import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { type TestContext, test } from "node:test";
import { Cicada, ConflictError, InvalidError, NotFoundError, UnauthorizedError, WaitTimeoutError } from "../src/index.ts";

// Against a node that hosts the sample service's types, such as
// `cargo run -p cicada-sample-service -- serve --store /tmp/cicada.db --no-auth`.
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
  await assert.rejects(cicada.retry(sent.id), ConflictError);

  assert.equal(await cicada.cancel(sent.id), "cancelled");
  assert.equal(await cicada.cancel(sent.id), "finished");
  assert.equal(await cicada.cancel(randomUUID()), "notFound");
  const cancelled = await Array.fromAsync(cicada.outcomes({ prefix: address, status: "cancelled" }));
  assert.deepEqual(cancelled.map(o => o.id), [sent.id]);

  const again = await cicada.retry(sent.id);
  assert.ok(again && again.id !== sent.id);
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
