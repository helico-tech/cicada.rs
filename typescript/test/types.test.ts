import { test } from "node:test";
import { type ActorRef, Cicada } from "../src/index.ts";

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
  const state: State | null = await cicada.state(counter);
  // @ts-expect-error: the state is typed, not `any`
  state?.totl;
  (await cicada.waitState(counter, s => s.total > 1))?.total.toFixed();
  (await cicada.get(counter))?.state.total.toFixed();
  await cicada.delete(counter);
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

test("a reference with types is checked and a plain one is not", () => {
  void typed;
  void plain;
});
