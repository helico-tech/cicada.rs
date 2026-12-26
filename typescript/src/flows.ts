// The client's side of flow runs: the routes `/flows/{type}/{key}` of one run, and `/flows`, `/flows/stats`,
// `/flows/types`, `/flows/bulk-cancel` and `/flows/bulk-retry` of all, of a node that serves them (`App::routes`).
import { type ActorRef, addressOf, type FlowRef, type Signals } from "./address.ts";
import type { Listing, Page, PageOptions } from "./client.ts";
import { isoDuration } from "./duration.ts";
import { NotFoundError } from "./errors.ts";
import type { Calls } from "./groups.ts";
import { type Answer, type Call, decode, type Http, type Query, repeated, search } from "./http.ts";
import { instant, labelPairs, refuseLost } from "./send.ts";
import { LAST_READ_MS, waitFor } from "./wait.ts";
import type * as wire from "./wire.ts";

/** The most that one read waits on the node, which holds a wait for 60 seconds at most. */
const LONGEST_READ_MS = 30_000;

/**
 * A run of a flow as the node reports it: its status, how it ended, what it waits for, and in `stuck` why it will not
 * go on by itself. `Output` is its output.
 */
export type FlowRunView<Output = unknown> = Omit<wire.FlowRunView, "output"> & { output?: Output };

/** A run in a list: without its output, its input and its steps, which {@link FlowRun.get} has. */
export type ListedRun = Required<Omit<wire.FlowRunView, "output" | "notRetryable" | "input" | "steps">> &
  Pick<wire.FlowRunView, "notRetryable">;

/** One page of the list of runs. */
export interface FlowRunsPage extends Page<ListedRun> {
  /** False while the node still builds the list, after an upgrade or its first start, so that runs may be missing. */
  complete: boolean;
}

/** Which runs to count. */
export interface FlowStatsFilter {
  /** Only runs of this flow, or of any of these. An empty list is no filter: it gives the runs of every flow. */
  type?: string | readonly string[];
  /** The start of the run's address: `flows.onboarding/` is one flow, `flows.onboarding/user-4` a start of the key. */
  prefix?: string;
  /** Only runs with all of these labels. */
  labels?: Record<string, string>;
  /** Only runs that started at or after this time, in whole milliseconds. */
  startedSince?: Date | string;
  /** Only runs that started before this time, in whole milliseconds. */
  startedUntil?: Date | string;
}

/** Which runs to list. */
export interface FlowRunFilter extends FlowStatsFilter, PageOptions {
  /** Only runs of this status, or of any of these. An empty list is no filter: it gives the runs of every status. */
  status?: wire.FlowRunStatus | readonly wire.FlowRunStatus[];
  /** Only runs that a turn of this actor created as children, such as a parent run. */
  parent?: ActorRef | string;
  /** Only runs that ended at or after this time, also those that started long before it. */
  endedSince?: Date | string;
  /** Only runs that ended before this time. */
  endedUntil?: Date | string;
  /**
   * `true`: only runs that have not ended and will not go on by themselves; `stuck` of a run says why, and
   * {@link FlowRun.retry} moves it on. Not together with `endedSince` or `endedUntil`.
   */
  stuck?: boolean;
  /** `desc`, the runs that started last first, by default; `asc` for the oldest first. */
  order?: "asc" | "desc";
}

/** Those filters of {@link FlowRunFilter} that `retry` takes. They mean the same. */
export type FlowRetryFilter = Pick<FlowRunFilter, "prefix" | "labels" | "endedSince" | "endedUntil" | "stuck">;

/**
 * Which runs `flows.cancel` acts on: these, by address or `flow.ref(key)`, or those that match a filter. Never both,
 * never neither, and `stuck` alone is no filter; `{ prefix: "" }` is every run.
 *
 * Unlike in a listing, a filter that is `undefined` or `null` is a `TypeError`, and so is a field that is not one of
 * these, such as `type`: without it the call would act on more runs than you meant. The same goes for a label
 * without a value, and for `labels` that are no plain object, such as a `Map`. Leave a filter out to not use it.
 */
export type FlowCancelSelection =
  | { runs: readonly (ActorRef | string)[]; prefix?: never; labels?: never; stuck?: never }
  | ({ runs?: never } & Omit<FlowRetryFilter, "endedSince" | "endedUntil">);

/** Which runs `flows.retry` acts on: as {@link FlowCancelSelection}, also those that ended in a range of time. */
export type FlowRetrySelection =
  | ({ runs: readonly (ActorRef | string)[] } & { [name in keyof FlowRetryFilter]?: never })
  | ({ runs?: never } & FlowRetryFilter);

/**
 * The runs of every flow, as `cicada.flows`. One run is {@link Cicada.flow}. The node needs the routes of flow runs and
 * the list, `App::project(cicada_actors::FlowRuns)`, which `cicada-server` has.
 */
