import assert from "node:assert/strict";
import { test } from "node:test";
import { type ActorRef, Cicada } from "../src/index.ts";
import { testTurn, TurnFailed } from "../src/testing.ts";
import { type Codec, defineActor, notifications, PermanentFailure, t, type Turn } from "../src/worker/index.ts";

const counter = defineActor({
  type: "counter",
  state: t.object({ total: t.int() }),
  messages: { Add: t.object({ amount: t.int() }) },
  handle(turn, message) {
    if (message.type === "Add") turn.state.total += message.payload.amount;
  },
});

const messages = { ...notifications, Go: t.object({}), Big: t.object({ n: t.int64() }) };
const wideState = t.object({ total: t.int(), big: t.int64(), note: t.optional(t.string()) });
type Wide = { total: number; big: bigint; note?: string | undefined };
type WideTurn = Turn<Wide, typeof messages>;

/** Runs one turn that does `handle`, on the actor `wide/test` with the message `Go` and the id `m`. */
const run = (handle: (turn: WideTurn) => void | Promise<void>, state: object = {}) => {
  const wide = defineActor({ type: "wide", state: wideState, messages, handle });
  return testTurn(wide, { state: { total: 1, big: 2, ...state }, message: { type: "Go", id: "m" } });
};

test("the example of the guide", async () => {
  const result = await testTurn(counter, { state: { total: 1 }, message: { type: "Add", payload: { amount: 2 } } });
  assert.deepEqual(result, {
    ...{ state: { total: 3 }, stopped: false, sent: [], created: [], cancelled: [], watches: [], controls: [] },
  });
});

test("the state is saved when it is another one, changed in place or assigned", async () => {
  for (const handle of [
    (turn: WideTurn) => void (turn.state.big += 1n),
    (turn: WideTurn) => void (turn.state = { total: 1, big: 3n, note: undefined }),
    async (turn: WideTurn) => {
      const { state } = turn;
      await null;
      state.big = 3n;
    },
  ]) {
    assert.deepEqual((await run(handle)).state, { total: 1, big: 3n });
  }
});

test("the report says unchanged for a state that is the same, also when the store has a field that is not known", async () => {
  const report = async (handle: (turn: WideTurn) => void) => {
    const wide = defineActor({ type: "wide", state: wideState, messages, handle });
    let state: unknown;
    const { execute } = wide;
    const spied = { ...wide, execute: async (...args: Parameters<typeof execute>) => {
      const end = await execute(...args);
      state = end.report.kind === "returned" ? end.report.state : end.report;
      return end;
    } };
    await testTurn(spied, { state: { total: 1, big: 2, newer: true } as never, message: { type: "Go" } });
    return state;
  };
  assert.deepEqual(await report(() => {}), { kind: "unchanged" });
  assert.deepEqual(await report(turn => void (turn.state = { ...turn.state })), { kind: "unchanged" });
  assert.deepEqual(await report(turn => void turn.state.total++), { kind: "set", value: { total: 2, big: 2 } });
});

test("a state that does not fit at the end fails for good, and one before the turn runs no handler", async () => {
  const refused = (message: string) => ({ name: "TurnFailed", message, retryable: false });
  await assert.rejects(run(turn => void (turn.state.total = 0.5)), refused(
    "state: total: expected an integer from -9007199254740991 to 9007199254740991",
  ));
  await assert.rejects(run(turn => void (turn.state = undefined as never)), refused("state: expected a value that JSON can hold"));
  await assert.rejects(run(turn => void (turn.state.total = Number.NaN)), refused("state: JSON has no NaN: 'total'"));
  await assert.rejects(run(() => assert.fail(), { note: 1 }), refused("note: expected a text"));
  const wrong = { type: "Add", payload: { amount: "2" } } as never;
  await assert.rejects(testTurn(counter, { state: { total: 1 }, message: wrong }), /amount: expected an integer/);
});

