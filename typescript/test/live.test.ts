import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { hostname, tmpdir } from "node:os";
import { join } from "node:path";
import { type TestContext, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { type ActorRef, Cicada, ConflictError, InvalidError, NotFoundError, UnauthorizedError, version, WaitTimeoutError } from "../src/index.ts";
import { DeadLetters } from "../src/actors.ts";
import { addressOf } from "../src/address.ts";
import { defineFlow, type FlowState, replyTo, sendReply } from "../src/flow/index.ts";
import { type Codec, defineActor, HttpTurnSource, notifications, PermanentFailure, t, Worker } from "../src/worker/index.ts";
import { signUp } from "./flow-worker.ts";

// Against a node that hosts the sample service's types, such as
// `cargo run -p cicada-sample-service -- serve --store /tmp/cicada.db --no-auth`, or the same with `dev`.
// `scripts/ci/typescript.sh` runs them against both, and there none may skip.
const { CICADA_SERVER: server, CICADA_TOKEN: token } = process.env;
const live = { skip: server ? false : "set CICADA_SERVER to the URL of a sample node", timeout: 60_000 };

type Counter = { count: number; lastSeq: number | bigint };

/** A client and a counter of its own, which is deleted at the end. */
async function setUp(t: TestContext, labels: Record<string, string> = {}) {
  const cicada = new Cicada(server ?? "", { token });
  const counter = { type: "e2e.counter", key: `ts/${randomUUID()} é` };
  const address = `e2e.counter/${encodeURIComponent(counter.key)}`;
  assert.deepEqual(await cicada.create(counter, { count: 0 }, { labels }), { address, created: true });
  t.after(() => cicada.delete(counter));
  return { cicada, counter, address };
}

test("create, send, wait, read and delete", live, async t => {
  const { cicada, counter, address } = await setUp(t);
  assert.equal((await cicada.create(counter, {})).created, false);

  const sent = await cicada.send(counter, "Step", { seq: 1 });
  assert.equal(sent.duplicate, false);
  const outcome = await cicada.waitOutcome(sent.id, { timeoutMs: 10_000 });
  assert.equal(outcome?.status, "done");
  assert.equal((await cicada.send(counter, "Step", { seq: 1 }, { id: sent.id })).duplicate, true);
  assert.equal((await cicada.sendAndWait(counter, "Step", { seq: 2 }, { timeoutMs: 10_000 }))?.status, "done");

  const state = await cicada.waitState<Counter>(counter, s => s.count >= 2, { timeoutMs: 10_000 });
  assert.equal(state?.lastSeq, 2);
  assert.equal((await cicada.get(address))?.address, address);
  await assert.rejects(cicada.waitState<Counter>(counter, s => s.count > 2, { timeoutMs: 100 }), WaitTimeoutError);

  assert.equal(await cicada.delete(counter), true);
  assert.equal(await cicada.delete(counter), false);
  assert.equal(await cicada.state(counter), null);
  await assert.rejects(cicada.send(counter, "Step", { seq: 3 }), NotFoundError);
  await assert.rejects(Array.fromAsync(cicada.children(counter)), NotFoundError);
});

test("2^63 - 1 goes to the node and comes back whole", live, async t => {
  const { cicada, counter } = await setUp(t);
  const seq = 2n ** 63n - 1n;
  const sent = await cicada.send(counter, "Step", { seq });
  assert.deepEqual((await cicada.message(sent.id))?.message.payload, { seq });
  await cicada.waitOutcome(sent.id);
  assert.equal((await cicada.state<Counter>(counter))?.lastSeq, seq);
});

test("a waiting message: listed, cancelled, sent again, delivered now", live, async t => {
  const { cicada, counter, address } = await setUp(t);
  assert.equal(await cicada.pause(counter), true);
  assert.equal((await cicada.get(counter))?.paused, true);
  const sent = await cicada.send(counter, "Step", { seq: 1 }, {
    delay: "1h",
    correlationId: "c",
    headers: { h: "1" },
    retry: { maxAttempts: 3, backoff: { kind: "exponential", initial: "500ms", max: "1m" } },
    retention: { done: { kind: "for", age: "1h" }, failed: { kind: "last", count: 3 } },
  });
  const [waiting] = await Array.fromAsync(cicada.mailbox(counter));
  assert.deepEqual([waiting?.id, waiting?.state, waiting?.headers], [sent.id, "pending", { h: "1" }]);
  assert.deepEqual((await Array.fromAsync(cicada.messages({ prefix: address }))).map(m => m.id), [sent.id]);
  const byFilter = cicada.messages({ prefix: address, messageType: "Step", correlationId: "c" });
  assert.deepEqual((await Array.fromAsync(byFilter)).map(m => m.id), [sent.id]);
  assert.deepEqual(await Array.fromAsync(cicada.messages({ prefix: address, overdue: true })), [], "not due, and paused");
  await assert.rejects(cicada.retry(sent.id), ConflictError);

  assert.equal(await cicada.cancel(sent.id), "cancelled");
  assert.equal(await cicada.cancel(sent.id), "finished");
  assert.equal(await cicada.cancel(randomUUID()), "notFound");
  const cancelled = await Array.fromAsync(cicada.outcomes({ prefix: address, status: "cancelled" }));
  assert.deepEqual(cancelled.map(o => o.id), [sent.id]);
  assert.deepEqual((await cicada.outcomes({ actor: counter, order: "desc" }).page()).items.map(o => o.id), [sent.id]);
  await assert.rejects(Array.fromAsync(cicada.outcomes({ actor: counter, prefix: address })), /exclude each other/);

  const again = await cicada.retry(sent.id);
  assert.ok(again && again.id !== sent.id);
  const [handled] = await Array.fromAsync(cicada.outcomes({ actor: counter, handled: true, messageType: "Step" }));
  assert.deepEqual([handled?.id, handled?.retriedBy, handled?.dismissedAt, handled?.node], [sent.id, again.id, null, null]);
  const later = await cicada.send(counter, "Step", { seq: 2 }, { deliverAt: new Date(Date.now() + 3_600_000) });
  assert.equal((await cicada.deliverNow(later.id))?.id, later.id);
  assert.equal(await cicada.resume(counter), true);
  assert.equal((await cicada.waitOutcome(later.id, { timeoutMs: 10_000 }))?.status, "done");
});

test("listings page by page, with labels", live, async t => {
  const label = randomUUID();
  const { cicada, address } = await setUp(t, { run: label });
  const other = await setUp(t, { run: label });
  const labels = { run: label };
  const both = [address, other.address].sort();
  assert.deepEqual(await Array.fromAsync(cicada.list({ prefix: "e2e.counter/", labels, limit: 1 })), both);
  const first = await cicada.listWithState<Counter>({ labels, limit: 1 }).page();
  assert.deepEqual(first.items.map(actor => [actor.address, actor.state.count]), [[both[0], 0]]);
  const second = await cicada.listWithState<Counter>({ labels, limit: 1 }).page(first.next);
  assert.deepEqual(second.items.map(actor => actor.address), [both[1]]);
  assert.deepEqual(await Array.fromAsync(cicada.children(address)), []);

  await cicada.pause(address);
  assert.deepEqual(await Array.fromAsync(cicada.list({ labels, paused: true })), [address]);
  assert.deepEqual(await Array.fromAsync(cicada.list({ labels, paused: false })), [other.address]);
  const counts = await cicada.stats({ prefix: address });
  assert.deepEqual([counts.actors, counts.paused, counts.types.map(of => of.type)], [1, 1, ["e2e.counter"]]);
});

test("types, health and what the node refuses", live, async t => {
  const { cicada, counter } = await setUp(t);
  assert.equal(await cicada.health(), true);
  assert.ok((await cicada.types()).some(type => type.name === "e2e.counter"));
  assert.deepEqual(Object.keys((await cicada.type("e2e.counter"))?.messages ?? {}), ["Step"]);
  assert.equal(await cicada.type("no.such.type"), null);
  await assert.rejects(cicada.send(counter, "Nothing"), InvalidError);
  await assert.rejects(cicada.send(counter, "Step", { seq: "one" }), InvalidError);
  await assert.rejects(cicada.rows("no-such-projection").page(), NotFoundError);
  if (token) await assert.rejects(new Cicada(server ?? "").types(), UnauthorizedError);
});

test("a paused type holds its actors, also one created later, until it is resumed", live, async t => {
  const { cicada } = await setUp(t);
  t.after(() => cicada.resumeType("e2e.counter"));
  assert.equal(await cicada.pauseType("e2e.counter"), true);
  assert.equal((await cicada.type("e2e.counter"))?.paused, true);
  const { counter } = await setUp(t);
  const { id } = await cicada.send(counter, "Step", { seq: 1 });
  await assert.rejects(cicada.waitOutcome(id, { timeoutMs: 300 }), WaitTimeoutError);
  assert.equal(await cicada.resumeType("e2e.counter"), true);
  assert.equal((await cicada.waitOutcome(id, { timeoutMs: 10_000 }))?.status, "done");
  assert.equal(await cicada.pauseType("no.such.type"), false);
});

test("a state is replaced at the version that was read, and not after it", live, async t => {
  const { cicada, counter, address } = await setUp(t);
  const read = await cicada.get<Counter>(counter);
  assert.ok(read);
  const replaced = await cicada.replaceState<Counter>(counter, { ...read.state, count: 41 }, read.version);
  assert.deepEqual([replaced?.address, replaced?.state.count, replaced?.version], [address, 41, read.version + 1]);
  await assert.rejects(cicada.replaceState(counter, read.state, read.version), ConflictError);
  await assert.rejects(cicada.replaceState<unknown>(counter, { count: "many" }, read.version + 1), InvalidError);
  assert.equal(await cicada.replaceState({ type: "e2e.counter", key: "no-such-actor" }, read.state, 0), null);
  const { id } = await cicada.send(counter, "Step", { seq: 1 });
  await cicada.waitOutcome(id, { timeoutMs: 10_000 });
  assert.equal((await cicada.state<Counter>(counter))?.count, 42, "the next turn starts from it");
});

test("many actors are paused, resumed and deleted in one call, and an empty selection is refused", live, async t => {
  const { cicada, counter, address } = await setUp(t);
  const twin = { type: "e2e.counter", key: `${counter.key}-twin` };
  const labels = { run: randomUUID() };
  await cicada.create(twin, { count: 0 }, { labels });
  const both = { prefix: address };
  assert.deepEqual(await cicada.bulkPauseActors(both), { affected: 2, more: false });
  assert.deepEqual(await cicada.bulkPauseActors(both), { affected: 0, more: false }, "they are paused already");
  assert.deepEqual(await cicada.bulkResumeActors({ actors: [counter] }), { affected: 1, more: false });
  assert.equal((await cicada.get(twin))?.paused, true);
  assert.deepEqual(await cicada.bulkDeleteActors({ labels }), { affected: 1, more: false });
  assert.deepEqual(await cicada.bulkDeleteActors(both), { affected: 1, more: false });
  assert.equal(await cicada.get(counter), null);
  for (const empty of [{ prefix: "" }, { prefix: address, labels: {} }, { actors: [] }, {} as { prefix: string }]) {
    await assert.rejects(cicada.bulkDeleteActors(empty), { status: 400 });
  }
});

test("the change stream says what to read again", live, async t => {
  const { cicada, counter, address } = await setUp(t);
  const stop = new AbortController();
  const seen: string[] = [];
  for await (const change of cicada.changes({ prefix: address, signal: stop.signal })) {
    seen.push(change.type);
    if (change.type === "resync" && seen.length === 1) await cicada.send(counter, "Step", { seq: 1 });
    if (change.type === "changed") {
      assert.equal(change.address, address);
      stop.abort();
    }
  }
  assert.equal(seen[0], "resync");
  assert.equal(seen.at(-1), "changed");
});

test("the groups: nodes, workers, turns, projections and watches, and what a counter's messages and mailbox do", live, async t => {
  const { cicada, counter, address } = await setUp(t);

  const stats = await cicada.stats({ prefix: address });
  assert.equal(stats.actors, 1);
  assert.equal(stats.pending, 0);
  assert.ok((await cicada.stats()).actors >= 1);

  const [node] = await cicada.nodes.list();
  assert.ok(node, "the node lists itself");
  assert.equal((await cicada.nodes.get(node.id))?.id, node.id);
  assert.equal(await cicada.nodes.get("no-such-node"), null);
  const serving = await cicada.node();
  assert.equal(serving.id, node.id);
  assert.deepEqual(serving.settings, node.settings);
  assert.ok(Array.isArray(await cicada.workers.list()));

  assert.equal(await cicada.turns.get(counter), null);
  assert.equal(await cicada.turns.cancel(counter), false);
  assert.deepEqual(await cicada.turns.list({ prefix: address }).page().then(page => page.items), []);

  // Two waiting messages: cancelled by id, sent again by id, and the copies purged from the mailbox.
  await cicada.pause(counter);
  const [one, two] = [await cicada.send(counter, "Step", { seq: 1 }), await cicada.send(counter, "Step", { seq: 2 })];
  assert.deepEqual(await cicada.bulkCancel({ ids: [one.id, two.id] }), { affected: 2, more: false });
  assert.deepEqual(await cicada.bulkRetry({ ids: [one.id, two.id] }), { affected: 2, more: false });
  assert.equal(await cicada.purgeMailbox(counter), 2);
  assert.equal(await cicada.purgeMailbox({ type: "e2e.counter", key: "no-such-actor" }), null);
  await cicada.resume(counter);

  const sent = await cicada.send(counter, "Step", { seq: 3 });
  await cicada.waitOutcome(sent.id, { timeoutMs: 10_000 });
  assert.deepEqual(await Array.fromAsync(cicada.caused(sent.id)), []);
  await assert.rejects(Array.fromAsync(cicada.caused("no-such-message")), NotFoundError);

  assert.equal(await cicada.removeType("no.such.type"), false);
  await assert.rejects(cicada.removeType("e2e.counter"), ConflictError);

  const projections = await cicada.projections.list();
  assert.ok(Array.isArray(projections));
  assert.ok(Array.isArray(await cicada.projections.undeclared()));
  assert.equal(await cicada.projections.schema("no-such-projection"), null);
  assert.equal(await cicada.projections.remove("no-such-projection"), null);
  await assert.rejects(Array.fromAsync(cicada.projections.changes("no-such-projection")), NotFoundError);

  const dead = { type: "cicada.dead-letters", key: "_" };
  assert.equal(await cicada.watch(dead, address), true);
  const watched = { watcher: dead, target: address };
  assert.deepEqual(await Array.fromAsync(cicada.watches.list(watched)), [{ watcher: "cicada.dead-letters/_", target: address }]);
  assert.equal(await cicada.watches.remove(dead, address), true);
  assert.equal(await cicada.watches.remove(dead, address), false);
  assert.deepEqual(await Array.fromAsync(cicada.watches.list(watched)), []);
});

/** An object with one integer, `field`: the schema for the node and the parser for the worker. */
const amount = <Field extends string>(field: Field): Codec<Record<Field, number>> => ({
  schema: { type: "object", properties: { [field]: { type: "integer" } }, required: [field], additionalProperties: false },
  parse(input) {
    const value = (input as Record<Field, unknown> | null)?.[field];
    if (typeof value !== "number" || !Number.isSafeInteger(value)) throw new Error(`${field} is a safe integer`);
    return { [field]: value } as Record<Field, number>;
  },
});

test("a worker written with the package runs a counter; a completion whose answer is lost counts once", live, async t => {
  let runs = 0;
  const counter = defineActor({
    type: "ts.counter",
    state: amount("count"),
    messages: { Add: amount("amount"), AddTwice: amount("amount") },
    handle(turn, { type, payload }) {
      runs++;
      const count = turn.state.count + payload.amount;
      if (!Number.isSafeInteger(count)) throw new PermanentFailure("the counter is full");
      turn.state.count = count;
      if (type === "AddTwice") turn.sendSelf("Add", payload);
    },
  });
  // The node takes the first report, and its answer gets lost.
  const completions: string[] = [];
  const lossy: typeof fetch = async (url, init) => {
    const answer = await fetch(url, init);
    if (!String(url).endsWith("/leases/complete")) return answer;
    completions.push(String(init?.body));
    if (completions.length > 1) return answer;
    await answer.arrayBuffer();
    throw new TypeError("fetch failed");
  };
  const owner = `ts-${randomUUID()}`;
  const worker = new Worker({
    source: new HttpTurnSource(server ?? "", { token, fetch: lossy }),
    owner,
    actors: [counter],
    pollIntervalMs: 50,
    log: () => {},
  });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  t.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const actor = { type: "ts.counter", key: randomUUID() };
  // Pinned, so that a second run of this test on the same node does not take its turns.
  await cicada.create(actor, { count: 2 }, { pinnedTo: owner });
  t.after(() => cicada.delete(actor));
  await assert.rejects(cicada.create({ ...actor, key: "bad" }, { count: "2" }), InvalidError);

  assert.equal((await cicada.sendAndWait(actor, "Add", { amount: 3 }, { timeoutMs: 10_000 }))?.status, "done");
  assert.deepEqual(await cicada.state(actor), { count: 5 });
  assert.equal(runs, 1);

  await cicada.send(actor, "AddTwice", { amount: 10 });
  assert.deepEqual(await cicada.waitState<{ count: number }>(actor, s => s.count >= 25), { count: 25 });
  // The worker repeats the lost report, and polls for the next turn at the same time: the repeat is not always the
  // second report. It is the one for the same message, and it may be a moment late.
  const first = JSON.parse(completions[0] ?? "{}") as { messageId: string };
  const again = () => completions.filter(body => (JSON.parse(body) as { messageId: string }).messageId === first.messageId);
  for (let tries = 0; again().length < 2 && tries < 100; tries++) await new Promise(resolve => setTimeout(resolve, 50));
  assert.deepEqual(again().slice(1, 2), [completions[0]], "the same report again");

  const retry = { maxAttempts: 3, backoff: { kind: "fixed", delay: "1s" } } as const;
  const full = await cicada.sendAndWait(actor, "Add", { amount: Number.MAX_SAFE_INTEGER }, { retry, timeoutMs: 10_000 });
  assert.deepEqual([full?.status, full?.error], ["failed", "the counter is full"]);
  const which = { actor, errorContains: "is full" };
  const open = () => Array.fromAsync(cicada.outcomes({ ...which, status: "failed", handled: false }));
  assert.equal((await cicada.bulkRetry({ ...which, until: new Date(0) })).affected, 0);
  assert.equal((await open()).length, 1);
  assert.deepEqual(await cicada.bulkDismiss(which), { affected: 1, more: false });
  assert.deepEqual(await open(), []);
  assert.equal((await cicada.bulkRetry(which)).affected, 0, "a filter leaves out what was dismissed");
  assert.deepEqual(await cicada.state(actor), { count: 25 });

  stop.abort();
  await running;
});

test("a worker is seen with what it is and the turn it runs", live, async context => {
  const began = Promise.withResolvers<void>();
  const open = Promise.withResolvers<void>();
  const slow = defineActor({
    type: "ts.slow",
    state: t.object({}),
    messages: { Work: t.object({}) },
    async handle() {
      began.resolve();
      await open.promise;
    },
  });
  const owner = `ts-${randomUUID()}`;
  const options = { label: "scans", appVersion: "2.1", concurrency: 3, pollIntervalMs: 50, log: () => {} };
  const worker = new Worker({ server: server ?? "", token, owner, actors: [slow], ...options });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  const cicada = new Cicada(server ?? "", { token });
  const actor = { type: "ts.slow", key: randomUUID() };
  context.after(async () => {
    open.resolve();
    stop.abort();
    await running;
    await cicada.delete(actor);
  });
  await cicada.create(actor, {}, { pinnedTo: owner });
  const sent = await cicada.send(actor, "Work", {});
  await began.promise;

  const seen = await cicada.workers.get(owner);
  assert.deepEqual(seen?.about, {
    ...{ label: "scans", hostname: hostname(), runtime: process.versions["bun"] ? `bun ${process.versions["bun"]}` : `node ${process.versions.node}` },
    ...{ clientVersion: version, appVersion: "2.1", concurrency: 3 },
  });
  assert.deepEqual([seen?.runningTurns, seen?.turns.length], [1, 1]);
  const [turn] = seen?.turns ?? [];
  assert.deepEqual([turn?.actor, turn?.messageId], [`ts.slow/${actor.key}`, sent.id]);
  assert.ok(Date.parse(turn?.startedAt ?? "") <= Date.now() + 60_000, "when the turn started");
  assert.equal(await cicada.workers.get("no-such-worker"), null);
});

test("a type with a retry policy is tried again by it, and by the sender's when there is one", live, async context => {
  const runs: number[] = [];
  const flaky = defineActor({
    type: "ts.flaky",
    state: t.object({}),
    messages: { Try: t.object({}) },
    retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "50ms" } },
    handle(turn) {
      runs.push(turn.message.failures);
      throw new Error(`run ${turn.message.failures + 1}`);
    },
  });
  const owner = `ts-${randomUUID()}`;
  const worker = new Worker({ server: server ?? "", token, owner, actors: [flaky], pollIntervalMs: 50, log: () => {} });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  context.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const actor = flaky.ref(randomUUID());
  await cicada.create(actor, {}, { pinnedTo: owner });
  context.after(() => cicada.delete(actor));
  const followed = await cicada.sendAndWait(actor, "Try", {}, { timeoutMs: 10_000 });
  assert.deepEqual([followed?.status, followed?.error, runs], ["failed", "run 3", [0, 1, 2]]);
  const retry = { maxAttempts: 1, backoff: { kind: "fixed", delay: "50ms" } } as const;
  const own = await cicada.sendAndWait(actor, "Try", {}, { timeoutMs: 10_000, retry });
  assert.deepEqual([own?.status, own?.error], ["failed", "run 1"]);
  stop.abort();
  await running;
});

