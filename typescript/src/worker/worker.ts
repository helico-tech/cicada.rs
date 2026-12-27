import { hostname } from "node:os";
import { CicadaError, isUnavailable } from "../errors.ts";
import { writeJson } from "../json.ts";
import { nanoseconds } from "../duration.ts";
import { LONGEST_TIMER, pause } from "../pause.ts";
import { version } from "../version.ts";
import type { ActorDefinition, HandlerEnd } from "./actor.ts";
import { contractHash } from "./canonical.ts";
import { owner as ownerId, type RegisteredType, type TurnLease, type TurnReport, type WorkerAbout } from "./leases.ts";
import { HttpTurnSource, type TurnSource } from "./source.ts";

/** The settings of a {@link Worker}. */
export interface WorkerOptions {
  /** The URL of the node's API that gives the turns. */
  server?: string;
  /** Sent to `server` as `Authorization: Bearer <token>`: a token with the scope `worker`, or `operator`. */
  token?: string | undefined;
  /** Where the turns come from, in place of `server` and `token`: a `HttpTurnSource` with settings of its own. */
  source?: TurnSource;
  /**
   * The id of this worker, at most 200 characters; a random one by default. Set one that stays the same when it starts
   * again to pin actors to it, and to know it in the logs and in the node's list of workers.
   */
  owner?: string;
  /** A text shown with this worker in the node's list of workers, such as `scans`; at most 200 characters. */
  label?: string | undefined;
  /** The version of your application, shown in the same list; at most 100 characters. */
  appVersion?: string | undefined;
  /** The types it hosts: 1 to 100, together with the flows. */
  actors?: readonly ActorDefinition[];
  /** The flows it hosts, of `defineFlow`. */
  flows?: readonly ActorDefinition[];
  /** How many turns run at once; 16 by default. */
  concurrency?: number;
  /** The longest pause before it asks again when it got fewer turns than it asked for; 500 by default. */
  pollIntervalMs?: number;
  /** The longest time a handler may take; 15 minutes by default. */
  maxTurnMs?: number;
  /** How long the turns that run at a stop may take to end before their signals abort; 30 seconds by default. */
  shutdownGracePeriodMs?: number;
  /** How long a handler may take to end once its signal aborted; 5 seconds by default. */
  cancelTimeoutMs?: number;
  /** Told at once what goes wrong, such as an error of a handler or a refused token; `console.error` by default. */
  log?: (text: string, error?: unknown) => void;
}

/** The most turns that one request may ask for. */
const LARGEST_BATCH = 100;

/** What a worker says about itself in each request for turns. It is for display, so what a node refuses is left out. */
function about({ label, appVersion }: WorkerOptions, concurrency: number): WorkerAbout {
  const text = (name: string, value: string | undefined, most: number) => {
    if (value === undefined || (value.trim() !== "" && [...value].length <= most && !value.includes("\0"))) return value;
    throw new TypeError(`The ${name} of a worker is a text of at most ${most} characters, not blank and without NUL`);
  };
  const host = hostname();
  return {
    label: text("label", label, 200),
    hostname: host.trim() !== "" && host.length <= 255 ? host : undefined,
    // Bun has `versions.node` too, for the Node it is compatible with.
    runtime: process.versions["bun"] ? `bun ${process.versions["bun"]}` : `node ${process.versions.node}`,
    clientVersion: version,
    appVersion: text("application version", appVersion, 100),
    concurrency: concurrency < 2 ** 32 ? concurrency : undefined,
  };
}

/** Why the signal of a turn aborted. */
type Why = "cancelled" | "lease lost" | "out of time" | "worker stops";

/** The reason of a turn's signal: what `signal.throwIfAborted()` throws in a handler. */
export class TurnInterrupted extends CicadaError {
  readonly why: Why;

  constructor(why: Why) {
    super(`The turn is interrupted: ${why}`);
    this.why = why;
  }
}

/**
 * Hosts actors written in TypeScript: it leases their turns from a node, runs the handlers and reports how they ended.
 * It runs up to `concurrency` turns at once, and never two of one actor.
 *
 * ```ts
 * const worker = new Worker({ server: "http://127.0.0.1:8080", token, actors: [order] });
 * await worker.run(signal);
 * ```
 */
