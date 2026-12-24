import assert from "node:assert/strict";
import { type TestContext, test } from "node:test";
import { InvalidError, UnauthorizedError, UnavailableError } from "../src/index.ts";
import {
  type Codec,
  type CompleteResult,
  contractHash,
  defineActor,
  type LeaseResult,
  PermanentFailure,
  type RenewResult,
  type RegisterResult,
  type Turn,
  TurnInterrupted,
  type TurnLease,
  type TurnReport,
  type TurnSource,
  Worker,
  type WorkerOptions,
} from "../src/worker/index.ts";
import { parseExact, parseJson, plain, writeJson } from "../src/json.ts";
import { settle } from "./fake.ts";

const integer: Codec<number> = {
  schema: { type: "integer" },
  parse(input) {
    if (!Number.isSafeInteger(input)) throw new Error("expected an integer");
    return input as number;
  },
};
const messages = { Add: integer };
type CounterTurn = Turn<number, typeof messages>;

const problem = (status: number) => ({ type: "about:blank", title: "T", status });
const unavailable = () => new UnavailableError(503, problem(503));
const renewed: RenewResult = { result: "renewed", ttl: "PT0.3S", leaseUntil: "2026-01-01T00:00:00Z", cancelRequested: false };
const completed: CompleteResult = {
  ...{ result: "completed", outcome: { kind: "done" }, cause: null },
  ...{ version: 1, sent: [], cancelled: [] },
};

/** A worker of one counter on a source that gives one lease again and again, and what the source was told. */
function harness(
  handle: (turn: CounterTurn, message: { type: "Add"; payload: number }) => void | Promise<void>,
  options: Partial<WorkerOptions> = {},
) {
  const actor = defineActor({ name: "counter", state: integer, messages, handle });
  const lease: TurnLease = {
    ...{ actor: "counter/a", epoch: 9007199254740993n, ttl: "PT0.3S", state: 17, version: 1 },
    ...{ claimedAt: "2026-01-01T00:00:00Z", leaseUntil: "2026-01-01T00:00:00Z" },
    message: {
      ...{ id: "m1", type: "Add", payload: 3, to: "counter/a", from: null, deliverAt: "2026-01-01T00:00:00Z" },
      ...{ correlationId: null, headers: {}, seq: 1, attempt: 1, failures: 0, lostClaims: 0, lastError: null },
      ...{ retry: null, causedBy: null, retention: null, notification: false },
    },
  };
  const reports: TurnReport[] = [];
  const released: unknown[] = [];
  const logged: string[] = [];
  const source: TurnSource = {
    types: async () => [],
    async register(name, contract): Promise<RegisterResult> {
      const hash = await contractHash(writeJson({ type: name, ...contract }));
      return { result: "registered", type: { version: 1, baseVersion: 0, ...contract, name, hash } as never };
    },
    async lease(owner, types, limit): Promise<LeaseResult> {
      assert.deepEqual([owner, Object.keys(types), limit], ["w", ["counter"], 1]);
      return { result: "leased", leases: [lease] };
    },
    renew: async () => renewed,
    async release(actor, epoch) {
      released.push([actor, epoch]);
    },
    async complete(actor, epoch, id, report) {
      assert.deepEqual([actor, epoch, id], [lease.actor, lease.epoch, lease.message.id]);
      reports.push(report);
      return completed;
    },
  };
  const log = (text: string) => void logged.push(text);
  const worker = new Worker({ owner: "w", actors: [actor], source, log, ...options });
  return { actor, worker, source, lease, reports, released, logged };
}

/** Time that only the test moves on. Register before a run: the hash of a contract is made on a thread of its own. */
function clock(t: TestContext) {
  let now = 0;
  t.mock.method(performance, "now", () => now);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  return {
    async advance(ms: number) {
      for (let left = ms; left > 0; left -= 5) {
        now += Math.min(5, left);
        t.mock.timers.tick(Math.min(5, left));
        await settle();
      }
    },
    /** A handler that holds the thread: the clock goes on, and no timer runs. */
    block: (ms: number) => void (now += ms),
  };
}

const aborted = (signal: AbortSignal): Promise<void> =>
  new Promise(resolve => signal.addEventListener("abort", () => resolve(), { once: true }));
