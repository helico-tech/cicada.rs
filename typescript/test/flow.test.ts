// What the shared cases (`flow-cases.test.ts`) do not reach: mistakes in the code of a flow, the promise that a turn
// leaves behind, interruptions, whole runs, and the states that the Rust engine wrote.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { type Call, type Cleanup, defineFlow, type FlowType, replyTo, sendReply, type Step, StepError } from "../src/flow/index.ts";
import { parseJson, writeJson } from "../src/json.ts";
import { testTurn, TurnFailed } from "../src/testing.ts";
import {
  canonicalJson,
  defineActor,
  PermanentFailure,
  t,
  type TurnSource,
  Worker,
  type WorkerOptions,
} from "../src/worker/index.ts";
import { settle } from "./fake.ts";
import { fakeNode, leaseOf, TestRun } from "./run.ts";

/** A flow with any input and output. */
const flowOf = (run: (step: Step, input: any) => Promise<unknown>, more: object = {}): FlowType<any, any> =>
  defineFlow({ type: "flows.test", input: t.json(), output: t.json(), run, ...more } as never);
/** A new run of it. */
const runOf = (run: (step: Step, input: any) => Promise<unknown>, more: object = {}) => {
  const flow = flowOf(run, more);
  return new TestRun(flow, flow.initial(null) as object);
};
/** The first turn that runs code. */
async function first(run: TestRun, signal?: AbortSignal): Promise<TestRun> {
  await run.turn("Continue");
  const [armed] = run.mailbox.splice(0);
  await run.turn("Continue", {}, { id: armed?.id ?? "", retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "PT1S" } } }, signal);
  return run;
}
const fixed = (maxAttempts: number) => ({ retry: { maxAttempts, backoff: { kind: "fixed", delay: "2s" } } }) as const;

// ---- one step at a time ----

test("two steps at once fail the turn for good, before anything is called, and the reason names both", async context => {
  const calls: string[] = [];
  const work = (name: string) => () => void calls.push(name);
  const cases: Record<string, [code: (step: Step) => Promise<unknown>, second: string, open: string]> = {
    "a forgotten await": [
      async step => {
        step.run("a", work("a"));
        await step.run("b", work("b"));
      },
      "step `b`",
      "step `a`",
    ],
    "a forgotten await of a send": [
      async step => {
        step.send("tell", "desk/a", "Ping");
        await step.sleep("nap", "1h");
      },
      "sleep `nap`",
      "send `tell`",
    ],
    "a forgotten await with work of its own after it": [
      async step => {
        step.sleep("nap", "1h");
        for (let i = 0; i < 20; i++) await undefined;
        await step.run("b", work("b"));
      },
      "step `b`",
      "sleep `nap`",
    ],
    "Promise.all": [step => Promise.all([step.run("a", work("a")), step.run("b", work("b"))]), "step `b`", "step `a`"],
    "Promise.race": [
      step => Promise.race([step.signal("go", t.json()), step.sleep("late", "1h")]),
      "sleep `late`",
      "signal `go`",
    ],
    "a catch around them": [
      async step => {
        await Promise.all([step.run("a", work("a")), step.run("b", work("b"))]).catch(() => {});
        await step.run("c", work("c"));
      },
      "step `b`",
      "step `a`",
    ],
    "a step in the call of another": [
      step => step.run("outer", async () => void (await step.run("inner", work("inner")))),
      "step `inner`",
      "step `outer`",
    ],
  };
  for (const [name, [code, second, open]] of Object.entries(cases)) {
    await context.test(name, async () => {
      const run = await first(runOf(code));
      const [failed, ...more] = run.failed;
      assert.deepEqual([failed?.retryable, more, calls, run.sent], [false, [], [], []]);
      assert.equal(
        failed?.reason,
        `the flow calls ${second} while ${open} still runs: await each step before the next one, and use step.all for ` +
          "work side by side",
      );
      assert.deepEqual(run.state.journal, []);
    });
  }
});

test("two steps at once show also when they are saved", async () => {
  const run = runOf(step => Promise.all([step.run("a", () => 1), step.run("b", () => 2)]));
  run.state.journal = [
    { kind: "step", id: "a", result: 1 },
    { kind: "step", id: "b", result: 2 },
  ];
  assert.match((await first(run)).failed[0]?.reason ?? "", /^the flow calls step `b` while step `a` still runs: .*step\.all/);
});

test("a flow that ends while a step runs fails for good, with the step and nothing called", async () => {
  const calls: string[] = [];
  const returned = await first(
    runOf(async step => {
      step.run("a", () => void calls.push("a"));
      return "done";
    }),
  );
  assert.deepEqual(returned.failed, [
    {
      reason: "the flow returned while step `a` still ran: await each step, and use step.all for work side by side",
      retryable: false,
    },
  ]);
  const failed = await first(
    runOf(async step => {
      step.run("a", () => void calls.push("a"));
      throw new Error("no stock");
    }),
  );
  assert.match(failed.failed[0]?.reason ?? "", /^the flow failed \(no stock\) while step `a` still ran: .*step\.all/);
  assert.deepEqual([calls, returned.state.status, failed.state.status], [[], "running", "running"]);
});

test("a flow that gives up on a step whose call runs fails, once that call has ended", async () => {
  const seen: string[] = [];
  const run = await first(
    runOf(async step => {
      const called = Promise.withResolvers<void>();
      const slow = step.run("slow", async (_, signal) => {
        called.resolve();
        await new Promise(resolve => signal.addEventListener("abort", resolve));
        seen.push(`${signal.reason.message}`);
        await settle();
        seen.push("ended");
      });
      await Promise.race([slow, called.promise]);
      return "too late";
    }),
  );
  assert.match(run.failed[0]?.reason ?? "", /^the flow returned while step `slow` still ran/);
  assert.deepEqual(seen, ["the turn of the flow is over", "ended"]);
});

