// The TypeScript program of the E2E class StockAgentRunsDockerTest (e2e/tests/suite/stock_agent_runs.rs): an app with a
// token of `calls=cicada.agent-run` starts a `command` run that prints a line each second, follows its transcript
// while it goes on, stops another run, and reads both ends and a file. It prints one line for each step, which the
// class reads; it needs no packages, as Node 26 runs the sources:
// `CICADA_SERVER=<url> CICADA_TOKEN=<token> node e2e/typescript/agent-run.ts <key prefix>`.
import { Cicada } from "../../typescript/src/index.ts";

const [server, token, prefix] = [process.env.CICADA_SERVER, process.env.CICADA_TOKEN, process.argv[2]];
if (!server || !token || !prefix) throw new Error("CICADA_SERVER, CICADA_TOKEN and a key prefix are needed");
const cicada = new Cicada(server, { token });

const command = (script: string) => ({
  author: { id: "app" },
  spec: { image: "command", prompt: "", harness: { kind: "command", argv: ["sh", "-c", script] } },
}) as const;

const follow = cicada.agentRun(`${prefix}-follow`);
const halt = cicada.agentRun(`${prefix}-halt`);
const script = "for i in $(seq 1 15); do echo tick $i; sleep 1; done; echo ended > /out/report.txt";
await follow.start(command(script));
await halt.start(command("echo started; sleep 300"));

const events = follow.transcript();
for (;;) {
  const { done, value } = await events.next();
  if (done) {
    console.log(`end ${JSON.stringify(value)}`);
    break;
  }
  console.log(`event ${value.seq} ${value.kind}`);
}

// A run that has no container yet is tried again by `stop` itself.
await halt.stop();
const [done, stopped] = await Promise.all([follow, halt].map(run => run.result({ timeoutMs: 120_000 })));
const outcomeOf = (end: typeof done | undefined) => (end?.status === "done" ? end.output.outcome : end?.status);
console.log(`outcomes ${outcomeOf(done)} ${outcomeOf(stopped)}`);
const files = await follow.files();
console.log(`files ${files?.complete} ${files?.items.map(({ path }) => path).join(",")}`);
console.log(`report ${JSON.stringify(await (await follow.download("report.txt"))?.text())}`);
console.log(`missing ${await follow.download("nope.txt")}`);
