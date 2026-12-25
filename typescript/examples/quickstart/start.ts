// The client: it starts a run of the flow, sends it the signal that it waits for, and waits for its end.
import { Cicada } from "@helico-tech/cicada";
import { greeter, welcome } from "./flow.ts";

const server = process.env["CICADA_SERVER"] ?? "http://127.0.0.1:8080";
const cicada = new Cicada(server, { token: process.env["CICADA_TOKEN"] });
const name = process.argv[2] ?? "Ann";

const run = cicada.flow(welcome, `welcome-${name}-${Date.now()}`);
await run.start({ name });
console.log(`started ${run.address}`);
await run.signal("approval", { by: "you" });
const end = await run.result({ timeoutMs: 120_000 });
if (end.status !== "done") throw new Error(`the run ended ${end.status}`);
console.log(end.output); // { greeting: 'Welcome, Ann!', approvedBy: 'you' }
console.log(await cicada.state(greeter.ref("all"))); // { greeted: 1 }, and one more for each run