test("a step that is called after its turn ended does nothing, and the log says so", async () => {
  const calls: string[] = [];
  const later = Promise.withResolvers<void>();
  const run = runOf(async step => {
    void later.promise.then(() => step.run("stray", () => void calls.push("stray")));
    await step.sleep("nap", "1h");
  });
  await first(run);
  const { journal } = run.state;
  assert.deepEqual([run.failed, journal.map(entry => entry.id)], [[], ["nap"]]);
  later.resolve();
  await settle();
  assert.deepEqual([calls, run.state.journal, run.logged.length], [[], journal, 1]);
  assert.equal(
    run.logged[0],
    "The flow of flows.test/r1 called step `stray` after its turn had ended with sleep `nap`, and nothing was done: " +
      "await each step before the next one, and use step.all for work side by side",
  );
  const over = runOf(async step => {
    void settle().then(() => step.run("stray", () => void calls.push("stray")));
    return 1;
  });
  await first(over);
  await settle();
  assert.match(over.logged[0] ?? "", /called step `stray` after the flow had returned/);
  assert.deepEqual([calls, over.state.status], [[], "done"]);
});

test("a flow may await work of its own between two steps", async () => {
  const run = await runOf(async step => {
    const a = await step.run("a", () => 1);
    await new Promise(resolve => setTimeout(resolve, 2));
    const own = Promise.all([settle(), settle()]);
    const b = await step.run("b", () => 2);
    await own;
    return a + b;
  }).start();
  assert.deepEqual([run.failed, run.state.status, run.state.output], [[], "done", 3]);
});

// ---- the promise that a turn leaves behind ----

test("no line after the step that decides a turn runs, a finally and a using included", async () => {
  const lines: string[] = [];
  const run = await first(
    runOf(async step => {
      using _ = { [Symbol.dispose]: () => void lines.push("dispose") };
      try {
        await step.run("a", () => 1);
        lines.push("after");
      } catch {
        lines.push("catch");
      } finally {
        lines.push("finally");
      }
    }),
  );
  await settle();
  assert.deepEqual([lines, run.state.journal.length], [[], 1]);
  await run.go();
  assert.deepEqual([lines, run.state.status], [["after", "finally", "dispose"], "done"]);
});

test("the code of a parked turn is collected", async () => {
  setFlagsFromString("--expose-gc");
  const gc = runInNewContext("gc") as () => void;
  const held: WeakRef<object>[] = [];
  for (let i = 0; i < 10; i++) {
    await first(
      runOf(async step => {
        const frame = { big: new Array(1000).fill(i) };
        held.push(new WeakRef(frame));
        await step.signal("go", t.json());
        return frame;
      }),
    );
  }
  for (let i = 0; i < 20 && held.some(ref => ref.deref()); i++) {
    await settle();
    gc();
  }
  assert.deepEqual([held.length, held.filter(ref => ref.deref()).length], [10, 0]);
});

// ---- what a step gives and keeps ----

test("a flow gets copies: what it does with them does not change what is saved", async () => {
  const run = await runOf(async (step, input: { list: number[] }) => {
    input.list.push(1);
    const made = await step.run("made", () => ({ list: [1], at: new Date(0), none: undefined }));
    assert.deepEqual(made, { list: [1], at: "1970-01-01T00:00:00.000Z" });
    made.list.push(2);
    const got = await step.signal("go", t.object({ list: t.array(t.int()) }));
    got.list.push(3);
    await step.sleep("nap", "1s");
    return [input, made, got];
  });
  run.state.input = { list: [] };
  await run.start();
  await run.turn("Signal", { name: "go", value: { list: [1] } });
  await run.go();
  const at = "1970-01-01T00:00:00.000Z";
  assert.deepEqual(run.state.output, [{ list: [1] }, { list: [1, 2], at }, { list: [1, 3] }]);
  assert.deepEqual(run.state.input, { list: [] });
  assert.deepEqual(run.state.journal[0]?.kind === "step" && run.state.journal[0].result, { list: [1], at });
});

test("a call that gave nothing gives null, and an integer beyond a number stays whole", async () => {
  const run = await runOf(async step => {
    const nothing = await step.run("nothing", () => {});
    const large = await step.run("large", () => 2n ** 63n - 1n, { as: t.int64() });
    const small = await step.run("small", () => 5, { as: t.int64() });
    return { nothing, large, small: typeof small };
  }).start();
  assert.deepEqual(run.state.output, { nothing: null, large: 2n ** 63n - 1n, small: "bigint" });
});

test("a result that its codec refuses is an error of the call", async () => {
  let calls = 0;
  const run = await runOf(step => step.run("a", () => (++calls === 1 ? {} : { ok: true }) as never, { as: t.object({ ok: t.boolean() }), ...fixed(3) })).start();
  assert.deepEqual([calls, run.state.output, run.failed], [2, { ok: true }, []]);
  assert.match(run.logged[0] ?? "", /^Step `a` of flows\.test\/r1 failed at attempt 1 and is tried again in PT2S: ok: expected a value$/);
});

test("an error has its causes in its text, each once", async () => {
  const failing = (error: unknown) => runOf(step => step.run("a", () => Promise.reject(error), fixed(1))).start();
  const refused = new Error("fetch failed", { cause: new Error("connect ECONNREFUSED") });
  assert.equal((await failing(refused)).state.failure, "fetch failed: connect ECONNREFUSED");
  assert.equal((await failing(new Error("a: b", { cause: new Error("b") }))).state.failure, "a: b");
  const loop = new Error("loop");
  loop.cause = loop;
  assert.equal((await failing(loop)).state.failure, "loop");
  assert.equal((await failing("text")).state.failure, "text");
  assert.equal((await failing(undefined)).state.failure, "undefined");
  assert.equal((await failing(Object.create(null))).state.failure, "an error that has no text");
});

test("a StepError can be caught, and a PermanentFailure ends a step at once", async () => {
  let calls = 0;
  const run = await runOf(async step => {
    try {
      await step.run("pay", () => {
        calls++;
        throw new PermanentFailure("card declined");
      }, fixed(5));
    } catch (error) {
      assert.ok(error instanceof StepError);
      return [error.step, error.message, error.permanent, error.name];
    }
  }).start();
  assert.deepEqual([calls, run.state.output], [1, ["pay", "card declined", true, "StepError"]]);
  const cause = await runOf(step => step.run("pay", () => {
    throw new Error("no order", { cause: new PermanentFailure("card declined") });
  }, fixed(5))).start();
  assert.equal(cause.state.failure, "no order: card declined");
  assert.deepEqual(cause.state.journal.map(entry => entry.kind), ["stepFailed"]);
});

