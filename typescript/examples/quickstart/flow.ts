// The actor and the flow of the quickstart. Both run in the worker of worker.ts.
import { defineFlow, succeeded } from "@helico-tech/cicada/flow";
import { defineActor, PermanentFailure, t } from "@helico-tech/cicada/worker";

/** An actor that counts the greetings. */
export const greeter = defineActor({
  type: "quickstart.greeter",
  state: t.object({ greeted: t.int() }),
  createOnSend: { greeted: 0 },
  messages: { Greet: t.object({ name: t.string() }) },
  handle(turn) {
    turn.state.greeted += 1;
  },
});

/** A flow of five kinds of step: code, a message to an actor, a sleep, a signal and a container. */
export const welcome = defineFlow({
  type: "quickstart.welcome",
  input: t.object({ name: t.string() }),
  output: t.object({ greeting: t.string(), approvedBy: t.string() }),
  signals: { approval: t.object({ by: t.string() }) },
  async run(step, { name }) {
    // A step of code: it runs once, and its result is saved.
    const greeting = await step.run("greeting", () => `Welcome, ${name}!`);
    // A message to an actor.
    await step.send("greet", greeter.ref("all"), "Greet", { name });
    // A sleep: it holds also while no worker runs.
    await step.sleep("pause", "2s");
    // A signal from outside, here for at most a minute.
    const approval = await step.signal("approval", t.object({ by: t.string() }), { timeout: "1m" });
    if (!approval) throw new PermanentFailure("nobody approved in time");
    // A container, which the node runs; the flow gets its end.
    const end = await step.container("shout", { image: "busybox:1.37.0", cmd: ["echo", greeting], timeout: "2m" });
    if (!succeeded(end)) throw new PermanentFailure(`the container failed: ${end.reason}`);
    return { greeting: end.logs.trim(), approvedBy: approval.by };
  },
});
