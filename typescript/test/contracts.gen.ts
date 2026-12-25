/* eslint-disable */
// Written by `cicada-ts gen` from the contracts of actor types. Do not edit it: run the command again.
import type { ActorRef, FlowRef } from "@helico-tech/cicada";

/** The actor of the type `counter` with this key. */
export function counter(key: string): ActorRef<counter.State, counter.Messages> {
  return { type: "counter", key };
}

export namespace counter {
  /** A counter. */
  export type State = {
    mode?: Mode;
    /** The sum so far. */
    total: number;
  };

  /** The payload of each message. */
  export type Messages = {
    /** Adds to the total. */
    Add: {
      /** How much. */
      amount: number;
      note?: string | null;
    };
    /** Back to zero. */
    Reset: { [key: string]: never };
  };

  /** Whether it counts. */
  export type Mode =
    /** It counts. */
    | "open"
    | "closed";
}

/** The actor of the type `delete` with this key. */
export function delete_(key: string): ActorRef<delete_.State, delete_.Messages> {
  return { type: "delete", key };
}

export namespace delete_ {
  /** Names and forms that need care: *\/ alert(1) */
  export type State = {
    "a-b"?: Pair_of_a_b;
    as?: as_;
    big?: 9223372036854775807n;
    parent?: State | null;
    string?: string_;
    tree: Tree;
    undescribed: unknown;
    [key: string]: unknown;
  };

  /** The payload of each message. */
  export type Messages = {
    Any: unknown;
    /**
     * Tagged, with the fields of another type.
     *
     * On two lines.
     */
    Shape:
      | {
          kind: "circle";
          r: number;
        }
      | Box & {
          kind: "box";
        }
      | Empty & {
          kind: "none";
        };
    "it's": {
      again?: Messages["it's"];
      tree: Tree2;
    };
  };

  export type Box = {
    side: unknown /* not */;
  };

  export type Empty = { [key: string]: unknown };

  export type Pair_of_a_b = [string, number | null];

  export type Same = intrinsic_;

  export type State2 = boolean;

  export type Tree = Tree[];

  export type Tree2 = string;

  export type as_ = {
    [key: string]:
      /** By name. */
      | "name"
      | "id";
  };

  export type intrinsic_ = {
    a?: string;
  };

  export type string_ = number | bigint;
}

/** The actor of the type `flows.sign-up` with this key. */
export function flowsSignUp(key: string): ActorRef<flowsSignUp.State, flowsSignUp.Messages> {
  return { type: "flows.sign-up", key };
}

