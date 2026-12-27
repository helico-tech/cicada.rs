// The container step and the pool steps against a fake node: the messages that go out are those that the Rust steps send,
// which `rust-steps.json` holds (made by printing them from Rust, with the run flows.x/r1 and the request id req-1).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { type Cleanup, type ContainerEnd, type ContainerRun, defineFlow, type FlowType, type Step, StepError, succeeded } from "../src/flow/index.ts";
import { t } from "../src/worker/index.ts";
import { TestRun } from "./run.ts";

const rust = JSON.parse(readFileSync(new URL("rust-steps.json", import.meta.url), "utf8")) as Record<string, any>;

/** A flow whose main code and cleanup are the given functions. */
const flowOf = (run: (step: Step) => Promise<unknown>, onCancel?: (cleanup: Cleanup) => Promise<void>): FlowType<any, any> =>
  defineFlow({ type: "flows.x", input: t.json(), output: t.json(), run, ...(onCancel && { onCancel }) } as never);

/** A new run, `flows.x/r1`. */
const runOf = (...code: Parameters<typeof flowOf>) => {
  const flow = flowOf(...code);
  return new TestRun(flow, flow.initial(null) as object);
};

/** The id of the message of the one request that the run sent last, which a reply names. */
const requestOf = (run: TestRun, id: string): string => {
  const entry = [...run.state.journal, ...run.state.cleanup].find(saved => saved.id === id);
  assert.equal(entry?.kind, "send");
  return entry.kind === "send" ? entry.message : "";
};

/** The payload with the id of the request as the fixtures name it. */
const named = (value: unknown, request: string): unknown => JSON.parse(JSON.stringify(value).replaceAll(request, "req-1"));

/** What a send holds beside its routing. */
const message = ({ type, payload }: { type: string; payload?: unknown }) => ({ type, ...(payload as object) });

/** Starts a run that sleeps, and runs what is due now. */
const begin = async (run: TestRun): Promise<void> => {
  await run.turn("Continue");
  await run.go(run.now);
};

const poolRetry = { ...rust.poolRetry };

// ---- the container step ----

const scan = { image: "alpine:3", cmd: ["echo", "hello"] };

test("the container step creates the job as a child and asks it as the Rust step does", async () => {
  const run = runOf(async step => (await step.container("scan", scan)).logs);
  await run.start();
  const request = requestOf(run, "scan");
  const [start] = run.sent;
  assert.match(start?.to ?? "", /^cicada\.container\/r1-scan-[0-9a-f]{8}$/);
  assert.equal(start?.to, `cicada.container/r1-scan-${request.slice(0, 8)}`);
  assert.deepEqual(named(message(start as never), request), {
    ...rust.startWithReply,
    reply: { run: "flows.x/r1", request: "req-1" },
  });
  const [created] = run.created;
  assert.deepEqual([created?.address, created?.child], [start?.to, true]);
  assert.deepEqual(created?.state, rust.containerState);
  const entry = run.state.journal[0];
  assert.deepEqual(entry?.kind === "send" && [entry.create, entry.reply, entry.onCancel], ["child", true, rust.remove && { type: "Remove", payload: {} }]);
  assert.equal(start?.retry, undefined, "the message has no policy of its own");
  assert.deepEqual(run.state.journal[1]?.kind === "wait" && run.state.journal[1].id, "scan:wait");
  assert.equal(run.state.armed, null, "the run waits for the end without a deadline");
});

test("the end of the container is the result: every end, the failed ones too", async () => {
  const run = runOf(async step => {
    const end = await step.container("scan", scan);
    return { ok: succeeded(end), code: end.code, outcome: end.outcome, kind: end.kind ?? null };
  });
  await run.start();
  const [start] = run.sent;
  const end = { outcome: "exited", code: 2, reason: "exited with code 2", logs: "no such file\n" };
  await run.turn("Reply", { request: requestOf(run, "scan"), value: end }, { from: start?.to });
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", { ok: false, code: 2, outcome: "exited", kind: null }]);
  assert.deepEqual(run.sent.map(({ type }) => type), ["StartWithReply"], "nothing else is sent");
});

