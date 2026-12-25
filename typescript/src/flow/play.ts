// One turn of a flow's code over its journal: the steps replay what is saved, and the first new one decides the turn.
// The texts of the refusals are those of the Rust engine, which `fixtures/flows.json` holds.
import { AsyncLocalStorage } from "node:async_hooks";
import { type ActorRef, addressOf } from "../address.ts";
import { type Duration, isoDuration, nanoseconds } from "../duration.ts";
import { writeJson } from "../json.ts";
import { pause } from "../pause.ts";
import { type CreateOptions, type RetryPolicy, wireRetry } from "../send.ts";
import { type Codec, codecsOf, copy, type Log, PermanentFailure, reasonOf } from "../worker/actor.ts";
import { expected, fieldsOf, retryPolicy, text } from "../worker/leases.ts";
import {
  CONTAINER_TYPE,
  type ContainerEnd,
  type ContainerRun,
  containerEnd,
  containerKey,
  containerState,
  MAX_CONTAINER_ID,
} from "./containers.ts";
import {
  checkedNeeds,
  MAX_POOL_ID,
  type PermitNotice,
  type PlacementAnswer,
  type Pool,
  POOL_RETRY,
  permitNotice,
  placementAnswer,
  poolOf,
  release,
  withdraw,
} from "./pools.ts";
import type { FlowState, JournalEntry, ReplyTo, StoredMessage } from "./state.ts";
import {
  type Call,
  type Cleanup,
  type FlowInterface,
  type FlowOutcome,
  type MainReply,
  type Request,
  StepError,
  type StepOptions,
  type Timeout,
} from "./step.ts";
import { ceil, formatDuration, formatInstant, MAX_DELAY, MAX_INSTANT, parseInstant } from "./time.ts";

const MAX_ENTRIES = 1_000;
const MAX_WAIT_REQUESTS = 100;
const MAX_CALLS = 100;
const MAX_ID_LENGTH = 100;
const MAX_CALLS_ID_LENGTH = MAX_ID_LENGTH - ":99".length;
const MAX_CANCEL_ID_LENGTH = MAX_ID_LENGTH - ":cancel".length;
const MAX_RESULT_DEPTH = 61;
const MAX_ON_CANCEL_DEPTH = MAX_RESULT_DEPTH - 1;

type Entry<Kind extends JournalEntry["kind"]> = Extract<JournalEntry, { kind: Kind }>;
type Send = Entry<"send">;
type Wait = Entry<"wait">;
type Signal = Entry<"signal">;
/** What the code calls: an entry of a request is a send with `reply`, one of a failed step still a step. */
type Kind = "step" | "sleep" | "send" | "request" | "wait" | "signal";

/** What a send does beside its entry. */
export interface Outbox {
  to: ActorRef | string;
  type: string;
  payload: unknown;
  make?: { state: unknown; child: boolean; options: CreateOptions };
  /** The retry policy of the message; the actor type's where absent. */
  retry?: RetryPolicy;
}

/** A retry policy as a node reads it, with ISO-8601 durations. */
export type Policy = ReturnType<typeof retryPolicy>;

/** How one call ended. */
export type Called = { id: string } & ({ result: unknown } | { error: unknown });

/** What a turn does; the first new step decides it. */
export type Decision =
  | { kind: "new"; entry: JournalEntry; outbox?: Outbox }
  /** A request whose run failed goes out once more. */
  | { kind: "again"; entry: Send; outbox: Outbox }
  /** A saved wait goes on until its deadline, or for ever. */
  | { kind: "waiting"; until: bigint }
  | { kind: "parked" }
  | { kind: "close"; entry: Wait; outcome: "received" | "timedOut"; received: string[] }
  | { kind: "signal"; index: number; entry: Signal }
  | { kind: "calls"; called: Called[]; retry: Policy | undefined }
  /** The turn fails for good, and changes nothing. */
  | { kind: "refused"; reason: string }
  /** The turn was interrupted before its work was done: it runs again. */
  | { kind: "interrupted"; error: unknown };

/** Thrown within a step to decide the turn; the code of a flow never sees it. */
class Decided {
  readonly decision: Decision;

  constructor(decision: Decision) {
    this.decision = decision;
  }
}

const decided = (decision: Decision): never => {
  throw new Decided(decision);
};
const refuse = (reason: string): never => decided({ kind: "refused", reason });

/** What the code of a turn starts from. */
export interface PlayOptions {
  /** The address of the run. */
  run: string;
  /** The time of the turn. */
  now: bigint;
  state: FlowState;
  /** The journal the code runs over. In the cleanup it looks into that of the main code too. */
  phase: "main" | "cleanup";
  mayHaveRun: boolean;
  /** The signal of the turn. */
  signal: AbortSignal;
  /** How long a turn that has failed waits for its calls to end. */
  cancelTimeoutMs: number;
  log: Log;
}

// Taken now: a test that mocks the timers must not hold up a flow.
const { setImmediate } = globalThis;
/** Settles when no code that can run now is left. */
const standstill = (): Promise<void> => new Promise(resolve => setImmediate(resolve));
/** Holds the code of a flow whose turn is over. Nothing else holds the promise, so both are collected. */
const never = (): Promise<never> => new Promise(() => {});

/** The play whose call the code runs in, if any. */
const inCall = new AsyncLocalStorage<Play>();
/** What the engine threw into the code, which is no failure of its own. */
const thrownIn = new WeakSet<Error>();
function ours(reason: string): PermanentFailure {
  const error = new PermanentFailure(reason);
  thrownIn.add(error);
  return error;
}

/**
 * What a step gives the code. It knows whether somebody listens: an error that nobody hears must fail the turn, and not
 * end the process, as Node does for a promise that is rejected without a listener.
 */
class StepPromise<T> extends Promise<T> {
  heard = false;

  // What `then` gives is the user's own promise.
  static override get [Symbol.species](): PromiseConstructor {
    return Promise;
  }

  // Also called by `await`, `catch` and `Promise.all`.
  override then<A = T, B = never>(
    ok?: ((value: T) => A | PromiseLike<A>) | null,
    failed?: ((error: unknown) => B | PromiseLike<B>) | null,
  ): Promise<A | B> {
    this.heard = true;
    return super.then(ok, failed);
  }
}

