/**
 * HTTP and process metric definitions plus the recording middleware (#679).
 *
 * The three acceptance criteria map onto the definitions declared here:
 *
 *   - **latency** -> `http_request_duration_ms` (histogram, so percentiles are
 *     computable from the buckets);
 *   - **throughput** -> `http_requests_total` (+ `http_requests_in_flight` for
 *     the instantaneous concurrency);
 *   - **errors** -> `http_errors_total`, labelled by status.
 *
 * ## Why the route label is bounded
 *
 * A metric label may only take a bounded set of values. Labelled by the raw
 * path, every distinct address, id or random URL would create a new time
 * series and the registry would grow until the process died — a self-inflicted
 * denial of service that looks like a memory leak. `normalizeRoute` therefore
 * reduces a request to its matched route pattern (`/api/v1/profiles/:address`)
 * or to the single fixed label `unmatched` when no route matched. Cardinality
 * is then bounded by the number of routes defined in the app, not by the
 * number of URLs a client can invent. The `method` and `status` labels are
 * bounded the same way.
 */
import type { NextFunction, Request, RequestHandler, Response } from "express";
import { DEFAULT_LATENCY_BUCKETS_MS, MetricDefinition, MetricsRegistry } from "./registry";

/** Fixed route label used for every request that matched no route. */
export const UNMATCHED_ROUTE = "unmatched";
/** Fixed method label used for non-standard HTTP methods. */
export const OTHER_METHOD = "OTHER";
/** Fixed status label used for a status code outside the HTTP range. */
export const UNKNOWN_STATUS = "unknown";

/** HTTP methods that keep their own bounded label value. */
const KNOWN_METHODS = new Set(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]);

export const HTTP_METRIC_DEFINITIONS: MetricDefinition[] = [
  {
    name: "http_requests_total",
    type: "counter",
    help: "Total HTTP requests handled, by method, route and status.",
    labelNames: ["method", "route", "status"],
  },
  {
    name: "http_request_duration_ms",
    type: "histogram",
    help: "HTTP request latency in milliseconds, by method and route.",
    labelNames: ["method", "route"],
    buckets: DEFAULT_LATENCY_BUCKETS_MS,
  },
  {
    name: "http_errors_total",
    type: "counter",
    help: "HTTP requests that produced a 4xx or 5xx status, by method, route and status.",
    labelNames: ["method", "route", "status"],
  },
  {
    name: "http_requests_in_flight",
    type: "gauge",
    help: "HTTP requests currently being handled.",
    labelNames: [],
  },
  {
    name: "db_probe_duration_ms",
    type: "histogram",
    help: "Latency of the database probe performed by the health check.",
    labelNames: [],
    buckets: DEFAULT_LATENCY_BUCKETS_MS,
  },
  {
    name: "service_up",
    type: "gauge",
    help: "1 when the last health check reached the database, 0 otherwise.",
    labelNames: [],
  },
  {
    name: "process_uptime_seconds",
    type: "gauge",
    help: "Process uptime in seconds.",
    labelNames: [],
  },
  {
    name: "process_resident_memory_bytes",
    type: "gauge",
    help: "Resident memory size in bytes.",
    labelNames: [],
  },
];

/**
 * Reduce a request to a bounded route label.
 *
 * A matched route is preferred (`req.route.path`), because Express already knows
 * the pattern and it cannot drift from the router. Every unmatched request maps
 * to one fixed label (`unmatched`): an arbitrary URL path can contain any
 * string, so keeping any part of it would let a client create unlimited
 * distinct `route` label values (and therefore unlimited time series).
 */
export function normalizeRoute(
  req: Pick<Request, "route" | "baseUrl" | "path">
): string {
  const matched = req.route as { path?: string } | undefined;
  if (matched?.path) {
    return `${req.baseUrl ?? ""}${matched.path}` || "/";
  }
  return UNMATCHED_ROUTE;
}

/**
 * Bound the HTTP method label to the standard method list. Unusual or
 * extension methods are grouped under `OTHER`, so arbitrary method tokens
 * cannot grow label cardinality.
 */
export function normalizeMethod(method: string | undefined): string {
  const upper = (method ?? "GET").toUpperCase();
  return KNOWN_METHODS.has(upper) ? upper : OTHER_METHOD;
}

/**
 * Bound the status label to valid HTTP status codes (100-599). Node sets a
 * numeric status code, but clamping keeps the label bounded even if a handler
 * assigns an out-of-range value.
 */
export function normalizeStatus(statusCode: number): string {
  return Number.isInteger(statusCode) && statusCode >= 100 && statusCode <= 599
    ? String(statusCode)
    : UNKNOWN_STATUS;
}

export interface MetricsMiddlewareOptions {
  registry: MetricsRegistry;
  /** Paths that are not recorded; scraping must not inflate its own numbers. */
  skipPaths?: string[];
  /** Injectable clock for deterministic tests. */
  now?: () => number;
}

const DEFAULT_SKIP_PATHS = ["/metrics", "/api/v1/metrics", "/health", "/version"];

/**
 * Express middleware that records latency, throughput and errors for every
 * request. Metrics are written on `finish` (the response actually went out) and
 * also on `close` when the client went away first — a slow request abandoned by
 * its client is exactly the kind of thing an operator needs to see, so it is
 * counted rather than dropped.
 */
export function createMetricsMiddleware(options: MetricsMiddlewareOptions): RequestHandler {
  const { registry } = options;
  const now = options.now ?? (() => Date.now());
  const skip = new Set(options.skipPaths ?? DEFAULT_SKIP_PATHS);

  // Per-instance concurrency counter. A module-level counter would be shared
  // across app instances (tests build many), and reading the gauge back out of
  // the registry on every request would be O(series).
  let inFlight = 0;

  return (req: Request, res: Response, next: NextFunction): void => {
    const path = (req.path ?? "").split("?")[0];
    if (skip.has(path)) {
      next();
      return;
    }

    const startedAt = now();
    inFlight += 1;
    registry.setGauge("http_requests_in_flight", inFlight);

    let recorded = false;
    const record = (): void => {
      if (recorded) return;
      recorded = true;

      const durationMs = Math.max(0, now() - startedAt);
      const method = normalizeMethod(req.method);
      const route = normalizeRoute(req);
      const status = normalizeStatus(res.statusCode);

      registry.increment("http_requests_total", { method, route, status });
      registry.observe("http_request_duration_ms", durationMs, { method, route });
      if (res.statusCode >= 400) {
        registry.increment("http_errors_total", { method, route, status });
      }
      inFlight = Math.max(0, inFlight - 1);
      registry.setGauge("http_requests_in_flight", inFlight);
    };

    // `finish` covers the normal path; `close` covers a client that disconnects
    // before the response is sent. `recorded` makes the pair idempotent.
    res.on("finish", record);
    res.on("close", record);
    next();
  };
}

/**
 * Refresh process-level gauges. Called by the `/metrics` handlers so a scrape
 * reports the value at scrape time rather than at startup.
 */
export function refreshProcessMetrics(registry: MetricsRegistry): void {
  // Guarded so a registry built without the process definitions (a focused unit
  // test, a custom embed) still renders instead of throwing on a scrape.
  if (registry.has("process_uptime_seconds")) {
    registry.setGauge("process_uptime_seconds", process.uptime());
  }
  const memory = typeof process.memoryUsage === "function" ? process.memoryUsage() : undefined;
  if (memory && registry.has("process_resident_memory_bytes")) {
    registry.setGauge("process_resident_memory_bytes", memory.rss);
  }
}