test("actors written with t: the counter of the guide, a child, its watcher, and what the node refuses", live, async context => {
  const child = defineActor({
    type: "ts.t-child",
    state: t.object({}),
    messages: { End: t.object({}) },
    handle: turn => turn.stop(),
  });
  const counter = defineActor({
    type: "ts.t-counter",
    state: t.object({ total: t.int(), gone: t.optional(t.string()) }),
    messages: { ...notifications, Add: t.object({ amount: t.int() }), Spawn: t.object({}) },
    handle(turn, message) {
      if (message.type === "Add") turn.state.total += message.payload.amount;
      if (message.type === "Stopped") turn.state.gone = `${message.payload.actor} ${message.payload.cause}`;
      if (message.type !== "Spawn") return;
      const below = child.ref(turn.message.id);
      turn.createChild(below, {}, { pinnedTo: turn.owner, labels: { of: "ts" } });
      turn.watch(below);
      turn.send(below, "End", {}, { headers: { h: "1" }, retry: { maxAttempts: 2, backoff: { kind: "fixed", delay: "1s" } } });
      turn.sendSelf("Add", { amount: 100 }, { delay: "1h", id: `${turn.message.id}/late` });
      turn.sendSelf("Add", { amount: 10 });
    },
  });
  const wide = defineActor({
    type: "ts.t-wide",
    state: t.object({ i64: t.int64(), u64: t.uint64(), i32: t.int32(), u32: t.uint32(), int: t.int() }),
    messages: { Turn: t.object({}) },
    handle(turn) {
      turn.state.i64 = -turn.state.i64 - 1n;
      turn.state.u64--;
    },
  });
  const owner = `ts-${randomUUID()}`;
  const worker = new Worker({ server: server ?? "", token, owner, actors: [counter, child, wide], pollIntervalMs: 50 });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  context.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const a = counter.ref(randomUUID());
  await assert.rejects(cicada.create(a, { total: "1" } as never), InvalidError);
  await assert.rejects(cicada.create(a, {} as never), InvalidError);
  await cicada.create(a, { total: 1 }, { pinnedTo: owner });
  context.after(() => cicada.delete(a));
  await assert.rejects(cicada.send(a, "Add", { amount: 0.5 }), InvalidError);
  assert.equal((await cicada.sendAndWait(a, "Add", { amount: 2 }, { timeoutMs: 10_000 }))?.status, "done");
  assert.deepEqual(await cicada.state(a), { total: 3 });

  const spawn = await cicada.sendAndWait(a, "Spawn", {}, { timeoutMs: 10_000 });
  assert.equal(spawn?.status, "done", spawn?.error ?? "");
  const gone = `${addressOf(child.ref(spawn.id))} stopped`;
  assert.deepEqual(await cicada.waitState(a, s => s.gone !== undefined && s.total > 3), { total: 13, gone });
  assert.equal(await cicada.cancel(`${spawn.id}/late`), "cancelled");

  // The ends of every size go to the node and back, and one past them does not get in.
  const b = wide.ref(randomUUID());
  const ends = { i64: 2n ** 63n - 1n, u64: 2n ** 64n - 1n, i32: 2 ** 31 - 1, u32: 2 ** 32 - 1, int: Number.MAX_SAFE_INTEGER };
  const least = { i64: -(2n ** 63n), u64: 0, i32: -(2 ** 31), u32: 0, int: Number.MIN_SAFE_INTEGER };
  for (const [name, most] of Object.entries(ends)) {
    // The node reads what is below -2^63 as a float, and rounds the first 1024 of them up to it.
    const below = name === "i64" ? 1025n : 1n;
    for (const past of [BigInt(most) + 1n, BigInt(least[name as keyof typeof least]) - below]) {
      await assert.rejects(cicada.create(b, { ...ends, [name]: past }), InvalidError, `${name}: ${past}`);
    }
  }
  const low = wide.ref(randomUUID());
  await cicada.create(low, least, { pinnedTo: owner });
  context.after(() => cicada.delete(low));
  await cicada.create(b, ends, { pinnedTo: owner });
  context.after(() => cicada.delete(b));
  assert.equal((await cicada.sendAndWait(b, "Turn", {}, { timeoutMs: 10_000 }))?.status, "done");
  assert.deepEqual(await cicada.state(b), { ...ends, i64: -(2n ** 63n), u64: 2n ** 64n - 2n });

  stop.abort();
  await running;
});