test("a mistake in a step fails the turn for good, with the step in the reason", async context => {
  const cases: Record<string, [code: (step: any) => Promise<unknown>, reason: RegExp]> = {
    duration: [step => step.sleep("nap", "1 week"), /^sleep `nap`: A duration is .*'1 week'/],
    retry: [step => step.run("a", () => 1, fixed(0)), /^step `a`: maxAttempts: expected an integer from 1 to 100/],
    "not JSON": [step => step.run("a", () => ({ n: NaN })), /^the result of step `a` does not encode: JSON has no NaN: 'n'/],
    function: [step => step.run("a", () => () => 1), /^the result of step `a` does not encode: expected a value that JSON can hold/],
    payload: [step => step.request("ask", "desk/a", "Go", () => { throw new Error("oops"); }, t.json()), /^request `ask`: oops/],
    address: [step => step.send("tell", "desk", "Go"), /^send `tell`: An actor is \{ type, key \}/],
    "a payload that does not fit": [
      step => step.send("tell", desk.ref("a"), "Review", { pull: "1" }),
      /^send `tell` to desk\/a is refused: send: pull: expected an integer/,
    ],
    "a message that is not there": [
      step => step.send("tell", desk.ref("a"), "Nothing"),
      /^send `tell` to desk\/a is refused: send: desk has no message 'Nothing'/,
    ],
    "a first state that does not fit": [
      step => step.send("tell", desk.ref("a"), "Ping", {}, { child: { open: "1" } }),
      /^send `tell` to desk\/a is refused: createChild: open: expected an integer/,
    ],
    "a stop that does not fit": [
      step => step.request("ask", desk.ref("a"), "Ping", () => ({}), t.json(), { onCancel: { type: "Stop" } }),
      /^the `on_cancel` message of request `ask` does not fit: desk has no message 'Stop'/,
    ],
    "an input that does not fit": [
      step => step.requestFlow("sub", { type: "flows.other", input: t.string(), output: t.json() }, "k", 1),
      /^request `sub`: input: expected a text/,
    ],
    "a pin without a create": [
      step => step.send("tell", "desk/a", "Ping", {}, { pinnedTo: "w1" }),
      /^send `tell` pins a target it does not create$/,
    ],
    "a label without a create": [
      step => step.request("ask", "desk/a", "Ping", () => ({}), t.json(), { labels: { team: "a" } }),
      /^request `ask` labels a target it does not create$/,
    ],
    "a look at the main code": [async step => step.mainKey("a"), /^main_key: only a cleanup looks into the main journal/],
  };
  for (const [name, [code, reason]] of Object.entries(cases)) {
    await context.test(name, async () => {
      const run = await first(runOf(code));
      assert.match(run.failed[0]?.reason ?? "", reason);
      assert.deepEqual([run.failed[0]?.retryable, run.failed.length, run.sent, run.created], [false, 1, [], []]);
    });
  }
});

test("an output that does not fit fails the turn for good", async () => {
  const flow = defineFlow({ type: "flows.test", input: t.json(), output: t.object({ sha: t.string() }), run: async () => ({}) as never });
  const run = await first(new TestRun(flow, flow.initial(null)));
  assert.deepEqual(run.failed, [{ reason: "the output of the run does not fit: sha: expected a value", retryable: false }]);
});

test("a cleanup sees the main code, and its refusal wins over a catch", async () => {
  const seen: unknown[] = [];
  const onCancel = async (cleanup: Cleanup) => {
    seen.push(cleanup.failure, cleanup.mainKey("build"), cleanup.mainResult("build"), cleanup.mainResult("more"));
    await cleanup.run("undo", key => void seen.push(key));
    try {
      cleanup.mainRequest("build", t.json());
    } catch (error) {
      seen.push((error as Error).message);
    }
  };
  const run = await runOf(async step => {
    await step.run("build", () => 1);
    throw new PermanentFailure("no");
  }, { onCancel }).start();
  assert.deepEqual(seen, [
    ...["no", "flows.test/r1/build", 1, undefined, "flows.test/r1/cancel/undo"],
    ...["no", "flows.test/r1/build", 1, undefined],
    "main_request asks for the request `build`, but the main journal holds step `build`",
  ]);
  assert.deepEqual([run.failed.length, run.failed[0]?.retryable, run.state.status], [1, false, "cancelling"]);
});

test("a flow replays: replaying and mayHaveRun say where it is", async () => {
  const seen: unknown[] = [];
  const run = await runOf(async step => {
    seen.push(step.actor, step.replaying, step.mayHaveRun);
    await step.run("a", () => 1);
    seen.push(step.replaying);
  }).start();
  assert.deepEqual([seen, run.failed], [["flows.test/r1", false, false, "flows.test/r1", true, false, false], []]);
});

// ---- requests and replies ----

const desk = defineActor({
  type: "desk",
  state: t.object({ open: t.int() }),
  messages: { Review: t.object({ pull: t.int(), reply: replyTo }), Ping: t.object({}) },
  handle(turn, message) {
    if (message.type === "Review") sendReply(turn, message.payload.reply, { ok: message.payload.pull > 1 });
  },
});

test("an actor answers a request of a flow with sendReply", async () => {
  const run = runOf(async (step, pull: number) => {
    const ok = t.object({ ok: t.boolean() });
    const asked = await step.request("ask", desk.ref("a"), "Review", reply => ({ pull, reply }), ok);
    return (await step.wait("reviewed", asked, { timeout: "1d" })) ?? "too late";
  });
  run.state.input = 7;
  await run.turn("Continue");
  await run.go(run.now);
  const [asked] = run.sent;
  assert.equal(asked?.to, "desk/a");
  const answered = await testTurn(desk, { state: { open: 1 }, key: "a", message: { type: "Review", payload: asked.payload as never } });
  const [reply] = answered.sent;
  assert.deepEqual([reply?.to, reply?.type], [run.address, "Reply"]);
  assert.deepEqual(run.mailbox.map(waiting => waiting.deliverAt), ["2027-01-02T00:00:00Z"], "the deadline");
  await run.turn("Reply", reply?.payload, { from: "desk/a" });
  assert.equal(run.now, "2027-01-01T00:00:00Z");
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", { ok: true }]);
});

