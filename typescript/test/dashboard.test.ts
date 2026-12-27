// The example `examples/dashboard`, run as a user runs it, against a fake node. The E2E class
// `TypeScriptFlowDockerTest` runs it against the stock server, which has all that the script shows.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const script = fileURLToPath(new URL("../examples/dashboard/dashboard.ts", import.meta.url));

/** Makes the package's name mean the sources, so that the example runs without a build: a hook of Node, a plugin of Bun. */
const sources = JSON.stringify(new URL("../src/index.ts", import.meta.url).href);
const hooks = `if (globalThis.Bun) {
  Bun.plugin({ name: "sources", setup: build => build.onResolve({ filter: /^@helico-tech\\/cicada$/ }, () => ({ path: process.getBuiltinModule("node:url").fileURLToPath(${sources}) })) });
} else {
  const { registerHooks } = await import("node:module");
  registerHooks({ resolve: (name, context, next) => name === "@helico-tech/cicada"
    ? { url: ${sources}, shortCircuit: true }
    : next(name, context) });
}`;

const runs = ["listFlowRuns", "getFlowStats"];
const containers = ["listContainers", "getContainer", "streamContainerLog"];
const lists = ["cicada.flow-runs", "cicada.container-jobs"];

/** Runs the script against a node with these operations and projections: what it prints and the paths it asks for. */
async function dashboard(t: TestContext, operations: string[], projections: string[]) {
  const asked: string[] = [];
  const answers: Record<string, unknown> = {
    "/node": { id: "n1", appVersion: "1", cicadaVersion: "0", operations, projections },
    "/stats": { actors: 1, pendingMessages: 0, openFailed: 1, types: [] },
    "/outcomes": {
      items: [
        {
          actor: "shop.order/7",
          message: { type: "Pay" },
          status: "failed",
          error: "no",
          finishedAt: "2026-01-01T00:00:00Z",
          retriedBy: null,
          dismissedAt: null,
        },
      ],
      next: null,
    },
    "/workers": { items: [], next: null },
    "/flows/stats": { total: { running: 0, failed: 0, done: 0 }, types: [], complete: true },
    "/flows": { items: [], next: null, complete: true },
    "/containers": { items: [], next: null, complete: true },
  };
  if (!operations.includes("listFlowRuns")) {
    delete answers["/flows"];
    delete answers["/flows/stats"];
  }
  if (!operations.includes("listContainers")) delete answers["/containers"];
  const node = createServer((request, response) => {
    const path = new URL(request.url ?? "/", "http://node").pathname;
    asked.push(path);
    const body = answers[path];
    response.writeHead(body ? 200 : 404, { "content-type": "application/json" });
    response.end(JSON.stringify(body ?? { type: "about:blank", title: "Not Found", status: 404 }));
  });
  node.listen(0, "127.0.0.1");
  await once(node, "listening");
  t.after(() => node.close());
  const { stdout } = await promisify(execFile)(
    process.execPath,
    ["--import", `data:text/javascript,${encodeURIComponent(hooks)}`, script],
    { env: { ...process.env, CICADA_SERVER: `http://127.0.0.1:${(node.address() as AddressInfo).port}` } },
  );
  return { stdout, asked };
}

test("the dashboard leaves out a list whose routes the host did not add", async t => {
  const { stdout, asked } = await dashboard(t, [], lists);
  assert.match(stdout, /^OPEN FAILURES: 1$/m);
  assert.match(stdout, /shop\.order\/7 {2}Pay {2}no$/m);
  assert.match(stdout, /^WORKERS: 0$/m);
  assert.deepEqual(asked, ["/node", "/stats", "/outcomes", "/workers"]);
});

test("the dashboard leaves out a list that the host does not keep", async t => {
  const { asked } = await dashboard(t, [...runs, ...containers], []);
  assert.deepEqual(asked, ["/node", "/stats", "/outcomes", "/workers"]);
});

test("the dashboard shows the lists of a host with their routes", async t => {
  const { stdout } = await dashboard(t, [...runs, ...containers], lists);
  assert.match(stdout, /^FLOW RUNS: 0 running, 0 failed$/m);
  assert.match(stdout, /^NO CONTAINER RUNS$/m);
});
