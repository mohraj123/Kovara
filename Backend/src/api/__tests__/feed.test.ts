import express from "express";
import request from "supertest";
import { Database, Post } from "../../db";
import { createFeedRouter } from "../../feed/routes";
import { createActivityRouter } from "../routes/activity";
import { PostgresActivityFeed } from "../../submissions/activity";
import type { ActivityItem, ActivityPage } from "../../submissions/activity";
import { decodeCursor, encodeCursor } from "../../utils/cursor-pagination.utils";

const NOW = Date.now();

function post(overrides: Partial<Post> = {}): Post {
  return {
    id: 1n,
    author: "GAUTHOR",
    content: "hello",
    deleted: false,
    tip_total: 0n,
    like_count: 0n,
    created_ledger: 100,
    deleted_ledger: null,
    created_at: new Date(NOW),
    deleted_at: null,
    ...overrides,
  };
}

function makeApp(posts: Post[]) {
  const db = {
    listPosts: jest.fn(async () => ({ posts, total: posts.length })),
  } as unknown as Database;
  const app = express();
  app.use(express.json());
  app.use("/feed", createFeedRouter(db));
  return app;
}

describe("GET /feed (#676)", () => {
  it("returns a ranked feed with explainable rules", async () => {
    const app = makeApp([
      post({ id: 1n, like_count: 10n, created_at: new Date(NOW - 3_600_000) }),
      post({ id: 2n, like_count: 500n, created_at: new Date(NOW - 86_400_000) }),
    ]);

    const res = await request(app).get("/feed?mode=ranked&limit=10");
    expect(res.status).toBe(200);
    expect(res.body.mode).toBe("ranked");
    expect(res.body.entries).toHaveLength(2);
    expect(res.body.ranking).toHaveProperty("weights");
    expect(res.body.entries[0]).toHaveProperty("signals");
    // Decimal-string fields, never numbers.
    expect(typeof res.body.entries[0].like_count).toBe("string");
  });

  it("supports explicit trending requests", async () => {
    const res = await request(makeApp([post()])).get("/feed?mode=trending");
    expect(res.status).toBe(200);
    expect(res.body.mode).toBe("trending");
    expect(res.body.ranking.trending_window_days).toBe(7);
  });

  it("returns 400 for an unknown mode", async () => {
    const res = await request(makeApp([])).get("/feed?mode=hot");
    expect(res.status).toBe(400);
    expect(res.body).toMatchObject({ code: "INVALID_MODE" });
  });

  it("returns 400 when the limit exceeds the cap", async () => {
    const res = await request(makeApp([])).get("/feed?limit=1000");
    expect(res.status).toBe(400);
    expect(res.body).toMatchObject({ code: "LIMIT_EXCEEDED" });
  });

  it("validates the trending window and passes a valid override", async () => {
    const invalid = await request(makeApp([])).get("/feed?mode=trending&trending_window_days=0");
    expect(invalid.status).toBe(400);
    expect(invalid.body).toMatchObject({ code: "INVALID_QUERY" });

    const excessive = await request(makeApp([])).get("/feed?mode=trending&trending_window_days=366");
    expect(excessive.status).toBe(400);
    expect(excessive.body).toMatchObject({ code: "LIMIT_EXCEEDED" });

    const valid = await request(makeApp([])).get("/feed?mode=trending&trending_window_days=14");
    expect(valid.status).toBe(200);
    expect(valid.body.ranking.trending_window_days).toBe(14);
  });

  it("returns an empty page rather than a 404 for a feed with no posts", async () => {
    const res = await request(makeApp([])).get("/feed");
    expect(res.status).toBe(200);
    expect(res.body).toMatchObject({ entries: [], total: 0, has_more: false });
  });
});