/** One turn of a flow's code. */
export class Play {
  readonly run: string;
  readonly now: bigint;
  readonly state: FlowState;
  readonly journal: JournalEntry[];
  /** The journal of the main code, in a cleanup. */
  readonly main: JournalEntry[] | undefined;
  readonly mayHaveRun: boolean;
  /** The signals that no wait took. */
  signals: { name: string; value: unknown }[];
  /** How many entries the code reached. */
  cursor = 0;
  decision: Decision | undefined;
  readonly #seen = new Map<string, Kind>();
  readonly #again: Set<string>;
  readonly #signal: AbortSignal;
  readonly #cancelTimeoutMs: number;
  readonly #log: Log;
  readonly #stop = new AbortController();
  readonly #callSignal: AbortSignal;
  readonly #settled = Promise.withResolvers<undefined>();
  /** The step that the code called and that gave nothing yet. */
  #open: string | undefined;
  /** The calls of the step that decides the turn. */
  #calls: Promise<unknown> | undefined;
  /** Whether one of them still runs. */
  #calling = false;
  /** The last step that threw into the code. */
  #failed: { what: string; why: string; given: StepPromise<unknown> } | undefined;
  #over = false;
  /** Settles when the calls have ended that still ran when the turn stopped waiting for them. */
  rest: Promise<unknown> | undefined;

  constructor({ run, now, state, phase, mayHaveRun, signal, cancelTimeoutMs, log }: PlayOptions) {
    this.run = run;
    this.now = now;
    this.state = state;
    this.journal = phase === "main" ? state.journal : state.cleanup;
    this.main = phase === "main" ? undefined : state.journal;
    this.mayHaveRun = mayHaveRun;
    this.signals = [...(state.signals ?? [])];
    this.#again = new Set(phase === "main" ? state.replies.filter(r => r.retry).map(r => r.request) : []);
    this.#signal = signal;
    this.#callSignal = AbortSignal.any([signal, this.#stop.signal]);
    this.#cancelTimeoutMs = cancelTimeoutMs;
    this.#log = log;
  }

