import { type ActorRef, addressOf, segment, watchTarget } from "./address.ts";
import type { Listing, Page, PageOptions } from "./client.ts";
import { isProblem, NotFoundError, ResponseError } from "./errors.ts";
import { type ContainerLogEnd, followLog, followProjection, type ProjectionChange } from "./events.ts";
import { type Answer, type Call, decode, type Http, type Query, search } from "./http.ts";
import { instant } from "./send.ts";
import type * as wire from "./wire.ts";

/** What the groups of a {@link Cicada} use of it: its requests and its listings. @internal */
export interface Calls {
  readonly http: Http;
  /** The answer, or null for the API's own 404 of the kind `absent`. */
  find(method: string, path: string, absent: string, call?: Call): Promise<Answer | null>;
  /** The JSON of a GET, or null for the API's own 404 of the kind `absent`. */
  read<T>(path: string, absent: string): Promise<T | null>;
  list<T, P extends Page<T> = Page<T>>(path: string, query: Query): Listing<T, P>;
}

/** Which running turns to list. */
export interface TurnFilter extends PageOptions {
  /** Only the turns that this node holds. */
  node?: string;
  /** The start of the actor's address: `counter/` is one type, `counter/a` a start of the key. */
  prefix?: string;
}

/** Which watches to list. */
export interface WatchFilter extends PageOptions {
  /** Only the watches of this watcher. */
  watcher?: ActorRef | string;
  /** Only the watches stored with exactly this target, as {@link Cicada.watch} takes it. */
  target?: ActorRef | string;
}

/** Which container jobs to list. */
export interface ContainerFilter extends PageOptions {
  /** Only jobs of this type, or of any of these. An empty list is no filter: it gives the jobs of every type. */
  type?: string | readonly string[];
  /** The start of the job's address: `cicada.container/` is one type, `cicada.container/build-` a start of the key. */
  prefix?: string;
  /** Only jobs with all of these labels. */
  labels?: Record<string, string>;
  /** Only jobs of this status, or of any of these. An empty list is no filter: it gives the jobs of every status. */
  status?: wire.ContainerStatus | readonly wire.ContainerStatus[];
  /** Only jobs that were created at or after this time, in whole milliseconds. */
  createdSince?: Date | string;
  /** Only jobs that were created before this time, in whole milliseconds. */
  createdUntil?: Date | string;
  /** `desc`, the jobs that were created last first, by default; `asc` for the oldest first. */
  order?: "asc" | "desc";
}

/** One page of the list of container jobs. */
export interface ContainersPage extends Page<wire.ContainerSummaryView> {
  /** False while the node still builds the list, after an upgrade or its first start, so that jobs may be missing. */
  complete: boolean;
}

/** Which lines of a log to read. */
export interface ContainerLogOptions {
  /** The lines after this position: the `next` or `position` of a page, or the `position` of a line. */
  cursor?: string;
  /** Start this many lines before the end, 1 to 1000. Not with `cursor` or `limit`. */
  tail?: number;
  /** At most this many lines, 1 to 1000; 1000 by default. */
  limit?: number;
}

/** Which lines of a log to follow. */
export interface FollowLogOptions extends Pick<ContainerLogOptions, "cursor" | "tail"> {
  /** Ends the reading. */
  signal?: AbortSignal;
}

/** How to download a file. */
export interface DownloadOptions {
  /** Ends the download, also while its body is read. */
  signal?: AbortSignal;
}

/** The nodes that run actors, as `cicada.nodes`. */
export class Nodes {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /** Every node with its status and the number of its running turns. */
  async list(): Promise<wire.NodeView[]> {
    return decode<wire.NodeListView>(await this.#calls.http.request("GET", "/nodes")).items;
  }

  /** One node with its status and its running turns, or null when no node has that id. */
  async get(id: string): Promise<wire.NodeDetailView | null> {
    return this.#calls.read(`/nodes/${segment(id, "id of a node")}`, "no-such-node");
  }
}

/** The workers that lease turns over HTTP, as `cicada.workers`. */
export class Workers {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /** Every worker that asked for leases, with its status and the number of its running turns. */
  async list(): Promise<wire.WorkerView[]> {
    return decode<wire.WorkerListView>(await this.#calls.http.request("GET", "/workers")).items;
  }

  /**
   * One worker with what it says about itself and its running turns, or null when no worker with that id asked for
   * leases in the last day.
   */
  async get(id: string): Promise<wire.WorkerDetailView | null> {
    return this.#calls.read(`/workers/${segment(id, "id of a worker")}`, "no-such-worker");
  }
}

/** The turns that run now, as `cicada.turns`. */
export class Turns {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /** The turns that run now, of one node or under a prefix. */
  list({ node, prefix, limit }: TurnFilter = {}): Listing<wire.RunningTurnView> {
    return this.#calls.list("/turns", { node, prefix, limit });
  }