test("a reply that is no end of a container fails the turn for good, and says why", async () => {
  const run = runOf(async step => step.container("scan", scan));
  await run.start();
  const [start] = run.sent;
  await run.turn("Reply", { request: requestOf(run, "scan"), value: { outcome: "weird" } }, { from: start?.to });
  await run.go();
  assert.match(run.failed.at(-1)?.reason ?? "", /does not decode as the type asked for.*outcome/s);
});

test("every field of the run reaches the request, and what is not given is not written", async () => {
  const full: ContainerRun = {
    ...{ image: "rust:1", entrypoint: ["sh"], cmd: ["-c", "true"], env: { A: "1" }, workdir: "/work", user: "1000:1000" },
    ...{ cpuMillis: 1500, memoryBytes: 536870912, timeout: "10m", outputs: "/work/out" },
  };
  const run = runOf(async step => step.container("full", full));
  await run.start();
  const state = run.created[0]?.state as { request: unknown };
  assert.deepEqual(state.request, { ...full, timeout: "PT600S" });
  const bare = runOf(async step => step.container("bare", { image: "alpine:3", env: {} }));
  await bare.start();
  assert.deepEqual((bare.created[0]?.state as { request: unknown }).request, { image: "alpine:3" });
});

test("the key of a container is the run, the id and the start of the request, with a name's characters only", async () => {
  const flow = flowOf(async step => step.container("scan:1~x", scan));
  const run = new TestRun(flow, flow.initial(null) as object);
  run.address; // flows.x/r1
  await run.start();
  assert.match(run.sent[0]?.to ?? "", /^cicada\.container\/r1-scan-1-x-[0-9a-f]{8}$/);
});

/** A flow that took a permit and then asks for a step that is wrong: it ends failed, cleans up and sends nothing for it. */
const wrongAfterPermit = (wrong: (step: Step) => Promise<unknown>) =>
  runOf(
    async step => {
      await step.takePermit("permit", "builds");
      await wrong(step);
    },
    async cleanup => cleanup.giveBack("permit"),
  );

test("an id of 94 characters is an error of the code: the run fails, cleans up, and nothing is sent for it", async () => {
  const run = wrongAfterPermit(step => step.container("s".repeat(94), scan));
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Reply", { request, value: granted(request, 6) }, { from: "cicada.permits/builds" });
  await run.go();
  const reason = "the id of a container step is at most 93 characters, was 94";
  assert.deepEqual([run.state.status, run.state.failure, run.failed], ["failed", reason, []]);
  assert.deepEqual(run.sent.map(({ type }) => type), ["AcquireWithReply", "Release"], "the permit is given back");
  assert.deepEqual(run.created, []);
});

test("an error of a bad container id or bad needs can be caught, and the code takes the same branch on a replay", async () => {
  const run = runOf(async step => {
    const errors: string[] = [];
    for (const id of ["a".repeat(94), "b".repeat(94)]) {
      try {
        await step.container(id, scan);
      } catch (error) {
        errors.push(error instanceof StepError ? `${error.permanent}` : "other");
      }
    }
    try {
      await step.takePlace("place", "runners", ["x\0"]);
    } catch (error) {
      errors.push(error instanceof StepError ? `${error.permanent}` : "other");
    }
    // A step after the caught ones is new, so that the code runs again over them.
    await step.run("after", () => "ok");
    await step.sleep("nap", "1h");
    return errors;
  });
  await run.turn("Continue");
  await run.go(run.now);
  assert.deepEqual(run.state.journal.map(saved => saved.id), ["after", "nap"], "nothing was saved for the wrong steps");
  assert.deepEqual(run.sent, []);
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", ["true", "true", "true"]]);
});

