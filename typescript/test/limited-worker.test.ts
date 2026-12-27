import assert from "node:assert/strict";
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { type TestContext, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { Cicada, CicadaError } from "../src/index.ts";
import { defineFlow } from "../src/flow/index.ts";
import { t, Worker } from "../src/worker/index.ts";

// A worker whose token is limited to types (ADR 0146), on the stock server with tokens. They need its binary, as
// `testing-node.test.ts` does.
const bin = process.env.CICADA_SERVER_BIN || "cicada-server";
const found = !spawnSync(bin, ["--version"]).error;
const real = { skip: found ? false : "set CICADA_SERVER_BIN to the binary of cicada-server", timeout: 60_000 };

const [runner, shop, admin] = ["r", "s", "a"].map(letter => letter.repeat(32)) as [string, string, string];

/** Runs of another program, which the worker with the token `runner` hosts. */
const report = defineFlow({
  type: "crm.report",
  input: t.object({ name: t.string(), hold: t.boolean() }),
  output: t.string(),
  async run(step, { name, hold }) {
    const text = await step.run("write", () => `report of ${name}`);
    if (hold) await step.signal("go-on", t.object({}));
    return text;
  },
});

/** A flow of the program with the token `shop`: it waits for one report, and starts and cancels another. */
const checkout = defineFlow({
  type: "shop.checkout",
  input: t.object({ order: t.string() }),
  output: t.object({ done: t.string(), stopped: t.string() }),
  async run(step, { order }) {
    const first = await step.requestFlow("report", report, `${order}-a`, { name: order, hold: false });
    const done = await step.wait("report-done", first);
    const second = await step.requestFlow("held", report, `${order}-b`, { name: order, hold: true }, { child: false });
    await step.send("stop", report.ref(`${order}-b`), "Cancel");
    const stopped = await step.wait("held-stopped", second);
    return { done: done.type === "FlowDone" ? done.output : done.type, stopped: stopped.type };
  },
});

/** A flow of that program that asks for more than its token may do. */
const greedy = defineFlow({
  type: "shop.greedy",
  input: t.object({}),
  output: t.string(),
  async run(step) {
    return (await step.container("list", { image: "alpine:3", cmd: ["ls"] })).logs;
  },
});

/** The path of a store in a folder of its own. */
const newStore = (): string => join(mkdtempSync(join(tmpdir(), "cicada-limited-")), "a.db");

/** The stock server with a token for each program, until it is killed, at the latest by the end of the test. */
async function serve(context: TestContext, runnerWords = "", store = newStore()) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("CICADA_")));
  const server: ChildProcess = spawn(bin, ["serve", "--listen", "127.0.0.1:0", "--store", store], {
    cwd: dirname(store),
    env: {
      ...env,
      CICADA_WORKER_TOKEN: `runner:${runner}${runnerWords}, shop:${shop} hosts=shop.* calls=crm.report`,
      CICADA_OPERATOR_TOKEN: admin,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const closed = once(server, "close");
  const kill = async () => {
    server.kill("SIGKILL");
    await closed;
  };
  context.after(async () => {
    await kill();
    rmSync(dirname(store), { recursive: true, force: true });
  });
  let output = "";
  for (const stream of [server.stdout, server.stderr]) {
    stream?.setEncoding("utf8").on("data", (text: string) => void (output += text));
  }
  for (;;) {
    const [, url] = /^Listening on (\S+)$/m.exec(output) ?? [];
    if (url && (await fetch(`${url}/ready`).catch(() => undefined))?.ok) return { url, kill };
    assert.equal(server.exitCode, null, output);
    await sleep(50);
  }
}

/** Runs a worker with these flows until the test ends, or until the function that it gives is called. */
type Flows = (typeof report | typeof checkout | typeof greedy)[];
async function host(context: TestContext, server: string, token: string, flows: Flows) {
  const worker = new Worker({ server, token, flows, pollIntervalMs: 20, log: () => {} });
  await worker.register();
  const stop = new AbortController();
  const running = worker.run(stop.signal);
  const end = async () => {
    stop.abort();
    await running;
  };
  context.after(end);
  return end;
}

test("a limited worker starts, awaits and cancels runs that another worker hosts", real, async context => {
  const { url: server } = await serve(context);
  await host(context, server, runner, [report]);
  await host(context, server, shop, [checkout, greedy]);
  const cicada = new Cicada(server, { token: shop });

  const run = cicada.flow(checkout, "o1");
  await run.start({ order: "o1" });
  const ended = await run.result({ timeoutMs: 30_000 });
  assert.deepEqual(ended, { status: "done", output: { done: "report of o1", stopped: "FlowCancelled" } });

  // The same with the client, outside a flow.
  const own = cicada.flow(report, "direct");
  await own.start({ name: "x", hold: true });
  await own.cancel();
  assert.deepEqual(await own.result({ timeoutMs: 30_000 }), { status: "cancelled" });
});

test("what is beyond the line of a token ends with the reason", real, async context => {
  const { url: server } = await serve(context);
  await host(context, server, shop, [checkout, greedy]);
  const cicada = new Cicada(server, { token: shop });
  const line = "its line has hosts=shop.* calls=crm.report";

  // An effect: the message fails, and the run says why it is stuck.
  const run = cicada.flow(greedy, "g1");
  await run.start({});
  const why = `the token shop may not call cicada.container; ${line}`;
  let view = await run.get();
  while (!view?.stuck) {
    await sleep(20);
    view = await run.get();
  }
  assert.deepEqual([view.stuck.reason, view.stuck.error], ["failed", why]);

  // A request: a worker does not start with a type that its token may not host.
  const wrong = new Worker({ server, token: shop, flows: [report], log: () => {} });
  await assert.rejects(wrong.register(), error => {
    return error instanceof CicadaError && error.message.includes(`the token shop may not host crm.report; ${line}`);
  });
});

test("a limited worker answers a type of another program that its line calls", real, async context => {
  const store = newStore();
  const flows = async (server: string) => {
    const workers = [await host(context, server, runner, [report]), await host(context, server, shop, [checkout])];
    return () => Promise.all(workers.map(stop => stop()));
  };
  const why = "the token runner may not call shop.checkout; its line has hosts=crm.report";

  // Without the word the report is done, and the flow that asked for it waits. The message with the end has failed.
  const first = await serve(context, " hosts=crm.report", store);
  const stopFirst = await flows(first.url);
  await new Cicada(first.url, { token: shop }).flow(checkout, "o1").start({ order: "o1" });
  const operator = new Cicada(first.url, { token: admin });
  let failures = await operator.outcomes({ status: "failed" }).page();
  while (failures.items.length === 0) {
    await sleep(20);
    failures = await operator.outcomes({ status: "failed" }).page();
  }
  const [failed] = failures.items;
  assert.deepEqual([failed?.actor, failed?.error], ["crm.report/o1-a", why]);
  const [asked, asks] = [await operator.flow(report, "o1-a").get(), await operator.flow(checkout, "o1").get()];
  assert.deepEqual([asked?.status, asks?.status, asks?.waiting, asks?.stuck], ["done", "running", "report-done", null]);
  await stopFirst();
  await first.kill();

  // With it, a retry of that message brings the end.
  const second = await serve(context, " hosts=crm.report calls=shop.checkout", store);
  await flows(second.url);
  await new Cicada(second.url, { token: admin }).retry(failed?.id ?? "");
  const ended = await new Cicada(second.url, { token: shop }).flow(checkout, "o1").result({ timeoutMs: 30_000 });
  assert.deepEqual(ended, { status: "done", output: { done: "report of o1", stopped: "FlowCancelled" } });
});