export namespace flowsSignUp {
  /**
   * The state of a run: its input, the journal of saved results, its status, the id of its armed `Continue`, the
   * replies it kept, the journal of its cleanup, how it ended: the output `O` of a done run, or the reason of a failed
   * one, and the caller's reply route with whether the outcome was sent.
   *
   * On the wire: `{"input":{"user":"u1"},"journal":[{"kind":"step","id":"account","result":"a1"}],
   * "status":"running","armed":"m1","replies":[],"cleanup":[]}`; `journal`, `status`, `armed`, `replies` and `cleanup`
   * default to empty, running, null, empty and empty, so a state of an earlier release decodes. `output` and `failure`
   * are written only when set (ADR 0080): a done run's output, `null` included, and the reason of a failed run, or of
   * one cancelling after its main code failed. A done run reads an absent `output` as `null`. `reply` and `replied` are
   * written only when set too (ADR 0081): the route saved by the first [`FlowMsg::Start`], and `true` once the outcome
   * was sent through it. `rerun` is written only when true (ADR 0092), and a state without it reads false; `tries` is
   * written only when not zero, and `signals`, the signals no wait has taken yet, only when there are some (ADR 0113).
   * An ended run keeps those it did not take. `mainFailed` and `failedStep`, on a run whose main code failed, and
   * `retries` are written only when set too (ADR 0113). `removesAt`, when an ended run removes itself, is written only
   * when set (ADR 0101), and so is `endedAt`, when the run ended (ADR 0106). Each entry of both journals holds `at`, the
   * store time of the turn that saved it, or that closed it for a wait, such as
   * `{"kind":"step","id":"account","result":"a1","at":"2026-12-08T10:00:00Z"}`; it is written only when set, and an
   * entry saved before 0.32.0 reads `None` and writes back without it (ADR 0093). Replay and the checks never read it. A
   * decoded state is checked (ADR 0044): each journal holds at most 1000 entries with valid ids, unique but for signals
   * of one name, at most 100 kept signals with valid names, sleeps and deadlines end at most at `MAX_INSTANT`, send
   * message ids are unique across both journals, waits and replies name earlier requests consistently, at most 2000
   * replies, the status agrees with `armed`, `cleanup` and any open wait, only a done run has an output, only a failed
   * run, which always has one, or a cancelling run has a reason, only a run whose main code failed has a failed step,
   * which is one of its journal, only a run with a route has replied, an ended run has an armed `Continue` only while
   * its route waits for the outcome, and only an ended run has a removal time or an end time. The schema describes field
   * types, presence, lengths, patterns and names; the checks across fields are typed checks, not part of it. A journal
   * given at the create is trusted as progress: replay checks its order and result types against the flow's code, not
   * whether its effects happened.
   */
  export type State = {
    /**
     * The id of the armed `Continue`; absent or null when none is armed, and on a done, cancelled or failed run
     * unless its outcome is still to be sent.
     */
    armed?: string | null;
    /** The cleanup's entries, with ids of their own, unique but for signals of one name; at most 1000; absent: none. */
    cleanup?: JournalEntry[];
    /** When the run ended; absent or null: on a running or cancelling run, and on a run that ended before 0.37.0. */
    endedAt?: string | null;
    /**
     * The id of the `stepFailed` entry of the journal that a retry goes back to, or of the wait that got a failed run;
     * absent or null: none, and always on a run whose main code did not fail.
     */
    failedStep?: string | null;
    /** Why a failed run failed, or a cancelling one's main code: at most 1000 characters; absent on every other run. */
    failure?: string | null;
    /** The input of the run. */
    input: SignUp;
    /**
     * The saved entries, in the order the flow reached them; at most 1000, with ids unique but for signals
     * of one name; absent: none.
     */
    journal?: JournalEntry[];
    /**
     * Whether the main code of a failed run failed, and not only the cleanup of a cancelled one; absent: false, or on
     * a run that failed before 0.41.0.
     */
    mainFailed?: boolean;
    /** The output of a done run, `null` included; absent on every other run, and read as `null` on a done one. */
    output?: null;
    /** When the ended run removes itself; absent or null: never, and always on a running or cancelling run. */
    removesAt?: string | null;
    /** Whether the outcome was sent, only with a `reply`; absent: false. */
    replied?: boolean;
    /** The replies kept for requests, one per request; at most 2000; absent: none. */
    replies?: FlowReply[];
    /** Where the outcome goes once the run ends: the route of the first `Start`; absent or null: none. */
    reply?: ReplyRoute | null;
    /** Whether the next new step may have run before without a commit; absent: false. */
    rerun?: boolean;
    /** How often the run was retried after a failure; absent: 0. */
    retries?: number;
    /** The signals no wait has taken yet, oldest first; at most 100; absent: none. */
    signals?: FlowSignal[];
    /** Running, cancelling, done, cancelled or failed; absent: running. */
    status?: FlowStatus;
    /**
     * How often the unfinished step was tried in turns that committed: one with a retry policy of its own, or a
     * parallel one of which some calls were saved; absent: 0.
     */
    tries?: number;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Stops a running run's main code, without running flow code: in its turn's one commit it cancels the armed
     * `Continue`, marks the run cancelling and arms a cleanup `Continue` with the flow's retry policy and its own
     * correlation id, keeping the input, the journal and the replies; a cancelling, done, cancelled or failed run
     * ignores it, writing nothing. It waits for the turn before it in the mailbox and does not undo effects already
     * made; the cleanup, [`Flow::on_cancel`], runs in later turns and marks the run cancelled when it succeeds.
     * Sending it only queues it: read the run's status to learn that it was cancelled.
     */
    Cancel: { [key: string]: never };
    /**
     * Starts or recovers a running or cancelling run; a done, cancelled or failed run ignores it, unless it has a saved
     * route whose outcome is not sent yet: then it sends the outcome (ADR 0081). Sent by a host, it
     * cancels the armed continuation and arms a fresh one with the flow's retry policy, without running flow code; the
     * armed one replays the flow, or its cleanup once the run is cancelling, and executes its next step.
     */
    Continue: { [key: string]: never };
    /**
     * Removes the ended run (ADR 0101): the run sends it to itself at [`FlowState::removes_at`], once its caller has
     * its outcome, when its flow has a [`Flow::keep`]. When `removes_at` is set and the turn's time is at or after it,
     * it stops the run ([`Turn::stop`]) with its descendants and their mailboxes, without their cleanup, and their
     * watchers get `Stopped`; otherwise, on a running or cancelling run, before its time, or on a run that never armed
     * one, it changes nothing. A host or a worker of 0.34 or earlier does not know it: upgrade them all first.
     */
    Remove: { [key: string]: never };
    /**
     * The reply of a target to a request of the run, sent with [`ReplyTo::send`]. The run keeps the first one from the
     * request's target and ignores any other, without running flow code; a cancelling run closes only a cleanup wait
     * with it. A grant of a permit or placement pool for a request the run did not make, such as one of a deleted run
     * at the same address, or that the pool answered `cancelled` before, is given back to the pool with a `Release`,
     * also by an ended run. An ended run that cannot be retried gives back a late grant for its own request too.
     */
    Reply: {
      /** The id of the request's message, saved with its send entry. */
      request: string;
      /** The reply's JSON, `null` included; required, so a missing value is not `null`. */
      value: unknown;
    };
    /**
     * Runs a failed run again from where it failed (ADR 0113); [`FlowHandle::retry`] sends it. The journal keeps what
     * worked: the run goes back to [`FlowState::failed_step`], drops that entry and the failed steps and waits after
     * it, and calls the step again with the key it had and all its attempts. Without a failed step to go back to, it
     * keeps the whole journal and runs the flow's code again. The replies and the signals of the waits it drops stay
     * for the new ones. This turn runs no flow code; it marks the run running, counts the retry in
     * [`FlowState::retries`] and arms a `Continue`. At its new end the run sends its outcome again.
     *
     * A run of [`Step::request_flow`] that failed runs again too, from where it failed itself, unless a wait that
     * stays in the journal has its failure. When the replay reaches such a request, a turn of its own sends the create
     * and the `Start` again, and then a `Retry`. So a run that was deleted meanwhile starts again at its first step.
     *
     * It fails for good, and changes nothing of the run, when the run has not failed, when it was cancelled and its
     * cleanup failed, when its main code saved anything but a failed step or a wait after [`FlowState::failed_step`],
     * when its cleanup saved any entry, that of a [`Target::on_cancel`] included, as those may have undone earlier
     * steps, and when the signals of the dropped waits are more than the run can keep. Its outcome has the reason.
     *
     * A `Retry` from the flow that requested the run never fails for that: the flow waits for an answer. A run that
     * runs already answers with its end, one that is done or was cancelled sends its outcome again, and a failed one
     * that cannot be retried sends [`FlowOutcome::FlowFailed`] with that reason before its own.
     */
    Retry: { [key: string]: never };
    /**
     * Tells a running or cancelling run something from outside, under a name (ADR 0113); build it with
     * [`FlowMsg::signal`], or send it with [`FlowHandle::signal`]. It runs no flow code: the run keeps the value in
     * [`FlowState::signals`], also before its first `Continue`, and the next [`Step::signal`] of that name takes it. A
     * run that waits for the name now gets a `Continue` due now, in place of a deadline's.
     *
     * It fails for good, and changes nothing of the run, when the run has ended, when the name is no valid step id,
     * when the value holds a NUL, is more than 61 levels deep or more than 64 KiB of JSON, and when the run would keep
     * more than 100 signals or 1 MiB of JSON in all of them. Its outcome has the reason.
     */
    Signal: {
      /** The name a wait of the flow asks for: 1 through 100 characters of `A-Za-z0-9._~-:`. */
      name: string;
      /** The signal's JSON, `null` included; required, so a missing value is not `null`. */
      value: unknown;
    };
    /**
     * Starts the run as a host `Continue` does, and asks for its [`FlowOutcome`] through `reply` once it ends (ADR
     * 0081); build it with [`FlowMsg::start`], or from a flow with [`Step::request_flow`]. A run has one caller: it
     * saves the first route, an actor route without a correlation id with this message's, and a later `Start` with
     * the same route changes nothing but the restart, while one with another route fails for good. On a running or
     * cancelling run it then cancels the armed `Continue` and arms a fresh one; on a done, cancelled or failed run
     * without a saved route it saves the route and sends the outcome in its own turn. A run that failed, sent its
     * outcome and is then retried ([`FlowMsg::Retry`]) sends a second one at its new end: an actor gets both, and a
     * flow keeps the first, as its wait is decided, until it is retried itself. A host or a worker of 0.26 or
     * earlier refuses it: upgrade them all before sending it.
     */
    Start: {
      /** Where the outcome goes: a flow's request or an actor; the wire is the same whatever the output type. */
      reply: ReplyRoute;
    };
  };

