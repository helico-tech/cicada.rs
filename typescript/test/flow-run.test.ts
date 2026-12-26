import assert from "node:assert/strict";
import { test } from "node:test";
import {
  Cicada,
  ConflictError,
  ConnectionError,
  InvalidError,
  NotFoundError,
  UnauthorizedError,
  WaitTimeoutError,
  type wire,
} from "../src/index.ts";
import { blockProgram, fake, hang, json, problem, refused, type Seen } from "./fake.ts";

const flow = { type: "flows.onboarding" };
const run = (cicada: Cicada, key = "user-42") => cicada.flow(flow, key);
const at = "2026-12-25T10:00:00Z";

/** The run as `GET /flows/...` answers. */
const view = (status: wire.FlowRunStatus, more: Partial<wire.FlowRunView> = {}) =>
  json({ run: "flows.onboarding/user-42", status, startedAt: at, retries: 0, ...more });
const lines = (seen: Seen[]) => seen.map(({ method, path }) => `${method} ${path}`);

test("start puts the input and says whether it made the run", async () => {
  const { cicada, seen } = fake([
    json({ run: "flows.onboarding/user-42", created: true }, 201),
    json({ run: "flows.onboarding/user-42", created: false }, 200),
  ]);
  const input = { email: "a@example.com", big: 12345678901234567890n };
  assert.deepEqual(await cicada.flow(flow, "user-42").start(input), { run: "flows.onboarding/user-42", created: true });
  assert.deepEqual(await run(cicada).start(null), { run: "flows.onboarding/user-42", created: false });
  assert.deepEqual(await run(cicada).start(), { run: "flows.onboarding/user-42", created: false });
  assert.deepEqual(lines(seen), Array(3).fill("PUT /flows/flows.onboarding/user-42"));
  assert.equal(seen[0]?.body, '{"input":{"email":"a@example.com","big":12345678901234567890}}');
  assert.equal(seen[0]?.headers["content-type"], "application/json");
  assert.equal(seen[1]?.body, '{"input":null}');
});

test("start takes labels, and get asks for the input and the steps", async () => {
  const steps: wire.FlowStepView[] = [
    { id: "mail", phase: "main", kind: "step", status: "failed", at, until: null, error: "no", to: null, message: null, waitsFor: [] },
  ];
  const stuck: wire.FlowRunStuckView = { reason: "failed", error: "a bug", since: at, message: "m1" };
  const { cicada, seen } = fake([
    json({ run: "flows.onboarding/user-42", created: true }, 201),
    view("running", { steps, stuck }),
    view("running", { input: null }),
  ]);
  await run(cicada).start(null, { labels: { tenant: "acme" } });
  assert.equal(seen[0]?.body, '{"input":null,"labels":{"tenant":"acme"}}');
  const read = await run(cicada).get({ include: "steps" });
  assert.deepEqual([read?.stuck, read?.steps], [stuck, steps]);
  await run(cicada).get({ include: ["input", "results"] });
  const path = "GET /flows/flows.onboarding/user-42";
  assert.deepEqual(lines(seen).slice(1), [`${path}?include=steps`, `${path}?include=input&include=results`]);
});

test("a key is encoded as in the path of an actor", async () => {
  const { cicada, seen } = fake(view("running"));
  await cicada.flow(flow, "jan@example.com/x y").get();
  await cicada.flow({ type: "a.b" }, "k:1").get();
  assert.deepEqual(lines(seen), ["GET /flows/flows.onboarding/jan%40example.com%2Fx%20y", "GET /flows/a.b/k:1"]);
  assert.throws(() => cicada.flow(flow, ""), TypeError);
  assert.throws(() => cicada.flow({ type: "Not a type" }, "k"), TypeError);
});

test("start says what the node refuses", async () => {
  const wrong = fake(problem(422, "invalid-state", "the input has no email")).cicada;
  const error = await run(wrong).start({ mail: "x" }).catch((e: unknown) => e);
  assert.ok(error instanceof InvalidError);
  assert.equal(error.status, 422);
  assert.match(error.message, /the input has no email/);
  const none = fake(problem(404, "no-such-type")).cicada;
  const missing = await run(none).start().catch((e: unknown) => e);
  assert.ok(missing instanceof NotFoundError);
  assert.equal(missing.problem.type, "urn:cicada:problem:no-such-type");
  await assert.rejects(run(fake(problem(401, "unauthorized")).cicada).start(), UnauthorizedError);
});