test("the sends, with every option", async () => {
  const at = new Date("2026-01-01T00:00:00Z");
  let ids: string[] = [];
  const { sent } = await run(turn => {
    ids = [
      turn.send(counter.ref("a b"), "Add", { amount: 2 }),
      turn.send("other/a", "Anything"),
      turn.send({ type: "other", key: "a" }, "Go", { n: 2n ** 60n }, { delay: "1h", id: "mine", correlationId: "c" }),
      turn.sendSelf("Big", { n: 5 }, {
        deliverAt: at,
        headers: { h: "1" },
        retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "1s" } },
        retention: { done: { kind: "remove" } },
      }),
      turn.sendSelf("Go"),
    ];
  });
  assert.deepEqual(sent.map(({ id }) => id), ids);
  assert.equal(new Set(ids).size, 5);
  assert.deepEqual(sent.map(({ id: _, ...rest }) => rest), [
    { to: "counter/a%20b", type: "Add", payload: { amount: 2 }, headers: {} },
    { to: "other/a", type: "Anything", payload: {}, headers: {} },
    { to: "other/a", type: "Go", payload: { n: 2n ** 60n }, delay: "PT3600S", correlationId: "c", headers: {} },
    {
      ...{ to: "wide/test", type: "Big", payload: { n: 5 }, deliverAt: at.toISOString(), headers: { h: "1" } },
      retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "PT1S" } },
      retention: { done: { kind: "remove" } },
    },
    { to: "wide/test", type: "Go", payload: {}, headers: {} },
  ]);
});

test("creates, cancels, watches, controls and a stop", async () => {
  const result = await run(turn => {
    turn.create(counter.ref("a"), { total: 0 }, { labels: { repo: "mono" }, pinnedTo: turn.owner });
    turn.createChild("other/a", { any: 1 });
    turn.createChild("other/a", { any: 1 });
    turn.cancel("m1");
    turn.cancel("m1");
    turn.cancel(turn.send("other/a", "Go"));
    turn.watch(counter.ref("a"));
    turn.watch("billing");
    turn.watchExisting("other/a");
    turn.unwatch("*");
    turn.pause("other/a");
    turn.resume("other/a");
    turn.purge("other/a");
    turn.purge("other/a");
    turn.delete("other/b");
    turn.state.total = 9;
    turn.stop();
  });
  const child = { address: "other/a", state: { any: 1 }, child: true };
  assert.deepEqual(result, {
    state: { total: 1, big: 2n },
    stopped: true,
    sent: [],
    created: [
      { address: "counter/a", state: { total: 0 }, child: false, labels: { repo: "mono" }, pinnedTo: "test" },
      ...[child, child],
    ],
    cancelled: ["m1"],
    watches: [
      { target: "counter/a", set: true },
      { target: "billing", set: true },
      { target: "other/a", set: true, existing: true },
      { target: "*", set: false },
    ],
    controls: [
      { effect: "resume", actor: "other/a" },
      { effect: "purge", actor: "other/a" },
      { effect: "delete", actor: "other/b" },
    ],
  });
});

test("a call that cannot be done fails at once and for good, and leaves nothing behind", async () => {
  const cases: [string, (turn: WideTurn) => void][] = [
    ["send: expected deliverAt or delay, not both", turn => turn.send("a/b", "Go", {}, { delay: 1, deliverAt: new Date() })],
    ["send: A duration is", turn => turn.send("a/b", "Go", {}, { delay: "30" as "30s" })],
    ["send: headers: h: expected a text", turn => turn.send("a/b", "Go", {}, { headers: { h: 1 as never } })],
    ["sendSelf: n: expected an integer from", turn => turn.sendSelf("Big", { n: 2n ** 63n })],
    ["cancel: a turn cannot cancel its own message", turn => turn.cancel("m")],
    ["cancel: expected a text that is not blank", turn => turn.cancel("")],
    ["create: state: expected a value", turn => turn.create("a/b", undefined)],
    ["create: the state of an actor cannot be null", turn => turn.create("a/b", null)],
    ["create: labels: ", turn => turn.create("a/b", {}, { labels: { A: "b" } })],
    ["createChild: this turn creates a/b already", turn => (turn.create("a/b", {}), turn.createChild("a/b", {}))],
    ["create: this turn creates a/b already", turn => (turn.create("a/b", {}), turn.create("a/b", {}, { pinnedTo: "w" }))],
    ["delete: a turn cannot delete its own actor: call stop()", turn => turn.delete(turn.actor)],
    ["delete: this turn creates a/b already", turn => (turn.create("a/b", {}), turn.delete("a/b"))],
    ["watch: ", turn => turn.watch("Billing")],
    ["watchExisting: An actor is", turn => turn.watchExisting("billing")],
    ["pause: An actor is", turn => turn.pause("billing")],
  ];
  for (const [reason, handle] of cases) {
    await assert.rejects(run(handle), (error: TurnFailed) => {
      assert.ok(error.message.startsWith(reason), `${reason}, not ${error.message}`);
      assert.ok(!error.retryable && error.cause instanceof PermanentFailure);
      return true;
    });
  }
  const { sent, created } = await run(turn => {
    assert.throws(() => turn.send("a/b", "Go", {}, { headers: { h: 1 as never } }), PermanentFailure);
    assert.throws(() => turn.create("a/b", null), PermanentFailure);
  });
  assert.deepEqual([sent, created], [[], []]);
});

