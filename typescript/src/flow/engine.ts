// What a message does to a run: the rules of the flow engine in Rust (`crates/cicada-actors/src/flow.rs`), which both
// engines are checked with (`fixtures/flows.json`).
import { type Duration, isoDuration, nanoseconds } from "../duration.ts";
import { writeJson } from "../json.ts";
import type { RetryPolicy, SendOptions } from "../send.ts";
import { type Codec, copy, type Host, type Log, type MessageOf, PermanentFailure, type Turn } from "../worker/actor.ts";
import {
  causes,
  type Decision,
  idProblem,
  jsonBytes,
  kindOf,
  type Outbox,
  Play,
  type Policy,
  select,
  shortened,
  Steps,
  unfit,
  whyOf,
} from "./play.ts";
import { isCancelled, POOL_RETRY, poolOf, release as releaseOf } from "./pools.ts";
import type { FlowMessages, FlowState, JournalEntry, ReplyRoute, ReplyTo } from "./state.ts";
import { type Cleanup, type FlowOutcome, type Step, StepError } from "./step.ts";
import { ceil, formatDuration, formatInstant, MAX_DELAY, MAX_INSTANT, nanosOf, parseInstant } from "./time.ts";

const MAX_OUTPUT_DEPTH = 60;
const MAX_SIGNALS = 100;
const MAX_SIGNAL_BYTES = 64 * 1024;
const MAX_SIGNALS_BYTES = 1024 * 1024;
const MAX_REASON = 1_000;
const CLEANUP_REASON = "cleanup: ";

/** The retry policy of a flow that names none: 7 attempts in about a minute. */
export const DEFAULT_RETRY: RetryPolicy = {
  maxAttempts: 7,
  backoff: { kind: "exponential", initial: "1s", factor: 2, max: "32s" },
};

/** The pause after the `tried`th failed attempt, as the policy says. */
export function pauseAfter({ backoff }: Policy, tried: number): bigint {
  if (backoff.kind === "fixed") return nanoseconds(`${backoff.delay}`);
  const max = nanoseconds(`${backoff.max}`);
  const raw = (Number(nanoseconds(`${backoff.initial}`)) / 1e9) * (backoff.factor ?? 2) ** (tried - 1);
  const pause = raw >= Number(max) / 1e9 ? max : BigInt(Math.round(raw * 1e9));
  return pause > MAX_DELAY ? MAX_DELAY : pause;
}

/** The code of a flow, and its settings. */
export interface Code {
  input: Codec<unknown>;
  output: Codec<unknown>;
  retry: RetryPolicy;
  keep: Duration | undefined;
  run(step: Step, input: unknown): Promise<unknown>;
  onCancel(cleanup: Cleanup, input: unknown): Promise<void>;
}

/** One turn of a run. */
export class Run {
  readonly #code: Code;
  readonly #turn: Turn<FlowState, FlowMessages>;
  readonly #state: FlowState;
  readonly #lease: Host["lease"];
  readonly #log: Log;
  readonly #leave: Host["leave"];
  readonly #cancelTimeoutMs: number;
  readonly #now: bigint;
  readonly #clock: () => number;
  readonly #started: number;

  constructor(code: Code, turn: Turn<FlowState, FlowMessages>, { lease, log, cancelTimeoutMs, clock, leave }: Host) {
    this.#clock = clock;
    this.#started = clock();
    this.#code = code;
    this.#turn = turn;
    this.#state = turn.state;
    this.#lease = lease;
    this.#log = log;
    this.#leave = leave;
    this.#cancelTimeoutMs = cancelTimeoutMs;
    this.#now = parseInstant(lease.claimedAt);
  }