  /** How a send entry created its target before its message: as an independent actor or as a child of the run. */
  export type CreateKind =
    /** Created with no parent, as [`Turn::create_raw`] does: an actor that exists already is left untouched. */
    | "independent"
    /** Created as a child of the run, as [`Turn::create_child_raw`] does: an actor owned elsewhere rejects the commit. */
    | "child";

  /** A reply a run kept for a request of one of its send entries. */
  export type FlowReply = {
    /** The id of the request's message. */
    request: string;
    /**
     * Whether the reply is the failure of a run that a retry of this one runs again (ADR 0113): the next turn that
     * reaches the request drops the reply and sends the request once more. Absent: false.
     */
    retry?: boolean;
    /** The reply's JSON, `null` included; required, so a missing value is not `null`. */
    value: unknown;
  };

  /** A signal a run keeps until a wait for its name takes it. */
  export type FlowSignal = {
    /** The name a wait asks for. */
    name: string;
    /** The signal's JSON, `null` included; required, so a missing value is not `null`. */
    value: unknown;
  };

  /** The phase of a run (ADR 0044): its main code runs while it is running, its cleanup while it is cancelling. */
  export type FlowStatus =
    /** Steps remain, or the flow has not yet returned. */
    | "running"
    /**
     * A run that took `Cancel` while running, or whose main code failed for good, and whose cleanup,
     * [`Flow::on_cancel`], has not yet succeeded.
     */
    | "cancelling"
    /**
     * The flow returned its output after replaying every saved entry; the run keeps its state, the output included,
     * until it is deleted or removes itself ([`Flow::keep`]), and ignores `Continue`, `Reply` and `Cancel`, except to
     * send its outcome to a caller.
     */
    | "done"
    /**
     * A run ended by `Cancel` whose cleanup succeeded; it keeps its state until it is deleted or removes itself, and
     * ignores `Continue`, `Reply` and `Cancel`, except to send its outcome to a caller.
     */
    | "cancelled"
    /**
     * A run whose main code failed for good and whose cleanup then succeeded, or whose cleanup failed for good
     * (ADR 0080); its `failure` says why. It keeps its state until it is deleted or removes itself, and ignores
     * `Continue` and `Cancel`, except to send its outcome to a caller. [`FlowHandle::retry`] runs it again from where
     * it failed. That is refused when it was cancelled, when it saved anything but a failed step or a wait after its
     * [`FlowState::failed_step`], and when its cleanup saved something. A run that can be retried keeps the replies to
     * its requests.
     */
    | "failed";

