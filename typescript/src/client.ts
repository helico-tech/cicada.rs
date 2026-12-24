import { type ActorRef, addressOf, type Messages, segment } from "./address.ts";
import { type Duration, isoDuration } from "./duration.ts";
import {
  ConflictError,
  ConnectionError,
  isUnavailable,
  NotFoundError,
  ResponseError,
  UnavailableError,
  WaitTimeoutError,
} from "./errors.ts";
import { type Change, followChanges } from "./events.ts";
import { type Answer, type Call, decode, Http } from "./http.ts";
import { pause } from "./pause.ts";
import type * as wire from "./wire.gen.ts";

/** The time the last read of a wait may take, at the deadline: enough for a node that answers at all. */
const LAST_READ_MS = 2_000;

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

/** What a create can carry besides the state. An actor that exists already keeps its own. */
export interface CreateOptions {
  /** Labels to list actors by. */
  labels?: Record<string, string>;
  /** The id of the one node or worker that may run its turns. */
  pinnedTo?: string;
}

/** When a message is tried again after its handler failed. */
export interface RetryPolicy {
  /** Runs of the handler in all, the first included: 1 to 100. */
  maxAttempts: number;
  /** The pause before each retry. `factor` is 2 by default. */
  backoff:
    | { kind: "exponential"; initial: Duration; factor?: number; max: Duration }
    | { kind: "fixed"; delay: Duration };
}

/** How long the record of a finished message stays. */
export type Keep = { kind: "remove" } | { kind: "for"; age: Duration } | { kind: "last"; count: number };

/** How long the record of a message stays, by how it ended; the node's own setting where absent. */
export interface Retention {
  done?: Keep;
  failed?: Keep;
}

/** What a send can carry besides the payload. */
export interface SendOptions {
  /** The id, by which the node knows a repeated send. The client makes one when absent. */
  id?: string;
  /** Deliver after this long; not together with `deliverAt`. */
  delay?: Duration;
  /** Deliver at this time: a `Date`, or ISO-8601 text. */
  deliverAt?: Date | string;
  /** Passed through to the handler. */
  correlationId?: string;
  /** Passed through to the handler. */
  headers?: Record<string, string>;
  retry?: RetryPolicy;
  retention?: Retention;
}

/** The last arguments of a send. The payload may be left out where `{}` is one: the node takes that then. */
export type PayloadAnd<Options, Payload> = {} extends Payload
  ? [payload?: Payload, options?: Options]
  : [payload: Payload, options?: Options];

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
}

/** Which messages to list. */
export interface MessageFilter extends PageOptions {
  /** The start of the actor's address. */
  prefix?: string;
}

/** Which outcomes to list. */
export interface OutcomeFilter extends MessageFilter {
  status?: Outcome["status"];
  /** Only messages that ended at or after this time. */
  since?: Date | string;
}

