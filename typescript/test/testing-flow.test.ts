import assert from "node:assert/strict";
import { test } from "node:test";
import { defineFlow } from "../src/flow/index.ts";
import { FlowNotEnded, testFlow, UnscriptedStep } from "../src/testing.ts";
import { PermanentFailure, t } from "../src/worker/index.ts";

/** The flow of the guide: an account, a minute, a person, a mail. */
const onboarding = defineFlow({
  type: "flows.onboarding",
  input: t.object({ email: t.string() }),
  output: t.object({ account: t.string() }),
  signals: { approval: t.boolean() },
  async run(step, { email }) {
    const account = await step.run("create-account", () => createAccount(email));
    await step.sleep("cool-off", "1m");
    const approved = await step.signal("approval", t.boolean(), { timeout: "7d" });
    if (!approved) throw new PermanentFailure("nobody approved");
    await step.run("welcome", () => welcome(account));
    return { account };
  },
});
// What the flow would do outside of a test: the test never reaches it.
const createAccount = (_email: string): string => {
  throw new Error("no real call in a test");
};
const welcome = (_account: string): void => {
  throw new Error("no real call in a test");
};

test("the example of the guide: scripted steps, a clock, a signal and a step that fails once", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" } });
  run.step("create-account").returns("acct-1");
  await run.advance("1m");
  run.signal("approval", true);
  run.step("welcome").fails(new Error("smtp down")).thenReturns(undefined);
  const outcome = await run.result();
  assert.deepEqual(outcome, { status: "done", output: { account: "acct-1" } });
  assert.equal(run.calls("welcome").length, 2);
  assert.match(String(run.calls("welcome")[0]?.error), /smtp down/);
  // The same key each time, as with a node: a service does the work once.
  assert.equal(run.calls("welcome")[0]?.key, run.calls("welcome")[1]?.key);
  // A step that is saved is not called again by the replay.
  assert.equal(run.calls("create-account").length, 1);
  assert.equal(run.state.status, "done");
});

test("a sleep that the clock does not reach keeps the run waiting", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" }, now: "2027-03-01T10:00:00Z" });
  run.step("create-account").returns("acct-1");
  await run.advance("59s");
  assert.deepEqual(run.waitingFor, { kind: "sleep", id: "cool-off", until: "2027-03-01T10:01:00Z" });
  assert.equal(run.state.status, "running");
  assert.equal(run.now.toISOString(), "2027-03-01T10:00:59.000Z");
  const waiting = await run.result().catch((error: unknown) => error);
  assert.ok(waiting instanceof FlowNotEnded);
  assert.match(waiting.message, /waits for the sleep "cool-off" until 2027-03-01T10:01:00Z: advance the clock/);
  // One second more: the sleep is over, and the run waits for the person.
  await run.advance("1s");
  assert.deepEqual(run.waitingFor, { kind: "signal", name: "approval", until: "2027-03-08T10:01:00Z" });
  const signal = await run.result().catch((error: unknown) => error);
  assert.match(String((signal as Error).message), /waits for the signal "approval"/);
});

test("a wait with a deadline gives undefined when the clock passes it", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" } });
  run.step("create-account").returns("acct-1");
  await run.advance("1m");
  await run.advance("7d");
  assert.deepEqual(await run.result(), { status: "failed", reason: "nobody approved" });
});

test("a step that is not scripted fails the test with its name, and the replay does not ask for the saved ones", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" } });
  const error = await run.advance("1m").catch((e: unknown) => e);
  assert.ok(error instanceof UnscriptedStep);
  assert.equal(error.step, "create-account");
  assert.match(error.message, /the step "create-account", which the test did not script/);
  assert.match(error.message, /run\.step\("create-account"\)\.returns/);

  const later = testFlow(onboarding, { input: { email: "a@example.com" } });
  later.step("create-account").returns("acct-1");
  later.signal("approval", true);
  await assert.rejects(later.advance("1m"), /the step "welcome", which the test did not script/);
});