test("a run that is cancelled while the container works stops it, waits for its end and runs its cleanup", async () => {
  const run = runOf(
    async step => step.container("scan", scan),
    async cleanup => void (await cleanup.run("after", () => "cleaned")),
  );
  await run.start();
  const [start] = run.sent;
  await run.turn("Cancel");
  await run.go();
  assert.equal(run.state.status, "cancelling", "it waits for the container");
  const remove = run.sent.find(send => send.type === "Remove");
  assert.deepEqual([remove?.to, remove?.payload], [start?.to, {}]);
  const entry = run.state.cleanup.map(saved => saved.id);
  assert.deepEqual(entry, ["scan:cancel", "scan:wait"]);
  const stopped = { outcome: "stopped", code: null, reason: "stopped on request", logs: "" };
  await run.turn("Reply", { request: requestOf(run, "scan"), value: stopped }, { from: start?.to });
  await run.go();
  assert.equal(run.state.status, "cancelled");
  assert.deepEqual(run.state.cleanup.map(saved => saved.id), ["scan:cancel", "scan:wait", "after"]);
});

// ---- the permit steps ----

const pooled = (id = "permit") =>
  runOf(
    async step => {
      const notice = await step.takePermit(id, "builds");
      if (notice.kind !== "granted") return notice.kind;
      await step.run("work", () => "worked");
      await step.release(id);
      return "released";
    },
    async cleanup => cleanup.giveBack(id),
  );

const granted = (request: string, grant = 4) => ({ pool: "builds", request, kind: "granted", grant });

test("takePermit asks the pool as the Rust step does, and its answer is data", async () => {
  const run = pooled();
  await run.start();
  const request = requestOf(run, "permit");
  const [ask] = run.sent;
  assert.equal(ask?.to, "cicada.permits/builds");
  assert.deepEqual(named(message(ask as never), request), { ...rust.acquireWithReply, request: "req-1" });
  assert.equal(request, (ask?.payload as { request: string }).request, "the request id is the message's own id");
  assert.deepEqual(ask?.retry, poolRetry, "with the retry policy of the Rust step");
  assert.deepEqual(run.created, [], "the pool exists already");
  assert.deepEqual(run.state.journal.map(saved => saved.id), ["permit", "permit:wait"]);
  const wait = run.state.journal[1];
  assert.deepEqual(wait?.kind === "wait" && [wait.requests, wait.until, wait.mode], [[request], null, "all"]);
  await run.turn("Reply", { request, value: granted(request) }, { from: "cicada.permits/builds" });
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", "released"]);
  const release = run.sent.at(-1);
  assert.equal(release?.to, "cicada.permits/builds");
  assert.deepEqual(named(message(release as never), request), { ...rust.permitRelease, request: "req-1" });
  assert.deepEqual(release?.retry, poolRetry);
  assert.deepEqual(run.state.journal.map(saved => saved.id), ["permit", "permit:wait", "work", "permit:release"]);
});

test("a refused permit is an answer, and release of it sends nothing", async () => {
  const run = pooled();
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Reply", { request, value: { pool: "builds", request, kind: "refused" } }, { from: "cicada.permits/builds" });
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", "refused"]);
  assert.deepEqual(run.sent.map(({ type }) => type), ["AcquireWithReply"]);
});

test("release on every path: a refused take saves nothing", async () => {
  const run = runOf(async step => {
    await step.takePermit("permit", "builds");
    await step.release("permit");
    return "done";
  });
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Reply", { request, value: { pool: "builds", request, kind: "refused" } }, { from: "cicada.permits/builds" });
  await run.go();
  assert.equal(run.state.output, "done");
  assert.deepEqual(run.state.journal.map(saved => saved.id), ["permit", "permit:wait"]);
});

test("release names a take that is not there, an entry of another kind, and an id that is too long", async () => {
  const lone = runOf(async step => step.release("permit"));
  await lone.start();
  assert.match(lone.failed[0]?.reason ?? "", /^release `permit` pairs with a take of a pool, but the journal holds no `permit` before this call$/);
  const step = runOf(async step => {
    await step.run("permit", () => 1);
    await step.release("permit");
  });
  await step.start();
  assert.match(step.failed[0]?.reason ?? "", /but the journal holds step `permit`$/);
  const other = runOf(async step => {
    const asked = await step.request("permit", "desk/a", "Review", reply => ({ reply }), t.json());
    await step.wait("permit:wait", asked);
    await step.release("permit");
  });
  await other.start();
  await other.turn("Reply", { request: requestOf(other, "permit"), value: 1 }, { from: "desk/a" });
  await other.go();
  assert.match(other.failed[0]?.reason ?? "", /but the journal holds a request `permit` to desk\/a$/);
  const long = runOf(async step => step.takePermit("p".repeat(93), "builds"));
  await long.start();
  assert.equal(
    long.failed[0]?.reason,
    `take_permit saves entries under \`${"p".repeat(93)}\` with suffixes, so its id is at most 92 characters, was 93`,
  );
  assert.deepEqual(long.sent, []);
});

