// What the code of a flow sees: the steps, and what they give.
import type { ActorRef, Messages } from "../address.ts";
import type { Duration } from "../duration.ts";
import type { CreateOptions, PayloadAnd, RetryPolicy } from "../send.ts";
import type { Codec, Plain } from "../worker/actor.ts";
import type { ContainerEnd, ContainerRun } from "./containers.ts";
import type { PermitNotice, PlacementAnswer } from "./pools.ts";
import type { ReplyTo } from "./state.ts";

/** What JSON holds as it is. It also ends {@link Saved} at a type that names itself, which would have no end. */
type Json = string | number | boolean | null | readonly Json[] | { readonly [name: string]: Json };

/**
 * `T` as a step gives it: what was saved is JSON, so a `Date` comes back as a text, a `bigint` as a `number` when one
 * can hold it, and a call that gave nothing as `null`. Give the step a codec with `as` to get another type.
 */
export type Saved<T> = 0 extends 1 & T
  ? T
  : T extends Json
    ? T
    : T extends undefined | void
      ? null
      : T extends bigint
        ? number | bigint
        : T extends { toJSON(): infer J }
          ? Saved<J>
          : T extends readonly unknown[]
            ? { [K in keyof T]: Saved<T[K]> }
            : T extends object
              ? { [K in keyof T]: T[K] extends infer F ? (F extends undefined ? undefined : Saved<F>) : never }
              : T;

/**
 * The work of a step. `key` is the same each time this step of this run is called: give it to the service, so that it
 * does the work once. `signal` aborts when the turn must end, such as when the worker stops: pass it on to `fetch`.
 */
export type Call<T> = (key: string, signal: AbortSignal) => T | Promise<T>;

/** The settings of a step with calls. */
export interface StepOptions {
  /** When a call is tried again; the policy of the flow where absent. */
  retry?: RetryPolicy;
}

/** A deadline of a wait. */
export interface Timeout {
  timeout: Duration;
}

/** Creates the target before the message: on its own with `create`, or below this run with `child`. */
export type MakeTarget<S> =
  | (({ create: S; child?: never } | { child: S; create?: never }) & CreateOptions)
  | { create?: never; child?: never; labels?: never; pinnedTo?: never };

/** The message that stops the work of a request. */
export type OnCancel<P extends Messages> = {
  [Name in keyof P & string]: { type: Name } & ({} extends P[Name] ? { payload?: P[Name] } : { payload: P[Name] });
}[keyof P & string];

/** A request that a flow made: give it to a wait. `T` is the type of its reply. */
export interface Request<T> {
  /** The id of the message. */
  readonly id: string;
  /** Reads the reply. */
  readonly as: Codec<T>;
}

/** The type name of a flow with the codecs of its input and output: what is needed to ask for a run of it. */
export interface FlowInterface<I, O> {
  readonly type: string;
  readonly input: Codec<I>;
  readonly output: Codec<O>;
}

/** How a run ended. */
export type FlowOutcome<O> =
  | { type: "FlowDone"; run: string; output: O }
  | { type: "FlowCancelled"; run: string }
  | { type: "FlowFailed"; run: string; reason: string };

/** What the calls `C` give, in their order. */
export type Results<C extends readonly Call<unknown>[]> = {
  -readonly [K in keyof C]: C[K] extends (...args: never[]) => infer T ? Saved<Awaited<T>> : never;
};
/** The replies to the requests `R`, in their order. */
export type Replies<R extends readonly Request<unknown>[]> = {
  -readonly [K in keyof R]: R[K] extends Request<infer T> ? T : never;
};
type Maybe<T extends readonly unknown[]> = { [K in keyof T]: T[K] | undefined };

/**
 * The steps of a flow. Each has an id of its own in the flow, under which its result is saved. The code runs again from
 * its start after each step: a step that is saved gives its result at once, and the first new one does its work.
 *
 * Await each step before you call the next one; {@link all} does work side by side.
 */