/** As `fetch` and the timers of Node do: rejects once the signal aborts. */
const interrupted = (signal: AbortSignal): Promise<never> =>
  new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason), { once: true }));
const failure = (report: TurnReport | undefined) =>
  report?.kind === "failed" ? [report.cause, report.retryable] : report?.kind;

test("a turn ends in one report, with the state and the sends", async () => {
  const { worker, reports } = harness((turn, message) => {
    assert.deepEqual([turn.actor, turn.owner, turn.message.id, message.type], ["counter/a", "w", "m1", "Add"]);
    turn.setState(turn.state + message.payload);
    assert.equal(turn.state, 20);
    const id = turn.sendSelf("Add", 4);
    assert.notEqual(id, turn.send({ type: "other", key: "a b" }, "Go", { big: 2n ** 63n }));
  });
  assert.equal(await worker.runOnce(), true);
  const [report, ...more] = reports;
  assert.ok(report?.kind === "returned" && more.length === 0);
  assert.deepEqual(report.state, { kind: "set", value: 20 });
  assert.deepEqual(
    report.effects.sends?.map(({ to, type, payload }) => [to, type, payload]),
    [["counter/a", "Add", 4], ["other/a%20b", "Go", { big: 2n ** 63n }]],
  );
});

test("a stop wins over a state, before and after it", async () => {
  const { worker, reports } = harness(turn => {
    turn.stop();
    turn.setState(1);
  });
  await worker.runOnce();
  assert.ok(reports[0]?.kind === "returned");
  assert.deepEqual(reports[0].state, { kind: "stop" });
});

test("a state or a message that does not fit fails for good, and no handler runs", async () => {
  for (const cause of ["state", "message", "unknown message"]) {
    const { worker, lease, reports } = harness(() => assert.fail("the handler ran"));
    if (cause === "state") lease.state = null;
    else if (cause === "message") lease.message.payload = "3";
    else lease.message.type = "toString";
    await worker.runOnce();
    assert.deepEqual(failure(reports[0]), [cause.split(" ").at(-1), false]);
  }
});

test("an error of a handler drops its effects and is logged; a PermanentFailure is not tried again", async () => {
  for (const error of [new Error("again"), new PermanentFailure("never")]) {
    const { worker, reports, logged } = harness(turn => {
      turn.setState(42);
      throw error;
    });
    await worker.runOnce();
    const [cause, retryable] = error instanceof PermanentFailure ? ["refused", false] : ["handler", true];
    assert.deepEqual(reports, [{ kind: "failed", cause, retryable, reason: error.message }]);
    assert.match(logged.join(), new RegExp(`counter/a for Add m1 failed: ${error.message}`));
  }
});

test("a send and a state are what they were at the call", async () => {
  type State = { count: number };
  const object: Codec<State> = { schema: true, parse: input => input as State };
  const { source, lease, reports } = harness(() => {});
  lease.state = { count: 0 };
  lease.message.payload = { n: 0 };
  let leaked: Turn<State, { Add: Codec<unknown> }> | undefined;
  const actor = defineActor({
    name: "counter",
    state: object,
    messages: { Add: { schema: true, parse: input => input } },
    handle(turn) {
      leaked = turn;
      const body = { n: 0 };
      for (body.n = 1; body.n <= 3; body.n++) {
        turn.send("other/a", "Go", body);
        turn.sendSelf("Add", body);
      }
      const next = { count: 1 };
      turn.setState(next);
      next.count = 98;
      assert.deepEqual(turn.state, { count: 1 });
      turn.state.count = 99;
    },
  });
  await new Worker({ source, owner: "w", actors: [actor] }).runOnce();
  leaked?.send("other/a", "Go", "too late");
  const [report] = reports;
  assert.ok(report?.kind === "returned");
  assert.deepEqual(report.state, { kind: "set", value: { count: 1 } });
  assert.deepEqual(report.effects.sends?.map(({ payload }) => payload), [1, 1, 2, 2, 3, 3].map(n => ({ n })));
});