export class Flows {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /**
   * The runs, those that started last first. The list can be a moment behind. A `NotFoundError` when the node keeps no
   * list; a `ConflictError` when a new version of it completed between two pages: read again from the first.
   *
   * ```ts
   * for await (const run of cicada.flows.list({ type: "flows.onboarding", status: "failed" })) {
   *   console.log(run.key, run.failure);
   * }
   * ```
   */
  list(filter: FlowRunFilter = {}): Listing<ListedRun, FlowRunsPage> {
    const { status, parent, endedSince, endedUntil, stuck, order, limit } = filter;
    return this.#calls.list("/flows", {
      ...counted("flows.list", filter),
      status,
      parent: parent && addressOf(parent),
      endedSince: endedSince && instant(endedSince),
      endedUntil: endedUntil && instant(endedUntil),
      stuck,
      order,
      limit,
    });
  }

  /** Counts of runs per flow and status, over every run that the filter finds. */
  async stats(filter: FlowStatsFilter = {}): Promise<wire.FlowStatsView> {
    const query = search(counted("flows.stats", filter));
    return decode(await this.#calls.http.request("GET", "/flows/stats", { query }));
  }

  /** The registered flows, each with the JSON Schema of its input: what a form to start a run needs. */
  async types(): Promise<wire.FlowTypeView[]> {
    return decode<wire.FlowTypeListView>(await this.#calls.http.request("GET", "/flows/types")).items;
  }

  /**
   * Asks runs to stop, at most 1000 per call: `more` is true when one more could be asked, so call again. Runs that
   * have ended or are being cancelled are skipped, and calling again does not ask a run twice. After 5 seconds a call
   * stops at the next run that it could ask, once it has asked one; runs that it skips do not stop it. With `stuck:
   * true` a filter takes only the stuck runs. `complete` is false while the node still builds the list, so that a
   * filter can miss runs. It needs an `operator` token.
   *
   * A filter also skips a run whose last cancel failed and that took no turn since, so that the loop comes to an end.
   * Once the code is mended, send the failed messages again with `cicada.bulkRetry`, or name the runs in `runs`, which
   * always asks them.
   */
  async cancel(selection: FlowCancelSelection): Promise<wire.BulkFlowRunsResponse> {
    refuseLost("flows.cancel", selection, ["runs", "prefix", "labels", "stuck"]);
    return this.#bulk("flows.cancel", "/flows/bulk-cancel", selection);
  }

  /**
   * Runs failed runs again from where each failed, at most 1000 per call: `more` is true when one more could be
   * retried, so call again. After 5 seconds a call stops at the next run that it could ask, once it has asked one; runs
   * that it skips do not stop it. With `stuck: true` a filter takes the stuck runs instead, and moves them
   * on; `runs` may be of both kinds. Runs that cannot be retried are skipped, and calling again does not retry a run
   * twice. `complete` is false while the node still builds the list, so that a filter can miss runs. It needs an
   * `operator` token.
   *
   * Give `endedUntil` when you loop. A run that fails again is a failed run again, so without it the loop may never end
   * while the cause is not mended. Stuck runs and `runs` have no such bound: mend the cause first.
   *
   * ```ts
   * const failed = { prefix: "flows.onboarding/", endedSince: incident, endedUntil: new Date() };
   * while ((await cicada.flows.retry(failed)).more);
   * ```
   */
  async retry(selection: FlowRetrySelection): Promise<wire.BulkFlowRunsResponse> {
    refuseLost("flows.retry", selection, ["runs", "prefix", "labels", "endedSince", "endedUntil", "stuck"]);
    return this.#bulk("flows.retry", "/flows/bulk-retry", selection);
  }

  async #bulk(call: string, path: string, selection: FlowRetrySelection): Promise<wire.BulkFlowRunsResponse> {
    const { runs, prefix, labels, endedSince, endedUntil, stuck } = selection;
    const body = {
      runs: runs?.map(addressOf),
      prefix,
      labels: labels && Object.fromEntries(labelPairs(call, labels)),
      endedSince: endedSince && instant(endedSince),
      endedUntil: endedUntil && instant(endedUntil),
      stuck,
    };
    return decode(await this.#calls.http.request("POST", path, { body }));
  }
}

function counted(call: string, { type, prefix, labels = {}, startedSince, startedUntil }: FlowStatsFilter): Query {
  return {
    type,
    prefix,
    label: labelPairs(call, labels).map(([name, value]) => `${name}=${value}`),
    startedSince: startedSince && instant(startedSince),
    startedUntil: startedUntil && instant(startedUntil),
  };
}

/** What a start takes besides the input. */
export interface StartOptions {
  /** Labels to find the run by, such as `{ tenant: "acme" }`: at most 16. A run that exists keeps its own. */
  labels?: Record<string, string>;
}

/** What a read of a run takes. */
export interface GetRunOptions {
  /** What to read besides the run: its `input`, its `steps`, or its steps with their `results`. */
  include?: wire.FlowRunInclude | readonly wire.FlowRunInclude[];
}

/** What `start` says. */
export interface Started {
  /** The run's address, `type/key`. */
  run: string;
  /** False when the run existed: it goes on as it was, and the input of this start was not used. */
  created: boolean;
}

/** A message that a signal, a cancel or a retry sent to the run. */
export interface Sent {
  /** The id of the message. */
  id: string;
  /** When it is delivered, in the store's time; null for a duplicate whose record is gone. */
  deliverAt: string | null;
  /** True when the node had this id already: the message is delivered once. */
  duplicate: boolean;
}

/** What `retry` says: the message, and how often the run was retried now. */
export interface Retried extends Omit<Sent, "duplicate"> {
  /** Pass it to `result` to wait for the end of this retry, not for the failure before it. */
  retries: number;
}

/** How a run ended: done with its output, cancelled, or failed with its reason. */
export type FlowResult<Output = unknown> =
  | { status: "done"; output: Output }
  | { status: "cancelled" }
  | { status: "failed"; reason: string };

/** The limits of a wait for the end of a run. */
export interface ResultOptions {
  /** How long to wait before a `WaitTimeoutError`; 30 seconds by default. 0 reads once. */
  timeoutMs?: number;
  /** Ends the wait early; it then rejects with the signal's reason. */
  signal?: AbortSignal | undefined;
  /**
   * An end counts once the run was retried this often. A handle that made the retry knows it by itself; pass it for one
   * that did not. Without it a read right after a retry may give the failure from before.
   */
  retries?: number;
}

/** What a handle needs of its client. @internal */
export interface FlowClient {
  readonly http: Http;
  readonly sendAttempts: number;
  readonly retryDelayMs: number;
}

/**
 * One run of a flow: the flow's type and the run's key. `Cicada.flow` makes it. Nothing is read or sent until a method
 * is called, so a handle is cheap, and one for a run that does not exist yet is fine.
 *
 * ```ts
 * const run = cicada.flow(onboarding, "user-42");
 * await run.start({ email: "a@example.com" });
 * await run.signal("approval", true);
 * const outcome = await run.result({ timeoutMs: 60_000 });
 * if (outcome.status === "done") console.log(outcome.output);
 * ```
 */
export class FlowRun<Input = unknown, Output = unknown, S extends Signals = Signals> {
  /** The run's address, `type/key`. */
  readonly address: string;
  readonly #client: FlowClient;
  readonly #path: string;
  /** The last retry of this handle: when it was sent, in the store's time, and the run's `retries` once it is taken. */
  #retried: { at: number; retries: number } | undefined;

  /** @internal */
  constructor(client: FlowClient, flow: FlowRef<Input, Output, S>, key: string) {
    this.#client = client;
    this.address = addressOf({ type: flow.type, key });
    this.#path = `/flows/${this.address}`;
  }

  /**
   * Starts the run with this input, which the node checks against the flow's registered contract: a misfit is an
   * `InvalidError`, a flow that no node or worker registered a `NotFoundError`. A run that exists is left as it is and
   * `created` is false, so a start is safe to repeat.
   */
  async start(
    ...rest: null extends Input ? [input?: Input, options?: StartOptions] : [input: Input, options?: StartOptions]
  ): Promise<Started> {
    const [input = null, { labels } = {}] = rest;
    const body: wire.StartFlowRunRequest = { input, ...(labels && { labels }) };
    const answer = await this.#repeat(() =>
      this.#client.http.request("PUT", this.#path, { body, expect: [201, 200] }),
    );
    return decode<wire.StartFlowRunResponse>(answer);
  }

  /**
   * The run as it is now, or null when it does not exist. With `include` also its input or its steps:
   *
   * ```ts
   * const run = await cicada.flow(onboarding, "user-42").get({ include: "steps" });
   * for (const step of run?.steps ?? []) console.log(step.id, step.status);
   * ```
   */
  async get({ include }: GetRunOptions = {}): Promise<FlowRunView<Output> | null> {
    return this.#read(search({ include }));
  }

  /**
   * Sends the run a signal that a wait of the flow asks for. It is safe to repeat: every try has the same id, or the
   * `id` you pass, so the signal counts once. A `NotFoundError` when the run does not exist, a `ConflictError` when it
   * has ended.
   */
  async signal<Name extends keyof S & string>(name: Name, value: S[Name], options: { id?: string } = {}): Promise<Sent> {
    const body: wire.SignalFlowRunRequest = { name, value, id: options.id ?? crypto.randomUUID() };
    const answer = await this.#repeat(() =>
      this.#client.http.request("POST", `${this.#path}/signals`, { body, expect: [202, 200] }),
    );
    return { ...sent(answer), duplicate: answer.status === 200 };
  }

  /**
   * Cancels the run: it runs its cleanup and ends as `cancelled`. A run that has ended is left alone, and the node
   * answers all the same. A `NotFoundError` when the run does not exist.
   */
  async cancel(): Promise<Sent> {
    const answer = await this.#repeat(() =>
      this.#client.http.request("POST", `${this.#path}/cancel`, { expect: [202] }),
    );
    return { ...sent(answer), duplicate: false };
  }

  /**
   * Runs a failed run again from the step where it failed, or moves a stuck run on from where it stopped. A
   * `ConflictError` when the run is neither, or cannot be retried; its `problem.detail` says why. Not repeated by
   * itself: a second retry of a run that failed again counts as one more. Wait for its end with {@link result}.
   */
  async retry(): Promise<Retried> {
    const answer = await this.#client.http.request("POST", `${this.#path}/retry`, { expect: [202] });
    const { id, deliverAt, retries } = decode<wire.RetryFlowRunResponse>(answer);
    this.#retried = { at: Date.parse(deliverAt ?? ""), retries };
    return { id, deliverAt: deliverAt ?? null, retries };
  }

  /**
   * Waits until the run ended and gives how: a run that failed is an answer here, with its reason, not an error that is
   * thrown. A `NotFoundError` when the run does not exist, a `WaitTimeoutError` when the time runs out, which has the
   * run as it was read last in `last`. The deadline holds against a node that does not answer: it holds the error up by 2
   * seconds at most. While the node cannot be reached the wait goes on. After {@link retry} on this handle it never gives
   * the failure from before the retry; the end of a new run under the same key counts.
   */
  async result(options: ResultOptions = {}): Promise<FlowResult<Output>> {
    const { timeoutMs = 30_000, signal } = options;
    if (!(timeoutMs >= 0)) throw new TypeError(`timeoutMs is 0 or more: ${timeoutMs}`);
    const { http } = this.#client;
    const { retries = 0 } = options;
    const read = async (limits: Call, left: number): Promise<FlowRunView<Output> | null> => {
      // At the deadline one read more, without a wait. Before it the node answers within the wait, or a little later.
      if (!(left > 0)) return this.#read(new URLSearchParams(), limits);
      const wait = Math.min(left, LONGEST_READ_MS);
      // The retry of this handle is not in the request: a node would hold back the end of a new run, which has none.
      const query = search({ wait: isoDuration(Math.ceil(wait)), retries: retries || undefined });
      return this.#read(query, { ...limits, timeoutMs: Math.min(left, wait + LAST_READ_MS) });
    };
    const view = await waitFor(
      http.timeoutMs,
      `Run ${this.address} did not end`,
      { timeoutMs, signal },
      read,
      // A node may answer with an end from before the retry that was asked for.
      run => run.retries >= retries && !this.#isRetried(run) && outcome(run) !== undefined,
    );
    if (view === null) throw new NotFoundError(404, notFound(this.address));
    return outcome(view) as FlowResult<Output>;
  }

  /** Whether `run` is still as it failed before the retry of this handle. A run that started after it is a new one. */
  #isRetried(run: FlowRunView<Output>): boolean {
    const retried = this.#retried;
    if (retried === undefined || run.status !== "failed" || run.retries >= retried.retries) return false;
    return !(Date.parse(run.startedAt) > retried.at);
  }

  async #read(query: URLSearchParams, limits: { signal?: AbortSignal | undefined; timeoutMs?: number } = {}) {
    try {
      const answer = await this.#client.http.request("GET", this.#path, { query, ...limits });
      return decode<FlowRunView<Output>>(answer);
    } catch (error) {
      if (error instanceof NotFoundError && error.problem.type === "urn:cicada:problem:no-such-instance") return null;
      throw error;
    }
  }

  #repeat<T>(request: () => Promise<T>): Promise<T> {
    return repeated(this.#client.sendAttempts, this.#client.retryDelayMs, request);
  }
}

/** How a run that is read ended, or undefined while it goes on. */
function outcome<Output>(view: FlowRunView<Output>): FlowResult<Output> | undefined {
  switch (view.status) {
    case "done":
      return { status: "done", output: (view.output ?? null) as Output };
    case "cancelled":
      return { status: "cancelled" };
    case "failed":
      return { status: "failed", reason: view.failure ?? "the run failed" };
    default:
      return undefined;
  }
}

function sent(answer: Answer): Omit<Sent, "duplicate"> {
  const { id, deliverAt } = decode<wire.SendResponse>(answer);
  return { id, deliverAt: deliverAt ?? null };
}

function notFound(address: string): wire.Problem {
  return { type: "urn:cicada:problem:no-such-instance", title: "Not Found", status: 404, detail: `No run ${address}` };
}