  /** The turn that runs now on an actor, or null when none does, or the actor does not exist. */
  async get(actor: ActorRef | string): Promise<wire.RunningTurnView | null> {
    return this.#calls.read(`${turnPath(actor)}`, "no-running-turn");
  }

  /**
   * Asks the node that runs a turn to cancel it; the turn ends within one heartbeat. False when no turn runs on the
   * actor.
   */
  async cancel(actor: ActorRef | string): Promise<boolean> {
    return (await this.#calls.find("POST", `${turnPath(actor)}/cancel`, "no-running-turn", { expect: [202] })) !== null;
  }
}

/**
 * The container jobs of every type, as `cicada.containers`. The node needs the container routes, and for the list
 * `App::project(cicada_containers::ContainerJobs)`; `cicada-server` has both.
 */
export class Containers {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /**
   * The jobs, those that were created last first, without their request. The list can be a moment behind. A
   * `NotFoundError` when the node keeps no list; a `ConflictError` when a new version of it completed between two
   * pages: read again from the first.
   *
   * ```ts
   * for await (const job of cicada.containers.list({ status: ["failed", "timedOut"] })) {
   *   console.log(job.address, job.code);
   * }
   * ```
   */
  list(filter: ContainerFilter = {}): Listing<wire.ContainerSummaryView, ContainersPage> {
    const { type, prefix, labels = {}, status, createdSince, createdUntil, order, limit } = filter;
    return this.#calls.list("/containers", {
      type,
      prefix,
      label: Object.entries(labels).map(([name, value]) => `${name}=${value}`),
      status,
      createdSince: createdSince && instant(createdSince),
      createdUntil: createdUntil && instant(createdUntil),
      order,
      limit,
    });
  }

  /** One job with its end and where the node reads its log, or null when there is no such job. */
  async get(job: ActorRef | string): Promise<wire.ContainerView | null> {
    return this.#calls.read(`/containers/${addressOf(job)}`, "no-such-instance");
  }

  /**
   * One page of the log of a job, oldest line first, or null when there is no such job and nothing is stored of its
   * log. Its `next` is the `cursor` of the page after it. {@link followLog} gives every line without pages.
   */
  async log(job: ActorRef | string, options: ContainerLogOptions = {}): Promise<wire.ContainerLogPage | null> {
    const { cursor, tail, limit } = options;
    const query = search({ cursor, tail, limit });
    const answer = await this.#calls.find("GET", `/containers/${addressOf(job)}/log`, "no-such-instance", { query });
    return answer && decode<wire.ContainerLogPage>(answer);
  }