test("a reply that a state cannot hold is refused where it is sent", async () => {
  const wrong = defineActor({
    ...{ type: "wrong", state: t.json(), messages: { Go: t.object({ reply: replyTo }) } },
    handle: (turn, { payload }) => void sendReply(turn, payload.reply, "\0"),
  });
  const message = { type: "Go", payload: { reply: { run: "flows.test/r1", request: "q1" } } } as const;
  await assert.rejects(testTurn(wrong, { state: 1, message }), {
    name: "TurnFailed",
    retryable: false,
    message: "the reply to request q1 cannot be sent: a string holds a NUL character",
  });
});

test("a flow runs in testTurn too", async () => {
  const flow = flowOf(step => step.run("a", key => key));
  const state = { ...flow.initial(1), armed: "m1" };
  const { state: after, sent } = await testTurn(flow, { state, key: "k", message: { type: "Continue", id: "m1" } });
  assert.equal(after.journal[0]?.kind === "step" && after.journal[0].result, "flows.test/k/a");
  assert.deepEqual(sent.map(({ to, type }) => [to, type]), [["flows.test/k", "Continue"]]);
  await assert.rejects(testTurn(flow, { state: { ...flow.initial(1), journal: 1 } as never, message: { type: "Continue" } }), TurnFailed);
});

test("a flow is checked when it is defined", () => {
  assert.throws(() => flowOf(async () => 1, fixed(0)), { message: /^retry: maxAttempts: / });
  assert.throws(() => flowOf(async () => 1, { keep: "1 week" }), { message: /^keep: A duration is / });
  assert.throws(() => flowOf(async () => 1, { type: "Flows" }), { message: /type name/ });
  assert.throws(() => defineFlow({ type: "a", input: t.string(), run: async () => {} }).initial(1 as never), {
    message: "input: expected a text",
  });
});

// ---- interruptions ----

/** A worker of one flow, on a source that gives its armed turn again and again until a report comes. */
function hosted(run: (step: Step) => Promise<unknown>, options: Partial<WorkerOptions> = {}, journal: object[] = [], ttl?: string) {
  const flow = flowOf(run);
  const { source, reports, released } = fakeNode(epoch => leaseOf(flow, epoch, journal, ttl));
  const logged: string[] = [];
  const log = (text: string) => void logged.push(text);
  const worker = new Worker({ owner: "w", flows: [flow], source, log, ...options });
  return { worker, source, reports, released, logged };
}

/** Time that only the test moves on. */
function clock(context: TestContext) {
  let now = 0;
  context.mock.method(performance, "now", () => now);
  context.mock.timers.enable({ apis: ["setTimeout"] });
  return async (ms: number) => {
    for (let left = ms; left > 0; left -= 5) {
      now += 5;
      context.mock.timers.tick(5);
      await settle();
    }
  };
}

const interrupted = (signal: AbortSignal): Promise<never> =>
  new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason), { once: true }));

/** A step and a parallel step with a call that stops at its signal. */
const waiting = {
  run: (step: Step, seen: string[]) =>
    step.run("slow", (_, signal) => interrupted(signal).catch(error => { seen.push(error.why); throw error; }), fixed(5)),
  all: (step: Step, seen: string[]) =>
    step.all("slow", [() => 1, (_, signal) => interrupted(signal).catch(error => { seen.push(error.why); throw error; })], fixed(5)),
};

for (const [name, code] of Object.entries(waiting)) {
  test(`a stop of the worker gives the turn of step.${name} back`, async context => {
    const seen: string[] = [];
    const { worker, reports, released } = hosted(step => code(step, seen), { shutdownGracePeriodMs: 20 });
    await worker.register();
    const advance = clock(context);
    const stop = new AbortController();
    const run = worker.run(stop.signal);
    await settle();
    stop.abort();
    await advance(30);
    await run;
    assert.deepEqual([seen, reports, released], [["worker stops"], [], [["flows.test/r1", 1]]]);
  });

  test(`a turn of step.${name} over its limit is tried again, and its step has not failed`, async context => {
    const seen: string[] = [];
    const { worker, reports } = hosted(step => code(step, seen), { maxTurnMs: 50 });
    await worker.register();
    const advance = clock(context);
    const run = worker.runOnce();
    await advance(60);
    await run;
    const reason = "The handler took longer than 50 ms";
    assert.deepEqual([seen, reports], [["out of time"], [{ kind: "failed", cause: "timeout", retryable: true, reason }]]);
  });

  test(`a lost lease in step.${name} reports nothing`, async context => {
    const seen: string[] = [];
    const { worker, source, reports, released } = hosted(step => code(step, seen));
    await worker.register();
    const advance = clock(context);
    source.renew = async () => ({ result: "leaseLost" });
    const run = worker.runOnce();
    await advance(110);
    await run;
    assert.deepEqual([seen, reports, released], [["lease lost"], [], []]);
  });
}

test("a call that ends well after a stop is saved, and after the limit the turn runs again", async context => {
  const advance = clock(context);
  const code = (step: Step) =>
    step.run("slow", async (_, signal) => {
      await interrupted(signal).catch(() => {});
      return "done";
    });
  const stopped = hosted(code, { shutdownGracePeriodMs: 20 });
  const stop = new AbortController();
  await stopped.worker.register();
  const run = stopped.worker.run(stop.signal);
  await settle();
  stop.abort();
  await advance(30);
  await run;
  const [report] = stopped.reports;
  assert.ok(report?.kind === "returned" && report.state.kind === "set");
  assert.deepEqual((report.state.value as { journal: { result: unknown }[] }).journal[0]?.result, "done");

  const late = hosted(code, { maxTurnMs: 50 });
  await late.worker.register();
  const once = late.worker.runOnce();
  await advance(60);
  await once;
  const [over] = late.reports;
  assert.ok(over?.kind === "failed" && over.cause === "timeout" && over.retryable);
});