test("a second release of a granted take fails for good", async () => {
  const run = runOf(async step => {
    await step.takePermit("permit", "builds");
    await step.release("permit");
    await step.release("permit");
  });
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Reply", { request, value: granted(request) }, { from: "cicada.permits/builds" });
  await run.go();
  assert.match(run.failed.at(-1)?.reason ?? "", /the flow calls the id `permit` twice|the flow calls the id `permit:release` twice/);
});

// ---- giving back in the cleanup ----

test("giveBack of a held permit releases it, once, with the answer's id and grant", async () => {
  const run = runOf(
    async step => {
      await step.takePermit("permit", "builds");
      await step.sleep("nap", "1h");
    },
    async cleanup => cleanup.giveBack("permit"),
  );
  await begin(run);
  const request = requestOf(run, "permit");
  await run.turn("Reply", { request, value: granted(request, 9) }, { from: "cicada.permits/builds" });
  await run.go(run.now);
  await run.turn("Cancel");
  await run.go(run.now);
  assert.equal(run.state.status, "cancelled");
  const release = run.sent.at(-1);
  assert.deepEqual(named(message(release as never), request), { ...rust.permitRelease, request: "req-1", grant: 9 });
  assert.deepEqual(run.state.cleanup.map(saved => saved.id), ["permit:release"]);
});

test("giveBack of a request that waits withdraws it, waits for the answer, and releases nothing for a cancelled one", async () => {
  const run = pooled();
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Cancel");
  await run.go();
  assert.equal(run.state.status, "cancelling");
  const withdraw = run.sent.at(-1);
  assert.equal(withdraw?.to, "cicada.permits/builds");
  assert.deepEqual(named(message(withdraw as never), request), { ...rust.permitWithdraw, request: "req-1" });
  assert.deepEqual(withdraw?.retry, poolRetry);
  assert.deepEqual(run.state.cleanup.map(saved => saved.id), ["permit:cancel", "permit:wait"]);
  await run.turn("Reply", { request, value: { pool: "builds", request, kind: "cancelled" } }, { from: "cicada.permits/builds" });
  await run.go();
  assert.equal(run.state.status, "cancelled");
  assert.deepEqual(run.sent.map(({ type }) => type), ["AcquireWithReply", "Withdraw"]);
});

test("giveBack releases a grant that crossed the withdrawal", async () => {
  const run = pooled();
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Cancel");
  await run.go();
  await run.turn("Reply", { request, value: granted(request) }, { from: "cicada.permits/builds" });
  await run.go();
  assert.equal(run.state.status, "cancelled");
  assert.deepEqual(run.sent.map(({ type }) => type), ["AcquireWithReply", "Withdraw", "Release"]);
  assert.deepEqual(run.state.cleanup.map(saved => saved.id), ["permit:cancel", "permit:wait", "permit:release"]);
});

test("giveBack sends nothing before the take, after the release, and fails for good on a main entry that is no take", async () => {
  const before = pooled();
  await before.turn("Cancel");
  await before.go();
  assert.deepEqual([before.state.status, before.sent], ["cancelled", []]);
  const released = runOf(
    async step => {
      await step.takePermit("permit", "builds");
      await step.release("permit");
      await step.sleep("nap", "1h");
    },
    async cleanup => cleanup.giveBack("permit"),
  );
  await begin(released);
  const request = requestOf(released, "permit");
  await released.turn("Reply", { request, value: granted(request) }, { from: "cicada.permits/builds" });
  await released.go(released.now);
  const sent = released.sent.length;
  await released.turn("Cancel");
  await released.go(released.now);
  assert.deepEqual([released.state.status, released.sent.length], ["cancelled", sent]);
  const wrong = runOf(
    async step => {
      await step.run("permit", () => 1);
      await step.sleep("nap", "1h");
    },
    async cleanup => cleanup.giveBack("permit"),
  );
  await begin(wrong);
  await wrong.turn("Cancel");
  await wrong.go(wrong.now);
  assert.match(
    wrong.failed.at(-1)?.reason ?? "",
    /^give_back `permit` pairs with a take of a pool, but the main journal holds step `permit`, no request to a pool$/,
  );
});

