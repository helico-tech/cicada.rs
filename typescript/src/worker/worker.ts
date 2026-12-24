import { CicadaError, isUnavailable } from "../errors.ts";
import { writeJson } from "../json.ts";
import { nanoseconds } from "../duration.ts";
import { LONGEST_TIMER, pause } from "../pause.ts";
import type { ActorDefinition, HandlerEnd } from "./actor.ts";
import { contractHash } from "./canonical.ts";
import { owner as ownerId, type TurnLease, type TurnReport } from "./leases.ts";
import type { RegisteredType, TurnSource } from "./source.ts";

/** The settings of a {@link Worker}. */
export interface WorkerOptions {
  /** Where the turns come from: a `HttpTurnSource`. */
  source: TurnSource;
  /** The id of this worker, which stays the same when it starts again: at most 200 characters. */
  owner: string;
  /** The types it hosts: 1 to 100. */
  actors: readonly ActorDefinition[];
  /** The pause before it asks again when there was no turn; 500 by default. */
  pollIntervalMs?: number;
  /** The longest time a handler may take; 15 minutes by default. */
  maxTurnMs?: number;
  /** How long a handler may take to end once its signal aborted; 5 seconds by default. */
  cancelTimeoutMs?: number;
  /** Told what went wrong and does not stop the worker, such as an error of a handler; `console.error` by default. */
  log?: (text: string, error?: unknown) => void;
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
 * It runs one turn at a time. For more, run more workers, also in one process and with the same owner.
 *
 * ```ts
 * const source = new HttpTurnSource("http://127.0.0.1:8080", { token });
 * const worker = new Worker({ source, owner: "orders-1", actors: [order] });
 * await worker.run(signal);
 * ```
 */
export class Worker {
  readonly #source: TurnSource;
  readonly #owner: string;
  readonly #actors = new Map<string, ActorDefinition>();
  readonly #pollIntervalMs: number;
  readonly #maxTurnMs: number;
  readonly #cancelTimeoutMs: number;
  readonly #log: (text: string, error?: unknown) => void;
  #hashes: Record<string, string> | undefined;
  #running = false;

