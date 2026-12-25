import { isoDuration, nanoseconds, type Duration } from "./duration.ts";
import { defineFlow, type FlowState, type FlowType } from "./flow/index.ts";
import type { JournalEntry } from "./flow/state.ts";
import { type FlowDefinition, recall } from "./flow/definition.ts";
import { pauseAfter } from "./flow/engine.ts";
import type { Step } from "./flow/step.ts";
import { formatDuration, formatInstant, parseInstant } from "./flow/time.ts";
import { parseExact, parseJson, writeJson } from "./json.ts";
import { instant } from "./send.ts";
import { TurnFailed } from "./turn-failed.ts";
import { PermanentFailure, type Plain } from "./worker/actor.ts";
import { answers, type ActorCreate, type TurnLease, type TurnSend } from "./worker/leases.ts";

/** What a call of a step did in a test. */
export interface StepCall {
  /** The key that the call got: the same for every call of this step of this run. */
  key: string;
  /** What the call gave, or `undefined` when it failed. */
  result?: unknown;
  /** What the call threw. */
  error?: unknown;
}

type Outcome = { returns: unknown } | { fails: Error };

/**
 * What the calls of one step do in a test, in order: the first call does the first, the second the second, and the last
 * one is what every call after it does.
 */
export class StepScript {
  readonly #outcomes: Outcome[] = [];
  /** The calls so far. */
  readonly calls: StepCall[] = [];

  /** The next call gives `value`. */
  returns(value?: unknown): this {
    this.#outcomes.push({ returns: value });
    return this;
  }

  /** The next call throws `error`; a text becomes an `Error`. A `PermanentFailure` is not tried again. */
  fails(error: string | Error): this {
    this.#outcomes.push({ fails: typeof error === "string" ? new Error(error) : error });
    return this;
  }

  /** As {@link returns}, for a chain that reads `fails(…).thenReturns(…)`. */
  thenReturns(value?: unknown): this {
    return this.returns(value);
  }

  /** As {@link fails}, for a chain that reads `returns(…).thenFails(…)`. */
  thenFails(error: string | Error): this {
    return this.fails(error);
  }

  /** @internal The call: its outcome, and a note of it. Undefined when nothing is scripted. */
  call(key: string): unknown {
    const outcome = this.#outcomes[Math.min(this.calls.length, this.#outcomes.length - 1)];
    if (!outcome) throw new Error("the script has no outcome");
    if ("fails" in outcome) {
      this.calls.push({ key, error: outcome.fails });
      throw outcome.fails;
    }
    this.calls.push({ key, result: outcome.returns });
    return outcome.returns;
  }

  /** @internal The outcome that answers a request, and a note of it. */
  answer(key: string): Outcome {
    const outcome = this.#outcomes[Math.min(this.calls.length, this.#outcomes.length - 1)];
    if (!outcome) throw new Error("the script has no outcome");
    this.calls.push("fails" in outcome ? { key, error: outcome.fails } : { key, result: outcome.returns });
    return outcome;
  }

  /** @internal Whether an outcome is scripted. */
  get scripted(): boolean {
    return this.#outcomes.length > 0;
  }
}

/** The run reached a step that the test did not script. */
export class UnscriptedStep extends Error {
  override readonly name = "UnscriptedStep";
  /** The id of the step. */
  readonly step: string;

  constructor(step: string) {
    super(
      `the flow reached the step "${step}", which the test did not script: ` +
        `call run.step("${step}").returns(…) or .fails(…) before it`,
    );
    this.step = step;
  }
}

/** What a run waits for. */
export type Waiting =
  | { kind: "sleep"; id: string; until: string }
  | { kind: "signal"; name: string; until: string | null }
  | { kind: "reply"; requests: string[]; steps: string[]; until: string | null }
  | { kind: "retry" };

/** The end of the run is asked for, but it has not ended. `waitingFor` says why. */
export class FlowNotEnded extends Error {
  override readonly name = "FlowNotEnded";
  /** What the run waits for; null when nothing is due. */
  readonly waitingFor: Waiting | null;

  constructor(waitingFor: Waiting | null, now: string) {
    const what = !waitingFor
      ? "and nothing is due"
      : waitingFor.kind === "sleep"
        ? `it waits for the sleep "${waitingFor.id}" until ${waitingFor.until}: advance the clock`
        : waitingFor.kind === "signal"
          ? `it waits for the signal "${waitingFor.name}": send it with run.signal()`
          : waitingFor.kind === "reply"
            ? `it waits for the replies to ${waitingFor.requests.join(", ")}: script ` +
              `${waitingFor.steps.map(id => `run.step("${id}").returns(…)`).join(", ")}, or send them`
            : "it waits to try a step again";
    super(`the run has not ended at ${now}: ${what}`);
    this.waitingFor = waitingFor;
  }
}

