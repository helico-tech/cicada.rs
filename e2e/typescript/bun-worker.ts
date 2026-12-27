// The Bun worker of the E2E class TypeScriptFlowDockerTest (e2e/tests/suite/typescript_flows.rs), the one that the class
// compiles with `bun build --compile` for Linux and runs in a container on the server's network: a flow with a sleep,
// which the class kills the worker in. `CICADA_SERVER=<url> CICADA_TOKEN=<worker token>` as for the other worker.
import { defineFlow } from "../../typescript/src/flow/index.ts";
import { t, Worker } from "../../typescript/src/worker/index.ts";

/** One id for each start of this program: a run that goes on in the next start shows two. */
const boot = crypto.randomUUID();

/** A step, a sleep of 12 seconds, a step: the class kills this program in the sleep and starts it again. */
const pause = defineFlow({
  type: "bun.pause",
  input: t.object({}),
  output: t.object({ runtime: t.string(), first: t.string(), last: t.string() }),
  async run(step) {
    const first = await step.run("first", () => boot);
    await step.sleep("pause", "12s");
    const last = await step.run("last", () => boot);
    return { runtime: `bun ${process.versions["bun"] ?? "none"}`, first, last };
  },
});

const { CICADA_SERVER: server, CICADA_TOKEN: token } = process.env;
if (!server) throw new Error("CICADA_SERVER names the node");
const stop = new AbortController();
process.on("SIGTERM", () => stop.abort());
const worker = new Worker({
  server,
  token,
  owner: "e2e-bun-worker",
  flows: [pause],
  pollIntervalMs: 100,
  log: (text, error) => console.error(text, error ?? ""),
});
await worker.register();
console.log("ready");
await worker.run(stop.signal);