test("a reference of a definition checks its state and its messages at the call, any other target does not", async () => {
  const a = counter.ref("a");
  const half = "amount: expected an integer from -9007199254740991 to 9007199254740991";
  const cases: [string, (turn: WideTurn) => void][] = [
    [`send: ${half}`, turn => turn.send(a, "Add", { amount: 0.5 })],
    ["send: amount: expected a value", turn => turn.send(a, "Add", {} as never)],
    ["send: counter has no message 'Ad'", turn => turn.send(a, "Ad" as "Add", { amount: 1 })],
    ["send: counter has no message 'toString'", turn => turn.send(a, "toString" as "Add", { amount: 1 })],
    [`create: ${half.replace("amount", "total")}`, turn => turn.create(a, { total: 0.5 })],
    ["createChild: total: expected a value", turn => turn.createChild(a, {} as never)],
  ];
  for (const [message, handle] of cases) {
    await assert.rejects(run(handle), (error: TurnFailed) => {
      assert.deepEqual([error.message, error.retryable, error.cause instanceof PermanentFailure], [message, false, true]);
      return true;
    });
  }
  const { sent, created } = await run(turn => {
    turn.send(a, "Add", { amount: 1, newer: true } as { amount: number });
    // A copy, a plain reference and an address carry no definition.
    for (const to of [{ ...a } as ActorRef, { type: "counter", key: "b" }, "counter/c"]) {
      turn.send(to, "Ad", { amount: 0.5 });
      turn.create(to, { total: 0.5 });
      turn.createChild(typeof to === "string" ? "other/c" : { type: "other", key: to.key }, 0.5);
    }
  });
  assert.deepEqual(sent.map(({ type, payload }) => [type, payload]), [
    ["Add", { amount: 1, newer: true }],
    ...Array(3).fill(["Ad", { amount: 0.5 }]),
  ]);
  assert.deepEqual(created.filter(({ child }) => !child).map(({ state }) => state), Array(3).fill({ total: 0.5 }));

  // What it carries is seen by nobody else: not in JSON, not by an equality, not in its keys.
  assert.deepEqual(a, { type: "counter", key: "a" });
  assert.deepEqual(a, counter.ref("a"));
  assert.equal(JSON.stringify(a), '{"type":"counter","key":"a"}');
  assert.deepEqual(Reflect.ownKeys(a), ["type", "key"]);
});

test("only a type with the notifications may watch, and it gets them typed", async () => {
  const watch = (more: Record<string, Codec<unknown>>) => {
    const plain = defineActor({
      ...{ type: "plain", state: t.object({}), messages: { Go: t.object({}), ...more } },
      handle: turn => (turn.unwatch("a/b"), turn.watch("a/b")),
    });
    return testTurn(plain, { state: {}, message: { type: "Go" } });
  };
  const wrong: Record<string, Codec<unknown>>[] = [{}, { Failed: notifications.Failed }, { ...notifications, Stopped: t.object({}) }];
  for (const more of wrong) {
    await assert.rejects(watch(more), { message: /^watch: plain cannot watch: add `\.\.\.notifications` to its messages/ });
  }
  assert.equal((await watch(notifications)).watches.length, 2);

  const seen: string[] = [];
  const watcher = defineActor({
    ...{ type: "watcher", state: t.object({}), messages: notifications },
    handle(turn, message) {
      assert.equal(turn.message.notification, true);
      if (message.type === "Stopped") seen.push(`${message.payload.actor} ${message.payload.cause} by ${message.payload.by}`);
      else seen.push(`${message.payload.actor} ${message.payload.cause}: ${message.payload.error}`);
    },
  });
  const failed = { actor: "a/b", messageId: "m", messageType: "Go", payload: {}, error: "no", attempts: 1 };
  await testTurn(watcher, { state: {}, message: { type: "Failed", payload: { ...failed, cause: "handler" } } });
  await testTurn(watcher, { state: {}, message: { type: "Stopped", payload: { actor: "a/b", cause: "deleted", by: null } } });
  assert.deepEqual(seen, ["a/b handler: no", "a/b deleted by null"]);
});

