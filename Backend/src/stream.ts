/**
 * Soroban event streaming via Horizon/Soroban RPC.
 *
 * Polls getEvents on the configured RPC endpoint and yields raw contract
 * events for the Kovara contract. Callers provide a cursor (latest processed
 * ledger) so the stream can resume after a restart.
 *
 * BE-42: Also provides replay recovery utilities so operators can re-process
 * a range of ledgers or specific event types after an interruption.
 */
 // const applied = await getAppliedMigrations(pool);
/**
 * Handle a Follow event.
 *
 * Inserts a directed edge (follower → followee) into the follow graph.
 * Idempotent: if the follow already exists the handler returns immediately
 * without issuing a database write.
 */
import { logger } from "./logger";

import { normalizeRawEvent } from "./normalize";
import {
  withRetry,
  classifyFailure,
  isPermanentError,
  parseRetryAfterMs,
  DEFAULT_MAX_ATTEMPTS,
} from "./retry";
import { buildIdempotencyKey, deriveEventId } from "./idempotency";
import { DeadLetterQueue, DeadLetterReason } from "./dead-letter";
import { EventStore } from "./event-store";
import { MetricDefinition, MetricsRegistry, metrics } from "./metrics";

    // current.requestCount++;
export interface RawEvent {
  type: string;
  ledger: number;
  ledgerClosedAt: string;
  contractId: string;
  id: string;
  pagingToken: string;
  topic: string[];
  value: string;
  txHash: string;
}

export interface StreamConfig {
  rpcUrl: string;
  contractId: string;
  startLedger: number;
  pollIntervalMs?: number;
  /**
   * BE-36: Optional metrics registry for event ingestion metrics. Defaults to
   * the process-wide registry so `/metrics` and `/api/v1/metrics` expose them
   * without extra wiring.
   */
  metricsRegistry?: MetricsRegistry;
  /**
   * BE-24: Maximum number of recent tx hashes to keep in the in-process
   * deduplication set.  Older entries are evicted in insertion order to
   * bound memory usage.  Defaults to 10 000.
   */
  dedupCacheSize?: number;
  /**
   * BE-42: Optional event type filter. When set, only events whose topic[0]
   * matches one of these strings are dispatched to the handler.
   */
  eventTypeFilter?: string[];
  /**
   * BA-033: Optional durable store used to persist/restore the latest safe
   * cursor, so a restart resumes exactly where the previous run left off
   * without re-processing committed events.
   */
  store?: EventStore;
  /**
   * BA-031: Optional durable store used to route repeated handler failures to
   * the dead-letter path. When omitted, failures are handled by the caller's
   * handler (e.g. status tracking) as before.
   */
  maxHandlerRetries?: number;
  /**
   * #650: Optional dead-letter queue. When set, an event that exhausts its retry
   * budget (or fails permanently) is recorded here with its full payload, so
   * the failure is inspectable and requeueable rather than only logged.
   */
  deadLetterQueue?: DeadLetterQueue;
}

/**
 * BE-36: Event ingestion source and lag metric definitions.
 *
 * `source` metrics describe the health and freshness of the RPC provider:
 * whether the last fetch worked, when it last succeeded, how many fetch cycles
 * succeeded or failed, and which ledger the source reports as its latest.
 *
 * `lag` metrics describe how far the stream is behind the source. An idle
 * stream (source reachable, no new events) has `ingest_lag_ledgers` at 0 and
 * `ingest_source_up` at 1. A lagging stream has a positive ledger lag, so the
 * two states are distinguishable from metrics alone. Every label set is
 * bounded: `source` is the configured RPC host and `outcome` is one of
 * `success` or `error`.
 */
export const INGEST_METRIC_DEFINITIONS: MetricDefinition[] = [
  {
    name: "ingest_source_up",
    type: "gauge",
    help: "1 when the last event source fetch succeeded, 0 otherwise.",
    labelNames: ["source"],
  },
  {
    name: "ingest_source_requests_total",
    type: "counter",
    help: "Total event source fetch cycles, by source and outcome.",
    labelNames: ["source", "outcome"],
  },
  {
    name: "ingest_source_last_success_timestamp_seconds",
    type: "gauge",
    help: "Unix time in seconds of the last successful event source fetch.",
    labelNames: ["source"],
  },
  {
    name: "ingest_source_latest_ledger",
    type: "gauge",
    help: "Latest ledger reported by the event source.",
    labelNames: ["source"],
  },
  {
    name: "ingest_processed_ledger",
    type: "gauge",
    help: "Highest ledger processed by the event stream.",
    labelNames: ["source"],
  },
  {
    name: "ingest_lag_ledgers",
    type: "gauge",
    help: "Ledgers between the latest source ledger and the processed ledger (0 when caught up).",
    labelNames: ["source"],
  },
  {
    name: "ingest_last_event_timestamp_seconds",
    type: "gauge",
    help: "Unix time in seconds when the stream last processed an event.",
    labelNames: ["source"],
  },
];