// ---- a grant that nobody wants ----

test("a grant for a request that the run did not make goes back to the pool that sent it", async () => {
  const run = runOf(async step => step.sleep("nap", "1h"));
  await run.start();
  await run.turn(
    "Reply",
    { request: "other-1", value: { pool: "builds", request: "other-1", kind: "granted", grant: 7 } },
    { from: "cicada.permits/builds", correlationId: "c1" },
  );
  const release = run.sent.at(-1);
  assert.deepEqual([release?.to, release?.type, release?.payload], ["cicada.permits/builds", "Release", { request: "other-1", grant: 7 }]);
  assert.deepEqual([release?.retry, release?.correlationId], [poolRetry, "c1"]);
  // A reply of another actor, and an answer without a grant, are ignored.
  const before = run.sent.length;
  await run.turn("Reply", { request: "other-2", value: { pool: "builds", request: "other-2", kind: "granted", grant: 8 } }, { from: "desk/a" });
  await run.turn("Reply", { request: "other-3", value: { pool: "builds", request: "other-3", kind: "refused" } }, { from: "cicada.permits/builds" });
  assert.equal(run.sent.length, before);
});

test("a grant that comes after the run kept the pool's cancelled goes back, also to an ended run", async () => {
  const run = pooled();
  await run.start();
  const request = requestOf(run, "permit");
  await run.turn("Cancel");
  await run.go();
  await run.turn("Reply", { request, value: { pool: "builds", request, kind: "cancelled" } }, { from: "cicada.permits/builds" });
  await run.go();
  assert.equal(run.state.status, "cancelled");
  const before = run.sent.length;
  await run.turn("Reply", { request, value: granted(request, 3) }, { from: "cicada.permits/builds" });
  assert.deepEqual(run.sent.slice(before).map(({ type, payload }) => [type, payload]), [["Release", { request, grant: 3 }]]);
});

// ---- the place steps ----

test("takePlace sorts its needs, asks the pool as the Rust step does, and releases the place", async () => {
  const run = runOf(
    async step => {
      const answer = await step.takePlace("place", "runners", ["gpu", "docker", "gpu"]);
      if (answer.kind !== "granted") return answer.kind;
      await step.release("place");
      return answer.node;
    },
    async cleanup => cleanup.giveBack("place"),
  );
  await run.start();
  const request = requestOf(run, "place");
  const [ask] = run.sent;
  assert.equal(ask?.to, "cicada.placement/runners");
  assert.deepEqual(named(message(ask as never), request), { ...rust.askWithReply, holder: "req-1", needs: ["docker", "gpu"] });
  assert.equal((ask?.payload as { holder: string }).holder, request);
  assert.deepEqual(ask?.retry, poolRetry);
  const answer = { pool: "runners", holder: request, kind: "granted", grant: 4, node: "mac-1" };
  await run.turn("Reply", { request, value: answer }, { from: "cicada.placement/runners" });
  await run.go();
  assert.deepEqual([run.state.status, run.state.output], ["done", "mac-1"]);
  assert.deepEqual(named(message(run.sent.at(-1) as never), request), { ...rust.placementRelease, holder: "req-1" });
});

test("giveBack of a place that waits withdraws it by its holder id", async () => {
  const run = runOf(
    async step => step.takePlace("place", "runners", ["docker"]),
    async cleanup => cleanup.giveBack("place"),
  );
  await run.start();
  const request = requestOf(run, "place");
  await run.turn("Cancel");
  await run.go();
  const withdraw = run.sent.at(-1);
  assert.deepEqual([withdraw?.to, withdraw?.type, withdraw?.payload], [
    "cicada.placement/runners",
    "Withdraw",
    { holder: request, reply: { run: "flows.x/r1", request } },
  ]);
  const gone = { pool: "runners", holder: request, kind: "gone", grant: 4, node: "mac-1" };
  await run.turn("Reply", { request, value: gone }, { from: "cicada.placement/runners" });
  await run.go();
  assert.equal(run.state.status, "cancelled");
  assert.deepEqual(run.sent.map(({ type }) => type), ["AskWithReply", "Withdraw"], "a place that is gone is not released");
});