  get #code(): string {
    return this.main ? "cleanup" : "flow";
  }

  /**
   * Runs the code to its end, or to the step that decides the turn: then the code stays at that step, and no line after
   * it runs. Gives how the code ended, or undefined when the turn is decided.
   */
  async drive<T>(code: () => Promise<T>): Promise<{ output: T } | { error: unknown } | undefined> {
    // While calls run, their end decides: the store must learn what they did.
    const interrupt = () => {
      if (!this.#calls) this.#decide({ kind: "interrupted", error: this.#signal.reason });
    };
    if (this.#signal.aborted) interrupt();
    this.#signal.addEventListener("abort", interrupt);
    try {
      if (this.decision) return undefined;
      const ended = (async () => code())().then(
        output => ({ output }),
        (error: unknown) => ({ error }),
      );
      const end = await Promise.race([this.#settled.promise, ended]);
      const mistake = this.#open === undefined ? this.#unheard() : ` while ${this.#open} still ran`;
      if (end && !this.decision && mistake) {
        const how = "error" in end ? `failed (${whyOf(end.error)})` : "returned";
        const advice = "await each step, and use step.all for work side by side";
        this.#decide({ kind: "refused", reason: `the ${this.#code} ${how}${mistake}: ${advice}` });
      } else if (this.decision) {
        void ended.then(late => {
          if ("error" in late) this.#dropped(`The ${this.#code} of ${this.run}`, "ended", late.error);
        });
      }
      this.#over = true;
      this.#stop.abort(new Error("the turn of the flow is over"));
      await this.#endOfCalls();
      return this.decision ? undefined : end;
    } finally {
      this.#signal.removeEventListener("abort", interrupt);
    }
  }

  /**
   * Waits for the calls, as the next turn of the run must not start beside one. A call can wait for what comes after its
   * step in the code, which does not come any more: such a one holds back the run, and not the report.
   */
  async #endOfCalls(): Promise<void> {
    if (!this.#calling) return;
    const ended = Promise.allSettled([this.#calls]);
    const patience = new AbortController();
    await Promise.race([ended.then(() => patience.abort()), pause(this.#cancelTimeoutMs, patience.signal)]);
    if (!this.#calling) return;
    this.rest = ended;
    this.#log(
      `A call of ${this.#open} of ${this.run} did not end after its signal aborted, and this worker runs no turn of the ` +
        "run until it ends",
    );
  }

  /** Logs an error that comes too late to be in the report. */
  #dropped(what: string, how: string, error: unknown): void {
    const ours = [this.#stop.signal.reason, this.#signal.reason];
    if (causes(error).some(cause => ours.includes(cause) || (cause instanceof Error && thrownIn.has(cause)))) return;
    this.#log(`${what} failed after its turn had ${how}: ${whyOf(error)}`, error);
  }

  /** What to say of a step whose error nobody listens to. */
  #unheard(): string | undefined {
    if (!this.#failed || this.#failed.given.heard) return undefined;
    return ` and did not await ${this.#failed.what}, which failed (${this.#failed.why})`;
  }

  #decide(decision: Decision): void {
    // A step beside one that decided is a mistake in the code, which must show.
    if (this.decision && (decision.kind !== "refused" || this.decision.kind === "refused")) return;
    this.decision = decision;
    this.#settled.resolve(undefined);
  }

  /** Does the `work` of the step that is called `what`. Two at once have no order that a replay could keep. */
  one<T>(what: string, work: () => T | Promise<T>): Promise<T> {
    const given = new StepPromise<T>((resolve, reject) => {
      this.#one(what, work).then(resolve, (error: unknown) => {
        if (error instanceof StepError) this.#failed = { what, why: error.message, given };
        reject(error);
      });
    });
    // Whether nobody listens is looked at when the code goes on or ends.
    Promise.prototype.then.call(given, undefined, () => {});
    return given;
  }

  async #one<T>(what: string, work: () => T | Promise<T>): Promise<T> {
    const advice = "await each step before the next one, and use step.all for work side by side";
    if (this.#over) {
      const after = this.#open ? `its turn had ended with ${this.#open}` : `the ${this.#code} had returned`;
      const reason = `The ${this.#code} of ${this.run} called ${what} after ${after}, and nothing was done: ${advice}`;
      if (this.decision?.kind !== "refused") this.#log(reason);
      return this.#leave(reason);
    }
    const unheard = this.#unheard();
    if (this.#open !== undefined || unheard) {
      const reason = `the ${this.#code} calls ${what}${unheard ?? ` while ${this.#open} still runs`}: ${advice}`;
      this.#decide({ kind: "refused", reason });
      return this.#leave(reason);
    }
    this.#open = what;
    // So that a second step beside this one shows also when this one is saved.
    await undefined;
    try {
      const value = await work();
      this.#open = undefined;
      return value;
    } catch (error) {
      if (error instanceof StepError) {
        this.#open = undefined;
        throw error;
      }
      const decision: Decision =
        error instanceof Decided ? error.decision : { kind: "refused", reason: `${what}: ${reasonOf(error)}` };
      if (decision.kind !== "refused") await standstill();
      this.#decide(decision);
      return never();
    }
  }

  /** Leaves the code at a step that does nothing. Within a call it throws, as the turn waits for the end of that call. */
  #leave(reason: string): Promise<never> {
    if (!this.#calling || inCall.getStore() !== this) return never();
    throw ours(reason);
  }

  /** Looks something up between the steps, without a wait. */
  look<T>(work: () => T): T {
    if (this.decision || this.#over) throw ours("this turn of the flow is over");
    try {
      return work();
    } catch (error) {
      if (!(error instanceof Decided) || error.decision.kind !== "refused") throw error;
      this.#decide(error.decision);
      throw ours(error.decision.reason);
    }
  }

  /** The saved entry of this step, or undefined when it is new. */
  replay(id: string, kind: Kind): JournalEntry | undefined {
    checkId(id);
    this.#see(id, kind);
    const saved = this.journal[this.cursor];
    if (!saved) return undefined;
    if (kindOf(saved) !== kind || saved.id !== id) return refuse(this.#mismatch(id, kind, saved));
    this.cursor++;
    return saved;
  }

  #see(id: string, kind: Kind): void {
    const before = this.#seen.get(id);
    this.#seen.set(id, kind);
    // A name of a signal may come back.
    if (before && !(before === "signal" && kind === "signal")) refuse(`the flow calls the id \`${id}\` twice`);
  }

  #mismatch(id: string, kind: Kind, saved: JournalEntry): string {
    return (
      `the flow calls ${kind} \`${id}\` where its journal holds ${kindOf(saved)} \`${saved.id}\` at entry ` +
      `${this.cursor + 1}: ${CHANGED}`
    );
  }

  /** Refuses a new entry in a full journal. */
  room(id: string, kind: Kind): void {
    if (this.journal.length >= MAX_ENTRIES) {
      refuse(`${kind} \`${id}\` would be entry ${MAX_ENTRIES + 1} of a journal that holds at most ${MAX_ENTRIES}`);
    }
  }

  /** The saved results of `count` calls under `id`, or the places of those that are missing. */
  replayCalls(id: string, count: number): { saved: unknown[] } | { missing: number[] } {
    helperId("a parallel step", id, MAX_CALLS_ID_LENGTH);
    if (count > MAX_CALLS) refuse(`step \`${id}\` has ${count} calls, at most ${MAX_CALLS} run at once`);
    const ids = Array.from({ length: count }, (_, index) => `${id}:${index}`);
    for (const id of ids) this.#see(id, "step");
    const saved = new Map<number, JournalEntry>();
    for (let entry = this.journal[this.cursor]; entry && kindOf(entry) === "step"; entry = this.journal[this.cursor]) {
      const index = ids.indexOf(entry.id);
      if (index < 0) break;
      saved.set(index, entry);
      this.cursor++;
    }
    const entries = ids.map((_, index) => saved.get(index));
    for (const entry of entries) if (entry?.kind === "stepFailed") throw stepError(entry);
    const missing = ids.flatMap((_, index) => (saved.has(index) ? [] : [index]));
    const [first] = missing;
    if (first === undefined) return { saved: entries.map(entry => (entry as Entry<"step">).result) };
    const other = this.journal[this.cursor];
    if (other) refuse(this.#mismatch(ids[first] ?? "", "step", other));
    if (this.journal.length + missing.length > MAX_ENTRIES) {
      refuse(
        `step \`${id}\` would add ${missing.length} entries to a journal of ${this.journal.length} that holds at most ` +
          `${MAX_ENTRIES}`,
      );
    }
    return { missing };
  }

  /** Makes the calls, side by side, and decides the turn with how they ended. */
  async call(calls: { id: string; call: Call<unknown>; as: Codec<unknown> | undefined }[], retry?: RetryPolicy): Promise<never> {
    const own = retry && retryPolicy(wireRetry(retry));
    // Another step beside this one, or an end of the code, shows before anything is called.
    await standstill();
    if (this.decision || this.#over) return never();
    const one = async ({ id, call, as }: (typeof calls)[number]): Promise<Called | { refused: string }> => {
      let result: unknown;
      try {
        result = await call(`${this.main ? `${this.run}/cancel` : this.run}/${id}`, this.#callSignal);
        if (as) as.parse(copy(result, "the result"));
      } catch (error) {
        return { id, error };
      }
      try {
        return { id, result: encoded(`the result of step \`${id}\``, result) };
      } catch (error) {
        if (error instanceof Decided && error.decision.kind === "refused") return { refused: error.decision.reason };
        throw error;
      }
    };
    this.#calling = true;
    const calling = inCall.run(this, () => Promise.all(calls.map(one)));
    this.#calls = calling.finally(() => {
      this.#calling = false;
    });
    const ended = await this.#calls.then(() => calling);
    if (this.decision || this.#over) {
      ended.forEach((call, n) => {
        const step = `Step \`${calls[n]?.id}\` of ${this.run}`;
        if ("refused" in call) this.#dropped(step, "failed", call.refused);
        else if ("error" in call) this.#dropped(step, "failed", call.error);
      });
      return never();
    }
    const called: Called[] = [];
    for (const call of ended) {
      if ("refused" in call) return refuse(call.refused);
      called.push(call);
    }
    // An error after the signal is the interruption, not a failure of the step.
    const failed = called.find(call => "error" in call);
    if (failed && this.#signal.aborted) return decided({ kind: "interrupted", error: failed.error });
    return decided({ kind: "calls", called, retry: own });
  }

  /** What was saved, for the code: a copy, as the state keeps the original. */
  read<T>(as: Codec<T> | undefined, value: unknown, refusal: (why: string) => string): T {
    try {
      const given = copy(value);
      return as ? as.parse(given) : (given as T);
    } catch (error) {
      return refuse(refusal(reasonOf(error)));
    }
  }

  /** When something that starts now and lasts `duration` ends. */
  wake(kind: Kind, id: string, duration: Duration): bigint {
    const lasts = nanoseconds(isoDuration(duration));
    if (lasts > MAX_DELAY) {
      refuse(
        `${kind} \`${id}\` lasts ${formatDuration(lasts)}, longer than the most a ${kind} may last, ` +
          formatDuration(MAX_DELAY),
      );
    }
    const until = ceil(this.now + lasts);
    if (until > MAX_INSTANT) {
      refuse(`${kind} \`${id}\` would end at ${formatInstant(until)}, after ${formatInstant(MAX_INSTANT)}`);
    }
    return until;
  }

  sleep(id: string, time: Duration): void {
    const saved = this.replay(id, "sleep") as Entry<"sleep"> | undefined;
    if (!saved) {
      this.room(id, "sleep");
      return decided({ kind: "new", entry: { kind: "sleep", id, until: formatInstant(this.wake("sleep", id, time)) } });
    }
    const until = parseInstant(saved.until);
    if (this.now < until) decided({ kind: "waiting", until });
  }

  /** Sends what `make` gives for the id of the message, unless that is saved; gives the id. */
  send(id: string, kind: "send" | "request", make: (message: string) => Target): string {
    const saved = this.replay(id, kind) as Send | undefined;
    if (saved && !this.#again.has(saved.message)) return saved.message;
    if (!saved) this.room(id, kind);
    // Sent again, the request keeps the id that the reply names.
    const message = saved?.message ?? crypto.randomUUID();
    const { to, type, payload, create, child, labels, pinnedTo, onCancel, retry } = make(message);
    const what = `${kind} \`${id}\``;
    const address = to === undefined ? refuse(`the target of ${what} has no address`) : addressOf(to);
    if (address === this.run) refuse(`${what} names the run itself, ${address}; a flow sends nothing to itself`);
    const state = child ?? create;
    if (state === undefined) {
      if (pinnedTo !== undefined) refuse(`${what} pins a target it does not create`);
      if (labels && Object.keys(labels).length > 0) refuse(`${what} labels a target it does not create`);
    }
    const stop = onCancel && this.#onCancel(id, to, onCancel);
    const entry: Send = {
      kind: "send",
      id,
      to: address,
      message,
      create: state === undefined ? null : child === undefined ? "independent" : "child",
      reply: kind === "request",
      ...(stop && { onCancel: stop }),
    };
    const outbox: Outbox = {
      to,
      type,
      payload: copy(payload, "payload"),
      ...(retry !== undefined && { retry }),
      ...(state !== undefined && {
        make: {
          state: copy(state, "the first state"),
          child: child !== undefined,
          options: { ...(labels && { labels: { ...labels } }), ...(pinnedTo !== undefined && { pinnedTo }) },
        },
      }),
    };
    if (!saved) return decided({ kind: "new", entry, outbox });
    if (saved.to !== address) {
      refuse(`${what} went to ${saved.to}, which failed, and the code now names ${address}: ${CHANGED}`);
    }
    return decided({ kind: "again", entry, outbox });
  }

  #onCancel(id: string, to: ActorRef | string, { type, payload = {} }: { type: string; payload?: unknown }): StoredMessage {
    if (id.length > MAX_CANCEL_ID_LENGTH) {
      refuse(
        `a cancel saves the entry \`${id}:cancel\`, so the id of a request with an \`on_cancel\` message is at most ` +
          `${MAX_CANCEL_ID_LENGTH} characters, was ${id.length}`,
      );
    }
    const what = `the \`on_cancel\` message of request \`${id}\``;
    const stop = { type: text(type), payload: encoded(what, payload, MAX_ON_CANCEL_DEPTH) };
    try {
      codecsOf(to)?.message(type).parse(copy(stop.payload));
    } catch (error) {
      refuse(`${what} does not fit: ${reasonOf(error)}`);
    }
    return stop;
  }

  /** The replies that `mode` asks of the requests, once they are there. `helper` names the wait in Rust's texts. */
  wait<T>(id: string, helper: string, asked: readonly Request<T>[], mode: Wait["mode"], timeout?: Duration): Selected<T>[] {
    const saved = this.replay(id, "wait") as Wait | undefined;
    const ids = asked.map(request => request.id);
    if (!saved) return decided({ kind: "new", entry: this.#newWait(id, ids, mode, timeout) });
    if (saved.mode !== mode || saved.requests.length !== ids.length || saved.requests.some((r, i) => r !== ids[i])) {
      refuse(`wait \`${id}\` is saved for ${listed(saved.requests, saved.mode)}, not for ${listed(ids, mode)}`);
    }
    if ((saved.until === null) !== (timeout === undefined)) {
      const saves = saved.until === null ? "without" : "with";
      const waits = `Step::${helper}${timeout === undefined ? "" : "_timeout"}`;
      refuse(
        `wait \`${id}\` is saved ${saves} a deadline, which ${waits} cannot replay: the code called a wait ${saves} a ` +
          "timeout there",
      );
    }
    if (saved.outcome) {
      const selected = saved.received.map(request => {
        const at = ids.indexOf(request);
        const reply = this.reply(request);
        if (at < 0 || !reply) return refuse(`wait \`${id}\` is saved closed without the reply to ${request}`);
        const value = this.read(asked[at]?.as, reply.value, why =>
          `the saved reply of wait \`${id}\` does not decode as the type asked for, at position ${at} (request ` +
          `${request}): ${why}; the outcome stays saved: fix the code and send a public Continue`,
        );
        return { index: at, value };
      });
      if (saved.outcome === "timedOut" && timeout === undefined) {
        refuse(`wait \`${id}\` is saved timed out without a deadline`);
      }
      return selected;
    }
    const received = select(saved.requests, mode, this.state.replies);
    if (received) return decided({ kind: "close", entry: saved, outcome: "received", received });
    if (saved.until === null) return decided({ kind: "parked" });
    const until = parseInstant(saved.until);
    if (this.now < until) return decided({ kind: "waiting", until });
    // What came in time, in the order of the requests; the first of several did not come.
    const partial = mode === "first" ? [] : saved.requests.filter(request => this.reply(request));
    return decided({ kind: "close", entry: saved, outcome: "timedOut", received: partial });
  }

  #newWait(id: string, asked: string[], mode: Wait["mode"], timeout: Duration | undefined): Wait {
    this.room(id, "wait");
    if (asked.length === 0 || asked.length > MAX_WAIT_REQUESTS) {
      refuse(`wait \`${id}\` names 1 through ${MAX_WAIT_REQUESTS} requests, had ${asked.length}`);
    }
    const twice = asked.find((request, index) => asked.indexOf(request) !== index);
    if (twice) refuse(`wait \`${id}\` names the request ${twice} twice`);
    this.#unused(id, asked);
    const until = timeout === undefined ? null : formatInstant(this.wake("wait", id, timeout));
    const received = select(asked, mode, this.state.replies);
    return {
      ...{ kind: "wait", id, requests: asked, mode, until },
      ...{ outcome: received ? "received" : null, received: received ?? [] },
    };
  }

  /** Refuses a request that this run did not make, or that another wait has. */
  #unused(id: string, asked: string[]): void {
    const all = [...(this.main ?? []), ...this.journal];
    for (const request of asked) {
      const named = (entry: JournalEntry): entry is Wait => entry.kind === "wait" && entry.requests.includes(request);
      if (!all.some(entry => entry.kind === "send" && entry.reply && entry.message === request)) {
        const journals = this.main ? "the cleanup or main journal" : "the journal";
        refuse(`wait \`${id}\` names ${request}, no earlier request of ${journals}`);
      }
      const closed = this.main?.filter(named).find(wait => wait.outcome);
      if (closed) {
        refuse(
          `wait \`${id}\` names the request ${request}, which the closed main wait \`${closed.id}\` names: a later ` +
            "reply to it is ignored, so the cleanup needs a new request",
        );
      }
      const other = this.journal.find(named);
      if (other) refuse(`wait \`${id}\` names the request ${request} of the wait \`${other.id}\``);
    }
  }

  reply(request: string): { value: unknown } | undefined {
    return this.state.replies.find(reply => reply.request === request);
  }

  /** The value of the next signal of this name; undefined when the time is over. */
  signal<T>(id: string, as: Codec<T>, timeout: Duration | undefined): T | undefined {
    const saved = this.replay(id, "signal") as Signal | undefined;
    if (saved && (saved.until === null) !== (timeout === undefined)) {
      const [is, waits] = saved.until === null ? ["without", "with"] : ["with", "without"];
      refuse(`signal \`${id}\` is saved ${is} a deadline, but the code waits ${waits} a timeout there: ${CHANGED}`);
    }
    if (saved?.outcome === "timedOut") return undefined;
    if (saved?.outcome === "received") {
      return this.read(as, saved.value ?? null, why =>
        `the saved value of signal \`${id}\` does not decode as the type asked for: ${why}; it stays saved: fix the ` +
        "code and send a public Continue",
      );
    }
    if (!saved) this.room(id, "signal");
    const until = saved ? saved.until : timeout === undefined ? null : formatInstant(this.wake("signal", id, timeout));
    let dropped = saved?.dropped;
    let taken: { value: unknown } | undefined;
    for (let at = this.#next(id); !taken && at >= 0; at = this.#next(id)) {
      const [signal] = this.signals.splice(at, 1);
      try {
        as.parse(copy(signal?.value));
        taken = { value: signal?.value };
      } catch (error) {
        const why = `the signal does not decode as the type the flow asks for: ${reasonOf(error)}`;
        this.#log(`Signal \`${id}\` of ${this.run} is dropped: ${why}`);
        dropped = shortened(why);
      }
    }
    // As for a wait, a new one never times out in its own turn.
    const over = !taken && saved && until !== null && this.now >= parseInstant(until);
    const entry: Signal = {
      ...{ kind: "signal", id, until, outcome: taken ? "received" : over ? "timedOut" : null },
      ...(taken && taken.value !== null && { value: taken.value }),
      ...(!taken && dropped !== undefined && { dropped }),
      ...(saved?.at !== undefined && { at: saved.at }),
    };
    return decided(saved ? { kind: "signal", index: this.cursor - 1, entry } : { kind: "new", entry });
  }

  #next(name: string): number {
    return this.signals.findIndex(signal => signal.name === name);
  }

  /** The entry of the main code with this id; `lookup` names what asks for it. */
  mainEntry(id: string, lookup: string): JournalEntry | undefined {
    if (!this.main) return refuse(`${lookup}: only a cleanup looks into the main journal`);
    checkId(id, `${lookup}: `);
    return this.main.find(entry => entry.id === id);
  }

  mainReply<T>({ id: asked, as }: Request<T>): MainReply<T> {
    const main = this.main ?? [];
    const request = main.find(entry => entry.kind === "send" && entry.reply && entry.message === asked);
    if (!request) return refuse(`main_reply was given ${asked}, which is no request of the main journal`);
    if (!main.some(entry => entry.kind === "wait" && entry.outcome && entry.requests.includes(asked))) {
      return { status: "open" };
    }
    const reply = this.reply(asked);
    if (!reply) return { status: "closed" };
    const value = this.read(as, reply.value, why =>
      `the kept reply to main request \`${request.id}\` does not decode as the type asked for: ${why}; it stays saved: ` +
      "fix the code and send a public Continue",
    );
    return { status: "replied", value };
  }

  /** Before the cleanup: tells each open request with a message for that to stop, and waits for the replies. */
  stopRequests(): Promise<void> {
    return this.one("the stop of its requests", () => {
      const stopped: { id: string; request: Request<unknown> }[] = [];
      for (const entry of this.main ?? []) {
        if (entry.kind !== "send" || !entry.onCancel) continue;
        const cancel = `${entry.id}:cancel`;
        if (!this.journal.some(saved => saved.id === cancel) && this.reply(entry.message)) continue;
        const { type, payload } = entry.onCancel;
        this.send(cancel, "send", () => ({ to: entry.to, type, payload }));
        stopped.push({ id: entry.id, request: { id: entry.message, as: anything } });
      }
      for (const { id, request } of stopped) {
        if (this.mainReply(request).status === "open") this.wait(`${id}:wait`, "wait", [request], "all");
      }
    });
  }

  cancelFlow<O>(id: string, flow: FlowInterface<unknown, O>, timeout: Duration): FlowOutcome<O> | "timedOut" | undefined {
    helperId("cancel_flow", id, MAX_CANCEL_ID_LENGTH);
    const entry = this.mainEntry(id, "cancel_flow");
    if (!entry) return undefined;
    if (entry.kind !== "send" || !entry.reply) {
      return refuse(
        `cancel_flow \`${id}\` cancels the run of a main request, but the main journal holds ${kindOf(entry)} \`${id}\``,
      );
    }
    if (entry.create !== "child") {
      return refuse(
        `cancel_flow \`${id}\` cancels only a run its request created as a child of this run, but the request ` +
          `\`${id}\` did not create ${entry.to} as one: it may have another caller`,
      );
    }
    const request = { id: entry.message, as: outcomeOf(flow.output) };
    const reply = this.mainReply(request);
    if (reply.status === "replied") return reply.value;
    this.send(`${id}:cancel`, "send", () => ({ to: entry.to, type: "Cancel", payload: {} }));
    if (reply.status === "closed") return "timedOut";
    return this.wait(`${id}:wait`, "wait", [request], "all", timeout)[0]?.value ?? "timedOut";
  }

  /** Asks a pool for a permit or a place: the request `id` and the wait `id:wait` for its one answer. */
  take<T>(helper: string, id: string, to: string, type: string, body: (request: string) => object, as: Codec<T>): T {
    helperId(helper, id, MAX_POOL_ID);
    const request = this.send(id, "request", message => ({
      ...{ to, type, retry: POOL_RETRY },
      payload: { ...body(message), reply: { run: this.run, request: message } },
    }));
    return (this.wait(`${id}:wait`, "wait", [{ id: request, as }], "all")[0] as Selected<T>).value;
  }

  /** The permit that the `take_permit` of `id` got is given back, when it was granted. */
  releaseTaken(id: string): void {
    helperId("release", id, MAX_POOL_ID);
    const misuse = (holds: string): never =>
      refuse(`release \`${id}\` pairs with a take of a pool, but the journal holds ${holds}`);
    const replayed = this.journal.slice(0, this.cursor);
    const entry = replayed.find(saved => saved.id === id);
    if (!entry) return misuse(`no \`${id}\` before this call`);
    if (entry.kind !== "send" || !entry.reply) return misuse(`${kindOf(entry)} \`${id}\``);
    const pool = poolOf(entry.to);
    if (pool === undefined) return misuse(`a request \`${id}\` to ${entry.to}`);
    const closed = replayed.find((saved): saved is Wait => {
      return saved.kind === "wait" && saved.id === `${id}:wait` && saved.outcome !== null && saved.requests.length === 1 && saved.requests[0] === entry.message;
    });
    if (!closed) return misuse(`no closed \`${id}:wait\` for the request \`${id}\` before this call`);
    const answer = closed.received.includes(entry.message) ? this.reply(entry.message)?.value : undefined;
    if (answer === undefined) return;
    this.#giveBack(`release \`${id}\``, pool, entry.to, `${id}:release`, answer);
  }

  /** What the cleanup gives back of the take `id` of the main code: see `Cleanup.giveBack`. */
  giveBack(id: string): void {
    helperId("give_back", id, MAX_POOL_ID);
    const entry = this.mainEntry(id, "give_back");
    if (!entry) return;
    const pool = entry.kind === "send" && entry.reply ? poolOf(entry.to) : undefined;
    if (entry.kind !== "send" || pool === undefined) {
      return refuse(
        `give_back \`${id}\` pairs with a take of a pool, but the main journal holds ${kindOf(entry)} \`${id}\`, no ` +
          "request to a pool",
      );
    }
    const released = `${id}:release`;
    if (this.main?.some(saved => saved.id === released)) return;
    const request = { id: entry.message, as: anything };
    const found = this.mainReply(request);
    if (found.status === "closed") return;
    let answer: unknown;
    if (found.status === "replied") answer = found.value;
    else {
      const stop = withdraw(pool, this.run, entry.message);
      this.send(`${id}:cancel`, "send", () => ({ to: entry.to, ...stop, retry: POOL_RETRY }));
      answer = (this.wait(`${id}:wait`, "wait", [request], "all")[0] as Selected<unknown>).value;
    }
    this.#giveBack(`give_back \`${id}\``, pool, entry.to, released, answer);
  }

  /** Sends the `Release` that `answer` calls for, as `id`; nothing for an answer without a grant. */
  #giveBack(what: string, pool: Pool, to: string, id: string, answer: unknown): void {
    const given = release(pool, answer);
    if (typeof given === "string") return refuse(`${what}: ${given}`);
    if (given) this.send(id, "send", () => ({ to, ...given, retry: POOL_RETRY }));
  }

  /** Runs a container as a child of this run and waits for its end: the request `id` and the wait `id:wait`. */
  container(id: string, run: ContainerRun): ContainerEnd {
    // An error of the code that called, as in Rust: the run fails and cleans up, or the code catches it. Nothing is saved.
    if (id.length > MAX_CONTAINER_ID) {
      const why = `the id of a container step is at most ${MAX_CONTAINER_ID} characters, was ${id.length}`;
      throw new StepError(id, why, true);
    }
    const request = this.send(id, "request", message => ({
      to: addressOf({ type: CONTAINER_TYPE, key: containerKey(nameOf(this.run), id, message) }),
      type: "StartWithReply",
      payload: { reply: { run: this.run, request: message } },
      child: containerState(run),
      onCancel: { type: "Remove" },
    }));
    return (this.wait(`${id}:wait`, "wait", [{ id: request, as: containerEnd }], "all")[0] as Selected<ContainerEnd>).value;
  }
}

/** What a send names: the target, how it is made, and the message. */
interface Target {
  to: ActorRef | string;
  type: string;
  payload: unknown;
  create?: unknown;
  child?: unknown;
  labels?: Record<string, string>;
  pinnedTo?: string;
  onCancel?: { type: string; payload?: unknown };
  retry?: RetryPolicy;
}

/** A reply that ended a wait, with the place of its request. */
interface Selected<T> {
  index: number;
  value: T;
}

const CHANGED = "changed flow code cannot replay this run";
const anything: Codec<unknown> = { schema: {}, parse: value => value };

/** The steps as the code of a flow sees them: what each does is in {@link Play}. */
export class Steps implements Cleanup {
  readonly #play: Play;

  constructor(play: Play) {
    this.#play = play;
  }

  get actor(): string {
    return this.#play.run;
  }
  get mayHaveRun(): boolean {
    return this.#play.mayHaveRun;
  }
  get replaying(): boolean {
    return this.#play.decision !== undefined || this.#play.cursor < this.#play.journal.length;
  }
  get failure(): string | undefined {
    return this.#play.main && this.#play.state.failure;
  }

  run(id: string, call: Call<unknown>, options: StepOptions & { as?: Codec<unknown> } = {}): Promise<never> {
    const play = this.#play;
    return play.one(named("step", id), () => {
      const saved = play.replay(id, "step");
      if (saved?.kind === "step") return play.read(options.as, saved.result, undecoded(id)) as never;
      if (saved?.kind === "stepFailed") throw stepError(saved);
      play.room(id, "step");
      return play.call([{ id, call, as: options.as }], options.retry);
    });
  }

  all(id: string, calls: readonly Call<unknown>[], options: StepOptions = {}): Promise<never> {
    const play = this.#play;
    return play.one(named("step", id), () => {
      const found = play.replayCalls(id, calls.length);
      if ("saved" in found) {
        return found.saved.map((result, n) => play.read(undefined, result, undecoded(`${id}:${n}`))) as never;
      }
      const missing = found.missing.map(n => ({ id: `${id}:${n}`, call: calls[n] as Call<unknown>, as: undefined }));
      return play.call(missing, options.retry);
    });
  }

  sleep(id: string, time: Duration): Promise<void> {
    return this.#play.one(named("sleep", id), () => this.#play.sleep(id, time));
  }

  signal(name: string, as: Codec<unknown>, options?: Timeout): Promise<never> {
    return this.#play.one(named("signal", name), () => this.#play.signal(name, as, options?.timeout) as never);
  }

  send(id: string, to: ActorRef | string, type: string, payload: unknown = {}, options: object = {}): Promise<void> {
    return this.#play.one(named("send", id), () => {
      this.#play.send(id, "send", () => ({ ...options, onCancel: undefined, to, type, payload }) as Target);
    });
  }

  request<T>(
    id: string,
    to: ActorRef | string,
    type: string,
    payload: (reply: ReplyTo) => unknown,
    as: Codec<T>,
    options: object = {},
  ): Promise<Request<T>> {
    return this.#play.one(named("request", id), () => ({
      id: this.#play.send(id, "request", message => {
        return { ...options, to, type, payload: payload({ run: this.actor, request: message }) } as Target;
      }),
      as,
    }));
  }

  requestFlow<I, O>(
    id: string,
    flow: FlowInterface<I, O>,
    key: string,
    input: unknown,
    options: CreateOptions & { child?: boolean; onCancel?: { type: "Cancel" } } = {},
  ): Promise<Request<FlowOutcome<O>>> {
    const { child = true, ...others } = options;
    return this.#play.one(named("request", id), () => ({
      id: this.#play.send(id, "request", message => ({
        to: { type: flow.type, key },
        type: "Start",
        payload: { reply: { run: this.actor, request: message } },
        ...{ [child ? "child" : "create"]: initialState(flow, input) },
        ...others,
      })),
      as: outcomeOf(flow.output),
    }));
  }

  wait<T>(id: string, request: Request<T>, options?: Timeout): Promise<T> {
    // Undefined when the time is over, which only the type of the call with a timeout says.
    return this.#play.one(named("wait", id), () => {
      return this.#play.wait(id, "wait", [request], "all", options?.timeout)[0]?.value as T;
    });
  }

  waitAll(id: string, requests: readonly Request<unknown>[], options?: Timeout): Promise<never> {
    return this.#play.one(named("wait", id), () => {
      const selected = this.#play.wait(id, "wait_all", requests, "all", options?.timeout);
      return requests.map((_, at) => selected.find(({ index }) => index === at)?.value) as never;
    });
  }

  waitFirst<T>(id: string, requests: readonly Request<T>[], options?: Timeout): Promise<Selected<T>> {
    return this.#play.one(named("wait", id), () => {
      return this.#play.wait(id, "wait_first", requests, "first", options?.timeout)[0] as Selected<T>;
    });
  }

  container(id: string, run: ContainerRun): Promise<ContainerEnd> {
    return this.#play.one(named("container", id), () => this.#play.container(id, run));
  }

  takePermit(id: string, pool: string): Promise<PermitNotice> {
    const to = addressOf({ type: "cicada.permits", key: pool });
    return this.#play.one(named("take_permit", id), () =>
      this.#play.take("take_permit", id, to, "AcquireWithReply", request => ({ request }), permitNotice),
    );
  }

  takePlace(id: string, pool: string, needs: readonly string[]): Promise<PlacementAnswer> {
    const to = addressOf({ type: "cicada.placement", key: pool });
    return this.#play.one(named("take_place", id), () => {
      helperId("take_place", id, MAX_POOL_ID);
      let sorted: string[];
      try {
        sorted = checkedNeeds(needs);
      } catch (error) {
        // An error of the code that called, as in Rust: the run fails and cleans up, or the code catches it.
        throw new StepError(id, reasonOf(error), true);
      }
      return this.#play.take("take_place", id, to, "AskWithReply", holder => ({ holder, needs: sorted }), placementAnswer);
    });
  }

  release(id: string): Promise<void> {
    return this.#play.one(named("release", id), () => this.#play.releaseTaken(id));
  }

  giveBack(id: string): Promise<void> {
    return this.#play.one(named("give_back", id), () => this.#play.giveBack(id));
  }

  mainKey(id: string): string {
    return this.#play.look(() => {
      this.#play.mainEntry(id, "main_key");
      return `${this.actor}/${id}`;
    });
  }

  mainResult<T>(id: string, as?: Codec<T>): T | undefined {
    return this.#play.look(() => {
      const entry = this.#play.mainEntry(id, "main_result");
      if (!entry || entry.kind === "stepFailed") return undefined;
      if (entry.kind !== "step") {
        return refuse(
          `main_result asks for the step \`${id}\`, but the main journal holds ${kindOf(entry)} \`${id}\``,
        );
      }
      return this.#play.read(as, entry.result, why =>
        `the saved result of main step \`${id}\` does not decode as the type asked for: ${why}; it stays saved: fix the ` +
        "code and send a public Continue",
      );
    });
  }

  mainRequest<T>(id: string, as: Codec<T>): Request<T> | undefined {
    return this.#play.look(() => {
      const entry = this.#play.mainEntry(id, "main_request");
      if (!entry) return undefined;
      if (entry.kind === "send" && entry.reply) return { id: entry.message, as };
      return refuse(
        `main_request asks for the request \`${id}\`, but the main journal holds ${kindOf(entry)} \`${id}\``,
      );
    });
  }

  mainReply<T>(request: Request<T>): MainReply<T> {
    return this.#play.look(() => this.#play.mainReply(request));
  }

  cancelFlow<O>(
    id: string,
    flow: FlowInterface<unknown, O>,
    timeout: Duration,
  ): Promise<FlowOutcome<O> | "timedOut" | undefined> {
    return this.#play.one(named("cancelFlow", id), () => this.#play.cancelFlow(id, flow, timeout));
  }
}