test("a changed contract at the same version: `dev` takes it and a turn runs with it, `serve` refuses it", live, async t => {
  const define = <Field extends string>(field: Field) =>
    defineActor({ type, state: amount(field), messages: { Add: amount("amount") }, handle: turn => void turn.state[field]++ });
  const type = `ts.changed-${randomUUID()}`;
  const source = new HttpTurnSource(server ?? "", { token });
  const worker = (actor: ReturnType<typeof define>) =>
    new Worker({ source, actors: [actor], pollIntervalMs: 50, log: () => {} });
  const [old, changed] = [worker(define("before")), worker(define("after"))];
  await old.register();
  const { types, replacesContracts } = await source.types();
  if (!replacesContracts) {
    await assert.rejects(changed.register(), /with another contract, version 1 .* Raise the version of the actor/);
    assert.deepEqual((await source.types()).types, types);
    return;
  }
  const stop = new AbortController();
  await changed.register();
  const running = changed.run(stop.signal);
  t.after(() => stop.abort());
  const cicada = new Cicada(server ?? "", { token });
  const actor = { type, key: "a" };
  await cicada.create(actor, { after: 1 });
  t.after(() => cicada.delete(actor));
  assert.equal((await cicada.sendAndWait(actor, "Add", { amount: 1 }, { timeoutMs: 10_000 }))?.status, "done");
  assert.deepEqual(await cicada.state(actor), { after: 2 });
  await assert.rejects(old.runOnce(), /the contract was replaced after this worker started/);
  stop.abort();
  await running;
});