  /** One saved entry of a journal. */
  export type JournalEntry =
    /** The saved result of a step. */
    | {
        /**
         * The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
         * absent: none, as on an entry saved before 0.32.0.
         */
        at?: string | null;
        /** The step id: 1 through 100 characters of `A-Za-z0-9._~-:`, unique in its journal. */
        id: string;
        kind: "step";
        /** The JSON result of its closure, `null` included. */
        result: unknown;
      }
    /**
     * A step whose closure failed for good (ADR 0113): with a permanent error, or on its last attempt. Replay returns
     * the error to the flow without calling the closure.
     */
    | {
        /** The store time at the claim of the turn that saved this entry (ADR 0093); absent: none. */
        at?: string | null;
        /** The text of the closure's last error, without NUL and cut at 1000 characters. */
        error: string;
        /** The step id, from the same namespace as the ids of the steps that succeeded. */
        id: string;
        kind: "stepFailed";
        /** Whether that error was permanent; false: an ordinary error on the last attempt. */
        permanent: boolean;
      }
    /** A durable sleep of [`Step::sleep`] until a store time: the flow goes on in the first turn at or after it. */
    | {
        /**
         * The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
         * absent: none, as on an entry saved before 0.32.0.
         */
        at?: string | null;
        /** The sleep id, from the same namespace as the step ids. */
        id: string;
        kind: "sleep";
        /** When the sleep ends; at most `MAX_INSTANT`. */
        until: string;
      }
    /**
     * A message of [`Step::send`], enqueued in the commit that saved this entry, after the create of its target if
     * any. Neither the message nor the initial state is saved.
     */
    | {
        /**
         * The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
         * absent: none, as on an entry saved before 0.32.0.
         */
        at?: string | null;
        /** How the target was created in the same commit; absent or null: not created. */
        create?: CreateKind | null;
        /** The send id, from the same namespace as the step ids. */
        id: string;
        kind: "send";
        /** The id of the message; unique among the sends of both journals. */
        message: string;
        /**
         * The message of [`Target::on_cancel`], which the run's cleanup sends to `to` when the request has no reply
         * by then (ADR 0116); absent: none, as on every plain send.
         */
        onCancel?: StoredMessage | null;
        /** Whether the message is a request of [`Step::request`] that a reply answers; absent: false. */
        reply?: boolean;
        /** Where the message went. */
        to: string;
      }
    /**
     * A wait for the replies of earlier requests: one request, or a join of several or of mode first, without or
     * with a deadline. Its saved selection, not the replies kept later, is what replay returns.
     */
    | {
        /**
         * The store time at the claim of the turn that saved this entry, or that closed it for a wait (ADR 0093);
         * absent: none, as on an entry saved before 0.32.0.
         */
        at?: string | null;
        /** The wait id, from the same namespace as the step ids. */
        id: string;
        kind: "wait";
        /** Every reply or the first one. */
        mode: WaitMode;
        /** How it ended; absent or null: it is open. */
        outcome?: WaitOutcome | null;
        /** The requests whose replies it selected, in the order of `requests`; absent: none. At most 100. */
        received?: string[];
        /** The message ids of the requests it waits for: 1 through 100, unique. */
        requests: string[];
        /** Its deadline; absent or null: none. At most `MAX_INSTANT`. */
        until?: string | null;
      }
    /**
     * A wait of [`Step::signal`] or [`Step::signal_timeout`] for a signal from outside (ADR 0113). It holds the value
     * it took, which replay returns.
     */
    | {
        /** The store time at the claim of the turn that saved this entry, or that closed it (ADR 0093); absent: none. */
        at?: string | null;
        /**
         * Why the last signal of this name was dropped, as its value did not decode as the type the flow asks for,
         * without NUL and cut at 1000 characters; absent: none was, or the wait took a later one.
         */
        dropped?: string | null;
        /** The name of the signal, from the same namespace as the step ids; other signal entries may have it too. */
        id: string;
        kind: "signal";
        /** How it ended; absent or null: it is open. */
        outcome?: WaitOutcome | null;
        /** Its deadline; absent or null: none. At most `MAX_INSTANT`. */
        until?: string | null;
        /** The JSON of the signal it took; absent: null, and always while it is open or when it timed out. */
        value?: unknown;
      };

