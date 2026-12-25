// A test process that starts a node and does not stop it, which `testing-node.test.ts` runs with `CICADA_ABANDON` set:
// it prints the process id and the folder of each node. `end` ends at once with the exit code 1. `wait` waits to be told
// to stop, and `wait-two` does so with two nodes. `on-before`, `once-after` and so on wait too, with a listener for
// SIGTERM of its own, added with `on` or `once` before the start, after it, or between the starts of two nodes: it ends
// the process with the code 0 after 300 ms of cleanup. Nothing of the nodes may be left when this process has ended.
// Node runs every file of this folder as a test, and without the variable this one does nothing.
import { type DevNode, startDevNode } from "../src/testing.ts";

const mode = process.env.CICADA_ABANDON;
if (mode) {
  const [how, place] = mode.split("-");
  const listen = () => {
    const cleanUp = () => void setTimeout(() => process.exit(0), 300);
    if (how === "on") process.on("SIGTERM", cleanUp);
    else process.once("SIGTERM", cleanUp);
  };
  const nodes: DevNode[] = [];
  if (place === "before") listen();
  nodes.push(await startDevNode());
  if (place === "between") listen();
  if (place === "between" || place === "two") nodes.push(await startDevNode());
  if (place === "after") listen();
  console.log(JSON.stringify(nodes.map(({ pid, dir }) => ({ pid, dir }))));
  if (mode === "end") process.exitCode = 1;
  else setInterval(() => {}, 1_000);
}