  /**
   * The lines of the log of a job so far, then each new one until the job has ended. A lost connection is opened again
   * after the last line, so none is lost or comes twice, also when another node answers. Only a line that Docker
   * stamped more than a second before the lines around it is missed then. After a `tail`, and where the stored lines
   * end, a line stamped in an earlier second than the first line read there is missed too, also without a new
   * connection. The first connection rejects with what is wrong: a `NotFoundError` when there is no such job.
   *
   * ```ts
   * for await (const line of cicada.containers.followLog("cicada.container/build-42", { tail: 100 })) {
   *   console.log(line.text);
   * }
   * ```
   *
   * The generator returns how the job ended, which a `for await` leaves out: {@link get} has it too.
   */
  followLog(
    job: ActorRef | string,
    options: FollowLogOptions = {},
  ): AsyncGenerator<wire.ContainerLogLine, ContainerLogEnd | undefined, undefined> {
    const { cursor, tail, signal } = options;
    return followLog(this.#calls.http, `/containers/${addressOf(job)}/log/stream`, search({ cursor, tail }), signal);
  }

  /**
   * The files that a job left in the output store of the node, by path, or null when there is no such job and nothing
   * is stored of it. They are stored at the end of the job: `complete` is false before it. `stored` is false when no
   * files of the job are kept.
   */
  async files(job: ActorRef | string): Promise<wire.ContainerFileListView | null> {
    return this.#calls.read(`/containers/${addressOf(job)}/files`, "no-such-instance");
  }

  /**
   * Opens the stored file of a job at `path`, one of {@link files}, or gives null when the node has no such file or
   * job. The answer is that of `fetch`, with its body still to be read: `await file.text()`,
   * `await file.arrayBuffer()`, or `file.body` for a large file. Reading it rejects when the file breaks off. `timeoutMs`
   * of the client is the time until the file starts, not that of the whole file.
   *
   * ```ts
   * const report = await cicada.containers.download("ci.build/main", "/out/report.txt");
   * if (report) console.log(await report.text());
   * ```
   */
  async download(job: ActorRef | string, path: string, options: DownloadOptions = {}): Promise<Response | null> {
    const from = `/containers/${addressOf(job)}/files/content`;
    try {
      // Not `search`: an empty path is a mistake for the node to refuse.
      return await this.#calls.http.download(from, new URLSearchParams({ path }), options.signal);
    } catch (error) {
      if (isProblem(error, NotFoundError, "no-such-file") || isProblem(error, NotFoundError, "no-such-instance")) {
        return null;
      }
      throw error;
    }
  }
}

/** The projections that the node declares, as `cicada.projections`. Their rows are {@link Cicada.rows}. */
export class Projections {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /** Every projection that the node declares, with its state and the version that reads serve. */
  async list(): Promise<wire.ProjectionView[]> {
    return decode<wire.ProjectionListView>(await this.#calls.http.request("GET", "/projections")).items;
  }

  /**
   * Every projection that is stored and that this node does not declare, with its versions. {@link remove} takes one out
   * once no other node declares it either. A `ResponseError` from a node before 0.42.0, which does not say.
   */
  async undeclared(): Promise<wire.StoredProjectionView[]> {
    const { undeclared } = decode<wire.ProjectionListView>(await this.#calls.http.request("GET", "/projections"));
    if (!Array.isArray(undeclared)) {
      throw new ResponseError("The node does not list undeclared projections; upgrade it to 0.42.0 or later");
    }
    return undeclared;
  }

  /** The JSON Schema of a row, with the version it belongs to, or null when the node declares no such projection. */
  async schema(name: string): Promise<wire.ProjectionSchemaView | null> {
    return this.#calls.read(`${projectionPath(name)}/schema`, "no-such-projection");
  }

  /**
   * Removes every stored version of a projection that no node declares any more, with its rows, and gives the number of
   * versions. Null when none is stored; a `ConflictError` while the node declares it.
   */
  async remove(name: string): Promise<number | null> {
    const answer = await this.#calls.find("DELETE", projectionPath(name), "no-such-projection");
    return answer && decode<wire.RemoveProjectionResponse>(answer).versions;
  }

  /**
   * Follows the changes of a projection's rows: a loop over hints of what to read again with {@link Cicada.rows}. It
   * connects again by itself, and each connection starts with a `resync`, as the node keeps no history. The first
   * connection throws when it fails, a `NotFoundError` for a projection that the node does not declare. `signal` ends the
   * loop without an error, and so does a `break`.
   */
  changes(name: string, { signal }: { signal?: AbortSignal | undefined } = {}): AsyncIterable<ProjectionChange> {
    return followProjection(this.#calls.http, `${projectionPath(name)}/changes`, signal);
  }
}

/** The watches that tell an actor of failures and endings, as `cicada.watches`. Set one with {@link Cicada.watch}. */
export class Watches {
  readonly #calls: Calls;

  /** @internal */
  constructor(calls: Calls) {
    this.#calls = calls;
  }

  /** The stored watches, in the order of target and watcher: all, or of one watcher and/or one target. */
  list({ watcher, target, limit }: WatchFilter = {}): Listing<wire.WatchView> {
    const query = {
      watcher: watcher === undefined ? undefined : addressOf(watcher),
      target: target === undefined ? undefined : watchTarget(target),
      limit,
    };
    return this.#calls.list("/watches", query);
  }

  /** Removes the watch of `watcher` on `target`, as {@link Cicada.watch} took them. False when it is not stored. */
  async remove(watcher: ActorRef | string, target: ActorRef | string): Promise<boolean> {
    const query = search({ watcher: addressOf(watcher), target: watchTarget(target) });
    return (await this.#calls.find("DELETE", "/watches", "no-such-watch", { query, expect: [204] })) !== null;
  }
}

function turnPath(actor: ActorRef | string): string {
  return `/actors/${addressOf(actor)}/turn`;
}

function projectionPath(name: string): string {
  return `/projections/${segment(name, "name of a projection")}`;
}