test("a step that fails for good fails the run, and a script keeps its last outcome", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" } });
  run.step("create-account").returns("acct-1");
  run.step("welcome").fails(new PermanentFailure("no such address"));
  run.signal("approval", true);
  await run.advance("1m");
  const end = await run.result();
  assert.equal(end.status, "failed");
  assert.match(end.status === "failed" ? end.reason : "", /no such address/);
  assert.equal(run.calls("welcome").length, 1);

  const flaky = testFlow(onboarding, { input: { email: "a@example.com" } });
  flaky.step("create-account").fails("down");
  assert.equal((await flaky.result()).status, "failed");
  // The default policy: 7 attempts.
  assert.equal(flaky.calls("create-account").length, 7);
});

test("cancel runs the cleanup, whose steps are scripted too, and what the run sent is kept", async () => {
  const cleaned: string[] = [];
  const flow = defineFlow({
    type: "flows.cleanup",
    input: t.object({}),
    async run(step) {
      await step.run("reserve", () => "r1");
      await step.send("note", "audit/log", "Note", { text: "reserved" });
      await step.signal("go", t.boolean());
    },
    async onCancel(cleanup) {
      cleaned.push(cleanup.mainKey("reserve"));
      await cleanup.run("release", () => "ok");
    },
  });
  const run = testFlow(flow, { input: {}, key: "k1" });
  run.step("reserve").returns("r1");
  run.step("release").returns("ok");
  await run.advance();
  assert.equal(run.waitingFor?.kind, "signal");
  assert.deepEqual(run.sent.map(({ to, type, payload }) => [to, type, payload]), [["audit/log", "Note", { text: "reserved" }]]);
  assert.deepEqual(await run.cancel().result(), { status: "cancelled" });
  // The cleanup code runs again from its start for each step, as the main code does.
  assert.deepEqual([...new Set(cleaned)], ["flows.cleanup/k1/reserve"]);
  assert.equal(run.calls("release").length, 1);
});

test("step.all is scripted by the id of each call", async () => {
  const flow = defineFlow({
    type: "flows.fan",
    input: t.object({}),
    output: t.object({ sum: t.int() }),
    async run(step) {
      const [a, b] = await step.all("fan", [() => 1, () => 2]);
      return { sum: a + b };
    },
  });
  const run = testFlow(flow, { input: {} });
  run.step("fan:0").returns(10);
  run.step("fan:1").returns(20);
  assert.deepEqual(await run.result(), { status: "done", output: { sum: 30 } });
  await assert.rejects(testFlow(flow, { input: {} }).result(), /the step "fan:0"/);
});

test("the compiler checks the input and the signals", () => {
  // Never called: it only has to compile, or not.
  const check = () => {
    // @ts-expect-error the input has no `mail`
    testFlow(onboarding, { input: { mail: "a@example.com" } });
    const run = testFlow(onboarding, { input: { email: "a@example.com" } });
    // @ts-expect-error the value of `approval` is a boolean
    run.signal("approval", "yes");
    // @ts-expect-error no such signal
    run.signal("approvel", true);
  };
  assert.equal(typeof check, "function");
});

test("a step with a retry policy of its own is tried again on the clock of the run", async () => {
  const flow = defineFlow({
    type: "flows.own-retry",
    input: t.object({}),
    output: t.object({ n: t.int() }),
    async run(step) {
      const n = await step.run("flaky", () => 0, { retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "30s" } } });
      return { n: n as number };
    },
  });
  const run = testFlow(flow, { input: {}, now: "2027-01-01T00:00:00Z" });
  run.step("flaky").fails("a").thenFails("b").thenReturns(5);
  await run.advance();
  assert.deepEqual(run.waitingFor, { kind: "retry" });
  assert.deepEqual(await run.result(), { status: "done", output: { n: 5 } });
  assert.equal(run.calls("flaky").length, 3);
  assert.ok(run.now.getTime() >= Date.parse("2027-01-01T00:01:00Z"));
  assert.match(run.log.join("\n"), /Step `flaky` .* failed at attempt 1 and is tried again in PT30S/);
});

const own = { retry: { maxAttempts: 3, backoff: { kind: "fixed", delay: "30s" } } } as const;