test("a stop does not wait for what a flow awaits outside its steps, and starts no step after it", async context => {
  const calls: string[] = [];
  const own = Promise.withResolvers<void>();
  const { worker, reports, released } = hosted(async step => {
    await own.promise;
    await step.run("a", () => void calls.push("a"));
  }, { shutdownGracePeriodMs: 20 });
  await worker.register();
  const advance = clock(context);
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await settle();
  stop.abort();
  await advance(25);
  await run;
  own.resolve();
  await settle();
  assert.deepEqual([calls, reports, released], [[], [], [["flows.test/r1", 1]]]);
});

test("no second turn of a run starts beside a call that does not stop", async context => {
  const call = Promise.withResolvers<string>();
  let running = 0;
  let most = 0;
  const { worker, source, reports, released, logged } = hosted(
    step =>
      step.run("deaf", async () => {
        most = Math.max(most, ++running);
        const result = await call.promise;
        running--;
        return result;
      }),
    { cancelTimeoutMs: 20, pollIntervalMs: 50 },
  );
  await worker.register();
  const advance = clock(context);
  let renewals = 0;
  const { renew } = source;
  source.renew = async (...args) => (renewals++ === 0 ? { result: "leaseLost" } : renew(...args));
  const stop = new AbortController();
  const run = worker.run(stop.signal);
  await advance(500);
  assert.match(logged[0] ?? "", /is given up: its lease was lost/);
  assert.deepEqual([running, most, reports], [1, 1, []]);
  assert.ok(released.length > 2, "the worker gives the run back while its call runs");
  call.resolve("done");
  await advance(100);
  assert.deepEqual([running, most, reports.length], [0, 1, 1]);
  stop.abort();
  await advance(5);
  await run;
});

// ---- mistakes in a worker ----

const failedStep = { kind: "stepFailed", id: "a", error: "no stock", permanent: true };
/** Work of the flow's own. Never set it against the engine, which ends a turn when no code can run: use a promise. */
const work = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const aborted = (signal: AbortSignal) => new Promise<void>(resolve => signal.addEventListener("abort", () => resolve()));
const advice = "use step.all for work side by side";

/** What a turn of this code reports, in a worker: nothing that it leaves behind may end the process. */
async function reported(run: (step: Step) => Promise<unknown>, journal: object[] = []) {
  const { worker, reports, released, logged } = hosted(run, {}, journal, "PT60S");
  await worker.runOnce();
  // An unhandled rejection shows a moment later, and fails the test.
  await settle();
  await work(2);
  assert.deepEqual([reports.length, released], [1, []]);
  const [report] = reports;
  const reason = report?.kind === "failed" ? report.reason : undefined;
  return { report, reason, forGood: report?.kind === "failed" && !report.retryable, logged };
}

test("a step that nobody awaits in the call of another fails the turn, whatever the step is", async context => {
  const ok = t.json();
  const inner: Record<string, (step: Step) => unknown> = {
    "step `inner`": step => step.run("inner", () => 1),
    "sleep `inner`": step => step.sleep("inner", "1s"),
    "signal `inner`": step => step.signal("inner", ok),
    "send `inner`": step => step.send("inner", "desk/a", "Go"),
    "request `inner`": step => step.request("inner", "desk/a", "Go", () => ({}), ok),
    "wait `inner`": step => step.waitFirst("inner", [{ id: "q1", as: ok }]),
  };
  inner["step `all`"] = step => step.all("all", [() => 1]);
  inner["wait `all`"] = step => step.waitAll("all", [{ id: "q1", as: ok }]);
  inner["wait `one`"] = step => step.wait("one", { id: "q1", as: ok });
  inner["request `flow`"] = step => step.requestFlow("flow", { type: "flows.other", input: ok, output: ok }, "k", 1);
  for (const [name, call] of Object.entries(inner)) {
    await context.test(name, async () => {
      const { reason, forGood } = await reported(step =>
        step.run("outer", async () => {
          call(step);
          return 5;
        }),
      );
      assert.ok(forGood);
      assert.match(reason ?? "", new RegExp(`^the flow calls ${name} while step \`outer\` still runs: .*${advice}$`));
    });
  }
});

test("the error of a saved step may be caught later, after work of the flow's own", async () => {
  const { report } = await reported(
    async step => {
      const a = step.run("a", () => 1);
      await work(3);
      return a.catch(error => `caught ${error.message}`);
    },
    [failedStep],
  );
  assert.ok(report?.kind === "returned" && report.state.kind === "set");
  assert.partialDeepStrictEqual(report.state.value, { status: "done", output: "caught no stock" });
});

test("a run that fails on a step without an entry keeps the failed step that it caught, as Rust does", async () => {
  const { report } = await reported(async step => {
    await step.run("a", () => 1).catch(() => {});
    // An id that is too long is a StepError of the code, and nothing is saved for it.
    await step.container("x".repeat(100), { image: "busybox", cmd: ["true"] });
  }, [failedStep]);
  assert.ok(report?.kind === "returned" && report.state.kind === "set");
  assert.partialDeepStrictEqual(report.state.value, { status: "cancelling", failedStep: "a" });
});

test("the error of a saved step that nobody awaits fails the turn, and the reason has it", async () => {
  const forgets = async (step: Step) => {
    step.run("a", () => 1);
    await work(1);
  };
  const returned = await reported(forgets, [failedStep]);
  assert.deepEqual(
    [returned.forGood, returned.reason],
    [true, `the flow returned and did not await step \`a\`, which failed (no stock): await each step, and ${advice}`],
  );
  const next = await reported(step => forgets(step).then(() => step.run("b", () => 2)), [failedStep]);
  assert.deepEqual(
    [next.forGood, next.reason],
    [
      true,
      "the flow calls step `b` and did not await step `a`, which failed (no stock): await each step before the next " +
        `one, and ${advice}`,
    ],
  );
  const threw = await reported(
    step =>
      forgets(step).then(() => {
        throw new Error("no address");
      }),
    [failedStep],
  );
  assert.match(threw.reason ?? "", /^the flow failed \(no address\) and did not await step `a`, which failed \(no stock\)/);
});

