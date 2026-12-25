// A worker in a process of its own, which `live.test.ts` kills in the middle of a run: the flow of a sign-up. Each call
// of a step is a line in the file `CICADA_FLOW_CALLS`. Without that variable this file only defines the flow.
import { appendFileSync } from "node:fs";
import { defineFlow } from "../src/flow/index.ts";
import { t, Worker } from "../src/worker/index.ts";

const { CICADA_SERVER: server, CICADA_TOKEN: token, CICADA_FLOW_CALLS: calls, CICADA_FLOW_OWNER: owner = "" } = process.env;
const called = (line: string): void => {
  if (calls) appendFileSync(calls, `${line}\n`);
};

export const signUp = defineFlow({
  type: "ts.sign-up",
  input: t.object({ email: t.string(), nap: t.string() }),
  output: t.object({ account: t.string() }),
  async run(step, { email, nap }) {
    const account = await step.run("create-account", key => {
      called(key);
      return `account of ${email}`;
    });
    await step.sleep("cool-off", nap as `${number}s`);
    const approval = await step.signal("approval", t.object({ by: t.string() }), { timeout: "1h" });
    if (!approval) throw new Error("nobody approved in time");
    await step.run("welcome", key => called(`${key} ${account} ${approval.by}`));
    return { account };
  },
});

if (server && calls) {
  const log = (text: string) => called(`log: ${text}`);
  const worker = new Worker({ server, token, owner, flows: [signUp], pollIntervalMs: 50, log });
  await worker.register();
  called("started");
  await worker.run(new AbortController().signal);
}