/** Ensure every ingestion metric is declared on `registry` (idempotent). */
export function registerIngestMetrics(registry: MetricsRegistry): void {
  for (const definition of INGEST_METRIC_DEFINITIONS) {
    registry.define(definition);
  }
}

/**
 * Bounded label for an RPC source. Uses the URL host so credentials, paths and
 * query strings never become label values; unparseable URLs map to a fixed
 * `unknown` value instead of creating one series per bad config string.
 */
export function ingestionSourceLabel(rpcUrl: string): string {
  try {
    return new URL(rpcUrl).host || "unknown";
  } catch {
    return "unknown";
  }
}

/** Record one fetch cycle outcome for a source. */
export function recordSourceFetch(
  registry: MetricsRegistry,
  source: string,
  outcome: "success" | "error",
  nowMs: number = Date.now()
): void {
  registry.increment("ingest_source_requests_total", { source, outcome });
  registry.setGauge("ingest_source_up", outcome === "success" ? 1 : 0, { source });
  if (outcome === "success") {
    registry.setGauge(
      "ingest_source_last_success_timestamp_seconds",
      Math.floor(nowMs / 1000),
      { source }
    );
  }
}

/**
 * Record how far the stream is behind the source. `lag` is clamped at 0 so a
 * source that briefly reports an older latest ledger never produces a
 * negative lag; `lag === 0` means caught up (idle or fully processed), while
 * `lag > 0` means the stream is lagging behind the source.
 */
export function recordSourceProgress(
  registry: MetricsRegistry,
  source: string,
  latestLedger: number,
  processedLedger: number
): void {
  registry.setGauge("ingest_source_latest_ledger", latestLedger, { source });
  registry.setGauge("ingest_processed_ledger", processedLedger, { source });
  registry.setGauge("ingest_lag_ledgers", Math.max(0, latestLedger - processedLedger), { source });
}

/** Record that the stream processed an event at `nowMs`. */
export function recordEventProcessed(
  registry: MetricsRegistry,
  source: string,
  nowMs: number = Date.now()
): void {
  registry.setGauge(
    "ingest_last_event_timestamp_seconds",
    Math.floor(nowMs / 1000),
    { source }
  );
}

export type EventHandler = (event: RawEvent) => Promise<void>;

/**
 * Validate that a raw event has the minimum required structure before dispatch.
 * Returns true if the event is structurally valid, false otherwise.
 */
export function validateEventPayload(event: unknown): event is RawEvent {
  if (!event || typeof event !== "object") return false;
  const e = event as Record<string, unknown>;
  if (typeof e.type !== "string" || e.type.trim() === "") return false;
  if (typeof e.ledger !== "number" || !Number.isInteger(e.ledger)) return false;
  if (typeof e.contractId !== "string" || e.contractId.trim() === "") return false;
  if (typeof e.id !== "string" || e.id.trim() === "") return false;
  if (typeof e.pagingToken !== "string" || e.pagingToken.trim() === "") return false;
  if (!Array.isArray(e.topic)) return false;
  if (typeof e.value !== "string") return false;
  if (typeof e.txHash !== "string" || e.txHash.trim() === "") return false;
  return true;
}

/**
 * BA-032: Verify that a structurally valid event belongs to the contract the
 * stream is configured for. Structural validation alone does not guarantee an
 * event came from the expected contract — a mismatched contract ID must be
 * rejected before persistence and dispatch.
 *
 * Returns true when the event's contractId matches the configured contract,
 * false otherwise.
 */
export function verifyContractOwnership(event: RawEvent, contractedContractId: string): boolean {
  if (!contractedContractId) return true;
  // Compare normalized (trimmed) identifiers to avoid spurious mismatches
  // caused by surrounding whitespace.
  return event.contractId.trim() === contractedContractId.trim();
}

