// The conformance app of fixtures/worker.json as a TypeScript worker, for the referee `cicada-conformance`
// (docs/how-to/test-a-worker.md): `cicada-conformance --command 'node typescript/conformance/main.ts'`.
import { readFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { Cicada } from "../src/index.ts";
import { type Codec, defineActor, HttpTurnSource, Worker } from "../src/worker/index.ts";

const { app } = JSON.parse(readFileSync(new URL("../../fixtures/worker.json", import.meta.url), "utf8"));
// The schemas as the fixture has them: any other text has another hash.
const contract = JSON.parse(app.contract);

const codec = <T>(schema: unknown): Codec<T> => ({ schema, parse: input => input as T });

const probe = defineActor({
  name: contract.type,
  state: codec<{ pings: number }>(contract.state),
  messages: {
    Ping: codec<Record<string, never>>(contract.messages.Ping),
    Sleep: codec<{ ms: number; probe: string }>(contract.messages.Sleep),
    Fail: codec<{ reason: string }>(contract.messages.Fail),
    Send: codec<{ to: string; count: number }>(contract.messages.Send),
  },
  async handle(turn, { type, payload }) {
    switch (type) {
      case "Ping":
        turn.setState({ pings: turn.state.pings + 1 });
        break;
      case "Sleep":
        await fetch(`${payload.probe}/start`, { method: "POST", signal: turn.signal });
        await sleep(payload.ms, undefined, { signal: turn.signal });
        await fetch(`${payload.probe}/end`, { method: "POST", signal: turn.signal });
        break;
      case "Fail":
        throw new Error(payload.reason);
      case "Send":
        for (let i = 0; i < payload.count; i++) turn.send(payload.to, "Ping", {});
    }
  },
});

const { CICADA_SERVER: server = "", CICADA_TOKEN: token, CICADA_NODE_ID: owner = "" } = process.env;
const stop = new AbortController();
process.once("SIGTERM", () => stop.abort());

const worker = new Worker({ source: new HttpTurnSource(server, { token }), owner, actors: [probe] });
await worker.register(stop.signal);

const cicada = new Cicada(server, { token });
for (const step of app.start) {
  if (step.op === "create") await cicada.create(step.address, JSON.parse(step.state));
  else await cicada.send(step.to, step.type, JSON.parse(step.payload));
}

await worker.run(stop.signal);