/** The name of a run: the key of its address, as it is written without the encoding. */
function nameOf(run: string): string {
  const key = run.slice(run.indexOf("/") + 1);
  try {
    return decodeURIComponent(key);
  } catch {
    return key;
  }
}

const named = (kind: string, id: string): string => `${kind} \`${id}\``;
const undecoded = (id: string) => (why: string) =>
  `the saved result of step \`${id}\` does not decode as the type asked for: ${why}`;
const stepError = ({ id, error, permanent }: Entry<"stepFailed">) => new StepError(id, error, permanent);

/** What the code called to get this entry. */
export function kindOf(entry: JournalEntry): Kind {
  if (entry.kind === "stepFailed") return "step";
  return entry.kind === "send" && entry.reply ? "request" : entry.kind;
}

/** The replies that end a wait for `requests`, or undefined while it must wait. */
export function select(
  requests: string[],
  mode: "all" | "first",
  replies: readonly { request: string }[],
): string[] | undefined {
  if (mode === "all") return requests.every(id => replies.some(({ request }) => request === id)) ? [...requests] : undefined;
  const winner = replies.find(({ request }) => requests.includes(request));
  return winner && [winner.request];
}

function listed(requests: string[], mode: "all" | "first"): string {
  const names = requests.join(", ");
  if (mode === "first") return `the first of the requests ${names}`;
  return requests.length === 1 ? `the request ${names}` : `all of the requests ${names}`;
}