const DEFAULT_POLL_INTERVAL_MS = 5_000;
const MAX_EVENTS_PER_PAGE = 100;
/**
 * #649: Handler attempts (the first try plus retries) before a failure is
 * dead-lettered. Shares the default with `retry.ts` so the RPC fetch and the
 * handler dispatch have one documented budget.
 */
const DEFAULT_MAX_HANDLER_RETRIES = DEFAULT_MAX_ATTEMPTS;
/**
 * BA-035: Cap for the progressive RPC backoff. After prolonged failures the
 * inter-poll delay grows toward this ceiling (60s) and resets on success.
 */
const MAX_BACKOFF_MS = 60_000;
/**
 * BA-037: Number of consecutive full pages that return the same cursor before
 * we treat the pagination as stalled and raise an error, avoiding an endless
 * tight loop. Repeated cursors never silently skip events — the stream stops
 * and surfaces the problem instead.
 */
const MAX_REPEATED_CURSOR = 3;
/**
 * BE-24: Default size of the in-memory tx-hash deduplication ring buffer.
 * Large enough to cover a typical replay window without exhausting memory.
 */
const DEFAULT_DEDUP_CACHE_SIZE = 10_000;

/** Hard ceiling on the in-memory set, whatever `dedupCacheSize` asks for. */
export const MAX_DEDUP_CACHE_SIZE = 100_000;

/**
 * Insertion-ordered set that evicts its oldest entry once full. This is only a
 * first-pass filter: the events table remains the authoritative deduplication.
 */
export class BoundedDedupSet {
  private readonly ids = new Set<string>();
  readonly capacity: number;

  constructor(requested: number = DEFAULT_DEDUP_CACHE_SIZE) {
    const size = Math.floor(requested);
    this.capacity = size >= 1 ? Math.min(size, MAX_DEDUP_CACHE_SIZE) : DEFAULT_DEDUP_CACHE_SIZE;
  }

  get size(): number {
    return this.ids.size;
  }

  has(id: string): boolean {
    return this.ids.has(id);
  }

  add(id: string): void {
    if (this.ids.has(id)) return;
    this.ids.add(id);
    if (this.ids.size > this.capacity) {
      const oldest = this.ids.values().next().value;
      if (oldest !== undefined) this.ids.delete(oldest);
    }
  }
}

const RPC_FETCH_TIMEOUT_MS = parseInt(process.env["RPC_FETCH_TIMEOUT_MS"] ?? "", 10) || 15_000;

/**
 * BA-036: Shape-validate a getEvents RPC result.
 *
 * Malformed provider responses must be surfaced as errors rather than being
 * silently coerced into an "empty page", which would hide a real provider
 * failure and could permanently stall ingestion. We validate the top-level
 * `result`, the `events` array, each event's structural fields, `latestLedger`,
 * and the pagination token carried by each event.
 *
 * Returns a normalized `{ events, latestLedger }` on success and throws an
 * Error describing the first schema violation it finds.
 */
export interface EventsResult {
  events: RawEvent[];
  latestLedger: number;
}

function validateLedger(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0) {
    throw new Error(`Invalid RPC result: ${field} must be a non-negative integer`);
  }
  return value;
}