test("a start is tried again after a failed attempt", async () => {
  const { cicada, seen } = fake([refused(), problem(503, "store-unavailable"), json({ run: "r", created: true }, 201)]);
  assert.equal((await run(cicada).start()).created, true);
  assert.equal(seen.length, 3);
});

test("get gives the run, or null for one that does not exist", async () => {
  const { cicada, seen } = fake([
    view("done", { output: { account: "a1" }, endedAt: at }),
    problem(404, "no-such-instance"),
    problem(404, "no-such-type"),
  ]);
  const done = await run(cicada).get();
  assert.equal(done?.status, "done");
  assert.deepEqual(done?.output, { account: "a1" });
  assert.equal(await run(cicada).get(), null);
  await assert.rejects(run(cicada).get(), NotFoundError);
  assert.deepEqual(lines(seen), Array(3).fill("GET /flows/flows.onboarding/user-42"));
});

test("signal posts a name, a value and an id, and is safe to repeat", async () => {
  const { cicada, seen } = fake([
    json({ id: "s1", deliverAt: at }, 202),
    json({ id: "s1", deliverAt: null }, 200),
    refused(),
    json({ id: "g", deliverAt: at }, 202),
  ]);
  assert.deepEqual(await run(cicada).signal("approval", { ok: true }, { id: "s1" }), {
    id: "s1",
    deliverAt: at,
    duplicate: false,
  });
  assert.deepEqual(await run(cicada).signal("approval", { ok: true }, { id: "s1" }), {
    id: "s1",
    deliverAt: null,
    duplicate: true,
  });
  assert.deepEqual(lines(seen.slice(0, 2)), Array(2).fill("POST /flows/flows.onboarding/user-42/signals"));
  assert.equal(seen[0]?.body, '{"name":"approval","value":{"ok":true},"id":"s1"}');

  // Without an id the client makes one, and a repeat after a lost answer has the same.
  await run(cicada).signal("approval", null);
  const [lost, again] = [seen[2], seen[3]].map(request => JSON.parse(request?.body ?? "") as Record<string, unknown>);
  assert.equal(typeof lost?.id, "string");
  assert.deepEqual(again, lost);
  assert.equal(lost?.value, null);
});

test("a signal to an ended run is a conflict, and to no run a not found", async () => {
  const ended = fake(problem(409, "flow-run-conflict", "the run has ended")).cicada;
  const conflict = await run(ended).signal("approval", true).catch((e: unknown) => e);
  assert.ok(conflict instanceof ConflictError);
  assert.equal(conflict.problem.type, "urn:cicada:problem:flow-run-conflict");
  assert.match(conflict.message, /the run has ended/);
  await assert.rejects(run(fake(problem(404, "no-such-instance")).cicada).signal("a", 1), NotFoundError);
});

test("cancel posts, and a run that has ended is answered all the same", async () => {
  const { cicada, seen } = fake([json({ id: "c1", deliverAt: at }, 202), problem(404, "no-such-instance")]);
  assert.deepEqual(await run(cicada).cancel(), { id: "c1", deliverAt: at, duplicate: false });
  assert.equal(seen[0]?.method, "POST");
  assert.equal(seen[0]?.path, "/flows/flows.onboarding/user-42/cancel");
  assert.equal(seen[0]?.body, null);
  await assert.rejects(run(cicada).cancel(), NotFoundError);
});

test("retry says how often the run was retried, and refuses a run that cannot be", async () => {
  const { cicada, seen } = fake([
    json({ id: "r1", deliverAt: at, retries: 1 }, 202),
    problem(409, "flow-run-conflict", "the run has not failed"),
    refused(),
  ]);
  assert.deepEqual(await run(cicada).retry(), { id: "r1", deliverAt: at, retries: 1 });
  assert.equal(seen[0]?.path, "/flows/flows.onboarding/user-42/retry");
  const refusal = await run(cicada).retry().catch((e: unknown) => e);
  assert.ok(refusal instanceof ConflictError);
  assert.match(refusal.message, /has not failed/);
  // It is not repeated by itself: a second one would count again.
  await assert.rejects(run(cicada).retry());
  assert.equal(seen.length, 3);
});