  export type ReplyRoute = ReplyTo | {
    actor: string;
    correlation?: string;
  };

  /**
   * Where a target sends the reply to a request of a flow: the run that waits and the id of the request's message. The
   * schema of every [`ReplyTo`], whatever its reply type.
   */
  export type ReplyTo = {
    /** The id of the request's message. */
    request: string;
    /** The run that waits for the reply. */
    run: string;
  };

  /** The input of the test flow. */
  export type SignUp = {
    /** The user who signs up. */
    user: string;
  };

  /**
   * A message an actor keeps to send later (ADR 0028): its type name and its JSON payload, as a store holds a message.
   * The actor that keeps it knows where it goes, so it holds no address. Build one with `StoredMessage::for_ref`.
   */
  export type StoredMessage = {
    /** The payload: the fields of the variant, without the type tag. */
    payload: unknown;
    /** The type name: the variant of the family. */
    type: string;
  };

  /** Whether a wait needs every listed reply or the first one. */
  export type WaitMode =
    /** Every request's reply. */
    | "all"
    /** The first accepted reply of any request. */
    | "first";

  /** How a wait ended. */
  export type WaitOutcome =
    /** The replies it needed arrived. */
    | "received"
    /** Its deadline passed first. */
    | "timedOut";

  export type Input = SignUp;

  export type Output = null;
}

/** The flow of the type `flows.sign-up`: `cicada.flow(flowsSignUpFlow, key)` starts and awaits a run of it. */
export const flowsSignUpFlow: FlowRef<flowsSignUp.Input, flowsSignUp.Output> = { type: "flows.sign-up" };