test("a value that no node takes fails at the call and for good, and names what is wrong", async () => {
  const circle: Record<string, unknown> = {};
  circle.self = circle;
  const cases: [string, (turn: CounterTurn) => void][] = [
    ["circular", turn => turn.send("other/a", "Go", circle)],
    ["send: JSON has no NaN: 'n'", turn => turn.send("other/a", "Go", { n: Number.NaN })],
    ["send: payload: expected a value", turn => turn.send("other/a", "Go", undefined)],
    ["surrogate", turn => turn.send("other/a", "Go", "\ud800")],
    ["send: An actor is", turn => turn.send("other", "Go", {})],
    ["sendSelf: JSON has no NaN", turn => turn.sendSelf("Add", Number.NaN)],
    ["sendSelf: counter has no message 'Go'", turn => turn.sendSelf("Go" as "Add", 1)],
    ["setState: JSON has no Infinity", turn => turn.setState(Number.POSITIVE_INFINITY)],
    ["setState: expected an integer", turn => turn.setState(0.5)],
  ];
  for (const [reason, handle] of cases) {
    const { worker, reports } = harness(turn => {
      handle(turn);
      assert.fail("it went on after the call");
    });
    await worker.runOnce();
    assert.deepEqual(failure(reports[0]), ["refused", false]);
    assert.ok(reports[0]?.kind === "failed" && reports[0].reason.includes(reason), JSON.stringify(reports[0]));
  }
  // A handler that catches it goes on, without the send.
  const { worker, reports } = harness(turn => {
    assert.throws(() => turn.setState(0.5), PermanentFailure);
    assert.throws(() => turn.send("other/a", "Go", Number.NaN), PermanentFailure);
    assert.equal(turn.state, 17);
  });
  await worker.runOnce();
  assert.ok(reports[0]?.kind === "returned" && reports[0].state.kind === "unchanged");
  assert.deepEqual(reports[0].effects.sends, []);
});
test("an uncertain completion sends the same report again; a rejection replaces it for good", async t => {
  let ran = 0;
  const { worker, source, released } = harness(turn => {
    ran++;
    turn.sendSelf("Add", 1);
  });
  await worker.register();
  const time = clock(t);
  const rejection = { cause: "commit", reason: "no such target", retryable: false } as const;
  const seen: TurnReport[] = [];
  source.complete = async (_actor, _epoch, _id, report) => {
    seen.push(report);
    if (seen.length === 1 || seen.length === 3) throw unavailable();
    return seen.length === 2 ? { result: "rejected", failure: rejection } : completed;
  };
  const run = worker.runOnce();
  await settle();
  await time.advance(150);
  assert.equal(await run, true);
  assert.equal(ran, 1);
  assert.deepEqual(released, []);
  assert.equal(seen.length, 4);
  assert.deepEqual(seen[0], seen[1]);
  assert.deepEqual([seen[2], seen[3]], [{ kind: "failed", ...rejection }, { kind: "failed", ...rejection }]);
});

test("a completion that cannot succeed gives the turn up, and the worker goes on", async () => {
  const answers: Record<string, () => Promise<CompleteResult>> = {
    invalid: () => Promise.reject(new InvalidError(413, problem(413))),
    fatal: () => Promise.reject(new UnauthorizedError(401, problem(401))),
    lost: async () => ({ result: "leaseLost" }),
    "a retryable rejection": async () => ({
      result: "rejected",
      failure: { cause: "handler", retryable: true, reason: "r" },
    }),
  };
  for (const [name, answer] of Object.entries(answers)) {
    const { worker, source, released, logged } = harness(() => {});
    const stop = new AbortController();
    let calls = 0;
    source.complete = () => {
      if (++calls === 2) stop.abort();
      return answer();
    };
    await worker.run(stop.signal);
    assert.equal(calls, 2, `${name}: one completion per turn, and a second turn`);
    assert.deepEqual(released, []);
    assert.match(logged[0] ?? "", /is given up/);
  }
});

test("a renewal that hangs ends at the deadline, and its late answer changes nothing", async t => {
  let signal: AbortSignal | undefined;
  const late = Promise.withResolvers<RenewResult>();
  const { worker, source, reports, released } = harness(turn => {
    signal = turn.signal;
    return aborted(signal);
  });
  await worker.register();
  const time = clock(t);
  source.renew = () => late.promise;
  const run = worker.runOnce();
  await settle();
  await time.advance(265);
  assert.equal(signal?.aborted, false);
  await time.advance(5);
  await run;
  assert.ok(signal?.reason instanceof TurnInterrupted && signal.reason.why === "lease lost");
  late.resolve({ ...renewed, ttl: "PT5S" });
  await settle();
  assert.deepEqual([reports, released], [[], []]);
});