export interface Step {
  /** The address of the run, `type/key`. */
  readonly actor: string;
  /** Whether the next new step may have run before without being saved, such as when the worker was killed in it. */
  readonly mayHaveRun: boolean;
  /** Whether the next step is a saved one. */
  readonly replaying: boolean;

  /**
   * Calls `call`, saves what it gives and gives that. An error is tried again as the retry policy says, and the last one
   * is saved and thrown as a {@link StepError}; a `PermanentFailure` is not tried again. `as` checks what was saved.
   */
  run<T>(id: string, call: Call<Plain<NoInfer<T>>>, options: StepOptions & { as: Codec<T> }): Promise<T>;
  run<T>(id: string, call: Call<T>, options?: StepOptions): Promise<Saved<T>>;
  /** Runs up to 100 calls side by side. Each result is saved, and only the calls that failed are tried again. */
  all<const C extends readonly Call<unknown>[]>(id: string, calls: C, options?: StepOptions): Promise<Results<C>>;
  /** Waits this long, also when no worker runs. */
  sleep(id: string, time: Duration): Promise<void>;
  /** Waits for a signal of this name from outside. With a `timeout` it gives `undefined` when that is over. */
  signal<T>(name: string, as: Codec<T>): Promise<T>;
  signal<T>(name: string, as: Codec<T>, options: Timeout): Promise<T | undefined>;

  /** Sends a message to an actor, once. */
  send<S, P extends Messages, Name extends keyof P & string>(
    id: string,
    to: ActorRef<S, P> | string,
    type: Name,
    ...rest: PayloadAnd<MakeTarget<NoInfer<S>>, P[Name]>
  ): Promise<void>;
  /**
   * Sends a message that an actor answers: `payload` gets the address for the reply to put into it, and `as` reads the
   * reply. Wait for the reply with {@link wait}. `onCancel` is sent when the run is cancelled, or fails, before the reply.
   */
  request<S, P extends Messages, Name extends keyof P & string, T>(
    id: string,
    to: ActorRef<S, P> | string,
    type: Name,
    payload: (reply: ReplyTo) => P[Name],
    as: Codec<T>,
    options?: MakeTarget<NoInfer<S>> & { onCancel?: OnCancel<NoInfer<P>> },
  ): Promise<Request<T>>;
  /**
   * Starts a run of another flow under `key`; its reply is how the run ends. The run is a child of this one, and goes
   * with it, unless `child` is false.
   */
  requestFlow<I, O>(
    id: string,
    flow: FlowInterface<I, O>,
    key: string,
    input: NoInfer<Plain<I>>,
    options?: CreateOptions & { child?: boolean; onCancel?: { type: "Cancel" } },
  ): Promise<Request<FlowOutcome<O>>>;

  /**
   * Runs a container on the node and gives its end. The ready-made job `cicada.container` does the work: a node must
   * host it, such as the stock server, and TypeScript never talks to Docker. **Every end is a result**, also a program
   * that exits with 1, an image that is not allowed and a timeout: branch on it, or call `succeeded(end)`.
   *
   * The container runs once, also when the worker stops meanwhile. When the run is cancelled or fails while it works,
   * the container is stopped and removed before the cleanup starts. It saves the request `id`, which creates the
   * container's actor as a child of this run, and the wait `{id}:wait`; `id` is at most 93 characters, and a longer one
   * is a permanent {@link StepError} of the code, with nothing saved or sent.
   */
  container(id: string, run: ContainerRun): Promise<ContainerEnd>;
  /**
   * Takes a permit of the pool `pool` (the key of a `cicada.permits` actor) for this run, in one call: the request
   * `id` and the wait `{id}:wait` for its one answer, without a deadline. The answer is data to branch on: `granted`
   * with its grant number, `refused` when the queue is full, `cancelled` when a withdrawal ended the request. It is
   * never `queued`: the run parks until the answer comes. Give the permit back with {@link release}, and in the cleanup
   * with {@link Cleanup.giveBack}. `id` is at most 92 characters.
   */
  takePermit(id: string, pool: string): Promise<PermitNotice>;
  /**
   * Takes a place of the pool `pool` (the key of a `cicada.placement` actor) on a node that has every one of `needs`,
   * as {@link takePermit} takes a permit. `granted` holds the `node` to pin the work to. At most 32 needs of 1 through
   * 100 characters each; others are a permanent {@link StepError} of the code, with nothing saved or sent.
   */
  takePlace(id: string, pool: string, needs: readonly string[]): Promise<PlacementAnswer>;
  /**
   * Gives back what the step `id`, a `takePermit` or a `takePlace` of this journal, got: when it was `granted`, the
   * send `{id}:release` to the pool; otherwise it saves nothing, so a flow may call it on every path.
   */
  release(id: string): Promise<void>;

