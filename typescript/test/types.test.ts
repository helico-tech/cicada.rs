import { test } from "node:test";
import { type ActorRef, Cicada, type TranscriptEvent } from "../src/index.ts";
import { type Codec, defineActor } from "../src/worker/index.ts";
import { counter as generated, delete_ } from "./contracts.gen.ts";

// Checked by `npm run check`: nothing here runs.
type State = { total: number };
type Counter = ActorRef<State, { Add: { amount: number }; Reset: Record<string, never> }>;

async function typed(cicada: Cicada, counter: Counter): Promise<void> {
  await cicada.create(counter, { total: 0 });
  // @ts-expect-error: not the state
  await cicada.create(counter, {});
  await cicada.send(counter, "Add", { amount: 5 });
  // @ts-expect-error: no such message
  await cicada.send(counter, "Ad", { amount: 5 });
  // @ts-expect-error: not the payload of Add
  await cicada.send(counter, "Add", { amout: 5 });
  // @ts-expect-error: not the payload of Add
  await cicada.sendAndWait(counter, "Add", { amount: "5" }, { timeoutMs: 1 });
  // @ts-expect-error: Add needs its payload
  await cicada.send(counter, "Add");
  // @ts-expect-error: Add needs its payload
  await cicada.sendAndWait(counter, "Add");
  await cicada.send(counter, "Reset");
  const state: State | null = await cicada.state(counter);
  // @ts-expect-error: the state is typed, not `any`
  state?.totl;
  (await cicada.waitState(counter, s => s.total > 1))?.total.toFixed();
  (await cicada.get(counter))?.state.total.toFixed();
  await cicada.delete(counter);
}

/** The references that `cicada-ts gen` writes. */
async function fromContracts(cicada: Cicada): Promise<void> {
  const a = generated("a");
  await cicada.create(a, { total: 0, mode: "open" });
  // @ts-expect-error: no such mode
  await cicada.create(a, { total: 0, mode: "ajar" });
  await cicada.send(a, "Add", { amount: 5, note: null }, { delay: "1s" });
  // @ts-expect-error: no such message
  await cicada.send(a, "Ad", { amount: 5 });
  // @ts-expect-error: not the payload of Add
  await cicada.send(a, "Add", { amout: 5 });
  // @ts-expect-error: not the payload of Add
  await cicada.send(a, "Add", { amount: 5, note: 1 });
  // @ts-expect-error: Add needs its payload
  await cicada.send(a, "Add");
  await cicada.send(a, "Reset");
  await cicada.sendAndWait(a, "Reset", {}, { timeoutMs: 1 });
  // @ts-expect-error: Reset has no fields
  await cicada.send(a, "Reset", { amount: 5 });
  const state: generated.State | null = await cicada.state(a);
  state?.total.toFixed();
  // @ts-expect-error: not in the state
  state?.totl;
  const add: generated.Messages["Add"] = { amount: 5 };
  await cicada.send(a, "Add", add);

  const odd = delete_("a");
  await cicada.create(odd, { tree: [[], [[]]], undescribed: 1, big: 9223372036854775807n, "a-b": ["a", null] });
  await cicada.send(odd, "Shape", { kind: "box", side: 1 });
  await cicada.send(odd, "Shape", { kind: "none" });
  // @ts-expect-error: a circle has a radius
  await cicada.send(odd, "Shape", { kind: "circle" });
  await cicada.send(odd, "it's", { tree: "a", again: { tree: "b" } });
  // @ts-expect-error: the `Tree` of this message is a text
  await cicada.send(odd, "it's", { tree: [] });
}

async function plain(cicada: Cicada, ref: ActorRef): Promise<void> {
  for (const actor of [ref, { type: "counter", key: "a" }, "counter/a"]) {
    await cicada.create(actor, { total: 0 });
    await cicada.send(actor, "Anything", { amount: 5 }, { delay: "30s" });
    await cicada.sendAndWait(actor, "Anything");
    (await cicada.state<State>(actor))?.total.toFixed();
    (await cicada.waitState<State>(actor, s => s.total > 1, { timeoutMs: 1 }))?.total.toFixed();
    const unknown = await cicada.state(actor);
    // @ts-expect-error: a state nobody gave a type is unknown
    unknown?.total;
  }
  // @ts-expect-error: no unit
  await cicada.send(ref, "Add", {}, { delay: "30" });
}

/** The agent runs: a spec that is `as const` starts a run, and the events of a transcript narrow by their kind. */
async function agentRuns(cicada: Cicada, events: AsyncIterable<TranscriptEvent>): Promise<void> {
  const spec = { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan", "/in"] } } as const;
  const run = cicada.agentRun("scan-42");
  await run.start({ author: { id: "app" }, spec });
  // @ts-expect-error: no such harness field
  await run.start({ author: { id: "app" }, spec: { ...spec, harnes: 1 } });
  // @ts-expect-error: a spec needs its image
  await run.start({ author: { id: "app" }, spec: { prompt: "", harness: spec.harness } });
  const harness = { kind: "claudeCode", model: "claude-opus-5-5", models: ["claude-haiku-5-5"] } as const;
  await run.start({ author: { id: "app" }, spec: { ...spec, harness } });
  // @ts-expect-error: a list of models
  await run.start({ author: { id: "app" }, spec: { ...spec, harness: { ...harness, models: "claude-haiku-5-5" } } });
  const finished = await run.result();
  if (finished.status === "done") {
    const incomplete: boolean | undefined = finished.output.countsIncomplete;
    void incomplete;
  }
  for await (const event of events) {
    const seq: number = event.seq;
    seq.toFixed();
    switch (event.kind) {
      case "message": {
        const text: string = event.text;
        const role: "assistant" | "user" = event.role;
        void [text, role];
        break;
      }
      case "toolResult": {
        const failed: boolean = event.isError;
        void failed;
        break;
      }
      case "usage":
        event.inputTokens.toFixed();
        break;
      // @ts-expect-error: not a kind
      case "mesage":
        break;
      default: {
        const other: TranscriptEvent & { kind: unknown } = event;
        String(other.kind);
        // @ts-expect-error: a kind that is handled has no part of this case's type
        event.isError;
      }
    }
    if (event.kind === "progress") {
      const stream: "out" | "err" = event.stream;
      void stream;
    }
  }
}

const text: Codec<{ text: string }> = { schema: {}, parse: input => input as { text: string } };
const count: Codec<{ count: number }> = { schema: {}, parse: input => input as { count: number } };

const actor = () =>
  defineActor({
    type: "typed",
    state: count,
    messages: { Say: text, Add: count },
    handle(turn, message) {
      if (message.type === "Say") message.payload.text.at(0);
      else message.payload.count.toFixed();
      // @ts-expect-error: only Say has a text
      message.payload.text;
      // @ts-expect-error: no such message
      if (message.type === "Sya") return;
      turn.state.count++;
      turn.state = { count: 1 };
      // @ts-expect-error: not a state
      turn.state = { count: "1" };
      turn.sendSelf("Add", { count: 1 });
      // @ts-expect-error: the payload of another message
      turn.sendSelf("Say", { count: 1 });
    },
  });

test("a reference with types is checked and a plain one is not", () => {
  void typed;
  void fromContracts;
  void plain;
  void actor;
  void agentRuns;
});