test("no real time passes within a turn: the pause of a retry is exactly what the test advances", async () => {
  const flow = defineFlow({
    type: "flows.exact",
    input: t.object({}),
    async run(step) {
      await step.run("flaky", () => 0, own);
      await step.all("fan", [() => 1, () => 2], own);
      await step.sleep("nap", "10s");
    },
  });
  const run = testFlow(flow, { input: {}, now: "2027-01-01T00:00:00Z" });
  run.step("flaky").fails("a").thenReturns(1);
  run.step("fan:0").returns(1);
  run.step("fan:1").fails("b").thenReturns(2);
  await run.advance();
  assert.deepEqual(run.waitingFor, { kind: "retry" });
  await run.advance("29s");
  assert.equal(run.calls("flaky").length, 1);
  await run.advance("1s");
  assert.equal(run.calls("flaky").length, 2);
  // The call of the second step failed at the same time, and is tried again 30 s later.
  assert.deepEqual(run.waitingFor, { kind: "retry" });
  await run.advance("30s");
  assert.deepEqual(run.waitingFor, { kind: "sleep", id: "nap", until: "2027-01-01T00:01:10Z" });
  assert.equal(run.calls("fan:1").length, 2);
  await run.advance("10s");
  assert.equal((await run.result()).status, "done");
});

test("a mistake in the code of the flow is tried again, then fails the run, and the log shows what was thrown", async () => {
  const flow = defineFlow({
    type: "flows.mistake",
    input: t.object({}),
    async run() {
      throw new TypeError("x is not a function");
    },
  });
  const run = testFlow(flow, { input: {} });
  assert.deepEqual(await run.result(), { status: "failed", reason: "x is not a function" });
  const log = run.log.join("\n");
  assert.match(log, /A turn of flows\.mistake\/test failed at attempt 1 and is tried again in PT1S: .*x is not a function/);
  assert.match(log, /TypeError: x is not a function\n\s+at /);
});

test("a step that fails with the policy of the flow shows in the log", async () => {
  const run = testFlow(onboarding, { input: { email: "a@example.com" } });
  run.step("create-account").fails("down");
  await run.result();
  // 7 attempts: 6 are tried again, and the last one fails the run.
  assert.equal(run.log.filter(line => /^A turn of .* failed at attempt \d and is tried again/.test(line)).length, 6);
  assert.match(run.log.join("\n"), /Error: down\n\s+at /);
});

// ---- steps that ask another actor ----

const child = defineFlow({
  type: "flows.child",
  input: t.object({ n: t.int() }),
  output: t.object({ doubled: t.int() }),
  run: async (step, { n }) => ({ doubled: await step.run("double", () => n * 2) }),
});

const pipeline = defineFlow({
  type: "flows.pipeline",
  input: t.object({ n: t.int() }),
  output: t.json(),
  async run(step, { n }) {
    const permit = await step.takePermit("permit", "builds");
    if (permit.kind !== "granted") return { permit: permit.kind };
    const scan = await step.container("scan", { image: "alpine:3", cmd: ["echo", "hi"] });
    const kid = await step.wait("kid-done", await step.requestFlow("kid", child, "k1", { n }));
    const desk = await step.wait(
      "desk-done",
      await step.request("ask", "desk/a", "Review", reply => ({ reply }), t.object({ ok: t.boolean() })),
    );
    await step.release("permit");
    return { code: scan.code, logs: scan.logs, kid, desk };
  },
  async onCancel(cleanup) {
    await cleanup.giveBack("permit");
  },
});

test("a container, a pool, a child flow and a request are scripted like a step of code", async () => {
  const run = testFlow(pipeline, { input: { n: 4 } });
  run.step("permit").returns({ kind: "granted", grant: 3 });
  run.step("scan").returns({ code: 0, logs: "hi\n" });
  run.step("kid").returns({ doubled: 8 });
  run.step("ask").returns({ ok: true });
  const end = await run.result();
  assert.deepEqual(end, {
    status: "done",
    output: {
      code: 0,
      logs: "hi\n",
      kid: { type: "FlowDone", run: "flows.child/k1", output: { doubled: 8 } },
      desk: { ok: true },
    },
  });
  // What the run sent is there to check, as the real engine sent it.
  assert.deepEqual(run.sent.map(({ to, type }) => [to, type]), [
    ["cicada.permits/builds", "AcquireWithReply"],
    [run.created[0]?.address, "StartWithReply"],
    ["flows.child/k1", "Start"],
    ["desk/a", "Review"],
    ["cicada.permits/builds", "Release"],
  ]);
  assert.deepEqual(run.calls("scan").map(call => call.result), [{ code: 0, logs: "hi\n" }]);
});