  /** Waits for the reply to a request. With a `timeout` it gives `undefined` when that is over. */
  wait<T>(id: string, request: Request<T>): Promise<T>;
  wait<T>(id: string, request: Request<T>, options: Timeout): Promise<T | undefined>;
  /** Waits for all replies. With a `timeout` it gives `undefined` for each that did not come in time. */
  waitAll<const R extends readonly Request<unknown>[]>(id: string, requests: R): Promise<Replies<R>>;
  waitAll<const R extends readonly Request<unknown>[]>(
    id: string,
    requests: R,
    options: Timeout,
  ): Promise<Maybe<Replies<R>>>;
  /** Waits for the reply that comes first; `index` is the place of its request in the list. */
  waitFirst<T>(id: string, requests: readonly Request<T>[]): Promise<{ index: number; value: T }>;
  waitFirst<T>(
    id: string,
    requests: readonly Request<T>[],
    options: Timeout,
  ): Promise<{ index: number; value: T } | undefined>;
}

/** What became of a request of the main code: no wait has decided on it, its reply came, or a wait went on without. */
export type MainReply<T> = { status: "open" } | { status: "replied"; value: T } | { status: "closed" };

/** The steps of a cleanup, with ids of their own, and a look at what the main code did. */
export interface Cleanup extends Step {
  /** Why the main code failed; undefined when the run was cancelled. */
  readonly failure: string | undefined;
  /** The key that the calls of a step of the main code got: undo by it what that step did, or may have done. */
  mainKey(id: string): string;
  /** The result of a step of the main code; undefined when it has none. */
  mainResult(id: string): unknown;
  mainResult<T>(id: string, as: Codec<T>): T | undefined;
  /**
   * Gives back what the `takePermit` or `takePlace` step `id` of the main code took or asked for, from the main journal
   * alone: nothing when the main code did not reach it or released it; the `Release` of a grant; and for a request
   * that has no answer yet a `Withdraw` under `{id}:cancel`, a wait for the answer under `{id}:wait`, and the `Release`
   * of a grant that crossed the withdrawal.
   */
  giveBack(id: string): Promise<void>;
  /** A request of the main code; undefined when it was not made. */
  mainRequest<T>(id: string, as: Codec<T>): Request<T> | undefined;
  /** What became of a request of the main code. */
  mainReply<T>(request: Request<T>): MainReply<T>;
  /**
   * Cancels the run that the main code asked for with `requestFlow` under this id, and waits for its end. It gives
   * `"timedOut"` when that takes too long, and undefined when the run was not asked for.
   */
  cancelFlow<O>(
    id: string,
    flow: FlowInterface<unknown, O>,
    timeout: Duration,
  ): Promise<FlowOutcome<O> | "timedOut" | undefined>;
}

/** The last error of a step, thrown where the flow awaits it. `message` is its text. */
export class StepError extends Error {
  override readonly name = "StepError";
  /** The id of the step. */
  readonly step: string;
  /** Whether it was a `PermanentFailure`. */
  readonly permanent: boolean;

  constructor(step: string, message: string, permanent: boolean) {
    super(message);
    this.step = step;
    this.permanent = permanent;
  }
}
