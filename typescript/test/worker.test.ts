import assert from "node:assert/strict";
import { hostname } from "node:os";
import { type TestContext, test } from "node:test";
import { InvalidError, type RetryPolicy, UnauthorizedError, UnavailableError, version } from "../src/index.ts";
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
  type WorkerAbout,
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

/**
 * A worker of one counter on a source that gives one lease again and again, and what the source was told. It runs one
 * turn at a time, as that is one actor.
 */
function harness(
  handle: (turn: CounterTurn, message: { type: "Add"; payload: number }) => void | Promise<void>,
  options: Partial<WorkerOptions> = {},
  retry?: RetryPolicy,
) {
  const actor = defineActor({ type: "counter", state: integer, messages, handle, ...(retry && { retry }) });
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
    types: async () => ({ types: [], replacesContracts: false }),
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
  const worker = new Worker({ owner: "w", actors: [actor], source, log, concurrency: 1, ...options });
  return { actor, worker, source, lease, reports, released, logged };
}

/** As {@link harness}, with the settings a worker has by default, on a source that gives the turns of `queue`. */
function many(count: number, handle: (turn: CounterTurn) => void | Promise<void>, options: Partial<WorkerOptions> = {}) {
  const made = harness(handle, { concurrency: undefined, ...options } as Partial<WorkerOptions>);
  const queue = Array.from({ length: count }, (_, n): TurnLease => {
    const actor = `counter/${n}`;
    return { ...made.lease, actor, epoch: n, ttl: "PT60S", message: { ...made.lease.message, id: `m${n}`, to: actor } };
  });
  const asked: number[] = [];
  const reported: [string, TurnReport][] = [];
  made.source.lease = async (_owner, _types, limit) => {
    asked.push(limit);
    return { result: "leased", leases: queue.splice(0, limit) };
  };
  made.source.renew = async () => ({ ...renewed, ttl: "PT60S" });
  made.source.complete = async (actor, _epoch, _id, report) => {
    reported.push([actor, report]);
    return completed;
  };
  return { ...made, queue, asked, reported };
}