test("a step in a call whose flow has ended fails the turn, and that call ends", async context => {
  /** Gives up on the step once its call runs; the call goes on after the end of the flow. */
  const giveUp = (step: Step, start: (call: Call<void>) => Promise<unknown>) => {
    const called = Promise.withResolvers<void>();
    const late: Call<void> = async (_, signal) => {
      called.resolve();
      await aborted(signal);
      await step.sleep("inner", "1s");
    };
    return Promise.race([start(late), called.promise.then(() => Promise.reject(new Error("too slow")))]);
  };
  const run = await reported(step => giveUp(step, late => step.run("outer", late)));
  assert.ok(run.forGood);
  assert.match(run.reason ?? "", /^the flow failed \(too slow\) while step `outer` still ran: /);
  const all = await reported(step => giveUp(step, late => step.all("outer", [late, () => 1])));
  assert.match(all.reason ?? "", /^the flow failed \(too slow\) while step `outer` still ran: /);
  await context.test("also in a cleanup", async () => {
    const run = runOf(async () => {}, {
      onCancel: (cleanup: Cleanup) => giveUp(cleanup, late => cleanup.run("outer", late)),
    });
    await run.turn("Cancel");
    await run.go();
    assert.match(run.failed[0]?.reason ?? "", /^the cleanup failed \(too slow\) while step `outer` still ran: /);
  });
});

test("a call that waits for the rest of the flow does not hold up the report, and holds back the run", async context => {
  const gate = Promise.withResolvers<void>();
  const { worker, reports, released, logged } = hosted(
    async step => {
      const called = Promise.withResolvers<void>();
      step.run("outer", () => {
        called.resolve();
        return gate.promise;
      });
      await called.promise;
      await step.run("inner", () => 1);
      gate.resolve();
    },
    { cancelTimeoutMs: 20 },
  );
  await worker.register();
  const advance = clock(context);
  const once = worker.runOnce();
  await advance(15);
  assert.equal(reports.length, 0);
  await advance(15);
  await once;
  const [report] = reports.splice(0);
  assert.ok(report?.kind === "failed" && !report.retryable);
  assert.match(report.reason, /^the flow calls step `inner` while step `outer` still runs: /);
  assert.match(logged[0] ?? "", /^A call of step `outer` of flows\.test\/r1 did not end after its signal aborted, .*until it ends$/);
  // The node gives the run again: not beside the call.
  await worker.runOnce();
  assert.deepEqual(reports, []);
  const given = released.length;
  assert.ok(given > 0);
  gate.resolve();
  await advance(5);
  const again = worker.runOnce();
  await advance(10);
  await again;
  assert.deepEqual([reports.length, released.length], [1, given]);
});

test("a run that is held back leaves its place to the other runs", async context => {
  const flow = flowOf(async (step, input) => {
    if (input !== null) return input;
    const called = Promise.withResolvers<void>();
    step.run("deaf", () => {
      called.resolve();
      return new Promise(() => {});
    });
    await called.promise;
    throw new Error("too slow");
  });
  const { source, reports, released } = fakeNode(() => undefined);
  // As a node: what is due the longest goes first, and nothing goes out twice. The first run stays due.
  const second = { ...leaseOf(flow, 1), actor: "flows.test/r2" };
  const due = [leaseOf(flow, 1), { ...second, message: { ...second.message, to: second.actor } }];
  (due[1]?.state as { input: unknown }).input = "second";
  const out = new Set<string>();
  const asked: string[][] = [];
  source.lease = async (_owner, _types, limit) => {
    const leases = due.filter(({ actor }) => !out.has(actor)).slice(0, limit);
    for (const { actor } of leases) out.add(actor);
    asked.push(leases.map(({ actor }) => actor));
    return { result: "leased", leases };
  };
  const { release, complete } = source;
  source.release = async (actor, epoch) => {
    out.delete(actor);
    return release(actor, epoch);
  };
  source.complete = async (actor, ...rest) => {
    if (actor === "flows.test/r2") due.pop();
    out.delete(actor);
    return complete(actor, ...rest);
  };
  const log = () => {};
  const worker = new Worker({ owner: "w", flows: [flow], source, log, concurrency: 1, cancelTimeoutMs: 20 });
  await worker.register();
  const advance = clock(context);
  const first = worker.runOnce();
  await advance(30);
  await first;
  assert.deepEqual([asked.splice(0), reports.length], [[["flows.test/r1"]], 1]);
  const next = worker.runOnce();
  await advance(5);
  assert.equal(await next, true);
  assert.deepEqual([asked, released], [[["flows.test/r1"], ["flows.test/r2"]], [["flows.test/r1", 1]]]);
  const [, report] = reports;
  assert.ok(report?.kind === "returned" && report.state.kind === "set");
  assert.equal((report.state.value as { output: unknown }).output, "second");
});

test("a step in work that a call left behind does nothing, and rejects nothing", async () => {
  const over = Promise.withResolvers<void>();
  const { report, logged } = await reported(step => {
    const leftBehind = async () => {
      await over.promise;
      await step.run("inner", () => 1);
    };
    return step.run("outer", () => {
      void leftBehind();
      return 5;
    });
  });
  over.resolve();
  await settle();
  assert.equal(report?.kind, "returned");
  assert.match(logged[0] ?? "", /called step `inner` after its turn had ended with step `outer`/);
});

test("what a call or the flow throws after its turn has failed goes to the log", async () => {
  const call = await reported(async step => {
    const called = Promise.withResolvers<void>();
    step.run("outer", async (_, signal) => {
      called.resolve();
      await aborted(signal);
      throw new Error("no paper");
    });
    await called.promise;
    await step.run("b", () => 1);
  });
  assert.match(call.reason ?? "", /^the flow calls step `b` while step `outer` still runs/);
  assert.ok(call.logged.includes("Step `outer` of flows.test/r1 failed after its turn had failed: no paper"), `${call.logged}`);
  const code = await reported(async step => {
    step.sleep("a", "1s");
    step.sleep("b", "1s");
    throw new Error("no ink");
  });
  assert.ok(code.logged.includes("The flow of flows.test/r1 failed after its turn had ended: no ink"), `${code.logged}`);
  // The refusal is the reason of the turn, which the worker logs: not once more.
  const look = await reported(async step => (step as Cleanup).mainResult("a"));
  assert.equal(look.logged.filter(line => line.includes("main_result")).length, 1, `${look.logged}`);
});