test("a renewal that fails in any way is tried again until the deadline", async t => {
  const errors = [unavailable(), new InvalidError(400, problem(400)), new UnauthorizedError(401, problem(401))];
  const { worker, source, reports, logged } = harness(async turn => {
    await Promise.race([interrupted(turn.signal), new Promise(resolve => setTimeout(resolve, 500))]);
  });
  await worker.register();
  const time = clock(t);
  const at: number[] = [];
  source.renew = async () => {
    at.push(performance.now());
    const error = errors[at.length - 1];
    if (error) throw error;
    return at.length === 4 ? { ...renewed, ttl: "PT0S" } : renewed;
  };
  const run = worker.runOnce();
  await settle();
  await time.advance(505);
  await run;
  assert.deepEqual(at.slice(0, 5), [100, 125, 150, 175, 200]);
  assert.equal(failure(reports[0]), "returned");
  assert.equal(logged.length, 1, "one line until it works again");
});

test("a cancel request of an operator aborts the handler, and the turn completes cancelled", async t => {
  const { worker, source, reports, released } = harness(turn => interrupted(turn.signal));
  await worker.register();
  const time = clock(t);
  source.renew = async () => ({ ...renewed, cancelRequested: true });
  const run = worker.runOnce();
  await settle();
  await time.advance(100);
  await run;
  assert.deepEqual([reports, released], [[{ kind: "cancelled" }], []]);
});

test("a cancel wins over a stop and over a handler out of time that came before it", async t => {
  const time = clock(t);
  const windDown = async (turn: CounterTurn): Promise<void> => {
    await aborted(turn.signal);
    await new Promise(resolve => setTimeout(resolve, 200));
    turn.signal.throwIfAborted();
  };
  for (const first of ["stop", "time"]) {
    const { worker, source, reports, released } = harness(windDown, { maxTurnMs: first === "time" ? 50 : 10_000 });
    await worker.register();
    const cancel = { asked: false };
    source.renew = async () => {
      cancel.asked = true;
      return { ...renewed, cancelRequested: true };
    };
    const stop = new AbortController();
    const run = worker.runOnce(stop.signal);
    await settle();
    await time.advance(50);
    if (first === "stop") stop.abort();
    await settle();
    assert.equal(cancel.asked, false);
    await time.advance(250);
    await run;
    assert.equal(cancel.asked, true);
    assert.deepEqual([reports, released], [[{ kind: "cancelled" }], []], first);
  }
});

test("a cancel after the handler ended changes nothing, and a lost lease wins over a cancel", async t => {
  const time = clock(t);
  const late = harness(turn => turn.setState(18));
  await late.worker.register();
  late.source.renew = async () => ({ ...renewed, cancelRequested: true });
  const complete = late.source.complete;
  let tries = 0;
  late.source.complete = (...args) => (++tries < 3 ? Promise.reject(unavailable()) : complete(...args));
  const run = late.worker.runOnce();
  await settle();
  // The renewal comes at 100 ms, between the second try and the third.
  await time.advance(200);
  await run;
  assert.deepEqual([tries, failure(late.reports[0])], [3, "returned"]);

  const lost = harness(async turn => {
    await aborted(turn.signal);
    await new Promise(resolve => setTimeout(resolve, 150));
  });
  await lost.worker.register();
  let renewals = 0;
  lost.source.renew = async () => (++renewals === 1 ? { ...renewed, cancelRequested: true } : { result: "leaseLost" });
  const gone = lost.worker.runOnce();
  await settle();
  await time.advance(300);
  await gone;
  assert.deepEqual([renewals, lost.reports, lost.released], [2, [], []]);
});

test("the lease counts from the request: a late answer is given back", async t => {
  const { worker, source, lease, released } = harness(() => assert.fail("the handler ran"));
  await worker.register();
  const time = clock(t);
  const answer = Promise.withResolvers<LeaseResult>();
  source.lease = () => answer.promise;
  const run = worker.runOnce();
  await settle();
  await time.advance(270);
  answer.resolve({ result: "leased", leases: [lease] });
  assert.equal(await run, false);
  assert.deepEqual(released, [[lease.actor, lease.epoch]]);
});