test("needs that the pool would refuse are an error of the code: the run fails and gives back what it took", async () => {
  for (const [needs, reason] of [
    [Array.from({ length: 33 }, (_, n) => `n${n}`), "at most 32 needs, had 33"],
    [[""], "a need must be 1 through 100 characters without NUL, had 0"],
    [["x".repeat(101)], "a need must be 1 through 100 characters without NUL, had 101"],
    [["a\0b"], "a need must be 1 through 100 characters without NUL, had 3"],
  ] as const) {
    const run = wrongAfterPermit(step => step.takePlace("place", "runners", needs));
    await run.start();
    const request = requestOf(run, "permit");
    await run.turn("Reply", { request, value: granted(request, 6) }, { from: "cicada.permits/builds" });
    await run.go();
    assert.deepEqual([run.state.status, run.state.failure, run.failed], ["failed", reason, []]);
    assert.deepEqual(run.sent.map(({ to, type }) => [to, type]), [
      ["cicada.permits/builds", "AcquireWithReply"],
      ["cicada.permits/builds", "Release"],
    ]);
    assert.deepEqual(run.state.cleanup.map(saved => saved.id), ["permit:release"]);
  }
});

test("a pool id over 92 characters is still refused for the turn, as in Rust", async () => {
  const run = runOf(async step => step.takePlace("p".repeat(93), "runners", ["docker"]));
  await run.start();
  assert.deepEqual([run.failed[0]?.retryable, run.sent], [false, []]);
});

// ---- the contracts ----

test("what the steps send and read has the fields of the contracts in docs/reference/contracts", () => {
  const contract = (name: string) =>
    JSON.parse(readFileSync(new URL(`../../docs/reference/contracts/cicada.${name}.json`, import.meta.url), "utf8")) as {
      messages: Record<string, { properties: Record<string, unknown> }>;
      state: { properties: Record<string, unknown>; $defs: Record<string, { properties: Record<string, unknown> }> };
    };
  const keys = (value: object): string[] => Object.keys(value).sort();
  const container = contract("container");
  assert.deepEqual(keys(rust.containerState), keys(container.state.properties));
  for (const message of [rust.startWithReply, rust.remove]) {
    assert.deepEqual(keys(message).filter(key => key !== "type"), keys(container.messages[message.type]?.properties ?? {}));
  }
  assert.deepEqual(keys(rust.containerState.request).filter(key => !(key in (container.state.$defs.Run?.properties ?? {}))), []);
  const run: ContainerRun = {
    ...{ image: "i", entrypoint: ["e"], cmd: ["c"], env: { A: "1" }, workdir: "/", user: "u" },
    ...{ cpuMillis: 1, memoryBytes: 1, timeout: "1s", outputs: "/out" },
  };
  assert.deepEqual(keys(run), keys(container.state.$defs.Run?.properties ?? {}), "every field of a run can be given");
  const end: Required<ContainerEnd> = {
    ...{ outcome: "exited", code: 0, kind: "missing", reason: "", logs: "" },
    outputs: { stored: 0, bytes: 0, skipped: 0, firstSkipped: [], error: null, logCut: false },
  };
  assert.deepEqual(keys(end), keys(container.state.$defs.ContainerEnd?.properties ?? {}), "every field of an end is read");
  assert.deepEqual(keys(end.outputs), keys(container.state.$defs.OutputsReport?.properties ?? {}));
  const permits = contract("permits");
  const placement = contract("placement");
  for (const [pool, message] of [
    ...[rust.acquireWithReply, rust.permitRelease, rust.permitWithdraw].map(message => [permits, message] as const),
    ...[rust.askWithReply, rust.placementRelease].map(message => [placement, message] as const),
  ]) {
    assert.deepEqual(keys(message).filter(key => key !== "type"), keys(pool.messages[message.type]?.properties ?? {}).sort(), message.type);
  }
});