test("a flow goes on in a new worker after the first is killed, and calls no step twice", live, async context => {
  const folder = mkdtempSync(join(tmpdir(), "cicada-flow-"));
  context.after(() => rmSync(folder, { recursive: true, force: true }));
  const calls = join(folder, "calls");
  const owner = `ts-${randomUUID()}`;
  /** Starts a worker in a process of its own, and gives what kills it. */
  const start = (): (() => Promise<void>) => {
    const child = spawn(process.execPath, [fileURLToPath(new URL("flow-worker.ts", import.meta.url))], {
      env: { ...process.env, CICADA_FLOW_CALLS: calls, CICADA_FLOW_OWNER: owner, NODE_TEST_CONTEXT: "" },
      stdio: ["ignore", "inherit", "inherit"],
    });
    const kill = async () => {
      if (child.exitCode !== null || child.signalCode !== null) return;
      child.kill("SIGKILL");
      await once(child, "exit");
    };
    context.after(kill);
    return kill;
  };
  const lines = () => {
    const file = readFileSync(calls, { encoding: "utf8", flag: "a+" });
    return file.split("\n").filter(Boolean);
  };
  const started = async (count: number) => {
    while (lines().filter(line => line === "started").length < count) await new Promise(resolve => setTimeout(resolve, 20));
  };

  const cicada = new Cicada(server ?? "", { token });
  const run = signUp.ref(randomUUID());
  const address = addressOf(run);
  const kill = start();
  await started(1);
  // It naps for longer than the second worker takes to start: the first one is killed in it.
  await cicada.create(run, signUp.initial({ email: "a@example.test", nap: "2s" }), { pinnedTo: owner });
  context.after(() => cicada.delete(run));
  await cicada.send(run, "Continue");
  const asleep = await cicada.waitState(run, state => state.journal.length === 2, { timeoutMs: 20_000 });
  await kill();
  assert.deepEqual(asleep?.journal.map(entry => entry.id), ["create-account", "cool-off"]);
  const killSecond = start();
  await started(2);
  const waiting = await cicada.waitState(run, state => state.journal.length === 3, { timeoutMs: 20_000 });
  assert.equal(waiting?.journal[2]?.kind, "signal");
  await killSecond();
  // The signal comes while no worker runs.
  await cicada.send(run, "Signal", { name: "approval", value: { by: "ann" } });
  start();
  const done = await cicada.waitState(run, state => state.status === "done", { timeoutMs: 20_000 });
  assert.deepEqual(done?.output, { account: "account of a@example.test" });
  assert.deepEqual(lines().filter(line => line !== "started"), [
    `${address}/create-account`,
    `${address}/welcome account of a@example.test ann`,
  ]);
});

