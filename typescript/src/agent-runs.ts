// The client's side of agent runs: the flow `cicada.agent-run` of one run, and the routes below
// `/agent-runs/cicada.agent-run/{key}`: its transcript, its files and its stop. Any node serves these routes (ADR 0149).
import type { cicadaAgentRun } from "./actors.gen.ts";
import { cicadaAgentRunFlow } from "./actors.gen.ts";
import { ConflictError, isProblem, NotFoundError } from "./errors.ts";
import { followTranscript, type TranscriptEnd, type TranscriptEvent } from "./events.ts";
import { type FlowClient, FlowRun } from "./flows.ts";
import type { DownloadOptions } from "./groups.ts";
import { decode, repeated } from "./http.ts";
import { pause } from "./pause.ts";
import type * as wire from "./wire.ts";

/** `T` with its arrays and objects read-only, so that a `const spec = {…} as const` fits. */
type Frozen<T> = T extends readonly (infer Item)[]
  ? readonly Frozen<Item>[]
  : T extends object
    ? { readonly [Name in keyof T]: Frozen<T[Name]> }
    : T;

/** What a start of an agent run takes: who asks for it, and its spec. */
export type RunRequest = Frozen<cicadaAgentRun.RunRequest>;
/** The spec of an agent run: its image, its harness, its prompt and what it may reach. */
export type RunSpec = Frozen<cicadaAgentRun.RunSpec>;
/** How an agent run ended, with its outcome, its result, its costs and where its files are; the output of the flow. */
export type RunEnd = cicadaAgentRun.RunEnd;

/** What a wait for a stop takes. */
export interface StopOptions {
  /** How long to try while the run has not asked for its container; 30 seconds by default. */
  timeoutMs?: number;
  /** Ends the stop early; it then rejects with the signal's reason. */
  signal?: AbortSignal | undefined;
}

/** What a read of the transcript takes. */
export interface TranscriptOptions {
  /** The `seq` of the first event; 1 by default. */
  from?: number;
  /** Ends the reading. */
  signal?: AbortSignal | undefined;
}

/**
 * One agent run, as `cicada.agentRun(key)` makes it: the flow `cicada.agent-run` with {@link start}, {@link result},
 * {@link cancel} and the rest of {@link FlowRun}, and what the node knows of the agent: {@link transcript},
 * {@link files}, {@link download} and {@link stop}. The node needs no catalog for these.
 *
 * ```ts
 * const run = cicada.agentRun("scan-42");
 * await run.start({ author: { id: "app" }, spec });
 * for await (const event of run.transcript()) console.log(event.seq, event.kind);
 * const end = await run.result({ timeoutMs: 600_000 });
 * ```
 */
export class AgentRunHandle extends FlowRun<RunRequest, RunEnd> {
  readonly #client: FlowClient;
  readonly #path: string;

  /** @internal */
  constructor(client: FlowClient, key: string) {
    super(client, cicadaAgentRunFlow, key);
    this.#client = client;
    this.#path = `/agent-runs/${this.address}`;
  }

  /**
   * What the agent does, as it does it: the events so far, then each new one, until the run has ended. It connects
   * again by itself, from the event after the last that it gave, so none is lost or comes twice, also when the node
   * restarts or another one answers. The first connection rejects with what is wrong, such as a `NotFoundError` when
   * there is no such run. After it a node that is away is waited for: end the reading with a `break` or a `signal`.
   *
   * ```ts
   * for await (const event of cicada.agentRun("scan-42").transcript()) {
   *   if (event.kind === "message") console.log(event.text);
   * }
   * ```
   *
   * An event of a kind that this version does not know comes as it was written, and does not end the reading. A node
   * that hosts the containers gives the events live, with `delta`s; another gives those of the stored log, some seconds
   * late and without them. The generator returns how the transcript ended, which `for await` leaves out: `cut` is true
   * when events are missing.
   */
  transcript(
    options: TranscriptOptions = {},
  ): AsyncGenerator<TranscriptEvent, TranscriptEnd | undefined, undefined> {
    const { from = 1, signal } = options;
    if (!Number.isSafeInteger(from) || from < 1) throw new TypeError(`from is a whole number from 1: ${from}`);
    return followTranscript(this.#client.http, `${this.#path}/transcript`, from, signal);
  }

  /**
   * The files that the agent left below its `/out`, by path, or null when there is no such run. They are stored when the
   * agent ends: `complete` is false before.
   */
  async files(): Promise<wire.AgentRunFileListView | null> {
    try {
      return decode(await this.#client.http.request("GET", `${this.#path}/files`));
    } catch (error) {
      if (isProblem(error, NotFoundError, "no-such-instance")) return null;
      throw error;
    }
  }

  /**
   * Opens one of the {@link files} by its path, such as `report.json`, or gives null when the node has no such file or
   * run. The answer is that of `fetch`, with its body still to be read: `await file.text()`, or `file.body` for a large
   * file. `timeoutMs` of the client is the time until the file starts.
   */
  async download(path: string, options: DownloadOptions = {}): Promise<Response | null> {
    try {
      // Not `search`: an empty path is a mistake for the node to refuse.
      const query = new URLSearchParams({ path });
      return await this.#client.http.download(`${this.#path}/files/content`, query, options.signal);
    } catch (error) {
      if (isProblem(error, NotFoundError, "no-such-file") || isProblem(error, NotFoundError, "no-such-instance")) {
        return null;
      }
      throw error;
    }
  }

  /**
   * Tells the agent to stop. The run then ends on its usual path, with a `RunEnd` whose outcome is `stopped`: wait
   * for it with {@link result}. A run that has ended is left alone. A run that has not asked for its container yet, as
   * it waits for a permit or a runner, has nothing to stop: the call tries again until `timeoutMs`, 30 seconds by
   * default, and once more at that time, and then rejects with a `ConflictError` that names {@link cancel}, which ends
   * such a run `cancelled`, without a `RunEnd`. The `timeoutMs` of the client holds for each request. A
   * `NotFoundError` when the run does not exist.
   */
  async stop(options: StopOptions = {}): Promise<void> {
    const { timeoutMs = 30_000, signal } = options;
    if (!(timeoutMs >= 0)) throw new TypeError(`timeoutMs is 0 or more: ${timeoutMs}`);
    const { http, sendAttempts, retryDelayMs } = this.#client;
    const deadline = performance.now() + timeoutMs;
    for (let wait = 100; ; wait = Math.min(wait * 2, 1_000)) {
      const left = deadline - performance.now();
      try {
        const request = () => http.request("POST", `${this.#path}/stop`, { expect: [204], signal });
        await repeated(sendAttempts, retryDelayMs, request);
        return;
      } catch (error) {
        if (!isProblem(error, ConflictError, "agent-run-not-started")) throw error;
        // The request that began at the deadline was the last.
        if (!(left > 0)) {
          const detail = `${this.address} has not asked for its container in ${timeoutMs} ms, so there is nothing to stop: wait longer, or end it with cancel()`;
          throw new ConflictError(409, { ...(error as ConflictError).problem, detail });
        }
      }
      await pause(Math.min(wait, left), signal);
      signal?.throwIfAborted();
    }
  }
}
