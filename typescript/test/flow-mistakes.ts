// A worker in a process of its own, which `flow.test.ts` starts: flows with mistakes that leave a promise behind, and
// then a good one. Each turn is a line on the output. A promise that the engine rejects and nobody hears ends the
// process before that.
import { defineFlow, type Step } from "../src/flow/index.ts";
import { t, Worker } from "../src/worker/index.ts";
import { fakeNode, leaseOf } from "./run.ts";

const pause = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
const flows: Record<string, [run: (step: Step) => Promise<unknown>, journal?: object[]]> = {
  nested: [
    step =>
      step.run("outer", async () => {
        step.run("inner", () => 1);
        return 5;
      }),
  ],
  forgotten: [
    async step => {
      step.run("a", () => 1);
      await pause(1);
    },
    [{ kind: "stepFailed", id: "a", error: "no stock", permanent: true }],
  ],
  late: [
    step => {
      const called = Promise.withResolvers<void>();
      const outer = step.run("outer", async (_, signal) => {
        called.resolve();
        await new Promise(resolve => signal.addEventListener("abort", resolve));
        await step.sleep("inner", "1s");
      });
      return Promise.race([outer, called.promise.then(() => Promise.reject(new Error("too slow")))]);
    },
  ],
  good: [async () => "done"],
};

for (const [name, [run, journal]] of Object.entries(flows)) {
  const flow = defineFlow({ type: `flows.${name}`, input: t.json(), output: t.json(), run: run as never });
  const { source, reports } = fakeNode(epoch => leaseOf(flow, epoch, journal, "PT60S"));
  await new Worker({ owner: "w", flows: [flow], source, log: () => {} }).runOnce();
  const [report] = reports;
  const state = report?.kind === "returned" && report.state.kind === "set" ? (report.state.value as { output: unknown }) : null;
  console.log(`${name}: ${report?.kind} ${report?.kind === "failed" ? report.reason : state?.output}`);
}
await pause(20);