test("a flow asks an actor and a flow, tries a step again, and undoes its work when it is cancelled", live, async context => {
  const undone: string[] = [];
  let tries = 0;
  const desk = defineActor({
    type: "ts.desk",
    state: t.object({}),
    messages: { Review: t.object({ pull: t.int(), reply: replyTo }) },
    handle: (turn, { payload }) => void sendReply(turn, payload.reply, { ok: payload.pull > 1 }),
  });
  const build = defineFlow({
    ...{ type: "ts.build", input: t.object({ pull: t.int(), hold: t.boolean() }), output: t.string() },
    async run(step, { pull, hold }) {
      if (hold) await step.signal("never", t.json());
      const once = { retry: { maxAttempts: 2, backoff: { kind: "fixed", delay: "50ms" } } } as const;
      return step.run("compile", () => {
        if (++tries === 1) throw new Error("out of memory");
        return `build ${pull}`;
      }, once);
    },
    onCancel: async cleanup => cleanup.run("clean", () => void undone.push("build")).then(() => {}),
  });
  const ship = defineFlow({
    ...{ type: "ts.ship", input: t.object({ pull: t.int(), hold: t.boolean() }), output: t.array(t.string()) },
    async run(step, { pull, hold }) {
      const make = { child: {}, pinnedTo: owner };
      const asked = await step.request("ask", desk.ref(`${step.actor}`), "Review", reply => ({ pull, reply }), t.object({ ok: t.boolean() }), make);
      const review = await step.wait("reviewed", asked);
      const [lint, size] = await step.all("checks", [key => `lint ${key.split("/").at(-1)}`, () => pull]);
      const made = await step.requestFlow("build", build, step.actor, { pull, hold }, { pinnedTo: owner });
      const end = await step.wait("built", made);
      if (end.type !== "FlowDone") throw new PermanentFailure(end.type);
      return [`ok ${review.ok}`, lint, `size ${size}`, end.output];
    },
    async onCancel(cleanup) {
      const end = await cleanup.cancelFlow("build", build, "10s");
      await cleanup.run("undo", () => void undone.push(`ship after ${end === "timedOut" ? end : end?.type}`));
    },
  });
  const owner = `ts-${randomUUID()}`;
  const logged: string[] = [];
  const log = (text: string) => void logged.push(text);
  const worker = new Worker({ server: server ?? "", token, owner, actors: [desk], flows: [build, ship], pollIntervalMs: 50, log });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  context.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const start = async (input: { pull: number; hold: boolean }) => {
    const run = ship.ref(randomUUID());
    await cicada.create(run, ship.initial(input), { pinnedTo: owner });
    context.after(() => cicada.delete(run));
    await cicada.send(run, "Continue");
    return run;
  };
  const run = await start({ pull: 7, hold: false });
  const done = await cicada.waitState(run, state => state.status === "done", { timeoutMs: 20_000 });
  assert.deepEqual(done?.output, ["ok true", "lint checks:0", "size 7", "build 7"]);
  assert.match(logged.join("\n"), /^Step `compile` of ts\.build\/\S+ failed at attempt 1 and is tried again in PT0\.050S: out of memory$/);

  const held = await start({ pull: 1, hold: true });
  await cicada.waitState(held, state => state.journal.at(-1)?.id === "built", { timeoutMs: 20_000 });
  await cicada.send(held, "Cancel");
  const cancelled = await cicada.waitState(held, state => state.status === "cancelled", { timeoutMs: 20_000 });
  assert.equal(cancelled?.status, "cancelled");
  assert.deepEqual(undone, ["build", "ship after FlowCancelled"]);
  stop.abort();
  await running;
});

