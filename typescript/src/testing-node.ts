import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

/** What {@link startDevNode} starts a node with. */
export interface DevNodeOptions {
  /**
   * The binary of `cicada-server`. `CICADA_SERVER_BIN` by default, else `cicada-server` on the `PATH`. A path with a
   * slash, such as `target/debug/cicada-server`, is read from the working folder of the test.
   */
  bin?: string;
  /** More variables for the node, such as `CICADA_CONTAINER_IMAGES`; the `CICADA_` variables of the test's own process do not pass. */
  env?: Record<string, string>;
  /** How long the start may take; 30 seconds by default. */
  timeoutMs?: number;
}

/** A node that a test started: see {@link startDevNode}. */
export interface DevNode extends AsyncDisposable {
  /** The address of the node, such as `http://127.0.0.1:54321`. */
  readonly url: string;
  /** The process id of the node. */
  readonly pid: number;
  /** The folder of the node: its store is in `.cicada` below it, and it is removed with the node. */
  readonly dir: string;
  /** Stops the node, waits for its end and removes its folder. It is safe to call twice. */
  stop(): Promise<void>;
}

const TAIL = 20_000;

/**
 * Starts `cicada-server dev` for a test: on a free port, with a store in a new temporary folder. It gives the node when
 * `GET /ready` answers. `stop()` ends the process and removes the folder. If the test fails before that, the process and
 * the folder go when the test process ends, also for SIGINT, SIGTERM and SIGHUP, after which it ends as it would have.
 * SIGKILL leaves them, and so can a worker thread: no signal arrives there, and nothing runs in it when the main thread
 * ends the process or the thread. Bun fires no exit event in a test file of `bun test` that imports `bun:test`, so
 * there they stay unless the test stops the node. `stop` in `t.after(…)`, `afterEach` or
 * `await using` removes them at once.
 *
 * ```ts
 * await using node = await startDevNode();
 * const cicada = new Cicada(node.url);
 * ```
 *
 * It needs the binary: `cargo build -p cicada-server`, and then `CICADA_SERVER_BIN=target/debug/cicada-server`.
 */
export async function startDevNode(options: DevNodeOptions = {}): Promise<DevNode> {
  const { timeoutMs = 30_000 } = options;
  const given = options.bin || process.env.CICADA_SERVER_BIN || "cicada-server";
  // A path is the caller's: the node itself runs in a folder of its own.
  const bin = /[\\/]/.test(given) ? resolve(given) : given;
  const dir = mkdtempSync(join(tmpdir(), "cicada-dev-"));
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("CICADA_")));
  let child: ChildProcess | undefined;
  const cleanup = () => {
    child?.kill("SIGKILL");
    rmSync(dir, { recursive: true, force: true });
  };
  try {
    child = spawn(bin, ["dev", "--listen", "127.0.0.1:0"], {
      cwd: dir,
      env: { ...env, ...options.env },
      stdio: ["ignore", "pipe", "pipe"],
    });
  } catch (error) {
    cleanup();
    throw error;
  }
  const server = child;
  // A test that fails before `stop` ends its process, and `cleanup` ends the node with it.
  server.unref();
  // Bun's pipes have no `unref`: there the child's own `unref` lets go of them.
  (server.stdout as unknown as { unref?(): void }).unref?.();
  (server.stderr as unknown as { unref?(): void }).unref?.();
  watch(cleanup);
  let output = "";
  const exited = new Promise<number | string | null>(resolveExit => {
    server.once("error", error => resolveExit(`cannot run ${bin}: ${error.message}${missing(error)}`));
    server.once("close", (code, signal) => resolveExit(code ?? signal));
  });
  const stop = async () => {
    if (server.exitCode === null && server.signalCode === null) server.kill("SIGTERM");
    const killer = setTimeout(() => server.kill("SIGKILL"), 20_000);
    await exited;
    clearTimeout(killer);
    unwatch(cleanup);
    rmSync(dir, { recursive: true, force: true });
  };
  try {
    const url = await listening(server, exited, timeoutMs, text => (output = (output + text).slice(-TAIL)));
    await ready(url, exited, timeoutMs);
    const pid = server.pid ?? 0;
    let stopping: Promise<void> | undefined;
    const node = { url, pid, dir, stop: () => (stopping ??= stop()), [Symbol.asyncDispose]: () => node.stop() };
    return node;
  } catch (error) {
    await stop();
    throw new Error(`${error instanceof Error ? error.message : String(error)}\nits output:\n${output}`, {
      cause: error,
    });
  }
}

const SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP"] as const;
/** What ends each node that is running, when this process ends. */
const running = new Set<() => void>();
const handlers = new Map<NodeJS.Signals, () => void>();

/**
 * Ends the nodes when this process is told to stop, and when it ends. After a signal this process ends as it would
 * have: the signal is sent again, unless the program has a listener of its own, which then decides. The handler comes
 * before those of the program, as Node removes a `once` listener before it calls it, and it would not be counted. Only a
 * `prependOnceListener` after the start of the node still escapes the count.
 */
function watch(cleanup: () => void): void {
  if (running.size === 0) {
    process.on("exit", endAll);
    for (const signal of SIGNALS) {
      const handler = () => {
        endAll();
        if (process.listenerCount(signal) === 0) process.kill(process.pid, signal);
      };
      handlers.set(signal, handler);
      process.prependListener(signal, handler);
    }
  }
  running.add(cleanup);
}

function unwatch(cleanup: () => void): void {
  running.delete(cleanup);
  if (running.size > 0) return;
  process.off("exit", endAll);
  for (const [signal, handler] of handlers) process.off(signal, handler);
  handlers.clear();
}

function endAll(): void {
  for (const cleanup of [...running]) {
    cleanup();
    unwatch(cleanup);
  }
}

const missing = (error: NodeJS.ErrnoException) =>
  error.code === "ENOENT" ? ": build it with `cargo build -p cicada-server` and set CICADA_SERVER_BIN, or put it on the PATH" : "";

/** The address in the first line `Listening on …` of the node; it goes on reading, or the node stops on a full pipe. */
function listening(
  child: ChildProcess,
  exited: Promise<number | string | null>,
  timeoutMs: number,
  note: (text: string) => void,
): Promise<string> {
  return new Promise((resolve, reject) => {
    let seen = "";
    let found = false;
    const timer = setTimeout(() => reject(new Error(`the node did not listen within ${timeoutMs} ms`)), timeoutMs);
    child.stdout?.setEncoding("utf8").on("data", (text: string) => {
      note(text);
      if (found) return;
      seen += text;
      const [, url] = /^Listening on (\S+)$/m.exec(seen) ?? [];
      if (url) {
        found = true;
        clearTimeout(timer);
        resolve(url);
      }
    });
    child.stderr?.setEncoding("utf8").on("data", note);
    void exited.then(how => {
      clearTimeout(timer);
      reject(new Error(typeof how === "string" && how.startsWith("cannot") ? how : `the node ended before it listened: ${how}`));
    });
  });
}

/** Waits for `GET /ready`. */
async function ready(url: string, exited: Promise<unknown>, timeoutMs: number): Promise<void> {
  let ended = false;
  void exited.then(() => (ended = true));
  const deadline = Date.now() + timeoutMs;
  while (!ended && Date.now() < deadline) {
    const answer = await fetch(`${url}/ready`).catch(() => undefined);
    if (answer?.ok) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error(ended ? "the node ended before it was ready" : `the node was not ready within ${timeoutMs} ms`);
}
