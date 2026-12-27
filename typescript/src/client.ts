import { AgentRunHandle } from "./agent-runs.ts";
import { type ActorRef, addressOf, type FlowRef, type Messages, segment, type Signals, watchTarget } from "./address.ts";
import {
  ConflictError,
  isProblem,
  NotFoundError,
  ResponseError,
  UnavailableError,
  WaitTimeoutError,
} from "./errors.ts";
import { type Change, followChanges } from "./events.ts";
import { FlowRun, Flows } from "./flows.ts";
import { type Calls, Containers, Nodes, Projections, Turns, Watches, Workers } from "./groups.ts";
import { type Answer, type Call, decode, Http, type Query, repeated, search } from "./http.ts";
import { type CreateOptions, instant, labelPairs, type PayloadAnd, refuseLost, type SendOptions, sendRequest } from "./send.ts";
import { waitFor } from "./wait.ts";
import type * as wire from "./wire.ts";

/** The settings of a {@link Cicada}. */
export interface CicadaOptions {
  /** Sent as `Authorization: Bearer <token>`; no header when absent or empty. */
  token?: string | undefined;
  /** The time one request may take, its answer included; 10 seconds by default. */
  timeoutMs?: number;
  /** How often a send is tried in all while the node cannot be reached or answers 503; 3 by default. */
  sendAttempts?: number;
  /** The pause before the second try of a send, doubled for each further one; 200 by default. */
  retryDelayMs?: number;
  /** Used in place of the global `fetch`, for example to add a header or to go through a proxy. */
  fetch?: typeof fetch;
}

/** The limits of a wait. */
export interface WaitOptions {
  /**
   * How long to wait before a `WaitTimeoutError`; 30 seconds by default. The wait reads one last time when it is over,
   * so 0 reads once. A node that does not answer that read holds the error up by 2 seconds at most.
   */
  timeoutMs?: number;
  /** Ends the wait early; it then rejects with the signal's reason. */
  signal?: AbortSignal | undefined;
}

/** The answer of a send. */
export interface Receipt {
  id: string;
  /** When it is delivered, in the store's time; null for a duplicate whose record is gone. */
  deliverAt: string | null;
  /** True when the node had this id already: it is still delivered once. */
  duplicate: boolean;
}

/** An actor as the node stores it. */
export type ActorView<State = unknown> = Omit<wire.ActorView, "state"> & { state: State };

/** A message that ended: `done`, `failed` with its `error`, `cancelled` or `purged`. */
export type Outcome = wire.MessageStatusView & {
  status: Exclude<wire.MessageState, "pending" | "running">;
  finishedAt: string;
};

/** What became of a cancel: only `cancelled` changed anything. */
export type CancelResult = "cancelled" | "running" | "finished" | "notFound";

/** One page of a listing. */
export interface Page<T> {
  items: T[];
  /** The cursor of the next page; null on the last. */
  next: string | null;
}

/** A row of a projection. `ord` is a `bigint` when a `number` cannot hold it. */
export type Row<R = unknown> = Omit<wire.ProjectedRowView, "ord" | "row"> & { ord: number | bigint; row: R };

/** One page of a projection's rows. */
export interface RowsPage<R = unknown> extends Page<Row<R>> {
  /** The version of the projection that was read. */
  version: number;
  /** False while its rows are still being built, so that some may be missing. */
  complete: boolean;
}

/** What every listing takes. */
export interface PageOptions {
  /** Items per page, 1 to 1000; 100 by default. It is not a limit on the items a loop sees. */
  limit?: number;
}

/** Which actors to list. */
export interface ActorFilter extends PageOptions {
  /** The start of the address: `counter/` is one type, `counter/a` a start of the key. */
  prefix?: string;
  /** Only actors with all of these labels. */
  labels?: Record<string, string>;
  /** True for only paused actors, false for only those that are not. */
  paused?: boolean;
}

/** Which messages to list. */
export interface MessageFilter extends PageOptions {
  /** The start of the actor's address. */
  prefix?: string;
  /** Only messages of this type. A page may then hold fewer items than `limit`, or none, and still have a `next`. */
  messageType?: string;
  /** Only messages with this correlation id. Together with `overdue`, a page may be short as with `messageType`. */
  correlationId?: string;
  /**
   * True for only the next message of each actor, when it is due while no turn runs and the actor is not paused, the
   * longest overdue first: what waits for capacity.
   */
  overdue?: boolean;
}

/**
 * Which outcomes to list. The open failures are `{ status: "failed", handled: false }`.
 *
 * With `messageType`, `errorContains`, `node`, or a `handled` that asks for something else than the open failures, a
 * page may hold fewer items than `limit`, or none, and still have a `next`. A loop over the listing reads on.
 */