test("a wrong batch is given back whole and stops the worker", async () => {
  const { lease } = harness(() => {});
  const batches: [RegExp, TurnLease[]][] = [
    [/more turns/, [lease, { ...lease, actor: "counter/b" }]],
    [/does not host/, [{ ...lease, actor: "other/a" }]],
    [/a message to counter\/b/, [{ ...lease, message: { ...lease.message, to: "counter/b" } }]],
    [/a lease of PT0S/, [{ ...lease, ttl: "PT0S" }]],
  ];
  for (const [error, leases] of batches) {
    const { worker, source, released } = harness(() => assert.fail("the handler ran"));
    source.lease = async () => ({ result: "leased", leases });
    await assert.rejects(worker.run(new AbortController().signal), error);
    assert.deepEqual(released, leases.map(each => [each.actor, each.epoch]));
  }
});

test("a stop gives back a turn that it interrupted, and leaves one that does not end", async t => {
  const time = clock(t);
  for (const cooperative of [true, false]) {
    const stop = new AbortController();
    const { worker, lease, reports, released } = harness(
      turn => (cooperative ? interrupted(turn.signal) : new Promise(() => {})),
      { cancelTimeoutMs: 5 },
    );
    await worker.register();
    const run = worker.run(stop.signal);
    await settle();
    stop.abort();
    await settle();
    await time.advance(5);
    await run;
    assert.deepEqual([reports, released], [[], cooperative ? [[lease.actor, lease.epoch]] : []]);
  }
});

test("a handler that returns or refuses is reported, also when the worker stops meanwhile", async () => {
  const ends: [string, (turn: CounterTurn) => Promise<void>][] = [
    ["returned", async turn => turn.setState((await aborted(turn.signal), 9))],
    ["refused", async turn => (await aborted(turn.signal), Promise.reject(new PermanentFailure("no")))],
  ];
  for (const [kind, handle] of ends) {
    const stop = new AbortController();
    const { worker, reports, released } = harness(turn => {
      queueMicrotask(() => stop.abort());
      return handle(turn);
    });
    await worker.runOnce(stop.signal);
    assert.equal([failure(reports[0])].flat()[0], kind);
    assert.deepEqual(released, []);
  }
});

test("a handler out of time fails; it runs again only when it stopped before its end", async t => {
  const time = clock(t);
  const handlers: [boolean, (turn: CounterTurn) => void | Promise<void>][] = [
    [true, turn => interrupted(turn.signal)],
    [false, turn => aborted(turn.signal)],
    [false, () => time.block(50)],
  ];
  for (const [retryable, handle] of handlers) {
    const { worker, reports } = harness(handle, { maxTurnMs: 25 });
    await worker.register();
    const run = worker.runOnce();
    await settle();
    await time.advance(25);
    await run;
    assert.deepEqual(failure(reports[0]), ["timeout", retryable]);
  }
});

test("a handler that holds the thread past its lease reports nothing", async t => {
  const time = clock(t);
  const { worker, reports, released, logged } = harness(() => time.block(300));
  await worker.register();
  await worker.runOnce();
  assert.deepEqual([reports, released], [[], []]);
  assert.match(logged.join(), /lease was lost/);
});

test("a completion that hangs ends at its budget, also after a renewal", async t => {
  const { worker, source, released } = harness(() => {});
  await worker.register();
  const time = clock(t);
  let calls = 0;
  let signal: AbortSignal | undefined;
  source.complete = async (_actor, _epoch, _id, _report, given) => {
    calls++;
    signal = given;
    return new Promise(() => {});
  };
  const run = worker.runOnce();
  await settle();
  await time.advance(295);
  assert.equal(signal?.aborted, false);
  await time.advance(5);
  await run;
  assert.deepEqual([signal?.aborted, calls, released], [true, 1, []]);
});

test("a stop bounds a completion that hangs", async t => {
  const stop = new AbortController();
  const { worker, source, released } = harness(() => {}, { cancelTimeoutMs: 5 });
  await worker.register();
  const time = clock(t);
  let calls = 0;
  source.complete = () => (calls++, new Promise(() => {}));
  const run = worker.run(stop.signal);
  await settle();
  stop.abort();
  await time.advance(5);
  await run;
  assert.deepEqual([calls, released], [1, []]);
});