  constructor(options: WorkerOptions) {
    this.#source = options.source;
    this.#owner = ownerId(options.owner);
    this.#pollIntervalMs = options.pollIntervalMs ?? 500;
    this.#maxTurnMs = options.maxTurnMs ?? 15 * 60_000;
    this.#cancelTimeoutMs = options.cancelTimeoutMs ?? 5_000;
    this.#log = options.log ?? ((text, error) => console.error(text, ...(error === undefined ? [] : [error])));
    for (const ms of [this.#pollIntervalMs, this.#maxTurnMs, this.#cancelTimeoutMs]) {
      if (!(ms > 0 && ms < Infinity)) throw new TypeError(`A time of a worker is more than 0 ms: ${ms}`);
    }
    for (const actor of options.actors) {
      if (this.#actors.has(actor.name)) throw new TypeError(`The worker has the type ${actor.name} twice`);
      this.#actors.set(actor.name, actor);
    }
    if (this.#actors.size < 1 || this.#actors.size > 100) throw new TypeError("A worker hosts 1 to 100 types");
  }

  /**
   * Registers the types, once; {@link run} does it too. Call it first when start-up code creates actors of these types.
   * A type that the node has with another contract is an error, and then none is registered.
   */
  async register(signal?: AbortSignal): Promise<void> {
    if (this.#hashes) return;
    const registered = new Map((await this.#source.types(signal)).map(type => [type.name, type]));
    const hashes: Record<string, string> = {};
    for (const { name, contract } of this.#actors.values()) {
      const hash = await contractHash(writeJson({ type: name, ...contract }));
      hashes[name] = hash;
      const existing = registered.get(name);
      if (!existing || existing.hash === hash) continue;
      // The rule of the registry (ADR 0100), looked at for every type before the first is replaced.
      const version = contract.version ?? 1;
      const baseVersion = contract.baseVersion ?? 0;
      const higher = version > existing.version || baseVersion > existing.baseVersion;
      const lower = version < existing.version || baseVersion < existing.baseVersion;
      if (!higher || lower) throw conflict(name, hash, existing);
    }
    for (const { name, contract } of this.#actors.values()) {
      const hash = hashes[name] ?? "";
      const answer = await this.#source.register(name, contract, signal);
      if (answer.result === "invalidContract") {
        throw new CicadaError(`The node refuses the contract of ${name}: ${answer.reason}`);
      }
      if (answer.result === "conflict") throw conflict(name, hash, answer.existing);
      if (answer.type.hash !== hash) throw conflict(name, hash, answer.type);
    }
    this.#hashes = hashes;
  }

  /**
   * Runs turns until `signal` aborts, and then ends the one it has. A node that cannot be reached is asked again. It
   * rejects when going on has no use: a refused token, a contract that is not the registered one, or an answer that no
   * node gives.
   */
  async run(signal: AbortSignal): Promise<void> {
    let reachable = true;
    await this.#alone(async () => {
      while (!signal.aborted) {
        let ran = false;
        try {
          ran = await this.#one(signal);
          reachable = true;
        } catch (error) {
          if (signal.aborted) return;
          if (!isUnavailable(error)) throw error;
          if (reachable) this.#log("The node gives no turns now; the worker asks again", error);
          reachable = false;
        }
        if (!ran) await pause(this.#pollIntervalMs, signal);
      }
    });
  }

  /** Asks once for a turn and runs it. False when there was none. */
  runOnce(signal: AbortSignal = new AbortController().signal): Promise<boolean> {
    return this.#alone(() => this.#one(signal));
  }

  async #alone<T>(work: () => Promise<T>): Promise<T> {
    if (this.#running) throw new Error("The worker runs already");
    this.#running = true;
    try {
      return await work();
    } finally {
      this.#running = false;
    }
  }

  async #one(shutdown: AbortSignal): Promise<boolean> {
    await this.register(shutdown);
    if (shutdown.aborted) return false;
    const sent = performance.now();
    // Without the signal: a lease that the node gave just then must be given back.
    const answer = await this.#source.lease(this.#owner, this.#hashes ?? {}, 1);
    if (answer.result === "contractMismatch") {
      const found = answer.registered ?? "no contract";
      throw new CicadaError(`The node has ${found} for ${answer.type}, and this worker ${answer.requested}`);
    }
    const [lease, ...more] = answer.leases;
    if (!lease) return false;
    const actor = this.#actors.get(lease.actor.split("/")[0] ?? "");
    const wrong =
      (more.length > 0 && "more turns than asked") ||
      (!actor && `a turn of ${lease.actor}, which this worker does not host`) ||
      (lease.message.to !== lease.actor && `a message to ${lease.message.to} for ${lease.actor}`) ||
      (nanoseconds(lease.ttl) < 2n && `a lease of ${lease.ttl}`);
    if (!actor || wrong) {
      await Promise.all(answer.leases.map(each => this.#release(each)));
      throw new CicadaError(`The node gave ${wrong}`);
    }
    if (shutdown.aborted || performance.now() >= deadline(sent, milliseconds(lease.ttl))) {
      await this.#release(lease);
      return false;
    }
    await this.#turn(actor, lease, sent, shutdown);
    return true;
  }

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
      const work = actor.execute(lease, this.#owner, interrupt.signal).then(end => {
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
      const report = this.#reportOf(end, late);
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
  #reportOf({ report, interruption, at }: HandlerEnd, late: number): TurnReport | undefined {
    const mayRepeat = report.kind === "failed" && report.retryable;
    const why = interruption instanceof TurnInterrupted ? interruption.why : undefined;
    if (why === "cancelled") return { kind: "cancelled" };
    // A handler that never waits holds up the timer too, so the time is looked at as well.
    if (why === "out of time" || (!why && at >= late)) {
      const reason = `The handler took longer than ${this.#maxTurnMs} ms`;
      return { kind: "failed", cause: "timeout", retryable: mayRepeat, reason };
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