export interface OutcomeFilter extends PageOptions {
  /** The start of the actor's address. */
  prefix?: string;
  /** The one actor, without the longer addresses that a `prefix` also matches. Not together with `prefix`. */
  actor?: ActorRef | string;
  status?: Outcome["status"];
  /** Only messages that ended at or after this time. */
  since?: Date | string;
  /** Only messages that ended before this time. */
  until?: Date | string;
  /** False for only the messages that were neither retried nor dismissed, true for only the others. */
  handled?: boolean;
  /** Only messages of this type. */
  messageType?: string;
  /** Only messages whose error holds this text, upper and lower case told apart. */
  errorContains?: string;
  /** Only messages whose turn ran on the node or worker with this id. One that failed at the claim limit names none. */
  node?: string;
  /** Only messages with this correlation id. */
  correlationId?: string;
  /** `asc`, the oldest first, by default; `desc` for the newest first. */
  order?: "asc" | "desc";
}

/** Which rows of a projection to read. */
export interface RowsFilter extends PageOptions {
  /** Only rows with these values, by field; the projection says which fields it can filter on. */
  filter?: Record<string, string>;
  /** `asc` by default. */
  order?: "asc" | "desc";
}

/**
 * Which messages `bulkCancel` acts on: these ids, or the messages that match a filter. Never both, never neither. As in
 * {@link FailureSelection}, a field that is unknown, `undefined` or `null` is a `TypeError`.
 */
export type MessageSelection =
  | { ids: readonly string[]; prefix?: never; messageType?: never }
  | { ids?: never; prefix?: string; messageType?: string };

/**
 * Which actors `bulkPauseActors`, `bulkResumeActors` and `bulkDeleteActors` act on: these, at least one, or those that
 * match a filter of a prefix, labels or both. Never both, never neither. A prefix that is empty is refused, and so are
 * labels without a label. A field that is unknown, `undefined` or `null` is a `TypeError`: a value that got lost must not
 * select more actors than you meant.
 */
export type ActorSelection =
  | { actors: readonly (ActorRef | string)[]; prefix?: never; labels?: never }
  | { actors?: never; prefix: string; labels?: Record<string, string> }
  | { actors?: never; prefix?: string; labels: Record<string, string> };

/** Those filters of {@link OutcomeFilter} that a bulk call on failures takes. They mean the same. */
export type FailureFilter = Pick<
  OutcomeFilter,
  "actor" | "prefix" | "messageType" | "errorContains" | "since" | "until"
>;

/**
 * Which messages `bulkRetry` and `bulkDismiss` act on: these ids, or the open failures that match a filter. Never both,
 * never neither; `{ prefix: "" }` is every open failure.
 *
 * Unlike in a listing, a filter that is `undefined` or `null` is a `TypeError`, and so is a field that is not one of
 * these, such as `node`: without it the call would act on more messages than you meant. Leave a filter out to not use it.
 */
export type FailureSelection =
  | ({ ids: readonly string[] } & { [name in keyof FailureFilter]?: never })
  | ({ ids?: never } & FailureFilter);

/**
 * A listing. Loop over it with `for await` to see the items of every page, or read one page with {@link page}. The
 * pages are not one snapshot: a message that is rescheduled in between can show up twice.
 */
export class Listing<T, P extends Page<T> = Page<T>> implements AsyncIterable<T> {
  readonly #read: (cursor: string | null) => Promise<P>;

  /** @internal */
  constructor(read: (cursor: string | null) => Promise<P>) {
    this.#read = read;
  }

  /** One page: the first, or the one after `cursor`, the `next` of the page before. */
  page(cursor?: string | null): Promise<P> {
    return this.#read(cursor ?? null);
  }

  /** The items of every page, each page read when the loop gets there. */
  async *[Symbol.asyncIterator](): AsyncGenerator<T, void, undefined> {
    let cursor: string | null = null;
    do {
      const page: P = await this.page(cursor);
      yield* page.items;
      cursor = page.next;
    } while (cursor !== null);
  }
}

/**
 * The client of one Cicada node, over its HTTP API. For servers and scripts, not for browsers.
 *
 * An actor is given as `{ type, key }`, or as the address that answers and hints hold. One thing that is not there is
 * a value: `null`, or `false`. Everything else that goes wrong is a {@link CicadaError}.
 *
 * ```ts
 * const cicada = new Cicada("http://127.0.0.1:8080", { token: process.env.CICADA_TOKEN });
 * const counter = { type: "counter", key: "a" };
 * await cicada.create(counter, { total: 0 });
 * await cicada.sendAndWait(counter, "Add", { amount: 5 });
 * const state = await cicada.state<{ total: number }>(counter);
 * ```
 */