/** How a run ended. */
export type FlowEnd<O> =
  | { status: "done"; output: O }
  | { status: "cancelled" }
  | { status: "failed"; reason: string };

/** What {@link testFlow} starts a run with. */
export interface TestFlowOptions<I> {
  /** The input of the run. */
  input: I;
  /** The time the run starts at: a `Date`, or ISO-8601 text. 2027-01-01T00:00:00Z by default. */
  now?: Date | string;
  /** The key of the run; `test` by default. */
  key?: string;
}

/** A message that waits, and the instant it is due. */
type Pending = TurnSend & { due: bigint; attempt: number; failures: number; from?: string };

/** What was thrown, with its trace when it has one. */
const stackOf = (error: unknown): string => (error instanceof Error ? (error.stack ?? String(error)) : String(error));

const CLOCK = "2027-01-01T00:00:00Z";

/** A run of a flow in a test: see {@link testFlow}. */
export class TestFlow<O, S extends Record<string, unknown>> {
  /** What the run sent to other actors, in order. */
  readonly sent: TurnSend[] = [];
  /** The actors it created. */
  readonly created: ActorCreate[] = [];
  /** What the engine logged, and each failed turn that is tried again, with what was thrown. */
  readonly log: string[] = [];
  readonly #scripts = new Map<string, StepScript>();
  readonly #flow: FlowType<unknown, O>;
  readonly #address: string;
  #state: FlowState;
  #now: bigint;
  #mailbox: Pending[] = [];
  #unscripted: UnscriptedStep | undefined;
  #count = 0;
  /** The requests whose reply was scripted, and the steps that ask for the run of a flow. */
  readonly #answered = new Set<string>();
  readonly #flows = new Set<string>();

