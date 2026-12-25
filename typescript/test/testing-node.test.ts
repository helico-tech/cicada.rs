import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { Cicada } from "../src/index.ts";
import { startDevNode } from "../src/testing.ts";
import { defineActor, t, Worker } from "../src/worker/index.ts";

// These need the binary of the stock server: `cargo build -p cicada-server`, and then
// `CICADA_SERVER_BIN=../target/debug/cicada-server`. `scripts/ci/typescript.sh` builds it and sets the variable.
const bin = process.env.CICADA_SERVER_BIN || "cicada-server";
const found = !spawnSync(bin, ["--version"]).error;
const real = { skip: found ? false : "set CICADA_SERVER_BIN to the binary of cicada-server", timeout: 60_000 };

/** Whether a process with this id exists. */
const alive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/** Runs `body` with a temporary folder of its own as the place for temporary files. */
async function inOwnTmp<T>(body: (folder: string) => Promise<T>): Promise<T> {
  const folder = mkdtempSync(join(tmpdir(), "cicada-node-test-"));
  const before = process.env.TMPDIR;
  process.env.TMPDIR = folder;
  try {
    return await body(folder);
  } finally {
    if (before === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = before;
    rmSync(folder, { recursive: true, force: true });
  }
}

test("it starts, answers, hosts a worker and stops without a process or a file left", real, async () => {
  await inOwnTmp(async folder => {
    const node = await startDevNode();
    assert.match(node.url, /^http:\/\/127\.0\.0\.1:\d+$/);
    assert.ok(alive(node.pid));
    assert.ok(existsSync(node.dir));
    assert.deepEqual(readdirSync(folder), [node.dir.slice(folder.length + 1)]);

    const cicada = new Cicada(node.url);
    assert.equal(await cicada.health(), true);
    assert.equal((await fetch(`${node.url}/ready`)).status, 200);

    // A worker of the test, and a send to it, as an application does.
    const counter = defineActor({
      type: "ts.dev-counter",
      state: t.object({ count: t.int() }),
      messages: { Add: t.object({ amount: t.int() }) },
      handle(turn, message) {
        turn.state.count += message.payload.amount;
      },
    });
    const worker = new Worker({ server: node.url, actors: [counter], pollIntervalMs: 20, log: () => {} });
    await worker.register();
    const stop = new AbortController();
    const running = worker.run(stop.signal);
    const actor = counter.ref("c1");
    await cicada.create(actor, { count: 1 });
    await cicada.send(actor, "Add", { amount: 2 });
    assert.deepEqual(await cicada.waitState(actor, state => state.count === 3, { timeoutMs: 10_000 }), { count: 3 });
    stop.abort();
    await running;

    await node.stop();
    await node.stop();
    assert.equal(alive(node.pid), false);
    assert.equal(existsSync(node.dir), false);
    assert.deepEqual(readdirSync(folder), []);
    await assert.rejects(fetch(`${node.url}/ready`));
  });
});

test("`await using` stops it at the end of the block, and two nodes do not meet", real, async () => {
  let first: { pid: number; dir: string; url: string };
  {
    await using one = await startDevNode();
    await using two = await startDevNode();
    assert.notEqual(one.url, two.url);
    first = one;
  }
  assert.equal(alive(first.pid), false);
  assert.equal(existsSync(first.dir), false);
});

const abandoned = fileURLToPath(new URL("dev-node-abandoned.ts", import.meta.url));

/** Runs `dev-node-abandoned.ts` in `mode`: how it ended after `signal` (none: by itself), and whether its nodes are gone. */
async function abandon(mode: string, signal?: NodeJS.Signals) {
  const child = spawn(process.execPath, [abandoned], {
    env: { ...process.env, CICADA_ABANDON: mode },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const ended = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>(resolve =>
    child.once("close", (code, by) => resolve({ code, signal: by })),
  );
  let text = "";
  const [line] = await new Promise<string[]>(resolve => {
    child.stdout.setEncoding("utf8").on("data", (chunk: string) => {
      text += chunk;
      if (text.includes("\n")) resolve(text.split("\n"));
    });
    void ended.then(() => resolve(text.split("\n")));
  });
  const nodes = JSON.parse(line ?? "") as { pid: number; dir: string }[];
  if (signal) child.kill(signal);
  const end = await ended;
  const left = () => nodes.some(node => alive(node.pid));
  for (let tries = 0; left() && tries < 100; tries++) await new Promise(resolve => setTimeout(resolve, 50));
  return { ...end, gone: nodes.length > 0 && !left() && !nodes.some(node => existsSync(node.dir)) };
}

test("a test that ends without stop leaves no process and no folder either", real, async () => {
  assert.deepEqual(await abandon("end"), { code: 1, signal: null, gone: true });
});

for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"] as const) {
  test(`${signal} to a test that did not stop the node: the node and its folder go, and the test ends as ${signal} ends it`, real, async () => {
    assert.deepEqual(await abandon("wait", signal), { code: null, signal, gone: true });
  });
}

test("two nodes are both gone, and the test still ends as the signal ends it", real, async () => {
  assert.deepEqual(await abandon("wait-two", "SIGTERM"), { code: null, signal: "SIGTERM", gone: true });
});

// `between` starts two nodes, one on each side of the listener. The listener ends the program with 0 after a while, so a
// signal that is sent again in the meantime shows as the end by SIGTERM.
for (const how of ["on", "once"] as const) {
  for (const place of ["before", "between", "after"] as const) {
    test(`a listener of the program (\`${how}\`, ${place}) decides, and the node is gone all the same`, real, async () => {
      assert.deepEqual(await abandon(`${how}-${place}`, "SIGTERM"), { code: 0, signal: null, gone: true });
    });
  }
}

test("a binary that is not there, or ends early, is an error with what it said, and leaves no folder", async () => {
  await inOwnTmp(async folder => {
    await assert.rejects(startDevNode({ bin: join(folder, "nothing") }), /cannot run .*nothing.*CICADA_SERVER_BIN/);
    const script = join(folder, "fake.sh");
    writeFileSync(script, "#!/bin/sh\necho 'no store here' >&2\nexit 3\n");
    chmodSync(script, 0o755);
    await assert.rejects(startDevNode({ bin: script }), /ended before it listened: 3[^]*no store here/);
    await assert.rejects(
      startDevNode({ bin: script, timeoutMs: 100, env: {} }),
      /ended before it listened|did not listen/,
    );
    // A path with a slash is read from the working folder of the test, not from that of the node.
    const before = process.cwd();
    process.chdir(folder);
    try {
      await assert.rejects(startDevNode({ bin: "./fake.sh" }), /ended before it listened: 3[^]*no store here/);
    } finally {
      process.chdir(before);
    }
    // A spawn that fails at once.
    await assert.rejects(startDevNode({ bin: join(script, "nothing") }), /ENOTDIR/);
    assert.deepEqual(readdirSync(folder).sort(), ["fake.sh"]);
  });
});