describe("activity pagination cursors (#1043)", () => {
  const ADDRESS = "GAZJ2EQV2ES6R5BLUNXMNFR5VN3HQF4KXJ2GM5Q7GQHT5XBC2CRX3GK3";
  const item: ActivityItem = {
    id: "submission:1",
    kind: "submission",
    occurredAt: "2026-01-01T00:00:00.000Z",
    submissionId: "1",
    details: {},
  };

  function makeActivityApp(page: ActivityPage) {
    const list = jest.fn(async () => page);
    const app = express();
    app.use("/activity", createActivityRouter({ list } as unknown as PostgresActivityFeed));
    return { app, list };
  }

  function page(overrides: Partial<ActivityPage> = {}): ActivityPage {
    return {
      address: ADDRESS,
      activities: [item],
      limit: 10,
      offset: 0,
      total: 20,
      hasMore: true,
      ...overrides,
    };
  }

  it("returns a next cursor only while more activity exists", async () => {
    const first = makeActivityApp(page());
    const firstRes = await request(first.app).get(`/activity/${ADDRESS}?limit=10`);
    expect(firstRes.status).toBe(200);
    expect(typeof firstRes.body.nextCursor).toBe("string");
    expect(decodeCursor(firstRes.body.nextCursor)).toBe("10");

    const last = makeActivityApp(page({ offset: 10, hasMore: false }));
    const lastRes = await request(last.app).get(`/activity/${ADDRESS}?limit=10&offset=10`);
    expect(lastRes.status).toBe(200);
    expect(lastRes.body).not.toHaveProperty("nextCursor");
  });

  it("decodes a validated cursor into the query offset", async () => {
    const { app, list } = makeActivityApp(page({ offset: 10 }));

    const res = await request(app)
      .get(`/activity/${ADDRESS}`)
      .query({ cursor: encodeCursor("10"), limit: "10" });

    expect(res.status).toBe(200);
    expect(list).toHaveBeenCalledWith(ADDRESS, 10, 10);
  });

  it("rejects a malformed or tampered cursor before querying", async () => {
    const { app, list } = makeActivityApp(page());

    const res = await request(app).get(`/activity/${ADDRESS}?cursor=tampered-cursor`);

    expect(res.status).toBe(400);
    expect(res.body).toMatchObject({ code: "INVALID_CURSOR" });
    expect(list).not.toHaveBeenCalled();
  });
});

describe("activity filters", () => {
  const ADDR = "GAZJ2EQV2ES6R5BLUNXMNFR5VN3HQF4KXJ2GM5Q7GQHT5XBC2CRX3GK3";

  function build() {
    const list = jest.fn().mockResolvedValue({ activities: [], hasMore: false });
    const app = express();
    app.use("/activity", createActivityRouter({ list } as unknown as PostgresActivityFeed));
    return { app, list };
  }

  it("composes kind and date filters", async () => {
    const { app, list } = build();
    const res = await request(app).get(`/activity/${ADDR}?kind=vote&from=2026-01-01&to=2026-02-01`);
    expect(res.status).toBe(200);
    expect(list).toHaveBeenCalledWith(ADDR, 20, 0, {
      kind: "vote",
      from: "2026-01-01T00:00:00.000Z",
      to: "2026-02-01T00:00:00.000Z",
    });
  });

  it.each(["from=nope", "from=2026-02-01&to=2026-01-01", "kind=other"])(
    "rejects %s with 400",
    async (query) => {
      const { app, list } = build();
      const res = await request(app).get(`/activity/${ADDR}?${query}`);
      expect(res.status).toBe(400);
      expect(list).not.toHaveBeenCalled();
    }
  );
describe("contributor activity includes tips and likes", () => {
  it("counts every source and shapes post-based entries", async () => {
    const query = jest
      .fn()
      .mockResolvedValueOnce({ rows: [{ total: "1" }] })
      .mockResolvedValueOnce({
        rows: [
          {
            id: "tip:abc",
            kind: "tip",
            occurred_at: "2026-01-01T00:00:00Z",
            submission_id: null,
            post_id: "4",
            details: { amount: "10" },
          },
        ],
      });
    const feed = new PostgresActivityFeed({ query } as never);

    const page = await feed.list("GABC", 10, 0);

    expect(query.mock.calls[0][0]).toContain("FROM tips");
    expect(query.mock.calls[0][0]).toContain("FROM likes");
    expect(page.activities[0]).toMatchObject({ kind: "tip", postId: "4" });
    expect(page.activities[0]).not.toHaveProperty("submissionId");
  });
});