/** What is wrong with the id of a step, if anything. */
export function idProblem(id: unknown): string | undefined {
  if (typeof id === "string" && id.length <= MAX_ID_LENGTH && /^[A-Za-z0-9._~:-]+$/.test(id)) return undefined;
  return `a step id is 1 through ${MAX_ID_LENGTH} characters of A-Za-z0-9._~-:, was ${JSON.stringify(id)}`;
}

function checkId(id: string, before = ""): void {
  const problem = idProblem(id);
  if (problem !== undefined) refuse(`${before}${problem}`);
}

/** Refuses an id that is too long for the entries that a helper saves under it. */
function helperId(helper: string, id: string, most: number): void {
  checkId(id, `${helper}: `);
  if (id.length > most) {
    refuse(
      `${helper} saves entries under \`${id}\` with suffixes, so its id is at most ${most} characters, was ${id.length}`,
    );
  }
}

/** The JSON of a value that is saved. `what` names it in a refusal. */
function encoded(what: string, value: unknown, most = MAX_RESULT_DEPTH): unknown {
  let json: unknown;
  try {
    json = copy(value ?? null);
  } catch (error) {
    return refuse(`${what} does not encode: ${reasonOf(error)}`);
  }
  const problem = unfit(json, most);
  return problem === undefined ? json : refuse(`${what} cannot be saved: ${problem}`);
}