  async handle(message: MessageOf<FlowMessages>): Promise<void> {
    const state = this.#state;
    const saved = message.type === "Start" && this.#saveRoute(message.payload.reply);
    if (state.status !== "running" && state.status !== "cancelling") return this.#handleEnded(message, saved);
    switch (message.type) {
      case "Reply":
        return this.#accept(message.payload.request, message.payload.value);
      case "Signal":
        return this.#keepSignal(message.payload.name, message.payload.value);
      case "Cancel":
        return state.status === "running" ? this.#cancel() : undefined;
      case "Retry":
        // From the caller: somebody retried it first, or this came with the start. Its end is the answer.
        return this.#fromCaller() ? undefined : this.#retry();
      case "Remove":
        return;
    }
    if (state.armed !== this.#lease.message.id) {
      if (state.armed !== null) {
        this.#turn.cancel(state.armed);
        // The one that is replaced may have run the next step without saving it.
        state.rerun = true;
      }
      delete state.tries;
      return this.#arm();
    }
    const main = state.status === "running";
    const play = new Play({
      ...{ run: this.#turn.actor, now: this.#now, state, phase: main ? "main" : "cleanup", log: this.#log },
      ...{ mayHaveRun: this.#lease.message.attempt > 1 || state.rerun === true, signal: this.#turn.signal },
      cancelTimeoutMs: this.#cancelTimeoutMs,
    });
    const steps = new Steps(play);
    const input = this.#code.input.parse(structuredClone(state.input));
    const end = await play.drive(async () => {
      if (main) return this.#code.run(steps as unknown as Step, input);
      await play.stopRequests();
      await this.#code.onCancel(steps, input);
      return undefined;
    });
    if (play.rest) this.#leave(play.rest);
    if (play.decision) return this.#settle(play, play.decision);
    if (end && "error" in end) return this.#fail(end.error);
    this.#finish(play, end?.output);
  }

  #handleEnded(message: MessageOf<FlowMessages>, saved: boolean): void {
    const state = this.#state;
    switch (message.type) {
      case "Signal":
        return refuse(`the run ${this.#turn.actor} is ${state.status} and takes no more signals`);
      case "Continue":
        return this.#sendOutcome();
      case "Start":
        return saved ? this.#sendOutcome() : undefined;
      case "Remove":
        if (state.removesAt !== undefined && this.#now >= parseInstant(state.removesAt)) this.#turn.stop();
        return;
      case "Retry": {
        const refusal = this.#fromCaller() ? this.#retryRefusal() : undefined;
        if (refusal === undefined) return this.#retry();
        // The caller waits for an answer.
        delete state.replied;
        return this.#sendOutcome(refusal);
      }
      case "Reply": {
        const { request, value } = message.payload;
        // A run that can be retried keeps the reply to a request that the retry has still.
        if (!this.#unwanted(request) && this.#retryRefusal() === undefined) {
          if (this.#eligible(request, this.#goesBack() ?? state.journal.length)) this.#keepReply(request, value);
          return;
        }
        // Every other run ignores it, but gives a pool's grant back that it did not know of: nobody will use it.
        if (this.#unwanted(request) || !state.replies.some(reply => reply.request === request)) {
          this.#returnGrant(value);
        }
      }
    }
  }

  /** The journal that the code runs over now. */
  get #journal(): JournalEntry[] {
    return this.#state.status === "running" ? this.#state.journal : this.#state.cleanup;
  }

  // ---- the end of a turn ----

  #settle(play: Play, decision: Decision): void {
    const state = this.#state;
    const at = formatInstant(this.#now);
    switch (decision.kind) {
      case "refused":
        return refuse(decision.reason);
      case "interrupted":
        throw thrown(decision.error);
      case "calls":
        return this.#settleCalls(decision);
      case "new": {
        const entry = { ...decision.entry, at };
        if (decision.outbox) this.#apply(entry, decision.outbox, false);
        state.signals = play.signals;
        this.#journal.push(entry);
        this.#progressed();
        if (entry.kind === "sleep") return this.#arm(parseInstant(entry.until));
        if ((entry.kind !== "wait" && entry.kind !== "signal") || entry.outcome) return this.#arm();
        // Without a deadline only a message goes on with it.
        if (entry.until === null) state.armed = null;
        else this.#arm(parseInstant(entry.until));
        return;
      }
      case "again": {
        const { entry, outbox } = decision;
        this.#apply(entry, outbox, true);
        state.replies = state.replies.filter(reply => reply.request !== entry.message);
        // No entry is saved, so the next new step is the same one.
        this.#mark("rerun", play.mayHaveRun);
        return this.#arm();
      }
      case "waiting":
        this.#mark("rerun", play.mayHaveRun);
        return this.#arm(decision.until);
      case "parked":
        this.#progressed();
        state.armed = null;
        return;
      case "close":
        Object.assign(decision.entry, { outcome: decision.outcome, received: decision.received, at });
        this.#progressed();
        return this.#arm();
      case "signal": {
        const { index, entry } = decision;
        state.signals = play.signals;
        this.#journal[index] = entry.outcome ? { ...entry, at } : entry;
        if (!entry.outcome && entry.until !== null) {
          this.#mark("rerun", play.mayHaveRun);
          return this.#arm(parseInstant(entry.until));
        }
        this.#progressed();
        if (entry.outcome) return this.#arm();
        state.armed = null;
      }
    }
  }

  #settleCalls({ called, retry: own }: Extract<Decision, { kind: "calls" }>): void {
    const state = this.#state;
    const at = formatInstant(this.#now);
    const before = state.tries ?? 0;
    const entries: JournalEntry[] = [];
    // After the results, so that a retry of the run keeps those and drops the calls that failed.
    const last: JournalEntry[] = [];
    const failed: { id: string; error: unknown; pause: bigint | undefined }[] = [];
    for (const call of called) {
      const { id } = call;
      if ("result" in call) {
        entries.push({ kind: "step", id, result: call.result, at });
        continue;
      }
      const pause = this.#nextTry(before, own, call.error);
      failed.push({ id, error: call.error, pause });
      if (pause !== undefined) continue;
      last.push({ kind: "stepFailed", id, error: shortened(whyOf(call.error)), permanent: isPermanent(call.error), at });
    }
    entries.push(...last);
    // The policy of the message tries the whole turn again.
    if (entries.length === 0 && !own && failed[0]) throw thrown(failed[0].error);
    const over = last.length > 0;
    const tries = this.#tried(before);
    for (const { id, error, pause } of failed) {
      const next =
        pause === undefined
          ? "for good"
          : over
            ? "and is not tried again, as another call failed for good"
            : `and is tried again in ${formatDuration(pause)}`;
      // The turn succeeds, so nothing else tells of the failure.
      this.#log(`Step \`${id}\` of ${this.#turn.actor} failed at attempt ${tries} ${next}: ${oneLine(whyOf(error))}`, error);
    }
    this.#journal.push(...entries);
    this.#progressed();
    const pause = failed[0]?.pause;
    if (over || pause === undefined) return this.#arm();
    // The calls that are left ran in this turn without an entry.
    state.rerun = true;
    state.tries = tries;
    const elapsed = nanosOf(this.#clock() - this.#started);
    this.#arm(ceil(this.#now + elapsed + pause));
  }

  /** The code returned. */
  #finish(play: Play, output: unknown): void {
    const state = this.#state;
    const next = play.journal[play.cursor];
    const main = state.status === "running";
    if (next) {
      refuse(
        `the ${main ? "flow" : "cleanup"} returned before reaching its saved ${kindOf(next)} \`${next.id}\`: changed ` +
          "flow code cannot replay this run",
      );
    }
    if (main) {
      let json: unknown;
      try {
        json = copy(output ?? null);
        this.#code.output.parse(copy(json));
      } catch (error) {
        refuse(`the output of the run does not fit: ${whyOf(error)}`);
      }
      const problem = unfit(json, MAX_OUTPUT_DEPTH);
      if (problem !== undefined) refuse(`the output of the run cannot be saved: ${problem}`);
      state.output = json;
    }
    state.status = main ? "done" : state.failure === undefined ? "cancelled" : "failed";
    this.#mark("mainFailed", state.status === "failed");
    this.#ended();
  }

  /** The code threw. */
  #fail(error: unknown): void {
    const state = this.#state;
    // An error after the signal is the interruption, not a failure of the run.
    if (this.#turn.signal.aborted) throw thrown(error);
    const step = causes(error).find(cause => cause instanceof StepError)?.step;
    // An error of the code itself is tried again; that of a step had its attempts.
    if (step === undefined && this.#nextTry(0, undefined, error) !== undefined) throw thrown(error);
    const run = this.#turn.actor;
    const why = whyOf(error);
    if (state.status === "running") {
      // A step with no entry in the journal (an id that is refused) says nothing: look at the end, as Rust does.
      const index = (step === undefined ? undefined : this.#failedAt(step)) ?? this.#failedAtTheEnd();
      const entry = index === undefined ? undefined : state.journal[index];
      this.#log(`The flow run ${run} failed${atEntry(entry)}: ${oneLine(why)}`, error);
      this.#set("failedStep", entry?.id);
      state.failure = shortened(why);
      return this.#cancel();
    }
    this.#log(`The cleanup of the flow run ${run} failed${step ? ` at step \`${step}\`` : ""}: ${oneLine(why)}`, error);
    this.#mark("mainFailed", state.failure !== undefined);
    state.failure =
      state.failure === undefined ? shortened(`${CLEANUP_REASON}${why}`) : joined(state.failure, why);
    state.status = "failed";
    this.#ended();
  }

  #ended(): void {
    const state = this.#state;
    state.endedAt ??= formatInstant(this.#now);
    this.#progressed();
    if (state.reply) return this.#arm();
    state.armed = null;
    this.#armRemoval();
  }

  #armRemoval(): void {
    const { keep, retry } = this.#code;
    if (this.#state.removesAt !== undefined || keep === undefined) return;
    const at = ceil(this.#now + nanoseconds(isoDuration(keep)));
    if (at > MAX_INSTANT) return;
    const deliverAt = formatInstant(at);
    this.#turn.sendSelf("Remove", {}, { deliverAt, retry });
    this.#state.removesAt = deliverAt;
  }

  /** Sends the end of the run to who asked for it, once. */
  #sendOutcome(refusal?: string): void {
    const state = this.#state;
    const { reply: route } = state;
    if (!route || state.replied) return;
    const run = this.#turn.actor;
    const failure = state.failure ?? "";
    const outcome: FlowOutcome<unknown> =
      state.status === "done"
        ? { type: "FlowDone", run, output: state.output ?? null }
        : state.status === "cancelled"
          ? { type: "FlowCancelled", run }
          : {
              ...{ type: "FlowFailed", run },
              reason: refusal === undefined ? failure : shortened(`${refusal}; it failed with: ${failure}`),
            };
    try {
      if ("run" in route) sendReply(this.#turn, route, outcome);
      else {
        const { type, ...payload } = outcome;
        this.#turn.send(route.actor, type, payload, correlated(route.correlation ?? this.#correlation));
      }
    } catch (error) {
      refuse(`the outcome of the run cannot be sent to ${writeJson(route)}: ${whyOf(error)}`);
    }
    if (state.armed !== null && state.armed !== this.#lease.message.id) this.#turn.cancel(state.armed);
    state.replied = true;
    state.armed = null;
    // A flow may still send its child a `Cancel` from its cleanup; and a child goes with its caller.
    if (!("run" in route)) this.#armRemoval();
  }

  // ---- messages ----

  /** Saves where the end goes; a run has one caller. */
  #saveRoute(given: ReplyRoute): boolean {
    const correlation = this.#correlation;
    const route = "run" in given || given.correlation !== undefined || !correlation ? given : { ...given, correlation };
    const { reply: saved } = this.#state;
    if (!saved) {
      this.#state.reply = route;
      return true;
    }
    if (writeJson(saved) === writeJson(route)) return false;
    return refuse(
      `the run ${this.#turn.actor} has a caller already, ${writeJson(saved)}; a run has one caller, so this start to ` +
        `${writeJson(route)} is refused`,
    );
  }

  #fromCaller(): boolean {
    const { reply } = this.#state;
    return reply !== undefined && "run" in reply && reply.run === this.#lease.message.from;
  }

  #cancel(): void {
    const state = this.#state;
    if (state.armed !== null && state.armed !== this.#lease.message.id) this.#turn.cancel(state.armed);
    state.status = "cancelling";
    this.#progressed();
    this.#arm();
  }

  #accept(request: string, value: unknown): void {
    const state = this.#state;
    // A pool's grant for a request that this run did not make, or got `cancelled` for, goes back to the pool.
    if (this.#unwanted(request)) return this.#returnGrant(value);
    if (!this.#eligible(request, state.journal.length)) return;
    this.#keepReply(request, value);
    const wait = this.#journal.at(-1);
    if (wait?.kind !== "wait" || wait.outcome || !wait.requests.includes(request)) return;
    const received = select(wait.requests, wait.mode, state.replies);
    if (!received) return;
    Object.assign(wait, { outcome: "received", received, at: formatInstant(this.#now) });
    this.#progressed();
    this.#rearm();
  }

  /** Whether a reply is the first to a request of this run, from who was asked, and no wait has decided on it. */
  #eligible(request: string, until: number): boolean {
    const { journal, cleanup, replies } = this.#state;
    const target = this.#asked(request);
    return (
      target !== undefined &&
      this.#lease.message.from === target &&
      !replies.some(reply => reply.request === request) &&
      !decidedOn(journal.slice(0, until), request) &&
      !decidedOn(cleanup, request)
    );
  }

  /** Whether the run has no use for a reply to `request`: it did not make it, or it keeps a pool's `cancelled` for it. */
  #unwanted(request: string): boolean {
    const target = this.#asked(request);
    return target === undefined || this.#state.replies.some(r => r.request === request && isCancelled(target, r.value));
  }

  /** Sends the pool that answered the `Release` of the grant in `value`, which this run has no use for. */
  #returnGrant(value: unknown): void {
    const from = this.#lease.message.from;
    const pool = from === null ? undefined : poolOf(from);
    if (from === null || pool === undefined) return;
    const release = releaseOf(pool, value);
    if (release === undefined || typeof release === "string") return;
    this.#turn.send(from, release.type, release.payload, { ...correlated(this.#correlation), retry: POOL_RETRY });
  }

  #keepReply(request: string, value: unknown): void {
    const problem = unfit(value);
    if (problem !== undefined) refuse(`the reply to request ${request} cannot be kept: ${problem}`);
    this.#state.replies.push({ request, value });
  }

  /** Whom a request of this run asked. */
  #asked(request: string): string | undefined {
    const { journal, cleanup } = this.#state;
    const sent = [...journal, ...cleanup].find(entry => {
      return entry.kind === "send" && entry.reply && entry.message === request;
    });
    return sent?.kind === "send" ? sent.to : undefined;
  }

  #keepSignal(name: string, value: unknown): void {
    const state = this.#state;
    const wrong = idProblem(name);
    if (wrong !== undefined) refuse(`the name of a signal is like a step id, and ${wrong}`);
    const problem = unfit(value);
    if (problem !== undefined) refuse(`the signal \`${name}\` cannot be kept: ${problem}`);
    const bytes = jsonBytes(value);
    if (bytes > MAX_SIGNAL_BYTES) {
      refuse(
        `the signal \`${name}\` is ${bytes} bytes of JSON, and a run takes at most ${MAX_SIGNAL_BYTES}: send where the ` +
          "data is, not the data",
      );
    }
    const kept = (state.signals ??= []);
    const full = (most: string): never =>
      refuse(
        `the run ${this.#turn.actor} keeps ${kept.length} signals that no wait has taken, and ${most}; \`${name}\` is ` +
          "refused",
      );
    if (kept.length >= MAX_SIGNALS) full("that is the most");
    const all = kept.reduce((sum, signal) => sum + jsonBytes(signal.value), bytes);
    if (all > MAX_SIGNALS_BYTES) {
      full(
        `with this one they would be ${all} bytes of JSON, more than the ${MAX_SIGNALS_BYTES} of all together`,
      );
    }
    kept.push({ name, value });
    const last = this.#journal.at(-1);
    if (last?.kind === "signal" && !last.outcome && last.id === name) this.#rearm();
  }

  // ---- the retry of a run ----

  #retry(): void {
    const state = this.#state;
    const refusal = this.#retryRefusal();
    if (refusal !== undefined) refuse(refusal);
    if (state.armed !== null) this.#turn.cancel(state.armed);
    const from = this.#goesBack();
    if (from !== undefined) {
      const dropped = state.journal.splice(from);
      state.signals = [...dropped.flatMap(takenSignal), ...(state.signals ?? [])];
    }
    // A run that failed is asked for again, unless a wait that stays has its failure.
    for (const reply of state.replies) {
      if (this.#isFailedRun(reply) && !decidedOn(state.journal, reply.request)) reply.retry = true;
      else delete reply.retry;
    }
    state.status = "running";
    for (const name of ["failedStep", "failure", "mainFailed", "replied", "removesAt", "endedAt", "tries"] as const) {
      delete state[name];
    }
    state.retries = (state.retries ?? 0) + 1;
    // The step that failed ran before, and may have acted.
    state.rerun = true;
    this.#arm();
  }

  /** Why the run cannot be retried, if so. */
  #retryRefusal(): string | undefined {
    const state = this.#state;
    const run = this.#turn.actor;
    if (state.status !== "failed") return `${run} is ${state.status}; only a failed run can be retried`;
    // Before 0.41.0 only the reason tells, and one that starts so may be the main code's own.
    if (!state.mainFailed && (state.failure?.startsWith(CLEANUP_REASON) ?? true)) {
      return `${run} was cancelled, and its cleanup failed; a cancelled run does not go on: start a new run under another key`;
    }
    const from = this.#goesBack();
    const dropped = from === undefined ? [] : state.journal.slice(from);
    const later = dropped.find(entry => !withoutEffect(entry));
    const [cleaned] = state.cleanup;
    const signals = (state.signals?.length ?? 0) + dropped.flatMap(takenSignal).length;
    const why = later
      ? `it went on after \`${dropped[0]?.id}\` failed (\`${later.id}\`) and may have undone earlier steps`
      : cleaned
        ? `its cleanup ran (\`${cleaned.id}\`) and may have undone earlier steps`
        : signals > MAX_SIGNALS
          ? `it would keep ${signals} signals that no wait has taken, and the most is ${MAX_SIGNALS}`
          : undefined;
    return why && `${run} cannot be retried: ${why}; start a new run under another key`;
  }

  /** The place in the journal where a retry starts: that of the step that failed. */
  #goesBack(): number | undefined {
    const { failedStep } = this.#state;
    return failedStep === undefined ? this.#failedAtTheEnd() : this.#failedAt(failedStep);
  }