test("a stop right after a call has ended keeps its result", async () => {
  const stop = new AbortController();
  const run = await first(
    runOf(step =>
      step.run("a", () => {
        // After the call has ended, and before the turn has.
        queueMicrotask(() => queueMicrotask(() => queueMicrotask(() => queueMicrotask(() => stop.abort()))));
        return "done";
      }),
    ),
    stop.signal,
  );
  assert.deepEqual([stop.signal.aborted, run.failed, run.state.journal.length], [true, [], 1]);
});

test("no mistake in a flow ends the process of its worker", () => {
  const file = fileURLToPath(new URL("flow-mistakes.ts", import.meta.url));
  const env = { ...process.env, NODE_TEST_CONTEXT: "" };
  const { status, stdout, stderr } = spawnSync(process.execPath, [file], { encoding: "utf8", env, timeout: 20_000 });
  assert.deepEqual([status, stderr], [0, ""]);
  const lines = stdout.trim().split("\n");
  assert.equal(lines.length, 4, stdout);
  assert.match(lines[0] ?? "", /^nested: failed the flow calls step `inner` while step `outer` still runs/);
  assert.match(lines[1] ?? "", /^forgotten: failed the flow returned and did not await step `a`, which failed \(no stock\)/);
  assert.match(lines[2] ?? "", /^late: failed the flow failed \(too slow\) while step `outer` still ran/);
  assert.equal(lines[3], "good: returned done", "the process takes the next turn");
});

test("a worker hosts flows and actors, each type once", () => {
  const flow = flowOf(async () => 1);
  const source = {} as TurnSource;
  assert.throws(() => new Worker({ source, actors: [flow], flows: [flow] }), /has the type flows\.test twice/);
  assert.throws(() => new Worker({ source }), /hosts 1 to 100 types/);
  assert.ok(new Worker({ source, actors: [desk], flows: [flow] }));
});

// ---- the engine in Rust ----

const read = (path: string): any => parseJson(readFileSync(new URL(path, import.meta.url), "utf8"));

test("the contract is that of a flow in Rust", () => {
  const { type, ...recorded } = read("../../crates/cicada-actors/tests/contracts/test.sign-up.json");
  const flow = defineFlow({ type, input: t.object({ user: t.string() }), async run() {} });
  // Rust names the type of the input in `$defs`; here it stands in its place. Descriptions are not compared.
  recorded.state.properties.input = recorded.state.$defs.SignUp;
  delete recorded.state.$defs.SignUp;
  const canonical = (contract: unknown) => JSON.parse(canonicalJson(writeJson(withoutDescriptions(contract))));
  assert.deepEqual(canonical(flow.contract), canonical(recorded));
});

/** `schema` without the keyword `description`; a property of that name stays. */
function withoutDescriptions(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutDescriptions);
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(
    Object.entries(value).filter(([name, item]) => name !== "description" || typeof item !== "string")
      .map(([name, item]) => [name, withoutDescriptions(item)]),
  );
}

/** The flow of `examples/src/flow_onboarding.rs`, with the steps that the samples beside it have. */
function onboarding(more: (step: Step) => Promise<unknown> = async () => {}, calls: string[] = []) {
  return defineFlow({
    ...{ type: "flows.onboarding", input: t.object({ email: t.string() }), output: t.string() },
    async run(step, { email }) {
      const account = await step.run("create-account", key => (calls.push(key), `acc of ${email}`), { as: t.string() });
      await step.run("send-welcome", key => void calls.push(key));
      await more(step);
      return step.run("provision-workspace", key => (calls.push(key), `ws of ${account}`), { as: t.string() });
    },
  });
}
const STATES = "../../sample-service/tests/states/flow-onboarding/";
const DAY = "2026-12-24T12:00:00Z";

test("a run that the Rust engine started goes on in this one", async context => {
  const nap = (step: Step) => step.sleep("cool-off", "1m");
  const answer = async (step: Step) => {
    await nap(step);
    await step.send("notify", "mailers/bob", "Notify", {}, { child: {} });
    const request = await step.request("review", "reviews/bob", "Review", reply => ({ reply }), t.nullable(t.string()));
    assert.equal(await step.wait("reviewed", request), null);
  };
  const approval = async (step: Step) => {
    const ok = t.object({ ok: t.boolean() });
    assert.deepEqual(await step.signal("approval", ok, { timeout: "1h" }), { ok: true });
    assert.equal(await step.signal("approval", ok, { timeout: "1h" }), undefined);
    assert.deepEqual(await step.signal("plan", t.object({ seats: t.int() })), { seats: 3 });
    assert.deepEqual(await step.signal("address", t.object({ city: t.string() })), { city: "Utrecht" });
  };
  const provisioned = ["flows.onboarding/r1/provision-workspace"];
  const done = { status: "done", output: "ws of acc-1" };
  type Sample = [more: ((step: Step) => Promise<unknown>) | undefined, message: [string, unknown?] | undefined, calls: string[], end: object];
  const samples: Record<string, Sample> = {
    "two-steps-saved": [nap, undefined, provisioned, done],
    sleeping: [nap, undefined, provisioned, done],
    "written-by-0.40.2": [nap, undefined, provisioned, done],
    "sent-and-replied": [answer, undefined, provisioned, done],
    timed: [answer, undefined, provisioned, done],
    "waiting-for-a-signal": [approval, ["Signal", { name: "plan", value: { seats: 3 } }], provisioned, { ...done, armed: null }],
    // The failure is of its own code, before 0.41.0: the retry goes on after the last entry.
    failed: [nap, ["Retry"], provisioned, { ...done, retries: 1 }],
    "failed-again": [undefined, ["Retry"], provisioned, { ...done, retries: 2 }],
    done: [nap, ["Continue"], [], { status: "done", output: "ws-1" }],
    "step-failed": [
      async step => {
        await assert.rejects(step.run("provision-workspace", () => "never"), { name: "StepError", message: "no such account" });
        await step.run("notify-support", () => {});
        throw new PermanentFailure("no workspace");
      },
      undefined,
      [],
      { status: "failed", failure: "no workspace", mainFailed: true },
    ],
  };
  const names = readdirSync(new URL(STATES, import.meta.url)).map(name => name.slice(0, -".json".length));
  const others = names.filter(name => name !== "written-by-typescript");
  assert.deepEqual(others.sort(), Object.keys(samples).sort(), "every sample that Rust wrote is read here");
  for (const [name, [more, message, calls, end]] of Object.entries(samples)) {
    await context.test(name, async () => {
      const made: string[] = [];
      const state = read(`${STATES}${name}.json`);
      const run = new TestRun(onboarding(more, made), state, DAY);
      if (state.armed) await run.turn("Continue", {}, { id: state.armed });
      if (message) await run.turn(...message);
      await run.go();
      assert.deepEqual([run.failed, made], [[], calls]);
      assert.partialDeepStrictEqual(run.state, end);
      const kept = state.journal.slice(0, 2);
      assert.deepEqual(run.state.journal.slice(0, 2), kept, "what Rust saved stays as it is");
    });
  }
});

