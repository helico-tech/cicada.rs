import { addressOf } from "./address.ts";
import { parseExact, parseJson, writeJson } from "./json.ts";
import { instant } from "./send.ts";
import type { ActorType, MessageCodecs, Plain, PlainMessages } from "./worker/actor.ts";
import {
  type ActorCreate,
  answers,
  type Control,
  type TurnMessage,
  type TurnSend,
  type WatchChange,
} from "./worker/leases.ts";

type PayloadField<Payload> = {} extends Payload ? { payload?: Payload } : { payload: Payload };

/** The message of a turn in a test: its name, its payload, and what else the handler looks at. */
export type TestMessage<M extends MessageCodecs> = {
  [Name in keyof M & string]: { type: Name } & PayloadField<PlainMessages<M>[Name]> &
    Partial<Omit<TurnMessage, "type" | "payload" | "to">>;
}[keyof M & string];

/** What {@link testTurn} runs a turn with. */
export interface TestTurnOptions<S, M extends MessageCodecs> {
  /** The state before the turn. */
  state: Plain<S>;
  message: TestMessage<M>;
  /** The key of the actor; `test` by default. */
  key?: string;
  /** The `now` of the turn: a `Date`, or ISO-8601 text. The time of the call by default. */
  now?: Date | string;
  /** The id of the worker, the `owner` of the turn; `test` by default. */
  owner?: string;
  /** The `signal` of the turn, for a test of a handler that is interrupted. */
  signal?: AbortSignal;
}

/** What a turn did. */
export interface TestTurnResult<S> {
  /** The state after the turn. After a stop, which saves none, the state before it. */
  state: S;
  /** Whether the actor stopped itself. */
  stopped: boolean;
  /** The messages it sent, in order, those to itself included; each has the address of its target in `to`. */
  sent: TurnSend[];
  /** The actors it created, the children with `child: true`. */
  created: ActorCreate[];
  /** The ids of the messages it cancelled, but for those it sent itself. */
  cancelled: string[];
  /** The watches it set, and those it ended with `set: false`. */
  watches: WatchChange[];
  /** The actors it paused, resumed, purged and deleted. */
  controls: Control[];
}

/** A turn that failed. `message` is the reason that a node records, and `cause` is what was thrown. */
export class TurnFailed extends Error {
  override readonly name = "TurnFailed";
  /** Whether a node tries the message again when its retry policy, or that of the type, asks for it. */
  readonly retryable: boolean;

  constructor(reason: string, retryable: boolean, cause: unknown) {
    super(reason, { cause });
    this.retryable = retryable;
  }
}

/**
 * Runs one turn of an actor without a node, and gives what it did. State, message and effects are JSON on the way, as
 * with a node. A turn that fails rejects with a {@link TurnFailed}.
 *
 * It runs the handler once and looks at nothing outside the turn: not whether an actor exists that the turn sends to.
 *
 * ```ts
 * const add = { type: "Add", payload: { amount: 2 } } as const;
 * const { state } = await testTurn(counter, { state: { total: 1 }, message: add });
 * assert.deepEqual(state, { total: 3 });
 * ```
 */
export async function testTurn<S, M extends MessageCodecs>(
  actor: ActorType<S, M>,
  options: TestTurnOptions<NoInfer<S>, NoInfer<M>>,
): Promise<TestTurnResult<S>> {
  const { state, message, key = "test", now = new Date(), owner = "test" } = options;
  const signal = options.signal ?? new AbortController().signal;
  const address = addressOf({ type: actor.type, key });
  const time = instant(now);
  const lease = {
    ...{ actor: address, epoch: 1, version: 1, state, claimedAt: time, leaseUntil: time, ttl: "PT30S" },
    message: {
      ...{ id: crypto.randomUUID(), payload: {}, from: null, deliverAt: time, correlationId: null, headers: {}, seq: 1 },
      ...{ attempt: 1, failures: 0, lostClaims: 0, lastError: null, retry: null, causedBy: null, retention: null },
      ...{ notification: message.type === "Failed" || message.type === "Stopped" },
      ...message,
      to: address,
    },
  };
  // Read as the answer of a node: a wrong header or time shows here.
  const answer = answers.lease(parseExact(writeJson({ result: "leased", leases: [lease] })));
  const [leased] = answer.result === "leased" ? answer.leases : [];
  if (!leased) throw new Error("no turn");
  const { report, error } = await actor.execute(leased, owner, signal);
  if (report.kind === "failed") throw new TurnFailed(report.reason, report.retryable, error);
  if (report.kind === "cancelled") throw new TurnFailed("The turn was cancelled", false, error);
  const { sends = [], creates = [], cancels = [], watches = [], controls = [] } = report.effects;
  return {
    state: actor.state.parse(report.state.kind === "set" ? report.state.value : parseJson(writeJson(state))),
    stopped: report.state.kind === "stop",
    sent: sends,
    created: creates,
    cancelled: cancels,
    watches,
    controls,
  };
}