function validateEventsResult(json: unknown): EventsResult {
  if (!json || typeof json !== "object") {
    throw new Error("Invalid RPC result: expected an object result");
  }
  const result = (json as Record<string, unknown>).result;
  if (!result || typeof result !== "object") {
    throw new Error("Invalid RPC result: missing object `result`");
  }
  const events = (result as Record<string, unknown>).events;
  if (!Array.isArray(events)) {
    throw new Error("Invalid RPC result: `result.events` is not an array");
  }

  const parsedEvents: RawEvent[] = [];
  for (const rawEvent of events) {
    if (!rawEvent || typeof rawEvent !== "object") {
      throw new Error("Invalid RPC result: event entry is not an object");
    }
    const e = rawEvent as Record<string, unknown>;
    if (typeof e.type !== "string" || e.type.trim() === "") {
      throw new Error("Invalid RPC result: event `type` must be a non-empty string");
    }
    if (typeof e.ledger !== "number" || !Number.isInteger(e.ledger) || e.ledger < 0) {
      throw new Error("Invalid RPC result: event `ledger` must be a non-negative integer");
    }
    if (typeof e.contractId !== "string" || e.contractId.trim() === "") {
      throw new Error("Invalid RPC result: event `contractId` must be a non-empty string");
    }
    // BE-002: a missing RPC id falls back to a derived stable identity; an
    // event without enough data to derive one is rejected by deriveEventId.
    let eventId = e.id;
    if (eventId === undefined || eventId === null || eventId === "") {
      eventId = deriveEventId({
        ledger: e.ledger,
        txHash: e.txHash as string,
        topic: e.topic as string[],
        value: e.value as string,
        pagingToken: typeof e.pagingToken === "string" ? e.pagingToken : undefined,
      });
    }
    if (typeof eventId !== "string" || eventId.trim() === "") {
      throw new Error("Invalid RPC result: event `id` must be a non-empty string");
    }
    if (typeof e.pagingToken !== "string" || e.pagingToken.trim() === "") {
      throw new Error("Invalid RPC result: event `pagingToken` (pagination) must be a non-empty string");
    }
    if (!Array.isArray(e.topic) || e.topic.some((t: unknown) => typeof t !== "string")) {
      throw new Error("Invalid RPC result: event `topic` must be an array of strings");
    }
    if (typeof e.value !== "string") {
      throw new Error("Invalid RPC result: event `value` must be a string");
    }
    if (typeof e.txHash !== "string") {
      throw new Error("Invalid RPC result: event `txHash` must be a string");
    }
    parsedEvents.push({ ...(rawEvent as RawEvent), id: eventId });
  }

  const latestLedger = validateLedger(
    (result as Record<string, unknown>).latestLedger,
    "result.latestLedger",
  );

  return { events: parsedEvents, latestLedger };
}

async function fetchEvents(
  rpcUrl: string,
  contractId: string,
  startLedger: number,
  cursor?: string
): Promise<{ events: RawEvent[]; latestLedger: number }> {
  const body: Record<string, unknown> = {
    jsonrpc: "2.0",
    id: 1,
    method: "getEvents",
    params: {
      // getEvents takes either a cursor or a start ledger, never both; after a
      // restart the persisted cursor alone decides where to resume.
      ...(cursor ? {} : { startLedger }),
      filters: [
        {
          type: "contract",
          contractIds: [contractId],
        },
      ],
      pagination: {
        limit: MAX_EVENTS_PER_PAGE,
        ...(cursor ? { cursor } : {}),
      },
    },
  };

  const controller = new AbortController();
  const timeoutId = setTimeout(() => controller.abort(), RPC_FETCH_TIMEOUT_MS);

  let response: Response;
  try {
    response = await fetch(rpcUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: controller.signal,
    });
  } finally {
    clearTimeout(timeoutId);
  }

  if (!response.ok) {
    // BE-004: carry the status and any Retry-After hint so withRetry can honour
    // it. The same cursor is re-requested, so no event is skipped or repeated.
    throw Object.assign(
      new Error(`RPC request failed: ${response.status} ${response.statusText}`),
      {
        status: response.status,
        retryAfterMs: parseRetryAfterMs(response.headers?.get("retry-after")),
      }
    );
  }

  const json = (await response.json()) as {
    result?: {
      events: RawEvent[];
      latestLedger: number;
    };
    error?: { message: string };
  };

  if (json.error) {
    throw new Error(`RPC error: ${json.error.message}`);
  }

  // BA-036: shape-validate the result so a malformed provider response is
  // surfaced instead of being silently treated as an empty page.
  return validateEventsResult(json);
}

/**
 * Stream Soroban contract events and invoke `handler` for each.
 *
 * Runs until `signal` is aborted. Maintains a cursor so restarts resume
 * without re-processing events. Returns the latest ledger seen.
 *
 * BE-24: An in-memory LRU-style ring buffer of recently seen event IDs
 * prevents the handler from being called twice for the same event when the
 * RPC layer returns overlapping pages or when the stream is restarted with
 * an overlapping start ledger. The database-level ON CONFLICT guards remain
 * in place as the authoritative deduplication layer; this is a cheaper
 * first-pass filter that avoids unnecessary round-trips.
 */