  constructor(flow: FlowType<any, any, any>, options: TestFlowOptions<unknown>) {
    const definition = recall(flow);
    // The same flow, but its steps call what the test scripted.
    const scripted: FlowDefinition = {
      ...definition,
      run: (step, input) => definition.run(this.#scripted(step), input),
      onCancel: async (cleanup, input) => definition.onCancel?.(this.#scripted(cleanup), input),
    };
    this.#flow = defineFlow(scripted as never) as never;
    this.#address = `${flow.type}/${options.key ?? "test"}`;
    this.#state = flow.initial(options.input) as FlowState;
    this.#now = parseInstant(instant(options.now ?? CLOCK));
    this.#queue("Continue", {});
  }

  /** What the calls of the step `id` do. For `step.all("fan", …)` the steps are `fan:0`, `fan:1`, … */
  step(id: string): StepScript {
    let script = this.#scripts.get(id);
    if (!script) this.#scripts.set(id, (script = new StepScript()));
    return script;
  }

  /** The calls that the step `id` got so far. */
  calls(id: string): StepCall[] {
    return this.#scripts.get(id)?.calls ?? [];
  }

  /** Sends the run a signal, due now. It is taken by the next call of {@link advance} or {@link result}. */
  signal<Name extends keyof S & string>(name: Name, value: S[Name]): this {
    return this.#queue("Signal", { name, value });
  }

  /** Cancels the run, as `cicada.flow(…).cancel()` does. */
  cancel(): this {
    return this.#queue("Cancel", {});
  }

  /**
   * Moves the clock on by `time` and runs every turn that falls due, each at its own time. Without a time it runs what
   * is due now. A sleep that the clock does not reach keeps the run waiting.
   */
  async advance(time: Duration = 0): Promise<this> {
    const limit = this.#now + nanoseconds(isoDuration(time));
    await this.#drive(limit, false);
    this.#now = limit > this.#now ? limit : this.#now;
    return this;
  }

  /**
   * Runs what is due and gives how the run ended. A step that failed is tried again at once, as its retry policy says, on
   * a clock that moves by the pause. A sleep, a wait for a signal or a reply does not move it: then the end is not
   * reached, and this rejects with a {@link FlowNotEnded} that says what the run waits for.
   */
  async result(): Promise<FlowEnd<Plain<O>>> {
    await this.#drive(this.#now, true);
    const state = this.#state;
    switch (state.status) {
      case "done":
        return { status: "done", output: state.output as Plain<O> };
      case "cancelled":
        return { status: "cancelled" };
      case "failed":
        return { status: "failed", reason: state.failure ?? "" };
      default:
        throw new FlowNotEnded(this.waitingFor, formatInstant(this.#now));
    }
  }

  /** The state of the run, as a node would keep it. */
  get state(): FlowState {
    return this.#state;
  }

  /** The clock of the run. */
  get now(): Date {
    return new Date(formatInstant(this.#now));
  }

  /** What the run waits for, or null when it has ended or nothing is due. */
  get waitingFor(): Waiting | null {
    const state = this.#state;
    if (this.#ended()) return null;
    if (state.tries !== undefined || this.#mailbox.some(message => message.failures > 0)) return { kind: "retry" };
    const last = (state.status === "running" ? state.journal : state.cleanup).at(-1);
    if (last?.kind === "sleep" && parseInstant(last.until) > this.#now) {
      return { kind: "sleep", id: last.id, until: last.until };
    }
    if (last?.kind === "signal" && !last.outcome) return { kind: "signal", name: last.id, until: last.until };
    if (last?.kind === "wait" && !last.outcome) {
      const all = [...state.journal, ...state.cleanup];
      const steps = last.requests.flatMap(request => all.find(e => e.kind === "send" && e.message === request)?.id ?? []);
      return { kind: "reply", requests: last.requests, steps, until: last.until };
    }
    return null;
  }

  #ended(): boolean {
    return this.#state.status === "done" || this.#state.status === "cancelled" || this.#state.status === "failed";
  }

  /** The steps of the flow, with the calls of the script instead of its own. */
  #scripted<T extends Step>(step: T): T {
    const script = (id: string) => (key: string) => {
      const found = this.#scripts.get(id);
      if (!found?.scripted) {
        this.#unscripted ??= new UnscriptedStep(id);
        // The run ends here; the test gets the error at its next call.
        throw new PermanentFailure(this.#unscripted.message);
      }
      return found.call(key);
    };
    return new Proxy(step, {
      get: (target, name) => {
        if (name === "run") return (id: string, _call: unknown, options?: object) => target.run(id, script(id), options);
        if (name === "all") {
          return (id: string, calls: readonly unknown[], options?: object) =>
            target.all(id, calls.map((_, n) => script(`${id}:${n}`)), options);
        }
        if (name === "requestFlow") {
          return (id: string, ...rest: unknown[]) => {
            this.#flows.add(id);
            return (target.requestFlow as (...args: unknown[]) => unknown)(id, ...rest);
          };
        }
        const value: unknown = Reflect.get(target, name, target);
        return typeof value === "function" ? value.bind(target) : value;
      },
    });
  }

  #queue(type: string, payload: unknown): this {
    const id = `test-${++this.#count}`;
    const deliverAt = formatInstant(this.#now);
    this.#mailbox.push({ id, type, payload, to: this.#address, deliverAt, due: this.#now, attempt: 1, failures: 0 });
    return this;
  }

  /** The turns that are due by `limit`, in the order of their time. With `retries` a pause before a new try is no limit. */
  async #drive(until: bigint, retries: boolean): Promise<void> {
    // A request that the test scripted since the last turn is answered now.
    this.#answer();
    while (!this.#ended()) {
      // What is due at the time that a pause has brought is due.
      const limit = until > this.#now ? until : this.#now;
      let next: Pending | undefined;
      for (const message of this.#mailbox) if (!next || message.due < next.due) next = message;
      if (!next) return;
      if (next.due > limit) {
        const retry = retries && (next.failures > 0 || (this.#state.tries !== undefined && next.id === this.#state.armed));
        if (!retry) return;
      }
      this.#mailbox = this.#mailbox.filter(message => message !== next);
      if (next.due > this.#now) this.#now = next.due;
      await this.#turn(next);
    }
  }

  async #turn(pending: Pending): Promise<void> {
    const { id, type, payload, retry, correlationId, attempt, failures, from } = pending;
    const at = formatInstant(this.#now);
    const message = {
      ...{ id, type, payload, to: this.#address, from: from ?? null, deliverAt: at, correlationId: correlationId ?? null },
      ...{ headers: {}, seq: 1, attempt, failures, lostClaims: 0, lastError: null, retry: retry ?? null },
      ...{ causedBy: null, retention: null, notification: false },
    };
    const lease = {
      ...{ actor: this.#address, epoch: 1, version: 1, ttl: "PT30S", message, state: this.#state },
      ...{ claimedAt: at, leaseUntil: at },
    };
    const answer = answers.lease(parseExact(writeJson({ result: "leased", leases: [lease] })));
    const leased = (answer.result === "leased" && answer.leases[0]) as TurnLease;
    const { report, error } = await this.#flow.execute(leased, "test", new AbortController().signal, {
      log: (text, error) => void this.log.push(error === undefined ? text : `${text}\n${stackOf(error)}`),
      // No time passes within a turn: the clock of the test moves between them.
      clock: () => 0,
    });
    const unscripted = this.#unscripted;
    this.#unscripted = undefined;
    if (unscripted) throw unscripted;
    if (report.kind === "failed") {
      // As a node does: the policy of the message gives the turn another try, a pause later.
      if (report.retryable && retry && failures + 1 < retry.maxAttempts) {
        const pause = pauseAfter(retry, failures + 1);
        const due = this.#now + pause;
        const next = `is tried again in ${formatDuration(pause)}`;
        this.log.push(`A turn of ${this.#address} failed at attempt ${attempt} and ${next}: ${report.reason}\n${stackOf(error)}`);
        this.#mailbox.push({ ...pending, attempt: attempt + 1, failures: failures + 1, due, deliverAt: formatInstant(due) });
        return;
      }
      throw new TurnFailed(report.reason, report.retryable, error);
    }
    if (report.kind === "cancelled") throw new TurnFailed("The turn was cancelled", false, error);
    const { sends = [], creates = [], cancels = [] } = report.effects;
    if (report.state.kind === "set") this.#state = parseJson(writeJson(report.state.value)) as FlowState;
    this.#mailbox = this.#mailbox.filter(waiting => !cancels.includes(waiting.id));
    for (const send of sends) {
      if (send.to !== this.#address) this.sent.push(send);
      else {
        const due = send.deliverAt ? parseInstant(send.deliverAt) : this.#now;
        this.#mailbox.push({ ...send, due, attempt: 1, failures: 0 });
      }
    }
    this.created.push(...creates);
    this.#answer();
  }

  /** Answers the requests that the test scripted, as the actors that were asked would: a `Reply` from the target. */
  #answer(): void {
    const { journal, cleanup, replies } = this.#state;
    for (const entry of [...journal, ...cleanup]) {
      if (entry.kind !== "send" || !entry.reply || this.#answered.has(entry.message)) continue;
      if (replies.some(reply => reply.request === entry.message)) continue;
      const script = this.#scripts.get(entry.id);
      if (!script?.scripted) continue;
      this.#answered.add(entry.message);
      const value = this.#replyTo(entry, script.answer(entry.message));
      const id = `test-${++this.#count}`;
      const due = this.#now;
      const payload = { request: entry.message, value };
      this.#mailbox.push({ id, type: "Reply", payload, to: this.#address, deliverAt: formatInstant(due), due, attempt: 1, failures: 0, from: entry.to });
    }
  }

  /** The reply that the scripted outcome of a request stands for. */
  #replyTo(entry: Extract<JournalEntry, { kind: "send" }>, outcome: Outcome): unknown {
    const flow = this.#flows.has(entry.id);
    if ("fails" in outcome) {
      if (!flow) {
        throw new TypeError(
          `the step "${entry.id}" is a request: script its reply with returns(…); fails(…) is for steps of code ` +
            "and for a flow that fails",
        );
      }
      return { type: "FlowFailed", run: entry.to, reason: outcome.fails.message };
    }
    const value = outcome.returns;
    if (flow) return { type: "FlowDone", run: entry.to, output: value ?? null };
    const [type = "", key = ""] = entry.to.split("/");
    const given = (typeof value === "object" && value !== null ? value : {}) as Record<string, unknown>;
    switch (type) {
      case "cicada.permits":
        return { pool: key, request: entry.message, ...given };
      case "cicada.placement":
        return { pool: key, holder: entry.message, ...given };
      case "cicada.container": {
        // An end that says only its code is a program that exited.
        const outcome = given.outcome ?? "exited";
        const code = given.code ?? (outcome === "exited" ? 0 : null);
        const reason = outcome === "exited" ? `exited with code ${String(code)}` : String(outcome);
        return { outcome, code, reason, logs: "", ...given };
      }
      default:
        return value ?? null;
    }
  }
}

/**
 * Runs a flow without a node, on a clock that the test moves. It is the real engine, one turn at a time as a node runs
 * it, so each step is saved and the code runs again from its start for the next: replay included. The calls of the steps
 * are the ones that the test scripts, and the code does nothing outside them.
 *
 * ```ts
 * const run = testFlow(signUp, { input: { email: "a@example.com" } });
 * run.step("create-account").returns({ id: "acct-1" });
 * await run.advance("1m");
 * run.signal("approval", { by: "ann" });
 * run.step("welcome").fails(new Error("smtp down")).thenReturns({ id: "mail-1" });
 * const end = await run.result();
 * assert.deepEqual(end, { status: "done", output: { account: "acct-1" } });
 * assert.equal(run.calls("welcome").length, 2);
 * ```
 *
 * A step that the flow reaches and the test did not script ends the run, and `advance` or `result` rejects with an
 * {@link UnscriptedStep} that names it. Nothing runs before the first `advance` or `result`.
 */
export function testFlow<I, O, S extends Record<string, unknown>>(
  flow: FlowType<I, O, S>,
  options: TestFlowOptions<Plain<I>>,
): TestFlow<O, S> {
  return new TestFlow<O, S>(flow, options);
}