test("result gives how the run ended: done, cancelled or failed", async () => {
  const done = fake(view("done", { output: { account: "a1" } }));
  assert.deepEqual(await run(done.cicada).result(), { status: "done", output: { account: "a1" } });
  // A done run whose output is null, and one whose answer leaves it out.
  assert.deepEqual(await run(fake(view("done", { output: null })).cicada).result(), { status: "done", output: null });
  assert.deepEqual(await run(fake(view("done")).cicada).result(), { status: "done", output: null });
  assert.deepEqual(await run(fake(view("cancelled")).cicada).result(), { status: "cancelled" });
  const failed = view("failed", { failure: "no mail server", notRetryable: "x" });
  assert.deepEqual(await run(fake(failed).cicada).result(), { status: "failed", reason: "no mail server" });
});

test("result asks the node to wait, and asks again while the run goes on", async () => {
  const { cicada, seen } = fake([view("running", { waiting: "approval" }), view("cancelling"), view("done", { output: 1 })]);
  const outcome = await run(cicada).result({ timeoutMs: 5_000 });
  assert.deepEqual(outcome, { status: "done", output: 1 });
  assert.equal(seen.length, 3);
  for (const { method, path } of seen) assert.equal(`${method} ${path.split("?")[0]}`, "GET /flows/flows.onboarding/user-42");
  // The wait is what is left of the time, at most 30 seconds, and has no `retries` for a run never retried.
  const [first] = seen.map(({ path }) => new URL(`http://x${path}`).searchParams);
  const waited = Number(/^PT(.*)S$/.exec(first?.get("wait") ?? "")?.[1]);
  assert.ok(waited > 3 && waited <= 5, `${first?.get("wait")}`);
  assert.equal(first?.has("retries"), false);

  const long = fake(view("done"));
  await run(long.cicada).result({ timeoutMs: 600_000 });
  assert.equal(new URL(`http://x${long.seen[0]?.path}`).searchParams.get("wait"), "PT30S");
});

test("result after a retry waits for the end of that retry, not for the failure before it", async () => {
  const old = view("failed", { failure: "old failure" });
  const { cicada, seen } = fake([
    json({ id: "r1", deliverAt: at, retries: 2 }, 202),
    old,
    old,
    view("done", { output: "ok", retries: 2 }),
  ]);
  const handle = run(cicada);
  await handle.retry();
  // The node answers early with the run as it is, which has not taken the retry yet; that is no end.
  assert.deepEqual(await handle.result({ timeoutMs: 5_000 }), { status: "done", output: "ok" });
  assert.equal(seen.length, 4);
  // The node is not told how often: it would hold a new run under this key, which has no retries.
  for (const { path } of seen) assert.equal(new URL(`http://x${path}`).searchParams.has("retries"), false);

  // Not even at the deadline, when no wait is sent: the run as it was read last is in the error.
  const stale = fake(old).cicada.flow(flow, "k");
  const error = await stale.result({ timeoutMs: 0, retries: 1 }).catch((e: unknown) => e);
  assert.ok(error instanceof WaitTimeoutError);
  assert.equal((error.last as wire.FlowRunView).failure, "old failure");
  assert.deepEqual(await stale.result({ timeoutMs: 0 }), { status: "failed", reason: "old failure" });

  // A handle that did not retry can be told how often.
  const other = fake(view("done", { retries: 3 }));
  await run(other.cicada).result({ retries: 3 });
  assert.equal(new URL(`http://x${other.seen[0]?.path}`).searchParams.get("retries"), "3");
  await assert.rejects(run(fake(view("done", { retries: 0 })).cicada).result({ retries: 3, timeoutMs: 80 }), WaitTimeoutError);
});

