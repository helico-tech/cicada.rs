// The TypeScript worker of the E2E class TypeScriptFlowDockerTest (e2e/tests/suite/typescript_flows.rs): flows that run
// a container and keep its files, start a flow that Rust hosts, and are started by one, and an actor that fails. The
// class starts it with `node` against the stock server, `CICADA_SERVER=<url> CICADA_TOKEN=<worker token> node
// e2e/typescript/worker.ts`; it needs no packages, as Node 26 runs the sources.
import { defineFlow, succeeded, type FlowInterface } from "../../typescript/src/flow/index.ts";
import { defineActor, PermanentFailure, t, Worker } from "../../typescript/src/worker/index.ts";

const BUSYBOX = "busybox:1.37.0";

/** Runs `echo` in a container and gives its end. */
const scan = defineFlow({
  type: "ts.scan",
  input: t.object({ word: t.string() }),
  output: t.object({ ok: t.boolean(), code: t.nullable(t.int()), logs: t.string() }),
  async run(step, { word }) {
    const end = await step.container("scan", { image: BUSYBOX, cmd: ["echo", word], timeout: "2m" });
    return { ok: succeeded(end), code: end.code, logs: end.logs };
  },
});

/** Runs a container that prints 300 lines and leaves a file, and gives how many files were kept. */
const report = defineFlow({
  type: "ts.report",
  input: t.object({}),
  output: t.object({ code: t.nullable(t.int()), stored: t.nullable(t.int()) }),
  async run(step) {
    const script = "mkdir /out && echo 'all well' > /out/report.txt && seq 1 300";
    const run = { image: BUSYBOX, cmd: ["sh", "-c", script], timeout: "2m", outputs: "/out" } as const;
    const end = await step.container("report", run);
    return { code: end.code, stored: end.outputs?.stored ?? null };
  },
});

/** Runs a container that sleeps for five minutes: a test cancels the run while it works. */
const sleeper = defineFlow({
  type: "ts.sleeper",
  input: t.object({}),
  output: t.object({ code: t.nullable(t.int()) }),
  async run(step) {
    const end = await step.container("sleep", { image: BUSYBOX, cmd: ["sleep", "300"], timeout: "10m" });
    return { code: end.code };
  },
});

/** Runs a container that prints a line each second for 20 seconds, each with a sequence that clears a terminal. */
const talker = defineFlow({
  type: "ts.talker",
  input: t.object({}),
  output: t.object({ code: t.nullable(t.int()) }),
  async run(step) {
    const script = "for i in $(seq 1 20); do printf 'talk %s \\033[2J\\n' $i; sleep 1; done";
    const end = await step.container("talk", { image: BUSYBOX, cmd: ["sh", "-c", script], timeout: "2m" });
    return { code: end.code };
  },
});

/** Fails every message, with an error that clears a terminal, and leaves an open failure. */
const refuser = defineActor({
  type: "ts.refuser",
  state: t.object({}),
  createOnSend: {},
  messages: { Refuse: t.object({}) },
  handle() {
    throw new PermanentFailure("refused \u001b[2J\u202e");
  },
});

/** A flow of Rust, `e2e.rust-child`, as TypeScript asks for it: its type name and the codecs of its input and output. */
const rustChild: FlowInterface<number, number> = { type: "e2e.rust-child", input: t.int(), output: t.int() };

/** Starts the Rust flow as its child, waits for it, and adds one. */
const parent = defineFlow({
  type: "ts.parent",
  input: t.object({ key: t.string(), n: t.int() }),
  output: t.int(),
  async run(step, { key, n }) {
    const kid = await step.requestFlow("kid", rustChild, key, n);
    const outcome = await step.wait("kid-done", kid);
    if (outcome.type !== "FlowDone") throw new Error(`the Rust child ended ${outcome.type}`);
    return outcome.output + 1;
  },
});

/** A flow that Rust starts as a child: it doubles its input. */
const child = defineFlow({
  type: "ts.child",
  input: t.int(),
  output: t.int(),
  async run(step, n) {
    return step.run("double", () => n * 2);
  },
});

const { CICADA_SERVER: server, CICADA_TOKEN: token } = process.env;
if (!server) throw new Error("CICADA_SERVER names the node");
const stop = new AbortController();
process.on("SIGTERM", () => stop.abort());
const worker = new Worker({
  server,
  token,
  owner: "e2e-ts-worker",
  actors: [refuser],
  flows: [scan, report, sleeper, talker, parent, child],
  pollIntervalMs: 100,
  log: (text, error) => console.error(text, error ?? ""),
});
await worker.register();
console.log("ready");
await worker.run(stop.signal);