test("a run of a flow is started, signalled, awaited, cancelled and retried over HTTP alone", live, async context => {
  let mails = 0;
  const onboarding = defineFlow({
    ...{ type: "ts.onboarding", input: t.object({ email: t.string() }), output: t.object({ account: t.string(), by: t.string() }) },
    signals: { approval: t.object({ by: t.string() }) },
    async run(step, { email }) {
      const account = await step.run("account", () => `account of ${email}`);
      await step.run("mail", () => {
        // Every other mail of a broken address fails for good: a retry sends it again.
        if (email.startsWith("broken@") && ++mails % 2 === 1) throw new PermanentFailure("no mail server");
      });
      const approval = await step.signal("approval", t.object({ by: t.string() }));
      return { account, by: approval.by };
    },
  });
  const owner = `ts-${randomUUID()}`;
  const worker = new Worker({ server: server ?? "", token, owner, flows: [onboarding], pollIntervalMs: 50, log: () => {} });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  context.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const handle = (name: string) => {
    const key = `${name}-${randomUUID()}`;
    context.after(() => cicada.delete(onboarding.ref(key)));
    return Object.assign(cicada.flow(onboarding, key), { ref: onboarding.ref(key) });
  };
  const atSignal = (run: { ref: ActorRef<FlowState> }) =>
    cicada.waitState(run.ref, state => state.journal.at(-1)?.kind === "signal", { timeoutMs: 20_000 });

  // Start, signal, result; a second start finds the run.
  const run = handle("ann");
  assert.equal(await run.get(), null);
  const labels = { tenant: "acme" };
  assert.deepEqual(await run.start({ email: "ann@example.test" }, { labels }), { run: run.address, created: true });
  assert.equal((await run.start({ email: "other@example.test" })).created, false);
  await atSignal(run);
  assert.deepEqual(await run.get().then(view => [view?.status, view?.waiting]), ["running", "approval"]);
  await run.signal("approval", { by: "bob" });
  assert.deepEqual(await run.result({ timeoutMs: 20_000 }), { status: "done", output: { account: "account of ann@example.test", by: "bob" } });
  const ended = await run.get({ include: ["input", "results"] });
  assert.deepEqual([ended?.status, ended?.stuck, ended?.input], ["done", null, { email: "ann@example.test" }]);
  assert.deepEqual(ended?.steps?.map(({ kind, status }) => `${kind} ${status}`), ["step done", "step done", "signal done"]);
  assert.deepEqual(ended?.steps?.at(-1)?.result, { by: "bob" });
  // An ended run takes no signal, and a cancel of it is answered all the same.
  await assert.rejects(run.signal("approval", { by: "eve" }), ConflictError);
  await run.cancel();
  assert.equal((await run.result()).status, "done");

  // The list has it a moment later, and the node knows the flow with its input by the contract alone.
  const mine = { type: "ts.onboarding", prefix: run.address, startedSince: new Date(Date.now() - 600_000) };
  while ((await cicada.flows.list({ ...mine, status: "done" }).page()).items.length === 0) await sleep(50, undefined, { signal: context.signal });
  const [listed] = await Array.fromAsync(cicada.flows.list(mine));
  assert.deepEqual(listed && [listed.run, listed.type, listed.key, listed.labels], [run.address, "ts.onboarding", run.ref.key, labels]);
  assert.deepEqual(await Array.fromAsync(cicada.flows.list({ ...mine, stuck: true })), []);
  assert.equal((await cicada.flows.stats(mine)).total.done, 1);
  const form = (await cicada.flows.types()).find(({ type }) => type === "ts.onboarding")?.input as { properties: object } | undefined;
  assert.deepEqual(form?.properties, { email: { type: "string" } });

  // An input that does not fit the registered contract, and a flow that nobody registered.
  await assert.rejects(handle("bad").start({ email: 1 } as never), InvalidError);
  await assert.rejects(cicada.flow({ type: "ts.nobody" }, "a").start(), NotFoundError);

  // Cancel a run that waits.
  const held = handle("cid");
  await held.start({ email: "cid@example.test" });
  assert.deepEqual(await held.result({ timeoutMs: 100 }).catch(error => error instanceof WaitTimeoutError), true);
  await held.cancel();
  assert.deepEqual(await held.result({ timeoutMs: 20_000 }), { status: "cancelled" });

  // A run that failed for good: its reason, and a retry that goes on from the step.
  const broken = handle("dan");
  await broken.start({ email: "broken@example.test" });
  const failed = await broken.result({ timeoutMs: 20_000 });
  assert.equal(failed.status, "failed");
  assert.match(failed.status === "failed" ? failed.reason : "", /no mail server/);
  const retried = await broken.retry();
  assert.equal(retried.retries, 1);
  await assert.rejects(handle("never-started").retry(), NotFoundError);
  await atSignal(broken);
  await broken.signal("approval", { by: "eve" });
  assert.deepEqual(await broken.result({ timeoutMs: 20_000 }), { status: "done", output: { account: "account of broken@example.test", by: "eve" } });
  await assert.rejects(broken.retry(), ConflictError);
  // The retried run is deleted and starts again with the same handle: its failure is an end.
  await cicada.delete(broken.ref);
  assert.equal((await broken.start({ email: "broken@example.test" })).created, true);
  assert.equal((await broken.result({ timeoutMs: 20_000 })).status, "failed");

  // Many at once, by address and by filter: a run that was asked already is not asked again.
  const two = { runs: [broken.ref, run.ref, "ts.onboarding/gone"] };
  assert.deepEqual(await cicada.flows.retry(two), { affected: 1, more: false, complete: true });
  assert.deepEqual(await cicada.flows.cancel({ prefix: run.address }), { affected: 0, more: false, complete: true });
  await atSignal(broken);
  const past = { prefix: broken.address, endedUntil: new Date(Date.now() - 600_000) };
  assert.equal((await cicada.flows.retry(past)).affected, 0);
  assert.deepEqual(await Array.fromAsync(cicada.flows.list(past)), []);
  assert.deepEqual(await cicada.flows.cancel({ runs: [broken.ref] }), { affected: 1, more: false, complete: true });
  assert.deepEqual(await broken.result({ timeoutMs: 20_000 }), { status: "cancelled" });
  assert.deepEqual(await cicada.flows.cancel({ runs: [broken.ref] }), { affected: 0, more: false, complete: true });
  stop.abort();
  await running;
});