test("result after a retry takes the end of a new run under the same key", async () => {
  const retried = json({ id: "r1", deliverAt: "2026-12-25T10:00:05.000250Z", retries: 1 }, 202);
  const old = view("failed", { failure: "old failure", endedAt: "2026-12-25T10:00:04Z" });
  const anew = { startedAt: "2026-12-25T10:00:09.5Z", retries: 0 };

  // The same handle starts it, once the retried run was deleted.
  const same = fake([
    retried,
    view("done", { output: 1, retries: 1 }),
    json({ run: "flows.onboarding/user-42", created: true }, 201),
    view("done", { ...anew, output: 2 }),
    view("failed", { ...anew, failure: "new failure" }),
  ]);
  const handle = run(same.cicada);
  await handle.retry();
  assert.deepEqual(await handle.result({ timeoutMs: 5_000 }), { status: "done", output: 1 });
  assert.equal((await handle.start()).created, true);
  assert.deepEqual(await handle.result({ timeoutMs: 5_000 }), { status: "done", output: 2 });
  assert.deepEqual(await handle.result({ timeoutMs: 5_000 }), { status: "failed", reason: "new failure" });
  assert.equal(same.seen.length, 5);

  // Another process starts it, while this handle still reads the failure from before the retry.
  for (const [end, outcome] of [
    [view("done", { ...anew, output: 2 }), { status: "done", output: 2 }],
    [view("failed", { ...anew, failure: "new failure" }), { status: "failed", reason: "new failure" }],
  ] as const) {
    const other = fake([retried, old, view("running", anew), end]);
    const waiting = run(other.cicada);
    await waiting.retry();
    assert.deepEqual(await waiting.result({ timeoutMs: 5_000 }), outcome);
    assert.equal(other.seen.length, 4);
  }

  // A retry of the new run counts from its own failure.
  const again = fake([
    json({ id: "r2", deliverAt: "2026-12-25T10:00:06Z", retries: 2 }, 202),
    json({ id: "r3", deliverAt: "2026-12-25T10:00:12Z", retries: 1 }, 202),
    view("failed", { ...anew, failure: "new failure" }),
    view("done", { ...anew, output: 3, retries: 1 }),
  ]);
  const twice = run(again.cicada);
  await twice.retry();
  await twice.retry();
  assert.deepEqual(await twice.result({ timeoutMs: 5_000 }), { status: "done", output: 3 });
});

test("result goes on over an outage, and says which run did not end in time", async () => {
  const { cicada, seen } = fake([refused(), problem(503, "store-unavailable"), view("done", { output: 7 })]);
  assert.deepEqual(await run(cicada).result({ timeoutMs: 5_000 }), { status: "done", output: 7 });
  assert.equal(seen.length, 3);

  const pending = await run(fake(view("running")).cicada).result({ timeoutMs: 120 }).catch((e: unknown) => e);
  assert.ok(pending instanceof WaitTimeoutError);
  assert.equal(pending.message, "Run flows.onboarding/user-42 did not end within 120 ms");
  assert.equal((pending.last as wire.FlowRunView).status, "running");

  // A node that takes the request and never answers: the deadline holds, 2 seconds late at the most.
  const start = performance.now();
  const hung = await run(fake(hang).cicada).result({ timeoutMs: 60 }).catch((e: unknown) => e);
  assert.ok(performance.now() - start < 2_900, "a request that hangs holds the wait up by 2 seconds at most");
  assert.ok(hung instanceof WaitTimeoutError);
  assert.equal(hung.last, undefined);
  assert.ok(hung.cause instanceof ConnectionError);

  const down = fake(refused());
  const unreachable = await run(down.cicada).result({ timeoutMs: 60 }).catch((e: unknown) => e);
  assert.ok(unreachable instanceof WaitTimeoutError);
  assert.equal(unreachable.last, undefined);
  assert.ok(unreachable.cause instanceof Error);

  // 0 reads once, without a wait.
  const once = fake(view("running"));
  await assert.rejects(run(once.cicada).result({ timeoutMs: 0 }), WaitTimeoutError);
  assert.equal(once.seen.length, 1);
  assert.equal(once.seen[0]?.path, "/flows/flows.onboarding/user-42");
  await assert.rejects(run(once.cicada).result({ timeoutMs: -1 }), TypeError);
});

test("result reads one last time, also when the program was busy until long after its deadline", async () => {
  // The first request waits for the end, and its time is over when the program goes on.
  const { cicada, seen } = fake([hang, view("done", { output: 7 })]);
  const start = performance.now();
  const wait = run(cicada).result({ timeoutMs: 300 });
  blockProgram();
  assert.deepEqual(await wait, { status: "done", output: 7 });
  assert.ok(performance.now() - start > 2_500, "the program was busy");
  assert.equal(seen.length, 2);
});

test("result for a run that does not exist, or that the token may not read, is an error", async () => {
  await assert.rejects(run(fake(problem(404, "no-such-instance")).cicada).result(), NotFoundError);
  await assert.rejects(run(fake(problem(404, "no-such-type")).cicada).result(), NotFoundError);
  await assert.rejects(run(fake(problem(403, "forbidden")).cicada).result(), UnauthorizedError);
});

test("a signal ends a wait for a run with its reason", async () => {
  for (const reply of [hang, view("running")]) {
    const stop = new AbortController();
    const reason = new Error("enough");
    setTimeout(() => stop.abort(reason), 20);
    const error = await run(fake(reply).cicada).result({ timeoutMs: 60_000, signal: stop.signal }).catch((e: unknown) => e);
    assert.equal(error, reason);
  }
});
