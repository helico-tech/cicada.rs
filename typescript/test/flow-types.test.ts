// The types of a flow. `npm run check` checks this file; run, it does nothing.
import { test } from "node:test";
import {
  type Cleanup,
  defineFlow,
  type FlowOutcome,
  type Request,
  replyTo,
  type Saved,
  type Step,
} from "../src/flow/index.ts";
import { Cicada } from "../src/index.ts";
import { defineActor, t } from "../src/worker/index.ts";
import { flowsSignUpFlow } from "./contracts.gen.ts";

type Same<A, B> = (<X>() => X extends A ? 1 : 2) extends <X>() => X extends B ? 1 : 2 ? true : false;
const same = <A, B>(_: Same<A, B>) => {};

const desk = defineActor({
  type: "desk",
  state: t.object({ open: t.int() }),
  messages: { Review: t.object({ pull: t.int(), reply: replyTo }), Ping: t.object({}) },
  handle() {},
});
const child = defineFlow({
  ...{ type: "child", input: t.object({ n: t.int64() }), output: t.object({ ok: t.boolean() }) },
  run: async () => ({ ok: true }),
});
/** A flow in Rust: its type name and its types are enough. */
const verify = { type: "verify", input: t.string(), output: t.uint32() };

type Json = null | boolean | number | string | Json[] | { [name: string]: Json };
interface Tree {
  at: Date;
  children: Tree[];
}

async function steps(step: Step): Promise<void> {
  // A step gives what JSON makes of the result of its call.
  same<typeof text, string>(true);
  const text = await step.run("text", async key => key);
  const made = await step.run("made", () => ({ at: new Date(), big: 1n, gone: undefined, maybe: "x" as string | undefined }));
  same<typeof made, { at: string; big: number | bigint; gone: undefined; maybe: string | undefined }>(true);
  const none = await step.run("none", async () => {});
  same<typeof none, null>(true);
  const maybe = await step.run("maybe", () => ["a"].at(0));
  same<typeof maybe, string | null>(true);
  const list = await step.run("list", () => [new Date(), undefined]);
  same<typeof list, (string | null)[]>(true);
  const json = await step.run("json", (): Json => null);
  same<typeof json, Json>(true);
  const tree = await step.run("tree", (): Tree => ({ at: new Date(), children: [] }));
  same<(typeof tree)["children"][number]["at"], string>(true);
  same<Saved<any>, any>(true);
  same<Saved<unknown>, unknown>(true);

  // With a codec it gives the type of that, and the call must give what the codec reads.
  const large = await step.run("large", async () => 5, { as: t.int64() });
  same<typeof large, bigint>(true);
  // @ts-expect-error: a text is no number
  await step.run("large", async () => "5", { as: t.int64() });

  // Each call of a parallel step has its own type.
  const [name, count] = await step.all("both", [async () => "x", () => 3], { retry: { maxAttempts: 1, backoff: { kind: "fixed", delay: "1s" } } });
  same<typeof name, string>(true);
  same<typeof count, number>(true);
  const many = await step.all("many", ["a", "b"].map(file => async (key: string) => ({ file, key })));
  same<typeof many, { file: string; key: string }[]>(true);

  // A wait with a timeout may give undefined, one without may not.
  const approved = await step.signal("approved", t.boolean());
  same<typeof approved, boolean>(true);
  const soon = await step.signal("soon", t.boolean(), { timeout: "3d" });
  same<typeof soon, boolean | undefined>(true);

  // The compiler checks the message, and the first state, against the reference.
  await step.send("ping", desk.ref("a"), "Ping");
  await step.send("ping", desk.ref("a"), "Ping", {}, { child: { open: 1 }, labels: { team: "a" }, pinnedTo: "w" });
  await step.send("any", "desk/a", "Anything", { n: 1 });
  // @ts-expect-error: no such message
  await step.send("ping", desk.ref("a"), "Pong");
  // @ts-expect-error: a pin needs a target that the send creates
  await step.send("ping", desk.ref("a"), "Ping", {}, { pinnedTo: "w" });
  // @ts-expect-error: and so do labels
  await step.send("ping", desk.ref("a"), "Ping", {}, { labels: { team: "a" } });
  // @ts-expect-error: a target is created once
  await step.send("ping", desk.ref("a"), "Ping", {}, { child: { open: 1 }, create: { open: 1 } });
  // @ts-expect-error: the state of a desk has a number
  await step.send("ping", desk.ref("a"), "Ping", {}, { create: { open: "1" } });

  const ok = t.object({ ok: t.boolean() });
  const asked = await step.request("ask", desk.ref("a"), "Review", reply => ({ pull: 1, reply }), ok, {
    onCancel: { type: "Ping" },
  });
  same<typeof asked, Request<{ ok: boolean }>>(true);
  // @ts-expect-error: the payload has no `pul`
  await step.request("ask", desk.ref("a"), "Review", reply => ({ pul: 1, reply }), ok);
  // @ts-expect-error: a stop is a message of the target
  await step.request("ask", desk.ref("a"), "Review", reply => ({ pull: 1, reply }), ok, { onCancel: { type: "Stop" } });
  const review = await step.wait("reviewed", asked, { timeout: "2d" });
  same<typeof review, { ok: boolean } | undefined>(true);

  // A flow of this package and one in Rust are asked for in the same way.
  const run = await step.requestFlow("sub", child, "k", { n: 1 });
  same<typeof run, Request<FlowOutcome<{ ok: boolean }>>>(true);
  const other = await step.requestFlow("other", verify, "k", "sha", { child: false, onCancel: { type: "Cancel" } });
  // @ts-expect-error: the input of that flow is a text
  await step.requestFlow("other", verify, "k", 1);
  const [first, second] = await step.waitAll("ends", [run, other]);
  if (first.type === "FlowDone") same<typeof first.output, { ok: boolean }>(true);
  if (second.type === "FlowDone") same<typeof second.output, number>(true);
  if (second.type === "FlowFailed") same<typeof second.reason, string>(true);
  const [late] = await step.waitAll("late", [run], { timeout: "1m" });
  same<typeof late, FlowOutcome<{ ok: boolean }> | undefined>(true);
  const winner = await step.waitFirst("winner", [run, run]);
  same<typeof winner, { index: number; value: FlowOutcome<{ ok: boolean }> }>(true);
  // @ts-expect-error: only a cleanup looks at the main code
  step.mainKey("text");
}