export class Worker {
  readonly #source: TurnSource;
  readonly #owner: string;
  readonly #about: WorkerAbout;
  readonly #actors = new Map<string, ActorDefinition>();
  readonly #concurrency: number;
  readonly #pollIntervalMs: number;
  readonly #maxTurnMs: number;
  readonly #shutdownGracePeriodMs: number;
  readonly #cancelTimeoutMs: number;
  readonly #log: (text: string, error?: unknown) => void;
  #hashes: Record<string, string> | undefined;
  #running = false;
  /** The runs of flows whose code has not ended, also of a turn that was given up. */
  readonly #busy = new Set<string>();

  constructor(options: WorkerOptions) {
    const { server, token, source } = options;
    if (source && (server !== undefined || token !== undefined)) {
      throw new TypeError("A worker has a source, or a server and its token");
    }
    if (!source && !server) throw new TypeError("A worker needs the URL of its server");
    this.#source = source ?? new HttpTurnSource(server ?? "", { token });
    this.#owner = ownerId(options.owner ?? crypto.randomUUID());
    this.#concurrency = options.concurrency ?? 16;
    this.#pollIntervalMs = options.pollIntervalMs ?? 500;
    this.#maxTurnMs = options.maxTurnMs ?? 15 * 60_000;
    this.#shutdownGracePeriodMs = options.shutdownGracePeriodMs ?? 30_000;
    this.#cancelTimeoutMs = options.cancelTimeoutMs ?? 5_000;
    const log = options.log ?? ((text, error) => console.error(text, ...(error === undefined ? [] : [error])));
    this.#log = (text, error) => {
      try {
        log(text, error);
      } catch (cause) {
        // A log that throws must not end the turns.
        console.error(text, cause);
      }
    };
    if (!Number.isInteger(this.#concurrency) || this.#concurrency < 1) {
      throw new TypeError(`The concurrency of a worker is a whole number of at least 1: ${this.#concurrency}`);
    }
    if (!(this.#shutdownGracePeriodMs >= 0 && this.#shutdownGracePeriodMs < Infinity)) {
      throw new TypeError(`The grace period of a worker is at least 0 ms: ${this.#shutdownGracePeriodMs}`);
    }
    for (const ms of [this.#pollIntervalMs, this.#maxTurnMs, this.#cancelTimeoutMs]) {
      if (!(ms > 0 && ms < Infinity)) throw new TypeError(`A time of a worker is more than 0 ms: ${ms}`);
    }
    this.#about = about(options, this.#concurrency);
    for (const actor of [...(options.actors ?? []), ...(options.flows ?? [])]) {
      if (this.#actors.has(actor.type)) throw new TypeError(`The worker has the type ${actor.type} twice`);
      this.#actors.set(actor.type, actor);
    }
    if (this.#actors.size < 1 || this.#actors.size > 100) throw new TypeError("A worker hosts 1 to 100 types");
  }

  /**
   * Registers the types, once; {@link run} does it too. Call it first when start-up code creates actors of these types.
   * A type that the node has with another contract is an error, and then none is registered. A node of the command
   * `dev` takes the contract of this worker instead.
   */
  async register(signal?: AbortSignal): Promise<void> {
    if (this.#hashes) return;
    const { types, replacesContracts } = await this.#source.types(signal);
    const registered = new Map(types.map(type => [type.name, type]));
    const hashes: Record<string, string> = {};
    for (const { type: name, contract } of this.#actors.values()) {
      const hash = await contractHash(writeJson({ type: name, ...contract }));
      hashes[name] = hash;
      const existing = registered.get(name);
      if (replacesContracts || !existing || existing.hash === hash) continue;
      // The rule of the registry (ADR 0100), looked at for every type before the first is replaced.
      const version = contract.version ?? 1;
      const baseVersion = contract.baseVersion ?? 0;
      const higher = version > existing.version || baseVersion > existing.baseVersion;
      const lower = version < existing.version || baseVersion < existing.baseVersion;
      if (!higher || lower) throw conflict(name, hash, existing);
    }
    for (const { type: name, contract } of this.#actors.values()) {
      const hash = hashes[name] ?? "";
      const answer = await this.#source.register(name, contract, signal);
      // A node that replaces contracts has a reason of its own: it hosts the type itself.
      if (answer.result === "invalidContract" || (answer.result === "conflict" && replacesContracts)) {
        throw new CicadaError(`The node refuses the contract of ${name}: ${answer.reason}`);
      }
      if (answer.result === "conflict") throw conflict(name, hash, answer.existing);
      if (answer.type.hash !== hash) throw conflict(name, hash, answer.type);
    }
    this.#hashes = hashes;
  }

  /**
   * Runs turns until `signal` aborts. It then takes no new ones, and the turns that run have the grace period to end
   * before they are interrupted. A node that cannot be reached is asked again.
   *
   * It rejects when going on has no use: a refused token, a contract that is not the registered one, or an answer that
   * no node gives. Its turns end first, as at a stop; the log has the error at once.
   */
  async run(signal: AbortSignal): Promise<void> {
    let reachable = true;
    await this.#serve(signal, async turns => {
      while (!signal.aborted) {
        const changed = turns.changed();
        const free = Math.min(this.#concurrency - turns.running.size, LARGEST_BATCH);
        let started = 0;
        if (free > 0) {
          try {
            started = await this.#lease(free, signal, turns);
            reachable = true;
          } catch (error) {
            if (signal.aborted) return;
            if (!isUnavailable(error)) {
              // Now, as the call rejects only when the running turns have ended.
              this.#log(`The worker ${this.#owner} stops, once its turns have ended`, error);
              throw error;
            }
            if (reachable) this.#log("The node gives no turns now; the worker asks again", error);
            reachable = false;
          }
        }
        // After a full batch more may be due.
        if (started === 0 || started < free) await pause(this.#pollIntervalMs, changed);
      }
    });
  }

  /**
   * Asks for one turn and runs it; it asks again for one, as long as the node gives only leases of runs that are held
   * back. False when there was none. A stop is as in {@link run}.
   */
  runOnce(signal: AbortSignal = new AbortController().signal): Promise<boolean> {
    return this.#serve(signal, async turns => {
      const started = await this.#lease(1, signal, turns);
      await turns.ended();
      return started > 0;
    });
  }

  /** Does `work`, which starts turns, and ends when they have ended. No other call may do so meanwhile. */
  async #serve<T>(signal: AbortSignal, work: (turns: Turns) => Promise<T>): Promise<T> {
    if (this.#running) throw new Error("The worker runs already");
    this.#running = true;
    const turns = new Turns(this.#shutdownGracePeriodMs);
    // The grace period counts from the stop, also while a request for turns is under way.
    const stop = () => turns.stop();
    signal.addEventListener("abort", stop);
    try {
      return await work(turns);
    } finally {
      stop();
      await turns.ended();
      signal.removeEventListener("abort", stop);
      this.#running = false;
    }
  }

  /**
   * Asks for at most `limit` turns, starts them and gives their number. A run that is held back would be the first at
   * each call and keep its place from the others: while this worker has its lease, the node gives the next ones.
   */
  async #lease(limit: number, shutdown: AbortSignal, turns: Turns): Promise<number> {
    const held = new Map<string, TurnLease>();
    let started = 0;
    try {
      for (let before = -1; before < held.size && started < limit && !shutdown.aborted; ) {
        before = held.size;
        started += await this.#ask(limit - started, shutdown, turns, held);
      }
      return started;
    } finally {
      await Promise.all(Array.from(held.values(), lease => this.#release(lease)));
    }
  }

  /** Asks once. The leases of runs that are held back go to `held`. */
  async #ask(limit: number, shutdown: AbortSignal, turns: Turns, held: Map<string, TurnLease>): Promise<number> {
    await this.register(shutdown);
    if (shutdown.aborted) return 0;
    const sent = performance.now();
    // Without the signal: a lease that the node gave just then must be given back.
    const answer = await this.#source.lease(this.#owner, this.#hashes ?? {}, limit, undefined, this.#about);
    if (answer.result === "contractMismatch") {
      const found = answer.registered ?? "no contract";
      const why = answer.registered
        ? ": the contract was replaced after this worker started. Start it again with the current code"
        : "";
      throw new CicadaError(`The node has ${found} for ${answer.type}, and this worker ${answer.requested}${why}`);
    }
    const { leases } = answer;
    const wrong = this.#wrong(leases, limit);
    if (wrong) {
      // As a turn that the end waits for, so that the error is not held up by a node that hangs.
      turns.start(async () => void (await Promise.all(leases.map(lease => this.#release(lease)))));
      throw new CicadaError(`The node gave ${wrong}`);
    }
    let started = 0;
    const unused: TurnLease[] = [];
    for (const lease of leases) {
      const actor = this.#actorOf(lease);
      // Looked at for each: the handler of the one before may have held the thread, or stopped the worker.
      const late = shutdown.aborted || performance.now() >= deadline(sent, milliseconds(lease.ttl));
      if (!actor || late || held.has(lease.actor)) {
        unused.push(lease);
        continue;
      }
      if (this.#busy.has(lease.actor)) {
        held.set(lease.actor, lease);
        continue;
      }
      turns.start(interrupt =>
        this.#turn(actor, lease, sent, interrupt).catch(error => {
          this.#log(`The turn of ${lease.actor} for ${lease.message.id} is given up`, error);
        }),
      );
      started++;
    }
    await Promise.all(unused.map(lease => this.#release(lease)));
    return started;
  }

  #actorOf(lease: TurnLease): ActorDefinition | undefined {
    return this.#actors.get(lease.actor.split("/")[0] ?? "");
  }

  /** What is wrong with a batch, if anything: then none of it runs. */
  #wrong(leases: TurnLease[], limit: number): string | undefined {
    if (leases.length > limit) return "more turns than asked";
    const seen = new Set<string>();
    for (const lease of leases) {
      if (!this.#actorOf(lease)) return `a turn of ${lease.actor}, which this worker does not host`;
      if (seen.has(lease.actor)) return `two turns of ${lease.actor} at once`;
      if (lease.message.to !== lease.actor) return `a message to ${lease.message.to} for ${lease.actor}`;
      if (nanoseconds(lease.ttl) < 2n) return `a lease of ${lease.ttl}`;
      seen.add(lease.actor);
    }
    return undefined;
  }

  /** Runs one turn. `shutdown` aborts when the grace period of a stop is over. */
  async #turn(actor: ActorDefinition, lease: TurnLease, sent: number, shutdown: AbortSignal): Promise<void> {
    const name = `The turn of ${lease.actor} for ${lease.message.type} ${lease.message.id}`;
    const interrupt = new AbortController();
    let cancelled = false;
    const stop = (why: Why) => {
      cancelled ||= why === "cancelled";
      interrupt.abort(new TurnInterrupted(why));
    };
    const grant = new Grant(this.#source, lease, sent, stop, error => {
      this.#log(`${name}: its lease was not renewed; the worker keeps trying`, error);
    });
    const stopping = () => stop("worker stops");
    shutdown.addEventListener("abort", stopping);
    const late = performance.now() + this.#maxTurnMs;
    const cancelOvertime = at(late, () => stop("out of time"));
    try {
      // The signal keeps its first reason. A cancel that comes after a stop, while the handler ends, still counts.
      if (actor.replays) this.#busy.add(lease.actor);
      const ran = actor.execute(lease, this.#owner, interrupt.signal, {
        log: this.#log,
        cancelTimeoutMs: this.#cancelTimeoutMs,
      });
      const free = () => void this.#busy.delete(lease.actor);
      ran.then(({ rest }) => (rest ? rest.then(free) : free()), free);
      const work = ran.then(end => {
        return cancelled && end.interruption ? { ...end, interruption: new TurnInterrupted("cancelled") } : end;
      });
      let end = await until(work, interrupt.signal);
      if (!end) {
        // JavaScript cannot stop a handler. The lease is kept for as long as this one may take to stop itself.
        const patience = new AbortController();
        const cancel = at(performance.now() + this.#cancelTimeoutMs, () => patience.abort());
        end = await until(work, AbortSignal.any([grant.lost, patience.signal]));
        cancel();
      }
      if (!grant.live()) return this.#log(`${name} is given up: its lease was lost`, end?.error);
      if (!end) return this.#log(`${name} is given up: the handler does not end after its signal aborted`);
      const report = this.#reportOf(end, late, actor.replays);
      if (!report) return await this.#release(lease);
      if (report.kind === "failed") this.#log(`${name} failed: ${report.reason}`, end.error);
      const why = await this.#complete(lease, grant, report, shutdown);
      if (why) this.#log(`${name} is given up`, why);
    } finally {
      shutdown.removeEventListener("abort", stopping);
      cancelOvertime();
      grant.end();
    }
  }

  /** What to report of a handler that ended; undefined for one that was stopped before its work was done. */
  #reportOf({ report, interruption, at }: HandlerEnd, late: number, replays = false): TurnReport | undefined {
    const mayRepeat = report.kind === "failed" && report.retryable;
    const why = interruption instanceof TurnInterrupted ? interruption.why : undefined;
    if (why === "cancelled") return { kind: "cancelled" };
    // A handler that never waits holds up the timer too, so the time is looked at as well.
    if (why === "out of time" || (!why && at >= late)) {
      const reason = `The handler took longer than ${this.#maxTurnMs} ms`;
      const defaultRetry = report.kind === "failed" ? report.defaultRetry : undefined;
      const retryable = mayRepeat || (replays && report.kind === "returned");
      return { kind: "failed", cause: "timeout", retryable, reason, ...(defaultRetry && { defaultRetry }) };
    }
    // What it threw after the signal is the stop itself. A handler that returned did its work: that is reported.
    return why === "worker stops" && mayRepeat ? undefined : report;
  }

  /** Reports until the node answers, and gives the reason when the turn is given up. */
  async #complete(lease: TurnLease, grant: Grant, first: TurnReport, shutdown: AbortSignal): Promise<unknown> {
    let report = first;
    const budget = performance.now() + grant.ttlMs;
    const over = new AbortController();
    const cancels = [at(budget, () => over.abort())];
    const stopping = () => void cancels.push(at(performance.now() + this.#cancelTimeoutMs, () => over.abort()));
    if (shutdown.aborted) stopping();
    else shutdown.addEventListener("abort", stopping);
    const signal = AbortSignal.any([grant.lost, over.signal]);
    let uncertain: unknown;
    try {
      for (let wait = 50; grant.live() && !signal.aborted && performance.now() < budget; ) {
        try {
          const call = this.#source.complete(lease.actor, lease.epoch, lease.message.id, report, signal);
          const answer = await until(call, signal);
          if (!answer) break;
          if (answer.result === "completed") return undefined;
          // When an answer was lost before, the report was most likely taken then.
          if (answer.result === "leaseLost") return uncertain ? undefined : new CicadaError("Its lease was lost");
          const { failure } = answer;
          const last = report.kind === "failed" && !report.retryable;
          if (last || failure.retryable || failure.cause === "claim-limit") {
            return new CicadaError(`The node refused a report that it must take: ${failure.reason}`);
          }
          report = { kind: "failed", ...failure };
          this.#log(`The node refused the report of ${lease.actor} for ${lease.message.id}: ${failure.reason}`);
        } catch (error) {
          if (signal.aborted) break;
          if (!isUnavailable(error)) return error;
          uncertain = error;
          await pause(wait, signal);
          wait = Math.min(wait * 2, 2_000);
        }
      }
      return uncertain ?? new CicadaError("The node did not answer its report in time");
    } finally {
      shutdown.removeEventListener("abort", stopping);
      for (const cancel of cancels) cancel();
    }
  }

  /** Gives a lease back. When that fails the lease runs out by itself. */
  async #release(lease: TurnLease): Promise<void> {
    await this.#source.release(lease.actor, lease.epoch).catch(() => {});
  }
}

/** The turns of one call of a worker, and their end at a stop. */
class Turns {
  readonly running = new Set<Promise<void>>();
  readonly #graceMs: number;
  readonly #interrupt = new AbortController();
  #change = new AbortController();
  #cancelGrace: (() => void) | undefined;

  constructor(graceMs: number) {
    this.#graceMs = graceMs;
  }

  /** Starts a turn; its signal aborts when the grace period of a stop is over. It must not reject. */
  start(turn: (interrupt: AbortSignal) => Promise<void>): void {
    const running = turn(this.#interrupt.signal).then(() => {
      this.running.delete(running);
      this.#change.abort();
    });
    this.running.add(running);
  }

  /** Aborts when a turn ends or a stop begins after this call. */
  changed(): AbortSignal {
    this.#change = new AbortController();
    return this.#change.signal;
  }

  /** Starts the grace period, once. */
  stop(): void {
    this.#cancelGrace ??= at(performance.now() + this.#graceMs, () => this.#interrupt.abort());
    this.#change.abort();
  }

  /** Waits for every turn that runs now. */
  async ended(): Promise<void> {
    await Promise.all(this.running);
    this.#cancelGrace?.();
  }
}

/** The lease of one turn: it is renewed until {@link end}, and lost at its deadline whatever the renewals do. */
class Grant {
  /** The TTL that the node gave last. */
  ttlMs: number;
  readonly #source: TurnSource;
  readonly #lease: TurnLease;
  readonly #stop: (why: Why) => void;
  readonly #failed: (error: unknown) => void;
  readonly #lost = new AbortController();
  #deadline: number;
  #failing = false;
  #cancelDeadline = () => {};
  #cancelRenewal = () => {};

  constructor(
    source: TurnSource,
    lease: TurnLease,
    sent: number,
    stop: (why: Why) => void,
    failed: (error: unknown) => void,
  ) {
    this.#source = source;
    this.#lease = lease;
    this.#stop = stop;
    this.#failed = failed;
    this.ttlMs = milliseconds(lease.ttl);
    this.#deadline = deadline(sent, this.ttlMs);
    this.#schedule();
  }

  /** Aborts when the lease is lost, and at the end. */
  get lost(): AbortSignal {
    return this.#lost.signal;
  }

  /** Whether the lease still holds. It looks at the clock too: a handler that never waits holds up the timers. */
  live(): boolean {
    if (performance.now() >= this.#deadline) this.#lose();
    return !this.lost.aborted;
  }

  end(): void {
    this.#cancelDeadline();
    this.#cancelRenewal();
    this.#lost.abort();
  }

  #lose(): void {
    if (this.lost.aborted) return;
    this.end();
    this.#stop("lease lost");
  }

  #schedule(): void {
    this.#cancelDeadline();
    this.#cancelDeadline = at(this.#deadline, () => this.#lose());
    const now = performance.now();
    const heartbeat = this.ttlMs / 3;
    this.#renewAt(this.#deadline - now < heartbeat ? now : now + heartbeat);
  }

  #renewAt(time: number): void {
    this.#cancelRenewal = at(time, () => void this.#renew());
  }

  async #renew(): Promise<void> {
    if (!this.live()) return;
    const sent = performance.now();
    try {
      const answer = await this.#source.renew(this.#lease.actor, this.#lease.epoch, this.lost);
      if (!this.live()) return;
      if (answer.result === "leaseLost") return this.#lose();
      if (nanoseconds(answer.ttl) < 2n) throw new CicadaError(`The node gave a lease of ${answer.ttl}`);
      this.ttlMs = milliseconds(answer.ttl);
      this.#deadline = Math.max(this.#deadline, deadline(sent, this.ttlMs));
      this.#failing = false;
      this.#schedule();
      if (answer.cancelRequested) this.#stop("cancelled");
    } catch (error) {
      // Any failure is tried again until the deadline, also a refusal: the lease holds until then.
      if (!this.live()) return;
      if (!this.#failing) this.#failed(error);
      this.#failing = true;
      this.#renewAt(performance.now() + Math.min(this.ttlMs / 12, 1_000));
    }
  }
}

function conflict(name: string, hash: string, { version, hash: registered }: RegisteredType): CicadaError {
  return new CicadaError(
    `The node has ${name} with another contract, version ${version} (${registered}), than this worker (${hash}). ` +
      "Raise the version of the actor to replace it, or give the type another name",
  );
}

function milliseconds(duration: string): number {
  return Number(nanoseconds(duration)) / 1e6;
}

/** When a lease ends for the worker that asked at `sent`: a little before it does for the node. */
function deadline(sent: number, ttlMs: number): number {
  return sent + ttlMs - Math.min(ttlMs / 10, 1_000);
}

/** Calls `then` at `time`, by `performance.now()`, however far away. The result cancels it. */
function at(time: number, then: () => void): () => void {
  const left = () => Math.ceil(time - performance.now());
  const check = () => {
    if (left() > 0) timer = wait();
    else then();
  };
  const wait = () => setTimeout(check, Math.max(0, Math.min(left(), LONGEST_TIMER)));
  let timer = wait();
  return () => clearTimeout(timer);
}

/** What `work` gives, or undefined when `signal` aborts first. */
async function until<T>(work: Promise<T>, signal: AbortSignal): Promise<T | undefined> {
  let stop = () => {};
  const aborted = new Promise<undefined>(resolve => {
    stop = () => resolve(undefined);
    if (signal.aborted) stop();
    signal.addEventListener("abort", stop);
  });
  try {
    return await Promise.race([work, aborted]);
  } finally {
    signal.removeEventListener("abort", stop);
  }
}