export class Cicada {
  readonly #http: Http;
  readonly #sendAttempts: number;
  readonly #retryDelayMs: number;

  /** The nodes that run actors. */
  readonly nodes: Nodes;
  /** The workers that lease turns over HTTP. */
  readonly workers: Workers;
  /** The turns that run now. */
  readonly turns: Turns;
  /** The runs of every flow; {@link flow} is one run. */
  readonly flows: Flows;
  /** The container jobs of every type. */
  readonly containers: Containers;
  /** The projections that the node declares. */
  readonly projections: Projections;
  /** The watches that tell an actor of failures and endings. */
  readonly watches: Watches;

  /** A client of the node whose API is at `url`. It connects with the first call. */
  constructor(url: string, options: CicadaOptions = {}) {
    this.#http = new Http(url, options.token, options.timeoutMs ?? 10_000, options.fetch ?? fetch);
    this.#sendAttempts = options.sendAttempts ?? 3;
    this.#retryDelayMs = options.retryDelayMs ?? 200;
    const calls: Calls = {
      http: this.#http,
      find: (method, path, absent, call) => this.#find(method, path, absent, call),
      read: (path, absent) => this.#read(path, absent),
      list: (path, query) => this.#list(path, query),
    };
    this.nodes = new Nodes(calls);
    this.workers = new Workers(calls);
    this.turns = new Turns(calls);
    this.flows = new Flows(calls);
    this.containers = new Containers(calls);
    this.projections = new Projections(calls);
    this.watches = new Watches(calls);
  }

  // ---- actors ----