test("a child flow that fails is scripted with fails, and a request is answered with returns only", async () => {
  const run = testFlow(pipeline, { input: { n: 1 } });
  run.step("permit").returns({ kind: "granted", grant: 1 });
  run.step("scan").returns({ code: 1, logs: "boom\n" });
  run.step("kid").fails("no room");
  run.step("ask").returns({ ok: false });
  const end = await run.result();
  assert.equal(end.status, "done");
  assert.deepEqual(end.status === "done" && (end.output as { kid: unknown }).kid, {
    type: "FlowFailed",
    run: "flows.child/k1",
    reason: "no room",
  });
  const wrong = testFlow(pipeline, { input: { n: 1 } });
  wrong.step("permit").returns({ kind: "granted", grant: 1 });
  wrong.step("scan").fails("no");
  await assert.rejects(wrong.result(), { name: "TypeError", message: /the step "scan" is a request: script its reply with returns/ });
});

test("a pool that refuses is scripted too, and the run that waits for an unscripted request says what to script", async () => {
  const refused = testFlow(pipeline, { input: { n: 1 } });
  refused.step("permit").returns({ kind: "refused" });
  assert.deepEqual(await refused.result(), { status: "done", output: { permit: "refused" } });
  const run = testFlow(pipeline, { input: { n: 1 } });
  run.step("permit").returns({ kind: "granted", grant: 1 });
  const waiting = await run.result().catch((error: unknown) => error);
  assert.ok(waiting instanceof FlowNotEnded);
  assert.match(waiting.message, /waits for the replies to .*: script run\.step\("scan"\)\.returns\(…\), or send them/);
  assert.deepEqual(waiting.waitingFor && waiting.waitingFor.kind === "reply" && waiting.waitingFor.steps, ["scan"]);
});

test("a cancel gives the permit back and removes the container, as the cleanup of the node does", async () => {
  const run = testFlow(pipeline, { input: { n: 1 } });
  run.step("permit").returns({ kind: "granted", grant: 5 });
  await run.advance();
  run.cancel();
  // The container never answers: the run waits for its stop.
  await run.advance();
  assert.equal(run.state.status, "cancelling");
  assert.ok(run.sent.some(send => send.type === "Remove"), "the container is told to stop");
  run.step("scan").returns({ outcome: "stopped" });
  await run.advance();
  assert.deepEqual(await run.result(), { status: "cancelled" });
  assert.ok(run.sent.some(send => send.type === "Release"), "the permit is given back");
});

test("the example of the guide: a deploy takes a permit and a place, and gives both back", async () => {
  const deploy = defineFlow({
    type: "flows.deploy",
    input: t.object({ app: t.string() }),
    output: t.string(),
    async run(step, { app }) {
      const permit = await step.takePermit("permit", "deploys");
      if (permit.kind !== "granted") throw new PermanentFailure(`no permit: ${permit.kind}`);
      const place = await step.takePlace("place", "runners", ["docker", "gpu"]);
      if (place.kind !== "granted") throw new PermanentFailure(`no place: ${place.kind}`);
      const done = await step.run("deploy", () => ({ id: `${app}@${place.node}` }));
      await step.release("place");
      await step.release("permit");
      return done.id;
    },
    async onCancel(cleanup) {
      await cleanup.giveBack("place");
      await cleanup.giveBack("permit");
    },
  });
  const run = testFlow(deploy, { input: { app: "shop" } });
  run.step("permit").returns({ kind: "granted", grant: 3 });
  run.step("place").returns({ kind: "granted", grant: 1, node: "mac-1" });
  run.step("deploy").returns({ id: "d-1" });
  assert.deepEqual(await run.result(), { status: "done", output: "d-1" });
  assert.deepEqual(run.sent.map(send => send.type), ["AcquireWithReply", "AskWithReply", "Release", "Release"]);
});