test("a flow ends with a failed reply sent again: by id, in bulk and by the dead letters", live, async context => {
  const desk = defineActor({
    type: "ts.reply-desk",
    state: t.object({}),
    messages: { Review: t.object({ reply: replyTo }) },
    handle: (turn, { payload }) => void sendReply(turn, payload.reply, "approved"),
  });
  const order = defineFlow({
    ...{ type: "ts.reply-order", input: t.object({}), output: t.string() },
    async run(step) {
      const asked = await step.request("ask", desk.ref(`${step.actor}`), "Review", reply => ({ reply }), t.string(), {
        child: {},
        pinnedTo: owner,
      });
      return step.wait("reviewed", asked);
    },
  });
  // While the worker is broken, each reply to a flow fails for good.
  const owner = `ts-${randomUUID()}`;
  let broken = true;
  const replies = new Set<string>();
  const breaking: typeof fetch = async (url, init) => {
    if (broken && String(url).endsWith("/leases/complete")) {
      const body = JSON.parse(String(init?.body));
      if (replies.has(body.messageId)) {
        const report = { kind: "failed", cause: "handler", retryable: false, reason: "no database" };
        return fetch(url, { ...init, body: JSON.stringify({ ...body, report }) });
      }
    }
    const answer = await fetch(url, init);
    if (String(url).endsWith("/leases")) {
      const { leases = [] } = (await answer.clone().json()) as { leases?: { message: { id: string; type: string } }[] };
      for (const { message } of leases) if (message.type === "Reply") replies.add(message.id);
    }
    return answer;
  };
  const source = new HttpTurnSource(server ?? "", { token, fetch: breaking });
  const worker = new Worker({ source, owner, actors: [desk], flows: [order], pollIntervalMs: 50, log: () => {} });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  context.after(() => stop.abort());

  const cicada = new Cicada(server ?? "", { token });
  const letters = DeadLetters("_");
  const ways: Record<string, (id: string) => Promise<unknown>> = {
    retry: id => cicada.retry(id),
    bulkRetry: async id => assert.equal((await cicada.bulkRetry({ ids: [id] })).affected, 1),
    async redrive(id) {
      await cicada.waitState(letters, state => id in (state.letters ?? {}), { timeoutMs: 10_000 });
      await cicada.sendAndWait(letters, "Redrive", { messageId: id }, { timeoutMs: 10_000 });
    },
  };
  for (const [way, sendAgain] of Object.entries(ways)) {
    broken = true;
    const run = order.ref(randomUUID());
    await cicada.create(run, order.initial({}), { pinnedTo: owner });
    context.after(() => cicada.delete(run));
    await cicada.send(run, "Continue");
    const failures = cicada.outcomes({ actor: run, status: "failed" });
    let failed = (await failures.page()).items[0];
    for (let tries = 0; !failed && tries < 400; tries++) {
      await sleep(25);
      failed = (await failures.page()).items[0];
    }
    assert.ok(failed, way);
    assert.equal(failed.error, "no database", way);
    assert.ok(replies.has(failed.id), way);
    assert.equal((await cicada.state(run))?.status, "running", way);
    broken = false;
    await sendAgain(failed.id);
    const done = await cicada.waitState(run, state => state.status === "done", { timeoutMs: 10_000 });
    assert.equal(done?.output, "approved", way);
  }
  stop.abort();
  await running;
});