  /**
   * Creates an actor. One that exists already is left as it is, and `created` is false. A type that no node or worker
   * registered is a `NotFoundError`, a state that does not fit its schema an `InvalidError`.
   */
  async create<State>(
    actor: ActorRef<State> | string,
    state: NoInfer<State>,
    { labels, pinnedTo }: CreateOptions = {},
  ): Promise<wire.CreateActorResponse> {
    const body = { state, labels, pinnedTo };
    return decode(await this.#http.request("PUT", actorPath(actor), { body, expect: [201, 200] }));
  }

  /** An actor with its state, version, labels and more, or null when it does not exist. */
  async get<State = unknown>(actor: ActorRef<State> | string): Promise<ActorView<State> | null> {
    return this.#read(actorPath(actor), "no-such-instance");
  }

  /** The state of an actor, or null when it does not exist. The type is not checked at run time. */
  async state<State = unknown>(actor: ActorRef<State> | string): Promise<State | null> {
    return (await this.get(actor))?.state ?? null;
  }

  /**
   * Replaces the state of an actor, to repair one that its type no longer decodes, and gives the actor as it is then.
   * Its messages, children, labels and pause stay. Null when it does not exist.
   *
   * `expectedVersion` is the `version` that `get` gave with the state you changed. Nothing is written when the actor went
   * on since, or while a turn runs on it: both are a `ConflictError`, of the problem type `state-version-changed` or
   * `turn-running`. So pause a busy actor first, and wait until `turns.get` gives null. A state that does not fit the
   * schema of the type is an `InvalidError`. The schema does not know what a state means: a changed journal of a flow can
   * fit and still break the run.
   */
  async replaceState<State>(
    actor: ActorRef<State> | string,
    state: NoInfer<State>,
    expectedVersion: number,
  ): Promise<ActorView<State> | null> {
    const body = { state, expectedVersion };
    const answer = await this.#find("PUT", `${actorPath(actor)}/state`, "no-such-instance", { body });
    return answer && decode<ActorView<State>>(answer);
  }

  /** Deletes an actor, everything below it and their messages. False when it does not exist. */
  async delete(actor: ActorRef | string): Promise<boolean> {
    return this.#act("DELETE", actorPath(actor), "no-such-instance");
  }

  /** Pauses an actor: messages wait, and no new turn starts. False when it does not exist. */
  async pause(actor: ActorRef | string): Promise<boolean> {
    return this.#act("POST", `${actorPath(actor)}/mailbox/pause`, "no-such-instance");
  }

  /** Resumes a paused actor. False when it does not exist. */
  async resume(actor: ActorRef | string): Promise<boolean> {
    return this.#act("POST", `${actorPath(actor)}/mailbox/resume`, "no-such-instance");
  }

  /**
   * Pauses the actors that `selection` names, at most 1000 per call and in one transaction. Actors that are paused
   * already or do not exist are skipped and not counted: call again while `more` is true. It holds the actors that exist
   * now; {@link pauseType} also holds those that are created later.
   *
   * ```ts
   * const tenant = { prefix: "order/", labels: { tenant: "acme" } };
   * while ((await cicada.bulkPauseActors(tenant)).more);
   * ```
   */
  async bulkPauseActors(selection: ActorSelection): Promise<wire.BulkResponse> {
    return this.#bulkActors("bulkPauseActors", "/actors/bulk-pause", selection);
  }

  /** Resumes paused actors, at most 1000 per call and in one transaction: call again while `more` is true. */
  async bulkResumeActors(selection: ActorSelection): Promise<wire.BulkResponse> {
    return this.#bulkActors("bulkResumeActors", "/actors/bulk-resume", selection);
  }

  /**
   * Deletes the actors that `selection` names, each with everything below it and their messages, at most 1000 per call
   * and for at most 5 seconds: call again while `more` is true. What goes with an actor above it is not counted, and goes
   * also when it does not match the filter. Each actor is a transaction of its own, so a call that fails half way keeps
   * what it did, and its error names the actor at which it stopped. {@link list} with the same filter lists what goes.
   */
  async bulkDeleteActors(selection: ActorSelection): Promise<wire.BulkResponse> {
    return this.#bulkActors("bulkDeleteActors", "/actors/bulk-delete", selection);
  }

  /** The addresses of actors, in order. */
  list(filter: ActorFilter = {}): Listing<string> {
    return this.#listActors("/actors", filter);
  }

  /** As {@link list}, each actor with its state. Large states make large pages: set a smaller `limit` for them. */
  listWithState<State = unknown>(filter: ActorFilter = {}): Listing<ActorView<State>> {
    return this.#listActors("/actors/states", filter);
  }

  /** The addresses of an actor's direct children. A `NotFoundError` when the actor does not exist. */
  children(actor: ActorRef | string, { limit }: PageOptions = {}): Listing<string> {
    return this.#list(`${actorPath(actor)}/children`, { limit });
  }

  /** The waiting messages of an actor, the running one included. A `NotFoundError` when it does not exist. */
  mailbox(actor: ActorRef | string, { limit }: PageOptions = {}): Listing<wire.MailboxMessageView> {
    return this.#list(`${actorPath(actor)}/mailbox`, { limit });
  }

  /**
   * Gives every waiting message of an actor the outcome `purged`, the running one excepted, and tells how many. The
   * actor stays. Null when it does not exist.
   */
  async purgeMailbox(actor: ActorRef | string): Promise<number | null> {
    const answer = await this.#find("POST", `${actorPath(actor)}/mailbox/purge`, "no-such-instance");
    return answer && decode<wire.PurgeResponse>(answer).purged;
  }

  // ---- flows ----

  /**
   * One run of a flow, by the flow's type and the run's key: start it, signal it, cancel or retry it, and wait for how it
   * ended. `flow` is a flow that {@link defineFlow} made, or a reference of `cicada-ts gen`, which type the input, the
   * output and the signals; `{ type: "flows.onboarding" }` takes any. The node needs the routes of flow runs
   * (`App::routes(cicada_actors::flow_routes)`); one without them answers with a `NotFoundError`.
   *
   * ```ts
   * const run = cicada.flow(onboarding, "user-42");
   * await run.start({ email: "a@example.com" });
   * await run.signal("approval", true);
   * const outcome = await run.result({ timeoutMs: 60_000 });
   * ```
   */
  flow<Input, Output, S extends Signals>(flow: FlowRef<Input, Output, S>, key: string): FlowRun<Input, Output, S> {
    const client = { http: this.#http, sendAttempts: this.#sendAttempts, retryDelayMs: this.#retryDelayMs };
    return new FlowRun(client, flow, key);
  }

  /**
   * One agent run of the stock type `cicada.agent-run`: a {@link flow} run with four more calls, `stop`, `transcript`,
   * `files` and `download`. The node needs the type hosted by a runner for a start, and no catalog for the rest.
   *
   * ```ts
   * const run = cicada.agentRun("scan-42");
   * await run.start({ author: { id: "app" }, spec: { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan"] } } });
   * for await (const event of run.transcript()) console.log(event.seq, event.kind);
   * const outcome = await run.result({ timeoutMs: 600_000 });
   * if (outcome.status === "done") console.log(outcome.output.outcome, await (await run.download("report.json"))?.text());
   * ```
   */
  agentRun(key: string): AgentRunHandle {
    return new AgentRunHandle({ http: this.#http, sendAttempts: this.#sendAttempts, retryDelayMs: this.#retryDelayMs }, key);
  }

  // ---- messages ----

  /**
   * Sends a message. It is safe to repeat: every try has the same id, so the message is delivered once even when an
   * answer was lost. To try again later yourself, pass the same `id`. An actor that does not
   * exist is a `NotFoundError`, unless its type has a first state (`createOnSend`): then the message creates it.
   */
  async send<M extends Messages = Messages, Name extends keyof M & string = keyof M & string>(
    actor: ActorRef<unknown, M> | string,
    type: Name,
    ...rest: PayloadAnd<SendOptions, M[Name]>
  ): Promise<Receipt> {
    const [payload, options = {}] = rest as [M[Name]?, SendOptions?];
    const path = `${actorPath(actor)}/messages`;
    const id = options.id ?? crypto.randomUUID();
    const body = sendRequest(id, type, payload, options);
    const answer = await repeated(this.#sendAttempts, this.#retryDelayMs, () =>
      this.#http.request("POST", path, { body, expect: [202, 200] }),
    );
    return { ...receipt(answer), duplicate: answer.status === 200 };
  }

  /**
   * Sends a message and waits until it ended: {@link send}, then {@link waitOutcome}. `timeoutMs` is for the wait after
   * the send. When it runs out the message stays: wait again with the id, which the `WaitTimeoutError` names.
   *
   * `signal` does not end a send that is under way. An abort during or after it rejects with the signal's reason, which
   * does not have the id: the message may have been sent. Pass an `id` of your own to find it again. A send that itself
   * fails rejects with its own error, also after an abort.
   */
  async sendAndWait<M extends Messages = Messages, Name extends keyof M & string = keyof M & string>(
    actor: ActorRef<unknown, M> | string,
    type: Name,
    ...rest: PayloadAnd<SendOptions & WaitOptions, M[Name]>
  ): Promise<Outcome | null> {
    const [, options = {}] = rest as [M[Name]?, (SendOptions & WaitOptions)?];
    options.signal?.throwIfAborted();
    const { id } = await this.send(actor, type, ...(rest as PayloadAnd<SendOptions, M[Name]>));
    return this.waitOutcome(id, options);
  }

  /** A message and where it is, or null for an id that is unknown or whose record is gone. */
  async message(id: string): Promise<wire.MessageStatusView | null> {
    return this.#read(messagePath(id), "no-such-message");
  }

  /** Cancels a message that waits. One that runs or has ended is left alone, and the result says so. */
  async cancel(id: string): Promise<CancelResult> {
    try {
      return (await this.#act("POST", `${messagePath(id)}/cancel`, "no-such-message")) ? "cancelled" : "notFound";
    } catch (error) {
      if (isProblem(error, ConflictError, "message-running")) return "running";
      if (isProblem(error, ConflictError, "message-finished")) return "finished";
      throw error;
    }
  }

  /**
   * Sends a failed or cancelled message again, as a new message with its own id and the same sender. Null when there is
   * no record of it; a `ConflictError` when it is not failed or cancelled. An actor that is gone is a `NotFoundError`,
   * unless its type has a first state (`createOnSend`): then the retry creates it.
   */
  async retry(id: string): Promise<Receipt | null> {
    const answer = await this.#find("POST", `${messagePath(id)}/retry`, "no-such-message", { expect: [202] });
    return answer && { ...receipt(answer), duplicate: false };
  }

  /** Makes a waiting message due now. Null when there is no record of it; a `ConflictError` when it runs or ended. */
  async deliverNow(id: string): Promise<wire.MessageView | null> {
    const answer = await this.#find("POST", `${messagePath(id)}/deliver-now`, "no-such-message");
    return answer && decode(answer);
  }

  /** The messages that wait or run, actor by actor, or with `overdue` the longest overdue first. */
  messages(filter: MessageFilter = {}): Listing<wire.MessageView> {
    const { prefix, messageType, correlationId, overdue, limit } = filter;
    refuseEmpty({ messageType, correlationId });
    const query = { prefix, messageType, correlationId, overdue, limit };
    return this.#list<wire.MessageView, Page<wire.MessageView>>("/messages", query, (_, page) => {
      const taken = page.items.every(message => fits(filter, message)) && (!overdue || isOverdue(page.items));
      if (!taken) throw ignoredFilter();
    });
  }

  /** The messages that ended and whose record is still kept. */
  outcomes(filter: OutcomeFilter = {}): Listing<wire.OutcomeView> {
    const { actor, prefix, status, since, until, handled, messageType, errorContains, node } = filter;
    const { correlationId, order, limit } = filter;
    refuseEmpty({ until, messageType, errorContains, node, correlationId });
    const address = actor === undefined ? undefined : addressOf(actor);
    const times = { since: since && instant(since), until: until && instant(until) };
    const what = { address, prefix, status, ...times, handled, messageType, errorContains, node, correlationId };
    const query = { ...what, order, limit };
    return this.#list<wire.OutcomeView, Page<wire.OutcomeView>>("/outcomes", query, (_, page) => {
      // An older node ignores the address and lists every actor.
      if (address !== undefined && page.items.some(outcome => outcome.actor !== address)) {
        throw new ResponseError(`The node ignored the address ${address}; upgrade it to 0.41.0 or later`);
      }
      const taken = page.items.every(outcome =>
        fits(filter, outcome.message)
        && (!errorContains || outcome.error?.includes(errorContains))
        && (!node || outcome.node === node)
        // An older node writes no `retriedBy`, a newer one always, null for none.
        && (handled === undefined
          || (outcome.retriedBy !== undefined && handled === Boolean(outcome.retriedBy ?? outcome.dismissedAt)))
        && (!times.until || !(Date.parse(outcome.finishedAt) > Date.parse(times.until))));
      if (!taken) throw ignoredFilter();
    });
  }

  /** The messages that the turn which handled a message sent, one level down. A `NotFoundError` for an unknown id. */
  caused(id: string, { limit }: PageOptions = {}): Listing<wire.MessageStatusView> {
    return this.#list(`${messagePath(id)}/caused`, { limit });
  }

  /**
   * Cancels the waiting messages that `selection` names, at most 1000 per call: `more` is true when the filter has more
   * to give, so call again. A message that runs or ended is left alone.
   */
  async bulkCancel(selection: MessageSelection): Promise<wire.BulkResponse> {
    refuseLost("bulkCancel", selection, ["ids", "prefix", "messageType"]);
    return decode(await this.#http.request("POST", "/messages/bulk-cancel", { body: selection }));
  }

  /**
   * Sends messages again, at most 1000 per call, and with a filter for at most 5 seconds. A filter takes the open
   * failures only, those that were neither retried nor dismissed: `outcomes({ ...filter, status: "failed", handled:
   * false })` lists them, and calling again while `more` is true does not send one twice. With `ids` it also takes
   * cancelled and dismissed messages, and each call sends another copy of each, whether it was sent again or not.
   */
  async bulkRetry(selection: FailureSelection): Promise<wire.BulkResponse> {
    return decode(await this.#http.request("POST", "/messages/bulk-retry", { body: failuresRequest("bulkRetry", selection) }));
  }

  /**
   * Marks failures as seen that nobody will retry, at most 1000 per call: they are no open failures any more, and a
   * `bulkRetry` with a filter skips them. Nothing is deleted, and `retry` with the id still sends one again. A message
   * that did not fail or was dismissed before is skipped and not counted in `affected`.
   */
  async bulkDismiss(selection: FailureSelection): Promise<wire.BulkResponse> {
    return decode(await this.#http.request("POST", "/messages/bulk-dismiss", { body: failuresRequest("bulkDismiss", selection) }));
  }

  /**
   * Has the actor `watcher` told when a message to `target` fails, and when that actor goes away. `target` is an actor;
   * or the start of type names such as `billing`, or `*`, which tell of failures only. False when it was watched already.
   * The type of the watcher must have the messages `Failed` and `Stopped`; one that has not is an `InvalidError`.
   */
  async watch(watcher: ActorRef | string, target: ActorRef | string): Promise<boolean> {
    const body: wire.WatchRequest = { watcher: addressOf(watcher), target: watchTarget(target) };
    const answer = await this.#http.request("PUT", "/watches", { body, expect: [201, 200] });
    decode<wire.WatchView>(answer);
    return answer.status === 201;
  }

  // ---- waiting ----

  /**
   * Waits until a message ended, and gives it: a message that failed is an answer here, with its `error`, not an error
   * that is thrown. Null when there is no record of it: the id is unknown, or its retention removed the record at its
   * end. While the node cannot be reached the wait goes on. A `WaitTimeoutError` when the time runs out.
   */
  async waitOutcome(id: string, options: WaitOptions = {}): Promise<Outcome | null> {
    const path = messagePath(id);
    const ended = await waitFor<wire.MessageStatusView>(
      this.#http.timeoutMs,
      `Message ${id} did not end`,
      options,
      limits => this.#read(path, "no-such-message", limits),
      ({ status }) => status !== "pending" && status !== "running",
    );
    return ended as Outcome | null;
  }

  /**
   * Waits until the state of an actor fits `until`, and gives that state. Null when the actor does not exist at a read:
   * it does not wait for one to appear. While the node cannot be reached the wait goes on. A `WaitTimeoutError` when
   * the time runs out.
   */
  async waitState<State = unknown>(
    actor: ActorRef<State> | string,
    until: (state: State) => boolean,
    options: WaitOptions = {},
  ): Promise<State | null> {
    const address = addressOf(actor);
    const read = async (limits: Call): Promise<State | null> => {
      const view = await this.#read<ActorView<State>>(`/actors/${address}`, "no-such-instance", limits);
      return view?.state ?? null;
    };
    return waitFor<State>(this.#http.timeoutMs, `The state of ${address} did not fit`, options, read, until);
  }

  // ---- types, projections, changes, health ----

  /** Every registered type with the JSON Schemas of its state and its messages, and whether it is `paused`. */
  async types(): Promise<wire.TypeView[]> {
    return decode<wire.TypeListView>(await this.#http.request("GET", "/types")).items;
  }

  /** One registered type, or null. */
  async type(name: string): Promise<wire.TypeView | null> {
    return this.#read(`/types/${segment(name, "name of a type")}`, "no-such-type");
  }

  /** Removes a type's registration. False when it is not registered; a `ConflictError` while actors of it exist. */
  async removeType(name: string): Promise<boolean> {
    return this.#act("DELETE", `/types/${segment(name, "name of a type")}`, "no-such-type");
  }

  /**
   * Pauses a whole type: messages wait, and once this resolves no new turn starts on any actor of it, also not on one
   * created later. False when the type is not registered. An `UnavailableError` whose `problem.type` is
   * `urn:cicada:problem:claim-under-way` says that the type is paused too, but that a claim from before the pause hangs,
   * whose turn may still start: pause it again to wait again.
   */
  async pauseType(name: string): Promise<boolean> {
    return this.#act("POST", `/types/${segment(name, "name of a type")}/pause`, "no-such-type");
  }

  /** Resumes a paused type; an actor that was paused by itself stays paused. False when the type is not registered. */
  async resumeType(name: string): Promise<boolean> {
    return this.#act("POST", `/types/${segment(name, "name of a type")}/resume`, "no-such-type");
  }

  /**
   * Counts of actors, running turns, pending messages and failures under an address prefix, or of all, and the oldest due
   * message: in total and per type in `types`. The node reads every row under the prefix for it. A `ResponseError` from
   * a node before 0.42.0, which does not have these counts.
   */
  async stats({ prefix }: { prefix?: string } = {}): Promise<wire.StatsView> {
    const stats = decode<wire.StatsView>(await this.#http.request("GET", "/stats", { query: search({ prefix }) }));
    // An older node leaves counts out, and what is missing would read as nothing to worry about.
    if (!Array.isArray(stats.types)) {
      throw new ResponseError("The node does not count per type; upgrade it to 0.42.0 or later");
    }
    return stats;
  }

  /**
   * The rows of a projection. A `NotFoundError` when the node has no such projection; a `ConflictError` when a new
   * version of it completed between two pages: read again from the first.
   */
  rows<R = unknown>(projection: string, options: RowsFilter = {}): Listing<Row<R>, RowsPage<R>> {
    const { filter, order, limit } = options;
    const path = `/projections/${segment(projection, "name of a projection")}`;
    return this.#list(path, { filter: pairs(filter), order, limit });
  }

  /**
   * Follows the changes of actors, those with the address prefix `prefix` or all: a loop over hints of what to read
   * again. It connects again by itself, and each connection starts with a `resync`, as the node keeps no history. The
   * first connection throws when it fails. `signal` ends the loop without an error, and so does a `break`.
   */
  changes({ prefix, signal }: { prefix?: string; signal?: AbortSignal | undefined } = {}): AsyncIterable<Change> {
    return followChanges(this.#http, search({ prefix }), signal);
  }

  /**
   * The node that answers: its version, the operations it serves, its settings, and the scopes and the name of this
   * client's token. It answers while the store is away too. Behind a load balancer the next call may reach another node.
   */
  async node(): Promise<wire.ServingNodeView> {
    return decode(await this.#http.request("GET", "/node"));
  }

  /** True when the node runs and reaches its store, false when it says it does not. */
  async health(): Promise<boolean> {
    try {
      await this.#http.request("GET", "/health");
      return true;
    } catch (error) {
      if (error instanceof UnavailableError && error.status === 503) return false;
      throw error;
    }
  }

  // ---- shared ----

  /** The answer, or null for the API's own 404 of the kind `absent`. A 404 of anything else, a wrong URL, throws. */
  async #find(method: string, path: string, absent: string, call: Call = {}): Promise<Answer | null> {
    try {
      return await this.#http.request(method, path, call);
    } catch (error) {
      if (isProblem(error, NotFoundError, absent)) return null;
      throw error;
    }
  }

  async #read<T>(path: string, absent: string, call?: Call): Promise<T | null> {
    const answer = await this.#find("GET", path, absent, call);
    return answer && decode<T>(answer);
  }

  async #act(method: string, path: string, absent: string): Promise<boolean> {
    return (await this.#find(method, path, absent, { expect: [204] })) !== null;
  }

  async #bulkActors(call: string, path: string, selection: ActorSelection): Promise<wire.BulkResponse> {
    refuseLost(call, selection, ["actors", "prefix", "labels"]);
    const { actors, prefix, labels } = selection;
    const body = {
      addresses: actors?.map(addressOf),
      prefix,
      labels: labels && Object.fromEntries(labelPairs(call, labels)),
    };
    return decode(await this.#http.request("POST", path, { body }));
  }

  #listActors<T>(path: string, { prefix, labels, paused, limit }: ActorFilter): Listing<T> {
    const label = pairs(labels);
    return this.#list(path, { prefix, label, paused, limit }, ({ headers }) => {
      // An older node ignores the filter and lists every actor: not something to loop over and delete.
      if (label.length > 0 && headers.get("cicada-label-filter") !== "applied") {
        throw new ResponseError("The node ignored the label filter; upgrade it to 0.34.0 or later");
      }
      if (paused !== undefined && headers.get("cicada-paused-filter") !== "applied") {
        throw new ResponseError("The node ignored the filter `paused`; upgrade it to 0.42.0 or later");
      }
    });
  }

  #list<T, P extends Page<T>>(path: string, query: Query, check?: (answer: Answer, page: P) => void): Listing<T, P> {
    return new Listing<T, P>(async cursor => {
      const answer = await this.#http.request("GET", path, { query: search({ ...query, cursor }) });
      const page = decode<P>(answer);
      if (!Array.isArray(page.items)) throw new ResponseError(`GET ${path} answered no page`);
      check?.(answer, page);
      return { ...page, next: page.next ?? null };
    });
  }
}

function pairs(values: Record<string, string> = {}): string[] {
  return Object.entries(values).map(([name, value]) => `${name}=${value}`);
}

function actorPath(actor: ActorRef | string): string {
  return `/actors/${addressOf(actor)}`;
}

function messagePath(id: string): string {
  return `/messages/${segment(id, "id of a message")}`;
}

/** True when `message` is of the type and the correlation id that `filter` asks for, if any. */
function fits({ messageType, correlationId }: MessageFilter, message: wire.MessageView): boolean {
  return (!messageType || message.type === messageType) && (!correlationId || message.correlationId === correlationId);
}

/** Whether `messages` can be a page of overdue ones: one of each actor, by its time and then by the actor. */
function isOverdue(messages: readonly wire.MessageView[]): boolean {
  return new Set(messages.map(message => message.to)).size === messages.length
    && messages.every((message, i) => {
      const before = messages[i - 1];
      // A `Date` has no microseconds, so of two times in one millisecond only equal texts tell the order.
      return !before || !(Date.parse(before.deliverAt) > Date.parse(message.deliverAt)
        || (before.deliverAt === message.deliverAt && before.to > message.to));
    });
}

/** Refuses an empty text in `filters`: left out of the query, as elsewhere, it would list everything. */
function refuseEmpty(filters: Record<string, unknown>): void {
  for (const [name, value] of Object.entries(filters)) {
    if (value === "") throw new TypeError(`The filter ${name} is empty: leave it out to list all`);
  }
}

/** The body of a bulk call on failures. The node refuses an empty filter. */
function failuresRequest(call: string, selection: FailureSelection): wire.BulkFailuresRequest {
  refuseLost(call, selection, ["ids", "actor", "prefix", "messageType", "errorContains", "since", "until"]);
  const { ids, actor, prefix, messageType, errorContains, since, until } = selection;
  return {
    ids: ids && [...ids],
    address: actor && addressOf(actor),
    prefix,
    messageType,
    errorContains,
    since: since && instant(since),
    until: until && instant(until),
  };
}

/** An answer with an item that its filter leaves out: an older node ignores a filter it does not know. */
function ignoredFilter(): ResponseError {
  return new ResponseError("The node ignored a filter; upgrade it to 0.42.0 or later");
}

function receipt(answer: Answer): Omit<Receipt, "duplicate"> {
  const { id, deliverAt } = decode<wire.SendResponse>(answer);
  return { id, deliverAt: deliverAt ?? null };
}