test("another contract on the node stops the worker before it leases", async () => {
  const { worker, source } = harness(() => {});
  const { register } = source;
  const other = { name: "counter", hash: "sha256:x", state: true, messages: {}, version: 1, baseVersion: 0 };
  let leased = 0;
  source.lease = async () => (leased++, { result: "leased", leases: [] });
  source.register = async () => ({ result: "conflict", existing: other, reason: "r" });
  await assert.rejects(worker.runOnce(), /another contract, version 1 \(sha256:x\)/);
  source.register = async () => ({ result: "registered", type: other });
  await assert.rejects(worker.runOnce(), /another contract/);
  source.register = async () => ({ result: "invalidContract", reason: "no schema" });
  await assert.rejects(worker.runOnce(), /no schema/);
  assert.equal(leased, 0);
  source.register = register;
  assert.equal(await worker.runOnce(), false);
  source.lease = async () => ({ result: "contractMismatch", type: "counter", registered: null, requested: "sha256:y" });
  await assert.rejects(worker.runOnce(), /no contract for counter/);
});

test("one type in conflict keeps every type from being registered; a higher version replaces", async () => {
  const names: string[] = [];
  const { source } = harness(() => {});
  const define = (name: string, version?: number) =>
    defineActor({ name, ...(version && { version }), state: integer, messages, handle() {} });
  const { register } = source;
  source.register = (name, contract) => (names.push(name), register(name, contract));
  const registered = { hash: "sha256:x", state: true, messages: {}, version: 1, baseVersion: 0 };
  source.types = async () => [{ ...registered, name: "a" }, { ...registered, name: "b" }];
  const worker = (...actors: ReturnType<typeof define>[]) => new Worker({ source, owner: "w", actors });
  await assert.rejects(worker(define("a", 2), define("b")).register(), /has b with another contract/);
  assert.deepEqual(names, []);
  await worker(define("a", 2), define("c")).register();
  assert.deepEqual(names, ["a", "c"]);
  assert.equal(define("a", 2).contract.version, 2);
});

test("run waits between two requests without a turn, and asks again when the node is away", async t => {
  const stop = new AbortController();
  const { worker, source, logged } = harness(() => {});
  await worker.register();
  const time = clock(t);
  let asked = 0;
  source.lease = async () => {
    if (++asked < 3) throw unavailable();
    return { result: "leased", leases: [] };
  };
  const run = worker.run(stop.signal);
  await settle();
  await assert.rejects(worker.runOnce(), /runs already/);
  await time.advance(1_000);
  assert.equal(asked, 3);
  assert.equal(logged.length, 1, "one line until it is back");
  stop.abort();
  await run;
  assert.equal(asked, 3);
});

test("a refused token ends the run", async () => {
  const { worker, source } = harness(() => {});
  source.lease = () => Promise.reject(new UnauthorizedError(401, problem(401)));
  await assert.rejects(worker.run(new AbortController().signal), UnauthorizedError);
});

test("wrong settings are refused at once", () => {
  const { actor, source } = harness(() => {});
  const make = (options: Partial<WorkerOptions>) => () => new Worker({ source, owner: "w", actors: [actor], ...options });
  for (const owner of [" ", "a".repeat(201), "a\0"]) assert.throws(make({ owner }), TypeError);
  assert.throws(make({ actors: [] }), TypeError);
  assert.throws(make({ actors: [actor, actor] }), /counter twice/);
  assert.throws(make({ maxTurnMs: 0 }), TypeError);
  assert.throws(() => defineActor({ name: "Counter", state: integer, messages, handle() {} }), TypeError);
});

test("JSON as Rust reads it tells 1.0 from 1, and a user gets plain numbers", () => {
  const text = '{"a":[1.0,-0,1e3,0.5,1],"rawJSON":"1.0","__proto__":{"x":2.0},"big":18446744073709551615}';
  assert.deepEqual(plain(parseExact(text)), parseJson(text));
  assert.notDeepEqual(parseExact(text), parseJson(text));
  assert.equal(writeJson(plain(parseExact(text))), text.replace("1.0,-0,1e3", "1,0,1000").replace("2.0", "2"));
  for (const refused of ["1e400", "9".repeat(400), '"\\ud800"', '{"\\ud800":1}']) {
    assert.throws(() => parseExact(refused), SyntaxError);
  }
});