test("the state that the Rust engine reads is what this one writes", async context => {
  let ids = 0;
  context.mock.method(crypto, "randomUUID", () => `00000000-0000-4000-8000-${String(++ids).padStart(12, "0")}`);
  const run = new TestRun(
    onboarding(async step => {
      await step.run("find-coupon", () => Promise.reject(new PermanentFailure("no such coupon"))).catch(() => {});
      await step.sleep("cool-off", "90s");
      await step.send("notify", { type: "mailers", key: "bob" }, "Notify", {}, { child: {}, labels: { team: "a" } });
      const review = { onCancel: { type: "Stop" } } as const;
      const asked = await step.request("review", "reviews/bob", "Review", reply => ({ reply }), t.json(), review);
      await step.wait("reviewed", asked, { timeout: "1h" });
      const again = await step.request("second-review", "reviews/bob", "Review", reply => ({ reply }), t.json());
      await step.wait("reviewed-again", again);
      await step.signal("approval", t.object({ ok: t.boolean() }), { timeout: "2d" });
      await step.signal("plan", t.object({ seats: t.int() }));
    }),
    onboarding().initial({ email: "bob@example.test" }),
    "2026-12-24T10:00:00.123456Z",
  );
  await run.turn("Start", { reply: { actor: "crm/bob" } }, { correlationId: "c1" });
  await run.go();
  const { payload } = run.sent.findLast(sent => sent.type === "Review") ?? {};
  await run.turn("Reply", { request: (payload as any).reply.request, value: { ok: true } }, { from: "reviews/bob" });
  await run.go(run.now);
  await run.turn("Signal", { name: "approval", value: { ok: true } });
  await run.go();
  await run.turn("Signal", { name: "address", value: { city: "Utrecht" } });
  await run.turn("Signal", { name: "plan", value: {} });
  await run.go();
  assert.deepEqual([run.failed, run.state.status, run.state.armed], [[], "running", null]);
  const file = new URL(`${STATES}written-by-typescript.json`, import.meta.url);
  const text = `${JSON.stringify(run.state, undefined, 2)}\n`;
  if (process.env.CICADA_UPDATE_STATES) writeFileSync(file, text);
  // `sample-service/tests/state_samples.rs` reads this file with the engine in Rust.
  assert.equal(readFileSync(file, "utf8"), text);
});

test("the steps of a cancelled run are written for the route of flow runs", async context => {
  let ids = 0;
  context.mock.method(crypto, "randomUUID", () => `00000000-0000-4000-8000-${String(++ids).padStart(12, "0")}`);
  const flow = defineFlow({
    ...{ type: "flows.onboarding", input: t.object({ email: t.string() }), output: t.string() },
    async run(step, { email }) {
      await step.run("create-account", () => `acc of ${email}`);
      await step.run("find-coupon", () => Promise.reject(new PermanentFailure("no such coupon"))).catch(() => {});
      await step.sleep("cool-off", "90s");
      await step.send("notify", "mailers/bob", "Notify", {});
      const check = await step.request("check", "flows.check/bob", "Start", reply => ({ reply }), t.json());
      await step.wait("checked", check);
      const review = await step.request("review", "reviews/bob", "Review", reply => ({ reply }), t.json());
      await step.wait("reviewed", review, { timeout: "1h" });
      await step.signal("approval", t.object({ ok: t.boolean() }));
      await step.signal("plan", t.object({ seats: t.int() }));
      return "never";
    },
    onCancel: cleanup => cleanup.run("delete-account", () => "deleted").then(() => {}),
  });
  const run = new TestRun(flow, flow.initial({ email: "bob@example.test" }), "2026-12-24T10:00:00.123456Z");
  await run.turn("Continue");
  await run.go();
  const { payload } = run.sent.findLast(sent => sent.type === "Start") ?? {};
  const failed = { type: "FlowFailed", run: "flows.check/bob", reason: "no such address" };
  await run.turn("Reply", { request: (payload as any).reply.request, value: failed }, { from: "flows.check/bob" });
  await run.go();
  await run.turn("Signal", { name: "approval", value: { ok: true } });
  await run.go();
  await run.turn("Cancel");
  await run.go();
  assert.deepEqual([run.failed, run.state.status], [[], "cancelled"]);
  const file = new URL("../../crates/cicada-actors/tests/states/cancelled-by-typescript.json", import.meta.url);
  const text = `${JSON.stringify(run.state, undefined, 2)}\n`;
  if (process.env.CICADA_UPDATE_STATES) writeFileSync(file, text);
  // `crates/cicada-actors/tests/flow_timeline.rs` reads this file.
  assert.equal(readFileSync(file, "utf8"), text);
});