async function runStream(
  config: StreamConfig,
  handler: EventHandler,
  signal: AbortSignal
): Promise<void> {
  const pollMs = config.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
  // BE-36: register ingestion metrics on the configured registry (defaults to
  // the process-wide one) and derive the bounded source label once.
  const metricsRegistry = config.metricsRegistry ?? metrics;
  registerIngestMetrics(metricsRegistry);
  const source = ingestionSourceLabel(config.rpcUrl);
  // BE-003: clamp to at least 1 so a zero/negative/NaN size cannot evict the
  // entry just recorded and lose protection at the cursor boundary.
  const requestedCacheSize = Math.floor(config.dedupCacheSize ?? DEFAULT_DEDUP_CACHE_SIZE);
  const maxCacheSize = requestedCacheSize >= 1 ? requestedCacheSize : DEFAULT_DEDUP_CACHE_SIZE;
  const deadLetterQueue = config.deadLetterQueue;
  let cursor: string | undefined;
  let startLedger = config.startLedger;
  // BE-36: highest ledger the stream has fully processed; drives the lag gauge.
  let processedLedger = config.startLedger;
  const advanceProcessedLedger = (ledger: unknown): void => {
    if (typeof ledger === "number" && Number.isInteger(ledger) && ledger > processedLedger) {
      processedLedger = ledger;
    }
  };

  // BA-035: Progressive backoff across poll iterations. Grows on consecutive
  // failures up to MAX_BACKOFF_MS and resets after a successful fetch.
  let backoffMs = pollMs;
  let consecutiveFailures = 0;
  // BA-037: Repeated-cursor stall detection.
  let repeatedCursor = 0;
  // BA-033: Restore the last safe cursor when a durable store is configured so
  // a restart resumes exactly where the previous run left off instead of
  // depending on manual ledger input.
  if (config.store) {
    try {
      const saved = await config.store.loadCursor();
      if (saved) {
        cursor = saved;
        console.log(`[stream] Restored cursor from durable store: ${cursor}`);
      } else {
        console.log(`[stream] No persisted cursor found; starting from ledger ${startLedger}`);
      }
    } catch (err) {
      logger.warn("[stream] Could not restore cursor from durable store:", err);
    }
  } else {
    console.log(
      `[stream] No durable store configured; cursor held in-memory only (ledger ${startLedger}).`
    );
  }

  // BE-24: keyed by event.id rather than txHash so that two distinct events
  // within the same transaction are not merged.
  const seenEventIds = new BoundedDedupSet(config.dedupCacheSize);

  console.log(`[stream] Starting from ledger ${startLedger}, contract=${config.contractId}`);

  while (!signal.aborted) {
    try {
      // BA-037: remember the cursor we are fetching from so we can detect
      // pagination that makes no forward progress.
      const fetchCursor = cursor;
      let fetchResult: EventsResult;
      try {
        fetchResult = await withRetry(
          () => fetchEvents(config.rpcUrl, config.contractId, startLedger, fetchCursor),
          {
            maxAttempts: 3,
            baseDelayMs: 300,
            backoffMultiplier: 2,
            // #649: No isRetryable override — let classifyFailure decide. The
            // previous hand-rolled predicate returned `true` for any non-Error
            // and for messages it did not recognise, which retried permanent
            // failures such as a malformed-response validation error.
            operationLabel: "fetchEvents",
            log: logger,
            signal,
          }
        );
      } catch (fetchErr) {
        recordSourceFetch(metricsRegistry, source, "error");
        throw fetchErr;
      }
      recordSourceFetch(metricsRegistry, source, "success");
      const { events, latestLedger } = fetchResult;
      recordSourceProgress(metricsRegistry, source, latestLedger, processedLedger);

      // A successful fetch resets the progressive backoff (BA-035).
      consecutiveFailures = 0;
      backoffMs = pollMs;

      // BA-034: Do not advance past events whose handler throwing. We process
      // events in order; the first failure halts page advancement so the failed
      // event remains retryable on the next pass, while events before it were
      // already marked seen and will not be re-dispatched.
      let pageFailed = false;

      for (const event of events) {
        if (signal.aborted) break;
        if (!validateEventPayload(event)) {
          // BA-039: Route through the structured logger so the payload is
          // redacted before it reaches the console.
          logger.warn("skipping_invalid_event", {
            eventType: String((event as RawEvent).type),
          });
          cursor = (event as RawEvent).pagingToken;
          advanceProcessedLedger((event as RawEvent).ledger);
          continue;
        }

        const normalizedEvent = normalizeRawEvent(event);

        // BA-032: Reject events that do not belong to the configured contract
        // before they are persisted or dispatched. Structural validation alone
        // cannot guarantee contract ownership.
        if (!verifyContractOwnership(normalizedEvent, config.contractId)) {
          console.error(
            `[stream] Rejecting event from unexpected contract id=${normalizedEvent.id} ` +
              `contract=${normalizedEvent.contractId} (expected ${config.contractId})`
          );
          cursor = normalizedEvent.pagingToken;
          advanceProcessedLedger(normalizedEvent.ledger);
          continue;
        }

        if (
          config.eventTypeFilter &&
          !config.eventTypeFilter.includes(normalizedEvent.topic[0] ?? "")
        ) {
          cursor = normalizedEvent.pagingToken;
          advanceProcessedLedger(normalizedEvent.ledger);
          continue;
        }

        // BE-24: Skip already-processed events before hitting the handler or DB.
        if (seenEventIds.has(normalizedEvent.id)) {
          logger.info("skipping_duplicate_event", {
            eventId: normalizedEvent.id,
            txHash: normalizedEvent.txHash,
          });
          cursor = normalizedEvent.pagingToken;
          advanceProcessedLedger(normalizedEvent.ledger);
          continue;
        }

        // BA-034: a handler error must NOT advance the cursor, so the failed
        // event is retried on a subsequent fetch instead of being lost.
        //
        // #648/#649/#650: the retry and dead-letter decision is made here rather
        // than by a blind re-dispatch. A transient failure is retried with
        // jittered backoff; a permanent one, or a transient one that has
        // exhausted its budget, is written to the dead-letter queue with enough
        // context to debug it. Either way the cursor is not advanced, so the
        // event is revisited on the next pass.
        const idempotencyKey = buildIdempotencyKey(
          normalizedEvent.contractId,
          normalizedEvent.ledger,
          normalizedEvent.id
        );

        try {
          await withRetry(() => handler(normalizedEvent), {
            maxAttempts: config.maxHandlerRetries ?? DEFAULT_MAX_HANDLER_RETRIES,
            operationLabel: `handleEvent:${normalizedEvent.type}`,
            eventId: normalizedEvent.id,
            log: logger,
            signal,
          });
          // Processing succeeded, so this event no longer owes a retry.
          deadLetterQueue?.reset(idempotencyKey);
          advanceProcessedLedger(normalizedEvent.ledger);
          recordEventProcessed(metricsRegistry, source);
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err);
          const reason: DeadLetterReason = isPermanentError(err)
            ? "permanent_failure"
            : "retries_exhausted";

          logger.error("handler_error", {
            eventId: normalizedEvent.id,
            eventType: normalizedEvent.type,
            classification: classifyFailure(err),
            attempts: deadLetterQueue?.attemptsFor(idempotencyKey) ?? 0,
            err,
          });

          if (deadLetterQueue) {
            const deadLettered = await deadLetterQueue.fail(idempotencyKey, {
              eventId: normalizedEvent.id,
              contractId: normalizedEvent.contractId,
              txHash: normalizedEvent.txHash,
              ledger: normalizedEvent.ledger,
              topic: normalizedEvent.topic,
              value: normalizedEvent.value,
              error: message,
            });
            if (deadLettered) {
              logger.error("event_dead_lettered", {
                eventId: normalizedEvent.id,
                reason: deadLettered,
                attempts: deadLetterQueue.attemptsFor(idempotencyKey),
              });
            }
          } else if (config.store) {
            // No queue configured: fall back to the durable status column so
            // the failure is at least retained and inspectable.
            try {
              await config.store.deadLetter(normalizedEvent.id, message);
            } catch (storeErr) {
              logger.warn("Could not dead-letter event", {
                eventId: normalizedEvent.id,
                err: storeErr,
              });
            }
          }

          pageFailed = true;
          break;
        }

        seenEventIds.add(normalizedEvent.id);
        cursor = normalizedEvent.pagingToken;

        // BA-033: Persist the cursor only after the event was processed
        // successfully, so a restart resumes from a safe, committed position.
        if (config.store) {
          try {
            // BE-22: event status and checkpoint commit together.
            await config.store.commitProcessed(normalizedEvent.id, cursor);
          } catch (err) {
            logger.warn("[stream] Could not persist cursor:", err);
          }
        }
      }

      // BE-36: when a page is drained without failure, the stream has reached
      // the source head if the page was not full. Mark that ledger processed so
      // the lag gauge returns to 0 for an idle (caught-up) stream instead of
      // drifting behind `latestLedger`. A full page keeps the lag positive
      // until pagination catches up.
      if (!pageFailed && events.length < MAX_EVENTS_PER_PAGE) {
        advanceProcessedLedger(latestLedger);
      }
      recordSourceProgress(metricsRegistry, source, latestLedger, processedLedger);

      // BE-001: events skipped above (invalid, other contract, filtered,
      // duplicate) advance the in-memory cursor without a save. Once the whole
      // batch succeeded, persist the final cursor so a restart resumes past them.
      if (!pageFailed && !signal.aborted && config.store && cursor && cursor !== fetchCursor) {
        try {
          await config.store.saveCursor(cursor);
        } catch (err) {
          logger.warn("[stream] Could not persist cursor:", err);
        }
      }

      // BA-037: A full page that does not advance the cursor means the RPC
      // provider keeps returning the same page. Guard against the resulting
      // endless tight loop with a bounded retry that surfaces the stall.
      // A handler failure (BA-034) also means no advance, but that must fall
      // through to the backoff sleep below so the failed event is retried
      // without spinning.
      if (pageFailed) {
        // Keep `cursor` at the last successfully-dispatched event so the failed
        // event is retried on the next pass. Fall through to the sleep below.
      } else {
        if (events.length === MAX_EVENTS_PER_PAGE && cursor === fetchCursor) {
          repeatedCursor += 1;
          if (repeatedCursor > MAX_REPEATED_CURSOR) {
            throw new Error(
              `[stream] Pagination stalled: ${MAX_REPEATED_CURSOR} consecutive full pages ` +
              `returned the same cursor "${cursor}". Aborting to avoid an endless loop.`,
            );
          }
          continue; // allow a bounded number of retries before raising
        }
        if (repeatedCursor > 0) repeatedCursor = 0;

        if (events.length === MAX_EVENTS_PER_PAGE) {
          continue;
        }

        startLedger = latestLedger;
      }
    } catch (err) {
      // BA-035: grow the backoff on consecutive failures, capped, and abortable.
      consecutiveFailures += 1;
      backoffMs = Math.min(MAX_BACKOFF_MS, backoffMs * 2);
      logger.error("Error fetching events:", err);
    }

    // The abort listener is removed once the wait ends, so a long-running
    // stream does not accumulate one stale listener per poll.
    await new Promise<void>((resolve) => {
      const onAbort = (): void => {
        clearTimeout(timer);
        resolve();
      };
      const timer = setTimeout(() => {
        signal.removeEventListener("abort", onAbort);
        resolve();
      }, backoffMs);
      signal.addEventListener("abort", onAbort, { once: true });
    });
  }

  console.log("[stream] Stopped.");
}

