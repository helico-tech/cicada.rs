// The entry `@helico-tech/cicada/flow`: durable flows, whose steps are saved one by one.
import type { ActorRef, FlowRef, Signals } from "../address.ts";
import type { Duration } from "../duration.ts";
import { isoDuration, nanoseconds } from "../duration.ts";
import { type RetryPolicy, wireRetry } from "../send.ts";
import { type ActorType, type Codec, makeActor, type Plain, type PlainMessages } from "../worker/actor.ts";
import { expected, part, retryPolicy } from "../worker/leases.ts";
import { FLOW_VERSION } from "./contract.ts";
import { remember } from "./definition.ts";
import { type Code, DEFAULT_RETRY, Run } from "./engine.ts";
import { initialState } from "./play.ts";
import { type FlowMessages, flowMessages, type FlowState, replyToCodec, stateCodec } from "./state.ts";
import type { Cleanup, FlowInterface, Step } from "./step.ts";

export { sendReply } from "./engine.ts";
export type { FlowMessages, FlowState, FlowStatus, JournalEntry, ReplyRoute, ReplyTo, StoredMessage } from "./state.ts";
export { replyToCodec as replyTo };
export type {
  Call,
  Cleanup,
  FlowInterface,
  FlowOutcome,
  MainReply,
  MakeTarget,
  OnCancel,
  Replies,
  Request,
  Results,
  Saved,
  Step,
  StepOptions,
  Timeout,
} from "./step.ts";
export { StepError } from "./step.ts";
export type {
  ContainerEnd,
  ContainerFailure,
  ContainerOutputs,
  ContainerOutcome,
  ContainerRun,
} from "./containers.ts";
export { succeeded } from "./containers.ts";
export type {
  PermitNotice,
  PermitNoticeKind,
  PlacementAnswer,
  PlacementAnswerKind,
  PlacementRefusal,
} from "./pools.ts";

/** What the code of a flow with the output `O` returns: nothing will do where `null` is one. */
export type Returned<O> = null extends O ? Plain<O> | void : Plain<O>;

/** The codecs of the signals that a flow takes, by name. */
export type SignalCodecs = Record<string, Codec<unknown>>;

/** The values of the signals of `C`, as a client sends them. */
export type SignalValues<C extends SignalCodecs> = { [Name in keyof C & string]: Plain<ReturnType<C[Name]["parse"]>> };

/**
 * A flow that a `Worker` hosts and that other flows ask for; {@link defineFlow} makes it. A `Cicada` takes it to start
 * and signal a run, `cicada.flow(flow, key)`, and the compiler then checks the input and the signals against it.
 */
export interface FlowType<I, O, S extends Signals = Signals>
  extends ActorType<FlowState<Plain<I>, Plain<O>>, FlowMessages>,
    FlowInterface<I, O>,
    FlowRef<Plain<I>, Plain<O>, S> {
  /** The run with this key. */
  ref(key: string): ActorRef<Plain<FlowState<Plain<I>, Plain<O>>>, PlainMessages<FlowMessages>>;
  /** The state to create a run with, before the `Continue` that starts it. */
  initial(input: Plain<I>): FlowState<Plain<I>, Plain<O>>;
}

const nothing: Codec<null> = {
  schema: { type: "null" },
  parse: input => (input === null ? null : expected("null")),
};

/**
 * Defines a flow: a function whose steps are saved, so that it goes on where it was after a crash, a restart or a week.
 *
 * ```ts
 * const signUp = defineFlow({
 *   type: "flows.sign-up",
 *   input: t.object({ email: t.string() }),
 *   async run(step, { email }) {
 *     const account = await step.run("account", key => createAccount(email, key));
 *     await step.sleep("cool-off", "1d");
 *     await step.run("welcome", key => sendWelcome(account, key));
 *   },
 * });
 * ```
 *
 * `signals` names the signals that callers send with `run.signal(name, value)` and the type of each value, so that the
 * compiler checks them there; the code reads one with `step.signal(name, codec)`, which is not tied to this list.
 * `run` runs again from its start in each turn, so what it does outside its steps must give the same each time: no
 * clock, no random value and no request. `input` and `output` are the codecs of what goes in and out; without `output`
 * the flow gives nothing. `retry` is for each step that names none, 7 attempts by default. With `keep` a run deletes
 * itself that long after its end; one that a flow asked for with `requestFlow` never does. `onCancel` runs when a run is
 * cancelled or fails. Raise `version` when the input or the output changes; the steps are no part of the contract.
 */
export function defineFlow<I, O = null, C extends SignalCodecs = SignalCodecs>(definition: {
  type: string;
  version?: number;
  input: Codec<I>;
  output?: Codec<O>;
  signals?: C;
  retry?: RetryPolicy;
  keep?: Duration;
  run(step: Step, input: I): Promise<NoInfer<Returned<O>>>;
  onCancel?(cleanup: Cleanup, input: I): Promise<void>;
}): FlowType<I, O, SignalValues<C>> {
  const { type, version, input, retry = DEFAULT_RETRY, keep } = definition;
  const output = definition.output ?? (nothing as Codec<unknown> as Codec<O>);
  // Both would only show when a run is under way.
  part("retry", retryPolicy, wireRetry(retry));
  if (keep !== undefined) part("keep", given => nanoseconds(isoDuration(given as Duration)), keep);
  const code: Code = {
    ...{ input, output, retry, keep },
    run: (step, given) => definition.run(step, given as I),
    onCancel: async (cleanup, given) => definition.onCancel?.(cleanup, given as I),
  };
  const actor = makeActor({
    ...{ type, baseVersion: FLOW_VERSION, replays: true, messages: flowMessages },
    ...(version !== undefined && { version }),
    state: stateCodec<Plain<I>, Plain<O>>(input, output),
    handle: (turn, message, host) => new Run(code, turn as never, host).handle(message),
  });
  const flow: FlowType<I, O, SignalValues<C>> = {
    ...{ ...actor, input, output },
    initial: given => initialState({ input }, given) as FlowState<Plain<I>, Plain<O>>,
  };
  remember(flow, definition as never);
  return flow;
}
