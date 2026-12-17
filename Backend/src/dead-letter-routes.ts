import { Router, Request, Response, NextFunction } from "express";
import { createHash, timingSafeEqual } from "crypto";
import { DeadLetterQueue, MAX_LIST_PAGE_SIZE } from "./dead-letter";

function matches(presented: string, expected: string): boolean {
  const digest = (value: string) => createHash("sha256").update(value).digest();
  return timingSafeEqual(digest(presented), digest(expected));
}

/**
 * Operator API for dead letters. Disabled unless `DEAD_LETTER_ADMIN_TOKEN` is
 * set. Requeueing only releases an event; it is reprocessed by the next startup
 * recovery pass, never automatically while dead.
 */
export function createDeadLetterRouter(
  queue: DeadLetterQueue,
  token: string | undefined = process.env.DEAD_LETTER_ADMIN_TOKEN
): Router {
  const router = Router();

  router.use((req: Request, res: Response, next: NextFunction): void => {
    if (!token) {
      res.status(503).json({ error: "Dead-letter API disabled", code: "DEAD_LETTER_DISABLED" });
      return;
    }
    const bearer = String(req.headers.authorization ?? "").replace(/^Bearer\s+/i, "");
    if (!matches(bearer, token)) {
      res.status(401).json({ error: "Invalid admin token", code: "UNAUTHORIZED" });
      return;
    }
    res.set("Cache-Control", "no-store");
    next();
  });

  router.get("/", async (req: Request, res: Response): Promise<void> => {
    const limit = req.query.limit === undefined ? 50 : Number(req.query.limit);
    const cursor = typeof req.query.cursor === "string" ? req.query.cursor : undefined;
    const validCursor = cursor === undefined || /^\d+$/.test(cursor);
    if (!Number.isInteger(limit) || limit < 1 || limit > MAX_LIST_PAGE_SIZE || !validCursor) {
      res.status(400).json({ error: "invalid limit or cursor", code: "INVALID_QUERY" });
      return;
    }
    res.json(await queue.listPage(limit, cursor));
  });

  router.post("/:key/requeue", async (req: Request, res: Response): Promise<void> => {
    const { requestedBy, reason } = (req.body ?? {}) as Record<string, unknown>;
    if (typeof requestedBy !== "string" || !requestedBy.trim() || typeof reason !== "string" || !reason.trim()) {
      res.status(400).json({ error: "requestedBy and reason are required", code: "INVALID_FIELD" });
      return;
    }
    const released = await queue.requeue(req.params.key, {
      requestedBy: requestedBy.trim(),
      reason: reason.trim(),
      source: "api",
    });
    if (!released) {
      res.status(404).json({ error: "Dead letter not found", code: "NOT_FOUND" });
      return;
    }
    res.status(202).json({ requeued: true });
  });

  return router;
}