/** Live subscriptions, one per RPC endpoint and contract. */
const activeStreams = new Map<string, { controller: AbortController; done: Promise<void> }>();

/**
 * Subscribe to contract events (BE-52).
 *
 * Only one subscription per RPC endpoint and contract can deliver at a time. If
 * a stream for the same key is still running — for example a reconnect started
 * before the old loop noticed it was dead — the stale one is aborted and fully
 * stopped before the new one starts, so each event reaches the consumer once.
 */
export async function streamEvents(
  config: StreamConfig,
  handler: EventHandler,
  signal: AbortSignal
): Promise<void> {
  const key = `${config.rpcUrl}|${config.contractId}`;

  let previous = activeStreams.get(key);
  while (previous) {
    logger.warn("stream_subscription_replaced", { contractId: config.contractId });
    previous.controller.abort();
    await previous.done.catch(() => undefined);
    previous = activeStreams.get(key);
  }

  const controller = new AbortController();
  const onAbort = (): void => controller.abort();
  if (signal.aborted) controller.abort();
  else signal.addEventListener("abort", onAbort, { once: true });

  const done = runStream(config, handler, controller.signal);
  const entry = { controller, done };
  activeStreams.set(key, entry);
  try {
    await done;
  } finally {
    signal.removeEventListener("abort", onAbort);
    if (activeStreams.get(key) === entry) activeStreams.delete(key);
  }
}