async function cleanups(cleanup: Cleanup): Promise<void> {
  same<typeof cleanup.failure, string | undefined>(true);
  const build = cleanup.mainResult("build", t.string());
  same<typeof build, string | undefined>(true);
  same<ReturnType<typeof unknown>, unknown>(true);
  const unknown = () => cleanup.mainResult("build");
  const request = cleanup.mainRequest("ask", t.boolean());
  if (!request) return;
  const reply = cleanup.mainReply(request);
  if (reply.status === "replied") same<typeof reply.value, boolean>(true);
  // @ts-expect-error: an open request has no value
  if (reply.status === "open") void reply.value;
  const end = await cleanup.cancelFlow("sub", child, "1m");
  same<typeof end, FlowOutcome<{ ok: boolean }> | "timedOut" | undefined>(true);
}

function definitions(): void {
  // Without an output a flow returns nothing.
  const quiet = defineFlow({ type: "quiet", input: t.string(), async run() {} });
  same<ReturnType<typeof quiet.initial>["input"], string>(true);
  // @ts-expect-error: so it may not return a text
  defineFlow({ type: "loud", input: t.string(), run: async () => "x" });
  // @ts-expect-error: the output must be there when the flow has one
  defineFlow({ type: "loud", input: t.string(), output: t.string(), async run() {} });
  // @ts-expect-error: and be of its type
  defineFlow({ type: "loud", input: t.string(), output: t.string(), run: async () => 1 });
  // @ts-expect-error: the first state holds the input of the flow
  child.initial({ m: 1 });
  // @ts-expect-error: the code of a flow is asynchronous
  defineFlow({ type: "sync", input: t.string(), output: t.string(), run: () => "x" });
}

async function client(cicada: Cicada): Promise<void> {
  await cicada.create(child.ref("a"), child.initial({ n: 1n }));
  await cicada.send(child.ref("a"), "Continue");
  await cicada.send(child.ref("a"), "Signal", { name: "go", value: { any: "json" } });
  const state = await cicada.state(child.ref("a"));
  same<NonNullable<typeof state>["output"], { ok: boolean } | undefined>(true);
}

/** The run of a flow, from a client. */
async function runs(cicada: Cicada): Promise<void> {
  const onboarding = defineFlow({
    ...{ type: "flows.onboarding", input: t.object({ email: t.string() }), output: t.object({ account: t.string() }) },
    signals: { approval: t.boolean(), note: t.object({ by: t.string() }) },
    run: async () => ({ account: "a1" }),
  });
  const run = cicada.flow(onboarding, "user-42");
  await run.start({ email: "a@example.com" });
  // @ts-expect-error: the input has an email
  await run.start({ mail: "a@example.com" });
  // @ts-expect-error: a flow with an input needs one
  await run.start();
  await run.signal("approval", true);
  await run.signal("note", { by: "me" }, { id: "n1" });
  // @ts-expect-error: the approval is a boolean
  await run.signal("approval", "yes");
  // @ts-expect-error: no such signal
  await run.signal("approvel", true);
  // @ts-expect-error: the note is not a boolean
  await run.signal("note", true);
  const outcome = await run.result({ timeoutMs: 1 });
  if (outcome.status === "done") same<typeof outcome.output, { account: string }>(true);
  if (outcome.status === "failed") same<typeof outcome.reason, string>(true);
  // @ts-expect-error: only a run that is done has an output
  if (outcome.status === "cancelled") void outcome.output;
  const view = await run.get();
  same<NonNullable<typeof view>["output"], { account: string } | undefined>(true);

  // A flow without a declared signal takes any name and any value, and one without an input needs none.
  await cicada.flow(child, "a").signal("anything", [1, 2]);
  const quiet = defineFlow({ type: "quiet", input: t.nullable(t.string()), async run() {} });
  await cicada.flow(quiet, "a").start();

  // The reference that `cicada-ts gen` writes for a flow, and a plain type name.
  const generated = cicada.flow(flowsSignUpFlow, "u1");
  await generated.start({ user: "u1" });
  // @ts-expect-error: the input has a user
  await generated.start({ email: "u1" });
  await generated.signal("anything", 1);
  const generatedOutcome = await generated.result();
  if (generatedOutcome.status === "done") same<typeof generatedOutcome.output, null>(true);
  await cicada.flow({ type: "flows.other" }, "k").start({ any: "json" });
}

test("the types of a flow are checked by the compiler", () => void [steps, cleanups, definitions, client, runs]);