test("a failure rejects with what was thrown and whether it is tried again", async () => {
  const error = new Error("smtp is down");
  await assert.rejects(run(() => Promise.reject(error)), { message: "smtp is down", retryable: true, cause: error });
  await assert.rejects(run(() => { throw new PermanentFailure("declined"); }), { message: "declined", retryable: false });
});

test("what the handler sees is what the test gives", async () => {
  const now = new Date("2026-02-03T04:05:06.789Z");
  let seen: unknown[] = [];
  const actor = defineActor({
    ...{ type: "seen", state: t.object({}), messages: { Go: t.object({}) } },
    handle: turn => {
      const { headers, attempt, from, to } = turn.message;
      seen = [turn.actor, turn.owner, turn.now, headers, attempt, from, to, turn.signal.aborted];
      turn.now.setFullYear(1);
      assert.deepEqual(turn.now, now, "a Date of its own");
    },
  });
  const message = { type: "Go", headers: { h: "1" }, attempt: 2, from: "a/b" } as const;
  await testTurn(actor, { state: {}, message, key: "a/é", now, owner: "w", signal: AbortSignal.abort() });
  assert.deepEqual(seen, ["seen/a%2F%C3%A9", "w", now, { h: "1" }, 2, "a/b", "seen/a%2F%C3%A9", true]);
  await assert.rejects(testTurn(actor, { state: {}, message: { type: "Go", from: "nobody" } }), TypeError);
});

// Checked by `npm run check`: nothing here runs.
const types = async (cicada: Cicada) => {
  const a = counter.ref("a");
  const reference: ActorRef<{ total: number }, { Add: { amount: number } }> = a;
  await cicada.create(a, { total: 0 });
  // @ts-expect-error: not the state
  await cicada.create(a, { totl: 0 });
  await cicada.send(a, "Add", { amount: 1 });
  // @ts-expect-error: no such message
  await cicada.send(a, "Ad", { amount: 1 });
  // @ts-expect-error: not the payload
  await cicada.send(a, "Add", { amount: "1" });
  (await cicada.state(a))?.total.toFixed();

  const wide = defineActor({
    ...{ type: "wide", state: wideState, messages },
    handle(turn, message) {
      if (message.type === "Big") turn.state.big += message.payload.n;
      // @ts-expect-error: only Big has an n
      message.payload.n;
      // @ts-expect-error: a bigint and a number do not add up
      turn.state.big += 1;
      turn.send(a, "Add", { amount: 1 }, { delay: "1s" });
      // @ts-expect-error: not the payload
      turn.send(a, "Add", { amout: 1 });
      // @ts-expect-error: Add needs its payload
      turn.send(a, "Add");
      turn.create(a, { total: 0 });
      // @ts-expect-error: not the state
      turn.createChild(a, {});
      // @ts-expect-error: Big needs its payload
      turn.sendSelf("Big");
      // @ts-expect-error: no such message
      turn.sendSelf("Bigger", {});
    },
  });
  // A client reads a small integer as a number, whatever its size in the schema.
  const big: number | bigint | undefined = (await cicada.state(wide.ref("a")))?.big;
  // @ts-expect-error: so it is not sure to be a bigint
  const sure: bigint | undefined = (await cicada.state(wide.ref("a")))?.big;
  await cicada.create(wide.ref("a"), { total: 1, big: 2 });
  await cicada.send(wide.ref("a"), "Go");

  const { state } = await testTurn(wide, { state: { total: 1, big: 2 }, message: { type: "Big", payload: { n: 1 } } });
  state.big += 1n;
  // @ts-expect-error: Big needs its payload
  await testTurn(wide, { state: { total: 1, big: 2 }, message: { type: "Big" } });
  // @ts-expect-error: not the state
  await testTurn(wide, { state: { total: 1 }, message: { type: "Go" } });
  return [reference, big, sure];
};
void types;