// ---------------------------------------------------------------------------
// BE-42: Replay recovery utilities
// ---------------------------------------------------------------------------

export interface ReplayConfig {
  rpcUrl: string;
  contractId: string;
  startLedger: number;
  endLedger: number;
  eventTypeFilter?: string[];
  batchSize?: number;
}

/**
 * Replay a range of ledgers (inclusive) by polling the RPC endpoint for every
 * ledger in [startLedger, endLedger].  Events that match the optional
 * eventTypeFilter are passed to `handler`.  No in-memory deduplication is
 * performed because the caller (or the handler's backing store) is expected to
 * enforce idempotency (e.g. ON CONFLICT DO NOTHING).
 *
 * Returns the number of events dispatched.
 */
export async function replayLedgerRange(
  config: ReplayConfig,
  handler: EventHandler,
  signal: AbortSignal,
): Promise<number> {
  const batchSize = config.batchSize ?? MAX_EVENTS_PER_PAGE;
  let totalDispatched = 0;
  let cursor: string | undefined;

  // BA-038: Reject invalid replay ranges before issuing any RPC requests.
  // The range is inclusive on both ends ([startLedger, endLedger]).
  if (!Number.isInteger(config.startLedger) || config.startLedger < 0) {
    throw new Error(
      `Invalid replay start ledger: ${config.startLedger}. Must be a non-negative integer.`
    );
  }
  if (!Number.isInteger(config.endLedger) || config.endLedger < 0) {
    throw new Error(
      `Invalid replay end ledger: ${config.endLedger}. Must be a non-negative integer.`
    );
  }
  if (config.startLedger > config.endLedger) {
    throw new Error(
      `Invalid replay range: start (${config.startLedger}) exceeds end (${config.endLedger}). ` +
        `The range is inclusive on both ends, so start must be <= end.`
    );
  }

  logger.info("replay_start", {
    startLedger: config.startLedger,
    endLedger: config.endLedger,
    contractId: config.contractId,
    eventTypes: config.eventTypeFilter?.join(",") ?? "all",
  });

  for (let ledger = config.startLedger; ledger <= config.endLedger && !signal.aborted; ledger++) {
    let hasMore = true;
    cursor = undefined;

    while (hasMore && !signal.aborted) {
      let repeatedCursor = 0;
      try {
        const { events } = await withRetry(
          () => fetchEvents(config.rpcUrl, config.contractId, ledger, cursor),
          {
            maxAttempts: 3,
            baseDelayMs: 300,
            backoffMultiplier: 2,
            // #649: classifyFailure decides, as in the live stream.
            operationLabel: "replayFetchEvents",
            log: logger,
            signal,
          },
        );

        // BA-037: record the cursor this page was fetched from so a page that
        // returns the same cursor can be detected and bounded.
        const fetchCursor: string | undefined = cursor;

        for (const event of events) {
          if (signal.aborted) break;
          if (!validateEventPayload(event)) continue;

          const normalized = normalizeRawEvent(event);

          // BA-032: Skip events from a contract other than the one being
          // replayed. Structural validity does not imply contract ownership.
          if (!verifyContractOwnership(normalized, config.contractId)) {
            console.error(
              `[replay] Skipping event from unexpected contract id=${normalized.id} ` +
                `contract=${normalized.contractId} (expected ${config.contractId})`
            );
            cursor = normalized.pagingToken;
            continue;
          }

          if (
            config.eventTypeFilter &&
            !config.eventTypeFilter.includes(normalized.topic[0] ?? "")
          ) {
            cursor = normalized.pagingToken;
            continue;
          }

          try {
            await handler(normalized);
            totalDispatched++;
          } catch (err) {
            logger.error("replay_handler_error", { eventId: normalized.id, err });
          }

          cursor = normalized.pagingToken;
        }

        hasMore = events.length === batchSize;

        // BA-037: a full page whose final cursor is unchanged means the provider
        // keeps returning the same page; abort instead of looping forever.
        if (hasMore && cursor === fetchCursor) {
          repeatedCursor += 1;
          if (repeatedCursor > MAX_REPEATED_CURSOR) {
            throw new Error(
              `[replay] Pagination stalled for ledger ${ledger}: ` +
              `${MAX_REPEATED_CURSOR} consecutive full pages returned the same cursor. ` +
              `Aborting to avoid an endless loop.`,
            );
          }
        }
      } catch (err) {
        logger.error("replay_fetch_error", { ledger, err });
        hasMore = false;
      }
    }
  }

  logger.info("replay_completed", { totalDispatched });
  return totalDispatched;
}

/**
 * Replay events for specific event types within a ledger range.
 * Convenience wrapper around `replayLedgerRange`.
 */
export async function replayEventTypes(
  config: ReplayConfig,
  handler: EventHandler,
  signal: AbortSignal,
): Promise<number> {
  return replayLedgerRange(
    {
      ...config,
      eventTypeFilter: config.eventTypeFilter,
    },
    handler,
    signal,
  );
}