  #failedAt(id: string): number | undefined {
    const at = this.#state.journal.findIndex(entry => entry.id === id && this.#isFailed(entry));
    return at < 0 ? undefined : at;
  }

  #failedAtTheEnd(): number | undefined {
    const { journal } = this.#state;
    const from = journal.findLastIndex(entry => !withoutEffect(entry)) + 1;
    const at = journal.findIndex((entry, index) => index >= from && this.#isFailed(entry));
    return at < 0 ? undefined : at;
  }

  #isFailed(entry: JournalEntry): boolean {
    if (entry.kind === "stepFailed") return true;
    if (entry.kind !== "wait") return false;
    return this.#state.replies.some(reply => entry.received.includes(reply.request) && this.#isFailedRun(reply));
  }

  #isFailedRun({ request, value }: FlowState["replies"][number]): boolean {
    const { type, run } = Object(value) as { type?: unknown; run?: unknown };
    return type === "FlowFailed" && run !== undefined && run === this.#asked(request);
  }

  // ---- effects ----

  /** Arms the next turn, now or at `wake`. */
  #arm(wake?: bigint): void {
    this.#state.armed = this.#turn.sendSelf("Continue", {}, {
      ...correlated(this.#correlation),
      retry: this.#code.retry,
      ...(wake !== undefined && { deliverAt: formatInstant(wake) }),
    });
  }

  /** Arms a turn that is due now in place of the one that waits. */
  #rearm(): void {
    const { armed } = this.#state;
    if (armed !== null && armed !== this.#lease.message.id) this.#turn.cancel(armed);
    this.#arm();
  }

  #apply(entry: JournalEntry, { to, type, payload, make, retry }: Outbox, again: boolean): void {
    if (entry.kind !== "send") throw new Error("only a send has an outbox");
    const options = correlated(this.#correlation);
    try {
      if (make?.child) this.#turn.createChild(to, make.state as never, make.options);
      else if (make) this.#turn.create(to, make.state as never, make.options);
      const sent = again ? options : { ...options, id: entry.message };
      this.#turn.send(to, type, payload, retry === undefined ? sent : { ...sent, retry });
      if (again) this.#turn.send(entry.to, "Retry", {}, { ...options, retry: DEFAULT_RETRY });
    } catch (error) {
      refuse(`${kindOf(entry)} \`${entry.id}\` to ${entry.to} is refused: ${whyOf(error)}`);
    }
  }

  get #correlation(): string | null {
    return this.#lease.message.correlationId;
  }

  /** The pause before the next attempt of what failed with `error`; undefined when there is none. */
  #nextTry(before: number, own: Policy | undefined, error: unknown): bigint | undefined {
    const policy = own ?? this.#lease.message.retry;
    const tried = this.#tried(before);
    if (!policy || isPermanent(error) || tried >= policy.maxAttempts) return undefined;
    return pauseAfter(policy, tried);
  }

  #tried(before: number): number {
    return before + this.#lease.message.failures + 1;
  }

  /** Something was saved: what was known of the next step is of the one before. */
  #progressed(): void {
    delete this.#state.rerun;
    delete this.#state.tries;
  }

  #mark(name: "rerun" | "mainFailed", is: boolean): void {
    if (is) this.#state[name] = true;
    else delete this.#state[name];
  }

  #set(name: "failedStep", value: string | undefined): void {
    if (value === undefined) delete this.#state[name];
    else this.#state[name] = value;
  }
}