/** Why the store cannot hold this JSON inside a state, if so. */
export function unfit(value: unknown, most = MAX_RESULT_DEPTH, depth = 0): string | undefined {
  if (typeof value === "string") return value.includes("\0") ? "a string holds a NUL character" : undefined;
  if (typeof value !== "object" || value === null) return undefined;
  if (depth >= most) return `it is more than ${most} arrays and objects deep`;
  for (const [key, item] of Object.entries(value)) {
    const problem = key.includes("\0") ? "a key holds a NUL character" : unfit(item, most, depth + 1);
    if (problem) return problem;
  }
  return undefined;
}

/** The state of a run of `flow` before its first turn. */
export function initialState<I>(flow: Pick<FlowInterface<I, unknown>, "input">, input: unknown): FlowState {
  const given = copy(input, "input");
  try {
    flow.input.parse(copy(given));
  } catch (error) {
    throw new TypeError(`input: ${reasonOf(error)}`);
  }
  return { input: given, journal: [], status: "running", armed: null, replies: [], cleanup: [] };
}

/** Reads the end of a run with this output. */
function outcomeOf<O>(output: Codec<O>): Codec<FlowOutcome<O>> {
  return {
    schema: {},
    parse(value) {
      const { type, run, output: given, reason } = fieldsOf(value);
      if (type === "FlowDone") return { type, run: text(run), output: output.parse(given ?? null) };
      if (type === "FlowCancelled") return { type, run: text(run) };
      if (type === "FlowFailed") return { type, run: text(run), reason: text(reason) };
      return expected("the end of a run");
    },
  };
}

/** `error` and what caused it, the cause last. */
export function causes(error: unknown): unknown[] {
  const chain: unknown[] = [];
  for (let next = error; next !== undefined && next !== null && !chain.includes(next) && chain.length < 16; ) {
    chain.push(next);
    next = next instanceof Error ? next.cause : undefined;
  }
  return chain.length > 0 ? chain : [error];
}

/** The text of an error with that of its causes: `fetch failed` alone says nothing. */
export function whyOf(error: unknown): string {
  const [first = "", ...rest] = causes(error).map(reasonOf);
  return rest.reduce((whole, cause) => (whole.endsWith(cause) ? whole : `${whole}: ${cause}`), first);
}

const MAX_REASON = 1_000;

/** A reason as a state keeps it: at most 1000 characters, without NUL. */
export function shortened(reason: string, most = MAX_REASON): string {
  const characters = [...reason.toWellFormed().replaceAll("\0", "\uFFFD")];
  return characters.length <= most ? characters.join("") : `${characters.slice(0, Math.max(0, most - 1)).join("")}…`;
}

/** The bytes of a value as JSON. */
export const jsonBytes = (value: unknown): number => Buffer.byteLength(writeJson(value));