/** Time that only the test moves on. Register before a run: the hash of a contract is made on a thread of its own. */
function clock(t: TestContext) {
  let now = 0;
  t.mock.method(performance, "now", () => now);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  return {
    async advance(ms: number, step = 5) {
      for (let left = ms; left > 0; left -= step) {
        now += Math.min(step, left);
        t.mock.timers.tick(Math.min(step, left));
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
    turn.state += message.payload;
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

test("a worker of a server sends its token and an id of its own", async t => {
  const { actor } = harness(() => {});
  const asked: [string, string | null, string][] = [];
  const hash = await contractHash(writeJson({ type: "counter", ...actor.contract }));
  t.mock.method(globalThis, "fetch", async (url: string | URL, init: RequestInit = {}) => {
    const { pathname } = new URL(url);
    asked.push([pathname, new Headers(init.headers).get("authorization"), String(init.body)]);
    if (pathname === "/types") return Response.json({ items: [] });
    if (pathname === "/leases") return Response.json({ result: "leased", leases: [] });
    return Response.json({ name: "counter", hash, ...actor.contract });
  });
  for (let i = 0; i < 2; i++) {
    const worker = new Worker({ server: "http://127.0.0.1:1", token: "secret", actors: [actor] });
    assert.equal(await worker.runOnce(), false);
  }
  assert.deepEqual([...new Set(asked.map(([, token]) => token))], ["Bearer secret"]);
  const owners = asked.filter(([path]) => path === "/leases").map(([, , body]) => JSON.parse(body).owner);
  assert.match(owners[0], /^[0-9a-f-]{36}$/);
  assert.notEqual(owners[0], owners[1]);
});

test("a stop wins over a state, before and after it", async () => {
  const { worker, reports } = harness(turn => {
    turn.state = 1;
    turn.stop();
    turn.state = 2;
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
      turn.state = 42;
      throw error;
    });
    await worker.runOnce();
    const [cause, retryable] = error instanceof PermanentFailure ? ["refused", false] : ["handler", true];
    assert.deepEqual(reports, [{ kind: "failed", cause, retryable, reason: error.message }]);
    assert.match(logged.join(), new RegExp(`counter/a for Add m1 failed: ${error.message}`));
  }
});

test("the retry policy of a type goes with a failure that may be tried again, and not into the contract", async t => {
  const policy: RetryPolicy = { maxAttempts: 5, backoff: { kind: "exponential", initial: "1s", max: "1m" } };
  const defaultRetry = {
    maxAttempts: 5,
    backoff: { kind: "exponential", initial: "PT1S", factor: 2, max: "PT60S" },
  };
  const boom = (error: Error) => () => {
    throw error;
  };
  const again = harness(boom(new Error("again")), {}, policy);
  await again.worker.runOnce();
  assert.deepEqual(again.reports, [
    { kind: "failed", cause: "handler", retryable: true, reason: "again", defaultRetry },
  ]);
  assert.deepEqual(again.actor.contract, harness(() => {}).actor.contract);

  const never = harness(boom(new PermanentFailure("never")), {}, policy);
  await never.worker.runOnce();
  assert.deepEqual(never.reports, [{ kind: "failed", cause: "refused", retryable: false, reason: "never" }]);

  const once = harness(boom(new Error("once")), {}, { ...policy, maxAttempts: 1 });
  await once.worker.runOnce();
  assert.deepEqual(once.reports, [{ kind: "failed", cause: "handler", retryable: true, reason: "once" }]);

  const time = clock(t);
  const late = harness(turn => interrupted(turn.signal), { maxTurnMs: 25 }, policy);
  await late.worker.register();
  const run = late.worker.runOnce();
  await settle();
  await time.advance(25);
  await run;
  const [report] = late.reports;
  assert.ok(report?.kind === "failed" && report.cause === "timeout");
  assert.deepEqual(report.defaultRetry, defaultRetry);
});

test("a retry policy that no node takes is refused at the definition", () => {
  const backoff = { kind: "fixed", delay: "5s" } as const;
  for (const maxAttempts of [0, 1.5, 101]) {
    assert.throws(() => harness(() => {}, {}, { maxAttempts, backoff }), { message: /^retry: maxAttempts: / });
  }
  const shrinking = { kind: "exponential", initial: "1m", max: "1s" } as const;
  assert.throws(() => harness(() => {}, {}, { maxAttempts: 2, backoff: shrinking }), { message: /^retry: backoff: / });
});

test("a handler that throws what has no text fails too", async () => {
  const noText = (message: unknown) => Object.assign(new Error(), { message });
  const silent = "an error that has no text";
  const cases: [unknown, string][] = [
    [Object.create(null), silent],
    [noText(Object.create(null)), silent],
    [noText(5), "5"],
    [noText({ code: 1 }), "[object Object]"],
    [undefined, "undefined"],
  ];
  for (const [thrown, reason] of cases) {
    const { worker, reports } = harness(() => {
      throw thrown;
    });
    await worker.runOnce();
    assert.deepEqual(reports, [{ kind: "failed", cause: "handler", retryable: true, reason }]);
  }
});

test("a send is what it was at the call, and the state what it was when the handler returned", async () => {
  type State = { count: number };
  const object: Codec<State> = { schema: true, parse: input => input as State };
  const { source, lease, reports } = harness(() => {});
  lease.state = { count: 0 };
  lease.message.payload = { n: 0 };
  let leaked: Turn<State, { Add: Codec<unknown> }> | undefined;
  const actor = defineActor({
    type: "counter",
    state: object,
    messages: { Add: { schema: true, parse: input => input } },
    handle(turn) {
      leaked = turn;
      const body = { n: 0 };
      for (body.n = 1; body.n <= 3; body.n++) {
        turn.send("other/a", "Go", body);
        turn.sendSelf("Add", body);
      }
      turn.state = { count: 1 };
      turn.state.count++;
    },
  });
  await new Worker({ source, owner: "w", actors: [actor] }).runOnce();
  assert.ok(leaked);
  leaked.state.count = 99;
  leaked.send("other/a", "Go", "too late");
  leaked.create("other/b", {});
  const [report] = reports;
  assert.ok(report?.kind === "returned");
  assert.deepEqual(report.state, { kind: "set", value: { count: 2 } });
  assert.deepEqual(report.effects.creates, []);
  assert.deepEqual(report.effects.sends?.map(({ payload }) => payload), [1, 1, 2, 2, 3, 3].map(n => ({ n })));
});

test("a value that no node takes fails at the call and for good, and names what is wrong", async () => {
  const circle: Record<string, unknown> = {};
  circle.self = circle;
  // V8 says "circular structure", JavaScriptCore "cyclic structures".
  const cases: [string | RegExp, (turn: CounterTurn) => void][] = [
    [/circular|cyclic/, turn => turn.send("other/a", "Go", circle)],
    ["send: JSON has no NaN: 'n'", turn => turn.send("other/a", "Go", { n: Number.NaN })],
    ["send: payload: expected a value", turn => turn.send("other/a", "Go", undefined)],
    ["surrogate", turn => turn.send("other/a", "Go", "\ud800")],
    ["send: An actor is", turn => turn.send("other", "Go", {})],
    ["address type/key with the key encoded: 'undefined'", turn => turn.send(undefined as never, "Go", {})],
    ["watch: An actor is", turn => turn.watch(undefined as never)],
    ["sendSelf: JSON has no NaN", turn => turn.sendSelf("Add", Number.NaN)],
    ["sendSelf: counter has no message 'Go'", turn => turn.sendSelf("Go" as "Add", 1)],
  ];
  for (const [reason, handle] of cases) {
    const { worker, reports } = harness(turn => {
      handle(turn);
      assert.fail("it went on after the call");
    });
    await worker.runOnce();
    assert.deepEqual(failure(reports[0]), ["refused", false]);
    const said = reports[0]?.kind === "failed" ? reports[0].reason : "";
    assert.ok(typeof reason === "string" ? said.includes(reason) : reason.test(said), JSON.stringify(reports[0]));
  }
  // A handler that catches it goes on, without the send.
  const { worker, reports } = harness(turn => {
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
    const { worker, source, reports, released } = harness(windDown, {
      maxTurnMs: first === "time" ? 50 : 10_000,
      shutdownGracePeriodMs: 0,
    });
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
  const late = harness(turn => void (turn.state = 18));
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
    [/more turns/, [lease, { ...lease, actor: "counter/b" }, { ...lease, actor: "counter/c" }]],
    [/two turns of counter\/a/, [lease, lease]],
    [/does not host/, [{ ...lease, actor: "other/a" }]],
    [/a message to counter\/b/, [{ ...lease, message: { ...lease.message, to: "counter/b" } }]],
    [/a lease of PT0S/, [{ ...lease, ttl: "PT0S" }]],
  ];
  for (const [error, leases] of batches) {
    const { worker, source, released } = harness(() => assert.fail("the handler ran"), { concurrency: 2 });
    // Once, and with a time limit: a worker that goes on by mistake then ends too.
    const batch = [...leases];
    source.lease = async () => ({ result: "leased", leases: batch.splice(0) });
    await assert.rejects(worker.run(AbortSignal.timeout(5_000)), error);
    assert.deepEqual(released, leases.map(each => [each.actor, each.epoch]));
  }
});

test("a wrong batch is logged at once, also when the node does not take the leases back", async t => {
  const { worker, source, lease, logged } = harness(() => assert.fail("the handler ran"), { concurrency: 2 });
  await worker.register();
  clock(t);
  const batch = [lease, lease];
  source.lease = async () => ({ result: "leased", leases: batch.splice(0) });
  const released = Promise.withResolvers<void>();
  source.release = () => released.promise;
  let error: unknown;
  const run = worker.run(new AbortController().signal).catch(reason => (error = reason));
  await settle();
  assert.deepEqual(logged, ["The worker w stops, once its turns have ended"]);
  assert.equal(error, undefined, "it ends when the leases are given back");
  released.resolve();
  await run;
  assert.match(String(error), /two turns of counter\/a/);
  assert.equal(logged.length, 1);
});

test("a stop gives back a turn that it interrupted, and leaves one that does not end", async t => {
  const time = clock(t);
  for (const cooperative of [true, false]) {
    const stop = new AbortController();
    const { worker, lease, reports, released } = harness(
      turn => (cooperative ? interrupted(turn.signal) : new Promise(() => {})),
      { cancelTimeoutMs: 5, shutdownGracePeriodMs: 5 },
    );
    await worker.register();
    const run = worker.run(stop.signal);
    await settle();
    stop.abort();
    await settle();
    await time.advance(10);
    await run;
    assert.deepEqual([reports, released], [[], cooperative ? [[lease.actor, lease.epoch]] : []]);
  }
});

test("a handler that returns or refuses is reported, also when the worker stops meanwhile", async () => {
  const ends: [string, (turn: CounterTurn) => Promise<void>][] = [
    ["returned", async turn => void (turn.state = (await aborted(turn.signal), 9))],
    ["refused", async turn => (await aborted(turn.signal), Promise.reject(new PermanentFailure("no")))],
  ];
  for (const [kind, handle] of ends) {
    const stop = new AbortController();
    const { worker, reports, released } = harness(
      turn => {
        queueMicrotask(() => stop.abort());
        return handle(turn);
      },
      { shutdownGracePeriodMs: 0 },
    );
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
  const { worker, source, released } = harness(() => {}, { cancelTimeoutMs: 5, shutdownGracePeriodMs: 5 });
  await worker.register();
  const time = clock(t);
  let calls = 0;
  source.complete = () => (calls++, new Promise(() => {}));
  const run = worker.run(stop.signal);
  await settle();
  stop.abort();
  await time.advance(10);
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
    defineActor({ type: name, ...(version && { version }), state: integer, messages, handle() {} });
  const { register } = source;
  source.register = (name, contract) => (names.push(name), register(name, contract));
  const registered = { hash: "sha256:x", state: true, messages: {}, version: 1, baseVersion: 0 };
  const types = [{ ...registered, name: "a" }, { ...registered, name: "b" }];
  source.types = async () => ({ types, replacesContracts: false });
  const worker = (...actors: ReturnType<typeof define>[]) => new Worker({ source, owner: "w", actors });
  await assert.rejects(worker(define("a", 2), define("b")).register(), /has b with another contract/);
  assert.deepEqual(names, []);
  await worker(define("a", 2), define("c")).register();
  assert.deepEqual(names, ["a", "c"]);
  assert.equal(define("a", 2).contract.version, 2);
});

/** A worker of `counter` with a second type, on a node that has `counter` with another contract, over HTTP. */
async function changed(t: TestContext, listing: Record<string, unknown>) {
  const { actor, lease } = harness(turn => void turn.state++);
  const other = defineActor({ type: "other", state: integer, messages, handle() {} });
  const puts: string[] = [];
  const reports: { state: unknown }[] = [];
  const registered = { name: "counter", hash: "sha256:x", state: true, messages: {}, version: 1, baseVersion: 0 };
  t.mock.method(globalThis, "fetch", async (url: string | URL, init: RequestInit = {}) => {
    const { pathname } = new URL(url);
    const body = init.body ? parseExact(String(init.body)) : undefined;
    if (pathname === "/types") return Response.json({ items: [registered], ...listing });
    if (pathname.startsWith("/types/")) {
      const name = pathname.slice("/types/".length);
      puts.push(name);
      return Response.json({ name, hash: await contractHash(writeJson({ type: name, ...(body as object) })), ...(body as object) });
    }
    if (pathname === "/leases") {
      assert.notEqual((body as { types: Record<string, string> }).types.counter, "sha256:x");
      return new Response(writeJson({ result: "leased", leases: [lease] }));
    }
    assert.equal(pathname, "/leases/complete");
    reports.push((body as { report: { state: unknown } }).report);
    return new Response(writeJson(completed));
  });
  return { worker: new Worker({ server: "http://127.0.0.1:1", actors: [other, actor] }), puts, reports };
}

test("a node that replaces contracts gets the changed one, and a turn runs with it", async t => {
  const { worker, puts, reports } = await changed(t, { replacesContracts: true });
  assert.equal(await worker.runOnce(), true);
  assert.deepEqual(puts, ["other", "counter"]);
  assert.deepEqual(reports[0]?.state, { kind: "set", value: 18 });
});

test("a node that replaces contracts gives its own reason when it hosts the type itself", async () => {
  const { worker, source } = harness(() => {});
  const existing = { name: "counter", hash: "sha256:x", state: true, messages: {}, version: 1, baseVersion: 0 };
  source.types = async () => ({ types: [existing], replacesContracts: true });
  source.register = async () => ({ result: "conflict", existing, reason: "This node hosts type counter" });
  await assert.rejects(worker.register(), { message: "The node refuses the contract of counter: This node hosts type counter" });
});

test("a node that does not say so, as an older one, gets no contract at all", async t => {
  for (const listing of [{}, { replacesContracts: false }]) {
    const { worker, puts, reports } = await changed(t, listing);
    await assert.rejects(worker.runOnce(), error => {
      const text = (error as Error).message;
      assert.match(text, /^The node has counter with another contract, version 1 \(sha256:x\), than this worker \(sha256:/);
      assert.match(text, /Raise the version of the actor to replace it, or give the type another name$/);
      return true;
    });
    assert.deepEqual([puts, reports], [[], []]);
    t.mock.restoreAll();
  }
});

test("a worker whose contract was replaced says why it stops", async () => {
  const { worker, source } = harness(() => {});
  source.lease = async () => ({ result: "contractMismatch", type: "counter", registered: "sha256:x", requested: "sha256:y" });
  await assert.rejects(worker.runOnce(), {
    message:
      "The node has sha256:x for counter, and this worker sha256:y: the contract was replaced after this worker " +
      "started. Start it again with the current code",
  });
});

test("each request for turns says what the worker is", async () => {
  const said = async (options: Partial<WorkerOptions>) => {
    const { worker, source } = harness(() => {}, options);
    let about: WorkerAbout | undefined;
    source.lease = async (_owner, _types, _limit, _signal, given) => {
      about = given;
      return { result: "leased", leases: [] };
    };
    await worker.runOnce();
    return about;
  };
  // Bun has `process.versions.bun`, and Node has not: the test sets it, and puts back what it found.
  const own = Object.getOwnPropertyDescriptor(process.versions, "bun");
  const restore = () => (own ? Object.defineProperty(process.versions, "bun", own) : delete process.versions["bun"]);
  const runtime = own ? `bun ${process.versions["bun"]}` : `node ${process.versions.node}`;
  const known = { hostname: hostname(), runtime, clientVersion: version, concurrency: 1 };
  assert.deepEqual(await said({}), { ...known, label: undefined, appVersion: undefined });
  const given = { label: "scans", appVersion: "2.1", concurrency: 8 };
  assert.deepEqual(await said(given), { ...known, ...given });

  Object.defineProperty(process.versions, "bun", { value: "1.5.0", configurable: true });
  try {
    assert.equal((await said({}))?.runtime, "bun 1.5.0", "also as Bun names a Node version");
  } finally {
    restore();
  }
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

test("16 turns run side by side, a 17th waits for a place, and each has its own renewals", async t => {
  const ends = new Map<string, () => void>();
  const signals = new Set<AbortSignal>();
  const { worker, source, asked, reported } = many(17, turn => {
    signals.add(turn.signal);
    return new Promise(resolve => ends.set(turn.actor, resolve));
  });
  await worker.register();
  const time = clock(t);
  const renewals: string[] = [];
  source.renew = async (actor, epoch) => {
    assert.equal(actor, `counter/${epoch}`);
    renewals.push(actor);
    return { ...renewed, ttl: "PT60S" };
  };
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await settle();
  assert.deepEqual([ends.size, signals.size, asked], [16, 16, [16]]);
  await time.advance(20_000, 100);
  assert.deepEqual([ends.size, asked], [16, [16]], "it asks for no more than it has places for");
  assert.deepEqual(renewals, [...ends.keys()]);

  // The place of a turn that ended is taken at once, not after the pause.
  ends.get("counter/3")?.();
  await settle();
  assert.deepEqual([ends.size, asked], [17, [16, 1]]);
  assert.deepEqual(reported.map(([actor]) => actor), ["counter/3"]);
  for (const end of ends.values()) end();
  await settle();
  assert.equal(reported.length, 17);
  assert.equal(asked.at(-1), 16);
  stop.abort();
  await run;
});

test("one request asks for 100 turns at most, also with more places", async t => {
  const { worker, asked, reported } = many(150, turn => aborted(turn.signal), {
    concurrency: 150,
    shutdownGracePeriodMs: 5,
  });
  await worker.register();
  const time = clock(t);
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await settle();
  assert.deepEqual(asked, [100, 50]);
  stop.abort();
  await time.advance(5);
  await run;
  assert.equal(reported.length, 150);
});

test("a stop takes no new turns and reports the handlers that end within 30 seconds", async t => {
  const failed = new Error("on its own");
  const { worker, queue, asked, reported, released, lease } = many(2, async turn => {
    await new Promise(resolve => setTimeout(resolve, 29_900));
    assert.equal(turn.signal.aborted, false);
    if (turn.actor === "counter/1") throw failed;
    turn.state = 18;
  });
  await worker.register();
  const time = clock(t);
  const stop = new AbortController();
  let ended = false;
  const run = worker.run(stop.signal).then(() => (ended = true));
  await settle();
  stop.abort();
  queue.push({ ...lease, actor: "counter/new" });
  await time.advance(29_000, 100);
  assert.deepEqual([ended, reported, asked], [false, [], [16]]);
  await time.advance(900, 100);
  await run;
  assert.deepEqual(
    reported.map(([actor, report]) => [actor, failure(report)]),
    [["counter/0", "returned"], ["counter/1", ["handler", true]]],
  );
  assert.deepEqual([released, asked], [[], [16]]);
});

test("a stop interrupts and gives back what takes longer, also while a request for turns hangs", async t => {
  const interruptedAt: number[] = [];
  const { worker, source, reported, released } = many(2, async turn => {
    if (turn.actor === "counter/0") return;
    turn.signal.addEventListener("abort", () => interruptedAt.push(performance.now()));
    await interrupted(turn.signal);
  });
  await worker.register();
  const time = clock(t);
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  const late = Promise.withResolvers<LeaseResult>();
  const { lease } = source;
  source.lease = (...args) => (reported.length === 0 ? lease(...args) : late.promise);
  await settle();
  // The end of the first turn made the worker ask again, and that answer does not come.
  assert.deepEqual(reported.map(([actor]) => actor), ["counter/0"]);
  stop.abort();
  await time.advance(29_995, 100);
  assert.deepEqual([interruptedAt, released], [[], []]);
  await time.advance(5);
  assert.deepEqual([interruptedAt, released], [[30_000], [["counter/1", 1]]]);
  late.reject(unavailable());
  await run;
  assert.equal(reported.length, 1);
});

test("what goes wrong in one turn leaves the others alone", async t => {
  const reasons: Record<string, unknown> = {};
  const { worker, source, reported, released, actor } = many(
    6,
    async turn => {
      if (turn.actor === "counter/3") throw new Error("its own");
      try {
        await Promise.race([interrupted(turn.signal), new Promise(resolve => setTimeout(resolve, 50_000))]);
      } catch (error) {
        reasons[turn.actor] = (error as TurnInterrupted).why;
        throw error;
      }
    },
    {
      log() {
        throw new Error("the log is full");
      },
    },
  );
  t.mock.method(console, "error", () => {});
  const { execute } = actor;
  Object.assign(actor, {
    execute: (lease: TurnLease, ...rest: [string, AbortSignal]) =>
      lease.actor === "counter/4" ? Promise.reject(new Error("no handler")) : execute(lease, ...rest),
  });
  await worker.register();
  const time = clock(t);
  source.renew = async actor => {
    if (actor === "counter/0") return { result: "leaseLost" };
    return { ...renewed, ttl: "PT60S", cancelRequested: actor === "counter/1" };
  };
  const { complete } = source;
  source.complete = (actor, ...rest) =>
    actor === "counter/2" ? Promise.reject(new InvalidError(413, problem(413))) : complete(actor, ...rest);
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await settle();
  await time.advance(50_000, 100);
  assert.deepEqual(reasons, { "counter/0": "lease lost", "counter/1": "cancelled" });
  assert.deepEqual(
    reported.map(([actor, report]) => [actor, failure(report)]),
    [["counter/3", ["handler", true]], ["counter/1", "cancelled"], ["counter/5", "returned"]],
  );
  assert.deepEqual(released, []);
  stop.abort();
  await run;
});

test("a worker that cannot go on says so at once, and lets its turns end first", async t => {
  const { worker, source, reported, logged } = many(2, async turn => {
    if (turn.actor === "counter/1") await new Promise(resolve => setTimeout(resolve, 1_000));
  });
  await worker.register();
  const time = clock(t);
  const { lease } = source;
  source.lease = (...args) =>
    reported.length === 0 ? lease(...args) : Promise.reject(new UnauthorizedError(401, problem(401)));
  let error: unknown;
  const run = worker.run(new AbortController().signal).catch(reason => (error = reason));
  await settle();
  assert.deepEqual(logged, ["The worker w stops, once its turns have ended"]);
  await time.advance(995);
  assert.deepEqual([error, reported.length], [undefined, 1]);
  await time.advance(5);
  await run;
  assert.ok(error instanceof UnauthorizedError);
  assert.deepEqual([reported.length, logged.length], [2, 1]);
});

test("a turn whose lease is over before it starts is given back, and the rest of its batch runs", async t => {
  const { worker, queue, reported, released } = many(3, turn => {
    if (turn.actor === "counter/0") time.block(500);
  });
  queue[1] = { ...queue[1], ttl: "PT0.3S" } as TurnLease;
  await worker.register();
  const time = clock(t);
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await settle();
  assert.deepEqual([reported.map(([actor]) => actor), released], [["counter/0", "counter/2"], [["counter/1", 1]]]);
  stop.abort();
  await run;
});

test("a refused token ends the run", async () => {
  const { worker, source } = harness(() => {});
  source.lease = () => Promise.reject(new UnauthorizedError(401, problem(401)));
  await assert.rejects(worker.run(AbortSignal.timeout(5_000)), UnauthorizedError);
});

test("wrong settings are refused at once", () => {
  const { actor, source } = harness(() => {});
  const make = (options: Partial<WorkerOptions>) => () => new Worker({ source, owner: "w", actors: [actor], ...options });
  for (const owner of [" ", "a".repeat(201), "a\0"]) assert.throws(make({ owner }), TypeError);
  for (const label of [" ", "a".repeat(201), "a\0"]) assert.throws(make({ label }), /The label of a worker/);
  for (const appVersion of ["", "a".repeat(101)]) assert.throws(make({ appVersion }), /The application version of a/);
  assert.throws(make({ actors: [] }), TypeError);
  assert.throws(make({ actors: [actor, actor] }), /counter twice/);
  assert.throws(make({ maxTurnMs: 0 }), TypeError);
  for (const concurrency of [0, 1.5, Number.NaN]) assert.throws(make({ concurrency }), TypeError);
  for (const shutdownGracePeriodMs of [-1, Infinity]) assert.throws(make({ shutdownGracePeriodMs }), TypeError);
  const bare = { actors: [actor] };
  assert.throws(() => new Worker(bare), /needs the URL of its server/);
  assert.throws(() => new Worker({ ...bare, source, server: "http://127.0.0.1:1" }), /a source, or a server/);
  assert.throws(() => new Worker({ ...bare, server: "nowhere" }), TypeError);
  assert.throws(() => defineActor({ type: "Counter", state: integer, messages, handle() {} }), TypeError);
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