/**
 * Answers a request of a flow. `reply` is what the flow put into the message; `value` is what its `wait` gives. The
 * flow keeps the first answer, and only one from the actor that it asked.
 */
export function sendReply(
  turn: Pick<Turn<never, never>, "send" | "message">,
  { run, request }: ReplyTo,
  value: unknown,
): string {
  const problem = unfit(value);
  if (problem !== undefined) refuse(`the reply to request ${request} cannot be sent: ${problem}`);
  return turn.send(run, "Reply", { request, value: value ?? null }, correlated(turn.message.correlationId));
}

const correlated = (id: string | null): SendOptions => (id === null ? {} : { correlationId: id });

function refuse(reason: string): never {
  throw new PermanentFailure(reason);
}

const isPermanent = (error: unknown): boolean =>
  causes(error).some(cause => cause instanceof PermanentFailure || (cause instanceof StepError && cause.permanent));

/** `error` with the texts of its causes in its own, as the reason of a failed message is that text alone. */
function thrown(error: unknown): unknown {
  const why = whyOf(error);
  return error instanceof Error && !(error instanceof PermanentFailure) && error.message === why
    ? error
    : new Error(why, { cause: error });
}

const oneLine = (reason: string): string => reason.split(/\s+/).filter(Boolean).join(" ");
const atEntry = (entry?: JournalEntry): string => (entry ? ` at ${kindOf(entry)} \`${entry.id}\`` : "");

function joined(main: string, cleanup: string): string {
  const tail = `; cleanup: ${cleanup}`;
  const room = Math.max(0, MAX_REASON - [...tail].length);
  return shortened(`${shortened(main, room)}${tail}`);
}

/** Whether an entry is a failed step or a wait that ended: a retry may drop it. */
function withoutEffect(entry: JournalEntry): boolean {
  return entry.kind === "stepFailed" || ((entry.kind === "wait" || entry.kind === "signal") && entry.outcome !== null);
}

function takenSignal(entry: JournalEntry): { name: string; value: unknown }[] {
  const taken = entry.kind === "signal" && entry.outcome === "received";
  return taken ? [{ name: entry.id, value: entry.value ?? null }] : [];
}

const decidedOn = (journal: JournalEntry[], request: string): boolean =>
  journal.some(entry => entry.kind === "wait" && entry.outcome !== null && entry.requests.includes(request));
