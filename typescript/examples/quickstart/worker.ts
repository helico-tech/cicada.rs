// The worker: it hosts the actor and the flow of flow.ts, and asks the node for their turns. Stop it with Ctrl-C.
import { Worker } from "@helico-tech/cicada/worker";
import { greeter, welcome } from "./flow.ts";

const server = process.env["CICADA_SERVER"] ?? "http://127.0.0.1:8080";
const stop = new AbortController();
process.once("SIGINT", () => stop.abort());
process.once("SIGTERM", () => stop.abort());

const worker = new Worker({ server, token: process.env["CICADA_TOKEN"], actors: [greeter], flows: [welcome] });
await worker.register();
console.log(`worker: hosting ${greeter.type} and ${welcome.type} for ${server}`);
await worker.run(stop.signal);