/** Which rows of a projection to read. */
export interface RowsFilter extends PageOptions {
  /** Only rows with these values, by field; the projection says which fields it can filter on. */
  filter?: Record<string, string>;
  /** `asc` by default. */
  order?: "asc" | "desc";
}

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

  /** A client of the node whose API is at `url`. It connects with the first call. */
  constructor(url: string, options: CicadaOptions = {}) {
    this.#http = new Http(url, options.token, options.timeoutMs ?? 10_000, options.fetch ?? fetch);
    this.#sendAttempts = options.sendAttempts ?? 3;
    this.#retryDelayMs = options.retryDelayMs ?? 200;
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

  // ---- messages ----

  /**
   * Sends a message. It is safe to repeat: every try has the same id, so the message is delivered once even when an
   * answer was lost. To try again later yourself, pass the same `id`. A send does not create its actor: that is a
   * `NotFoundError`.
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
    for (let attempt = 1; ; attempt++) {
      try {
        const answer = await this.#http.request("POST", path, { body, expect: [202, 200] });
        return { ...receipt(answer), duplicate: answer.status === 200 };
      } catch (error) {
        const again =
          error instanceof ConnectionError || (error instanceof UnavailableError && error.status === 503);
        if (!again || !(attempt < this.#sendAttempts)) throw error;
      }
      await pause(this.#retryDelayMs * 2 ** (attempt - 1));
    }
  }

  /**
   * Sends a message and waits until it ended: {@link send}, then {@link waitOutcome}. `timeoutMs` is for the wait after
   * the send. When it runs out the message stays: wait again with the id, which the `WaitTimeoutError` names.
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
   * Sends a failed or cancelled message again, as a new message with its own id. Null when there is no record of it; a
   * `ConflictError` when it is not failed or cancelled.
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

  /** The messages that wait or run, actor by actor. */
  messages({ prefix, limit }: MessageFilter = {}): Listing<wire.MessageView> {
    return this.#list("/messages", { prefix, limit });
  }

  /** The messages that ended and whose record is still kept. */
  outcomes({ prefix, status, since, limit }: OutcomeFilter = {}): Listing<wire.OutcomeView> {
    return this.#list("/outcomes", { prefix, status, since: since && instant(since), limit });
  }

  /**
   * Has the actor `watcher` told when a message to `target` fails, and when that actor goes away. `target` is an actor,
   * the start of type names such as `billing`, or `*`. False when it was watched already. The type of the watcher must
   * have the messages `Failed` and `Stopped`; one that has not is an `InvalidError`.
   */
  async watch(watcher: ActorRef | string, target: ActorRef | string): Promise<boolean> {
    const watched = typeof target === "string" && !target.includes("/") ? target : addressOf(target);
    const body: wire.WatchRequest = { watcher: addressOf(watcher), target: watched };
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
    const ended = await this.#wait<wire.MessageStatusView>(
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
    return this.#wait<State>(`The state of ${address} did not fit`, options, read, until);
  }

  // ---- types, projections, changes, health ----

  /** Every registered type with the JSON Schemas of its state and its messages. */
  async types(): Promise<wire.TypeView[]> {
    return decode<wire.TypeListView>(await this.#http.request("GET", "/types")).items;
  }

  /** One registered type, or null. */
  async type(name: string): Promise<wire.TypeView | null> {
    return this.#read(`/types/${segment(name, "name of a type")}`, "no-such-type");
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

  #listActors<T>(path: string, { prefix, labels, limit }: ActorFilter): Listing<T> {
    const label = pairs(labels);
    return this.#list(path, { prefix, label, limit }, ({ headers }) => {
      // An older node ignores the filter and lists every actor: not something to loop over and delete.
      if (label.length > 0 && headers.get("cicada-label-filter") !== "applied") {
        throw new ResponseError("The node ignored the label filter; upgrade it to 0.34.0 or later");
      }
    });
  }

  #list<T, P extends Page<T>>(path: string, query: Query, check?: (answer: Answer) => void): Listing<T, P> {
    return new Listing<T, P>(async cursor => {
      const answer = await this.#http.request("GET", path, { query: search({ ...query, cursor }) });
      check?.(answer);
      const page = decode<P>(answer);
      if (!Array.isArray(page.items)) throw new ResponseError(`GET ${path} answered no page`);
      return { ...page, next: page.next ?? null };
    });
  }

  /** Reads until `fits` is true of what was read, or nothing was there; for the last time at the deadline. */
  async #wait<T>(
    what: string,
    { timeoutMs = 30_000, signal }: WaitOptions,
    read: (limits: Call) => Promise<T | null>,
    fits: (value: T) => boolean,
  ): Promise<T | null> {
    const deadline = performance.now() + timeoutMs;
    let last: T | undefined;
    let cause: unknown;
    for (let step = 50; ; step = Math.min(step * 2, 1_000)) {
      const left = deadline - performance.now();
      const limit = left > 0 ? left : LAST_READ_MS;
      let value: T | null | undefined;
      try {
        value = await read({ signal, timeoutMs: Math.min(this.#http.timeoutMs, limit) });
        cause = undefined;
      } catch (error) {
        if (!isUnavailable(error)) throw error;
        cause = error;
      }
      if (value === null) return null;
      if (value !== undefined) {
        if (fits(value)) return value;
        last = value;
      }
      // Only a read that began at the deadline has seen all that happened in time.
      if (!(left > 0)) throw new WaitTimeoutError(`${what} within ${timeoutMs} ms`, last, cause);
      await pause(Math.min(step, deadline - performance.now()), signal);
      signal?.throwIfAborted();
    }
  }
}

type Query = Record<string, string | number | readonly string[] | null | undefined>;

/** The query of `values`: a list repeats its name, and what is absent or empty is left out. */
function search(values: Query): URLSearchParams {
  const query = new URLSearchParams();
  for (const [name, value] of Object.entries(values)) {
    for (const one of Array.isArray(value) ? value : [value ?? ""]) if (one !== "") query.append(name, String(one));
  }
  return query;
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

function instant(time: Date | string): string {
  if (typeof time === "string") return time;
  if (Number.isNaN(time.getTime())) throw new TypeError("The time is an invalid Date");
  return time.toISOString();
}

function isProblem(error: unknown, kind: typeof NotFoundError | typeof ConflictError, slug: string): boolean {
  return error instanceof kind && error.problem.type === `urn:cicada:problem:${slug}`;
}

function receipt(answer: Answer): Omit<Receipt, "duplicate"> {
  const { id, deliverAt } = decode<wire.SendResponse>(answer);
  return { id, deliverAt: deliverAt ?? null };
}

/** The body of a send. What is undefined in it is not written. */
function sendRequest(id: string, type: string, payload: unknown, options: SendOptions): wire.SendRequest {
  const { delay, deliverAt, correlationId, headers, retry, retention } = options;
  return {
    id,
    type,
    payload,
    ...(delay !== undefined && { delay: isoDuration(delay) }),
    ...(deliverAt !== undefined && { deliverAt: instant(deliverAt) }),
    ...(correlationId !== undefined && { correlationId }),
    ...(headers && { headers }),
    ...(retry && { retry: { ...retry, backoff: wireBackoff(retry.backoff) } }),
    ...(retention && {
      retention: {
        ...(retention.done && { done: wireKeep(retention.done) }),
        ...(retention.failed && { failed: wireKeep(retention.failed) }),
      },
    }),
  };
}

function wireBackoff(backoff: RetryPolicy["backoff"]): wire.Backoff {
  return backoff.kind === "fixed"
    ? { ...backoff, delay: isoDuration(backoff.delay) }
    : { ...backoff, initial: isoDuration(backoff.initial), max: isoDuration(backoff.max) };
}

function wireKeep(keep: Keep): wire.Keep {
  return keep.kind === "for" ? { ...keep, age: isoDuration(keep.age) } : keep;
}
