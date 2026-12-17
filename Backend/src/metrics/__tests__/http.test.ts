import { EventEmitter } from "events";
import type { NextFunction, Request, Response } from "express";
import {
  createMetricsMiddleware,
  HTTP_METRIC_DEFINITIONS,
  normalizeMethod,
  normalizeRoute,
  normalizeStatus,
  OTHER_METHOD,
  UNMATCHED_ROUTE,
  UNKNOWN_STATUS,
} from "../http";
import { MetricsRegistry } from "../registry";

describe("normalizeRoute", () => {
  it("prefers the matched route pattern", () => {
    expect(
      normalizeRoute({
        route: { path: "/:address" },
        baseUrl: "/api/v1/profiles",
        path: "/api/v1/profiles/GAB",
      })
    ).toBe("/api/v1/profiles/:address");
  });

  it("maps arbitrary unmatched URLs to one fixed label", () => {
    const paths = [
      "/",
      "/api/v1/profiles/GAZJ2EQV2ES6R5BLUNXMNFR5VN3HQF4KXJ2GM5Q7GQHT5XBC2CRX3GK3",
      "/api/v1/posts/12345",
      "/a/b/c/d/e/f",
      "/random-token-1",
      "/random-token-2",
      "/deep/arbitrary/path/with/many/unique/segments/12345",
    ];
    for (const path of paths) {
      expect(normalizeRoute({ route: undefined, baseUrl: "", path })).toBe(UNMATCHED_ROUTE);
    }
  });
});

describe("label bounds", () => {
  it("keeps standard HTTP methods and groups unknown methods", () => {
    expect(normalizeMethod("get")).toBe("GET");
    expect(normalizeMethod("POST")).toBe("POST");
    expect(normalizeMethod(undefined)).toBe("GET");
    expect(normalizeMethod("PROPFIND")).toBe(OTHER_METHOD);
    expect(normalizeMethod("X-RANDOM-METHOD")).toBe(OTHER_METHOD);
  });

  it("keeps valid status codes and clamps invalid values", () => {
    expect(normalizeStatus(200)).toBe("200");
    expect(normalizeStatus(404)).toBe("404");
    expect(normalizeStatus(99)).toBe(UNKNOWN_STATUS);
    expect(normalizeStatus(600)).toBe(UNKNOWN_STATUS);
    expect(normalizeStatus(200.5)).toBe(UNKNOWN_STATUS);
  });
});

interface Fake {
  req: Request;
  res: Response;
  next: NextFunction;
}

function fake(statusCode = 200, path = "/posts"): Fake {
  const res = new EventEmitter() as unknown as Response;
  (res as unknown as { statusCode: number }).statusCode = statusCode;
  const req = {
    method: "GET",
    path,
    baseUrl: "/api/v1",
    route: { path: "/" },
    headers: {},
  } as unknown as Request;
  return { req, res, next: jest.fn() };
}

describe("createMetricsMiddleware", () => {
  function make() {
    const registry = new MetricsRegistry(HTTP_METRIC_DEFINITIONS);
    const middleware = createMetricsMiddleware({
      registry,
      now: (() => {
        let t = 100;
        return () => (t += 25);
      })(),
    });
    return { registry, middleware };
  }

  it("records throughput, latency and in-flight on finish", () => {
    const { registry, middleware } = make();
    const { req, res, next } = fake(200);
    middleware(req, res, next);

    expect(next).toHaveBeenCalled();
    // While the request is open the gauge is 1.
    expect(
      registry.snapshot().gauges.find((g) => g.name === "http_requests_in_flight")?.value
    ).toBe(1);

    (res as unknown as EventEmitter).emit("finish");

    const snap = registry.snapshot();
    expect(snap.counters.find((c) => c.name === "http_requests_total")?.value).toBe(1);
    expect(snap.histograms.find((h) => h.name === "http_request_duration_ms")?.count).toBe(1);
    expect(snap.gauges.find((g) => g.name === "http_requests_in_flight")?.value).toBe(0);
    // No error counter for a 2xx response.
    expect(snap.counters.find((c) => c.name === "http_errors_total")).toBeUndefined();
  });

  it("counts 4xx/5xx responses as errors", () => {
    const { registry, middleware } = make();
    const { req, res } = fake(500);
    middleware(req, res, jest.fn());
    (res as unknown as EventEmitter).emit("finish");

    const errors = registry.snapshot().counters.find((c) => c.name === "http_errors_total");
    expect(errors).toMatchObject({ value: 1, labels: { status: "500" } });
  });

  it("records once even when both finish and close fire", () => {
    const { registry, middleware } = make();
    const { req, res } = fake(200);
    middleware(req, res, jest.fn());
    const emitter = res as unknown as EventEmitter;
    emitter.emit("finish");
    emitter.emit("close");

    const total = registry.snapshot().counters.find((c) => c.name === "http_requests_total");
    expect(total?.value).toBe(1);
  });

  it("records a client disconnect via close", () => {
    const { registry, middleware } = make();
    const { req, res } = fake(200);
    middleware(req, res, jest.fn());
    (res as unknown as EventEmitter).emit("close");
    expect(registry.snapshot().counters.find((c) => c.name === "http_requests_total")?.value).toBe(
      1
    );
  });

  it("keeps label cardinality fixed across arbitrary unmatched URLs", () => {
    const { registry, middleware } = make();
    for (let i = 0; i < 50; i += 1) {
      const { req, res } = fake(404, `/arbitrary/${i}/path/${Math.random().toString(36).slice(2)}`);
      (req as unknown as { route: unknown }).route = undefined;
      (req as unknown as { method: string }).method = i % 2 === 0 ? "GET" : "X-ARBITRARY";
      middleware(req, res, jest.fn());
      (res as unknown as EventEmitter).emit("finish");
    }

    const requests = registry
      .snapshot()
      .counters.filter((c) => c.name === "http_requests_total");
    const routes = new Set(requests.map((c) => c.labels.route));
    const methods = new Set(requests.map((c) => c.labels.method));
    expect(routes).toEqual(new Set([UNMATCHED_ROUTE]));
    expect(methods).toEqual(new Set(["GET", OTHER_METHOD]));
  });

  it("skips scrape and health paths so they do not inflate the numbers", () => {
    const { registry, middleware } = make();
    for (const path of ["/metrics", "/api/v1/metrics", "/health", "/version"]) {
      const { req, res, next } = fake(200, path);
      middleware(req, res, next);
      (res as unknown as EventEmitter).emit("finish");
      expect(next).toHaveBeenCalled();
    }
    expect(
      registry.snapshot().counters.find((c) => c.name === "http_requests_total")
    ).toBeUndefined();
  });
});
