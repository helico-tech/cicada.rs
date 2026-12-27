/* eslint-disable */
// Written by `cicada-ts gen` from the contracts of actor types. Do not edit it: run the command again.
import type { ActorRef } from "@helico-tech/cicada";

/** The actor of the type `cicada.batcher` with this key. */
export function cicadaBatcher(key: string): ActorRef<cicadaBatcher.State, cicadaBatcher.Messages> {
  return { type: "cicada.batcher", key };
}

export namespace cicadaBatcher {
  /**
   * The state of a [`Batcher`]: its target, message type, count limit, longest wait and target retry policy, fixed at
   * its create, and the batch it holds. Build it with `BatcherState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"target":"indexer/_","messageType":"Index","maxItems":100,"maxWait":"PT5S"}`, with `retry`, and
   * `items`, `firstAt` and `armed` while it holds a batch.
   */
  export type State = {
    /** The id of the armed `Flush`; absent or null between batches, and may be absent while items are held. */
    armed?: string | null;
    /** The store time the first item of the batch was handled; present exactly while items are held. */
    firstAt?: string | null;
    /** The items held, in handling order; fewer than `maxItems`; absent: none. */
    items?: unknown[];
    /** The items that make a batch full; 1 through 1000. A full batch is sent at once, so a state holds fewer. */
    maxItems: number;
    /**
     * The longest time from the first item of a batch to its scheduled flush, as an ISO-8601 duration; positive and
     * at most `MAX_DELAY`.
     */
    maxWait: string;
    /**
     * The message type of each batch, whose payload is `{"items": [...]}`; not empty, at most `MAX_TYPE_LENGTH`
     * characters, without NUL. The target's registry is checked only when a batch is sent.
     */
    messageType: string;
    /**
     * The retry policy of each batch at the target; absent or null: that of the target's type, one attempt unless it
     * says otherwise.
     */
    retry?: RetryPolicy | null;
    /** The target of each batch. */
    target: string;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Appends one item, any JSON value, `null` included. The first item of a batch arms a `Flush` at the longest wait;
     * an item that fills the batch, or that comes at or after that deadline, sends the batch with it in this turn.
     */
    Add: {
      /** The item. */
      item: unknown;
    };
    /**
     * Sends the items held to the target, cancels the armed flush and clears the batch, in one commit; with nothing
     * held it does nothing. Anyone may send it: the armed timer, or an operator who delivers early or recovers a
     * flush that failed. It sends what is held when it runs, not what was held when it was sent.
     */
    Flush: { [key: string]: never };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
  };
}

/** The actor of the type `cicada.container` with this key. */
export function cicadaContainer(key: string): ActorRef<cicadaContainer.State, cicadaContainer.Messages> {
  return { type: "cicada.container", key };
}

export namespace cicadaContainer {
  /**
   * The state of a container actor: the host's typed request, never a spec, and the reconciliation's progress. Create it
   * with [`ContainerState::new`]; a decoded state is checked the same way.
   */
  export type State = {
    /** The id of the armed poll; absent or null when none is armed. */
    armed?: string | null;
    /** The deadline of a running container; absent or null without a timeout. */
    deadline?: string | null;
    /** When the armed poll is due; present exactly with `armed`. */
    due?: string | null;
    /** The end; present exactly once ended or removed. */
    end?: ContainerEnd | null;
    /** When the end was recorded; absent or null before that, and for one that ended before 0.42.0. */
    endedAt?: string | null;
    /** Runtime errors in a row; absent: 0. */
    errors?: number;
    /**
     * Run, stop or remove; absent or null before the first `Start`, `Stop` or `Remove`, and set in any other phase
     * than new.
     */
    goal?: Goal | null;
    /** The bytes of text of those lines; absent: 0. */
    logBytesRead?: number | bigint;
    /** Whether the collection reached the cap of the stored log; absent: false. */
    logCut?: boolean;
    /** The lines of the container's log read while collecting; absent: 0. */
    logLinesRead?: number | bigint;
    /**
     * The container's name in the runtime and its key in the output store; absent or null before the first step to its
     * start, and for a container started before 0.42.0.
     */
    name?: string | null;
    /**
     * When the stored outputs of a removed container are deleted; absent or null when none wait, and set only when
     * removed.
     */
    outputsUntil?: string | null;
    /**
     * The end held while the outputs are collected; present exactly while collecting. Its `outputs` are absent, or
     * have an `error`: that the log was not read and is not stored yet, a marker until the log is in the store, or
     * that a `Remove` ended the collection, which the next poll sends.
     */
    pending?: ContainerEnd | null;
    /** New, started, collecting, ended or removed; absent: new. */
    phase?: Phase;
    /** The lower-case hex SHA-256 of the last progress text sent; absent or null exactly while `progressSeq` is 0. */
    progressHash?: string | null;
    /** The `seq` of the last progress sent; absent: 0, before the first. */
    progressSeq?: number | bigint;
    /** The route of the end to a flow run; absent or null before the first `StartWithReply`, and with a target. */
    reply?: ReplyTo | null;
    /** The host's request, from which its job builds the spec at each create. */
    request: Run;
    /**
     * When the actor saw its container started; absent or null before that, and for one started before 0.42.0. Null
     * does not mean that the container never ran: the actor may not have seen it until its end.
     */
    startedAt?: string | null;
    /** Where the end goes; absent or null before the first `Start`, and with a reply route. */
    target?: EndTarget | null;
    /** Why the end could not be sent; absent or null when it was, or was not yet. */
    undelivered?: string | null;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Arms a fresh poll when one was lost: due when the armed one was, or at once when that passed. Does nothing with
     * no work left; a removed container whose stored outputs wait for their deletion has work left.
     */
    Check: { [key: string]: never };
    /** The actor's own timer: only the armed one acts, by taking one step toward the goal. Any other is ignored. */
    Poll: { [key: string]: never };
    /**
     * Stops the container if needed, records its end, then removes it. Most ended containers are removed without it:
     * the setting `remove_on_end` says which. On a removed one it changes nothing. Send it before deleting the actor,
     * or a container that is not removed yet stays. With a store and an output retention, the actor deletes the
     * stored outputs that long after the removal; deleting the actor before then leaves them in the store. Sent while
     * the actor collects, it ends the collection: to keep all outputs, wait for the end first.
     */
    Remove: { [key: string]: never };
    /**
     * Runs the container until it ends, and sends the end to `to`, with its progress first when `progressType` is
     * given. The first `Start` sets the target; a later one changes nothing, unless the container has ended: then it
     * sends the saved end to its own target at once, again for each such `Start`. While the outputs are collected
     * the end is not saved yet: it goes to the first target when the collection finishes. A message type out of
     * bounds, and a `Start` on a container whose `StartWithReply` named a route, are refused for good, and nothing is
     * saved.
     */
    Start: {
      /**
       * The message type of the end, whose payload is `{"key": …, "end": …}`, a [`ContainerEnded`]; not empty, at
       * most 200 characters, without NUL. The target's registry is checked only when the end is sent.
       */
      messageType: string;
      /**
       * The message type of the container's progress, whose payload is a [`ContainerProgress`]; bounded as
       * `messageType`. With it, the program finds its progress file, the job's `PROGRESS_FILE`, in
       * `CICADA_PROGRESS_FILE`; absent or null: no progress is read.
       */
      progressType?: string | null;
      /** The target of the end. */
      to: string;
    };
    /**
     * Runs the container until it ends, as `Start` does, and sends the end through `reply` to the flow run that asked,
     * in the commit that records it: a flow's `Step::request` builds it, and its wait returns the [`ContainerEnd`].
     * No progress is read. A container with a route has one caller: the first `StartWithReply` saves its route; the
     * same route again only re-arms, and on an ended container sends the saved end again. Another route, or a route
     * on a container whose first `Start` named a target, is refused for good, and nothing is saved.
     *
     * Keep the run until the container is removed, as a reply to a deleted run rejects every commit that records the
     * end: create the container as the run's child (`Target::child`), and send it `Remove` where the flow stops
     * waiting for the end, such as in its `on_cancel`.
     */
    StartWithReply: {
      /** The route of the end: the flow run that waits and the id of its request. */
      reply: ReplyTo;
    };
    /**
     * Stops the container and ends it `stopped`, or `timedOut` past its deadline; one never started is never created.
     * Sent while the actor collects, it does not cut that short: the container has stopped, and its end comes with all
     * outputs.
     */
    Stop: { [key: string]: never };
  };

  /**
   * The end of a container: saved in the state and sent to the target in the commit that records it, before anything
   * removes the container. Decoding refuses a `kind` on an end that is not `failed`, in a state and in a
   * [`ContainerEnded`] alike.
   *
   * Built as a literal, it names every field: `outputs: None` for an end without a store.
   */
  export type ContainerEnd = {
    /** The exit code, when the runtime gave one. */
    code?: number | bigint | null;
    /** Why it failed, on a `failed` end only; none on an end saved before 0.21.0. */
    kind?: FailureKind | null;
    /**
     * The tail of its output, stdout and stderr together: at most the settings' last lines and bytes, without NUL;
     * empty when nothing was made, or `(no logs: …)` when they could not be read.
     */
    logs?: string;
    /** How it ended. */
    outcome: Outcome;
    /**
     * What went into the actor's [`OutputStore`](crate::OutputStore) at the end: on every end of a container that ran,
     * when the actor has a store; absent without a store, on an end the container did not run for (`notStarted`,
     * `missing`, `runtimeErrors`) and on an end saved before 0.23.0.
     */
    outputs?: OutputsReport | null;
    /** Why, in words: at most 1 KiB, without NUL. */
    reason: string;
  };

  /** Where the end and the progress go: the target and message types of the first `Start`. */
  export type EndTarget = {
    /** The message type, whose payload is a [`ContainerEnded`]. */
    messageType: string;
    /** The message type of the progress, whose payload is a [`ContainerProgress`]; absent or null: no progress is read. */
    progressType?: string | null;
    /** The target. */
    to: string;
  };

  /**
   * Why a container ended `failed`, for a host that routes failures: set on every `failed` end since 0.21.0 and on no
   * other end. An end saved before has none, also when it failed, as no kind is guessed from its reason.
   */
  export type FailureKind =
    /** It never ran: its key, spec, image, start or inputs were refused, or a runtime call it needs is unsupported. */
    | "notStarted"
    /**
     * The runtime killed it for lack of memory: it reported `Failed` with the reason
     * [`OUT_OF_MEMORY`](crate::OUT_OF_MEMORY).
     */
    | "outOfMemory"
    /** The runtime reported another failure of a started container, such as a dead one or an error of the daemon. */
    | "runtimeEnded"
    /** A started container was gone. */
    | "missing"
    /**
     * The runtime failed the settings' maximum errors in a row, or a step failed in every try of its poll, such as a
     * pull that takes longer than the turn limit. The container may still run.
     */
    | "runtimeErrors";

  /** What is wanted of a container; it moves only forward. */
  export type Goal =
    /** Running until it ends. */
    | "run"
    /** Stopped, with its end recorded. */
    | "stop"
    /** Removed, after its end is recorded. */
    | "remove";

  /** How a container ended. */
  export type Outcome =
    /** The program exited by itself, with its code. */
    | "exited"
    /**
     * The runtime ended it, or it could not be run: it did not start, ran out of memory, went missing, the runtime
     * failed too often in a row, or its key, request, spec, start or inputs were refused. The end's
     * [`kind`](ContainerEnd::kind) says which.
     */
    | "failed"
    /** It ran past its deadline and was stopped. */
    | "timedOut"
    /** It was stopped on request, or never made. */
    | "stopped";

  /**
   * What the container actor stored at a container's end, in [`ContainerEnd::outputs`]: the rest of its log, then the
   * files of its job's [`outputs`](crate::ContainerJob::outputs) folder within its limits. The counts are those of the
   * collection that went through, all 0 without an outputs folder. With an `error` they are those of what
   * the store holds, or 0 when it did not answer in time or another job's container took the name.
   */
  export type OutputsReport = {
    /** Their bytes together. */
    bytes: number | bigint;
    /**
     * Why the outputs could not be stored, as `(no outputs: …)`: the collection failed too often in a row, or a retry
     * cannot help (a bad outputs path, a runtime or store without the call, or the container gone), or a `Remove`
     * ended the collection; none when it went through. What was stored before the error stays stored.
     */
    error?: string | null;
    /**
     * The first 10 skipped entries, each with its path and reason (a size appears only in a reason); both without NUL
     * and at most 1 KiB.
     */
    firstSkipped: SkippedFile[];
    /**
     * Whether the stored log is cut: the container's log had more than the settings'
     * [`stored_log_lines`](crate::ContainerSettings::stored_log_lines) or
     * [`stored_log_bytes`](crate::ContainerSettings::stored_log_bytes), and only its first lines are stored. A log
     * archiver still at work on the log at the end can store more of it after.
     */
    logCut?: boolean;
    /**
     * How many entries were skipped: by [`copy_out`](crate::ContainerRuntime::copy_out)'s limits and link rule, or
     * refused by the store.
     */
    skipped: number;
    /** How many files were stored. */
    stored: number;
  };

  /** Where a container is. */
  export type Phase =
    /** Nothing made yet, or made by a step whose commit was lost. */
    | "new"
    /** Created and started. */
    | "started"
    /**
     * Ended, its end held as pending while its log and outputs go into the actor's
     * [`OutputStore`](crate::OutputStore); its end is recorded and sent when that is done. Only with a store.
     */
    | "collecting"
    /** Ended, its end recorded. */
    | "ended"
    /** Removed, after its end. */
    | "removed";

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

  /**
   * A container to run in one call, with [`ContainerSteps::container`](crate::ContainerSteps::container) in a flow or
   * [`Containers::run`](crate::Containers::run) in host code: an image and what a first run needs. The node must host
   * [`ContainerActor::generic`].
   *
   * It is the request of the job, so it is saved in the store and shown to whoever may read actors: **put no secret in
   * it**. For secrets, mounts, networks and input files, write a [`ContainerJob`] of your own.
   *
   * ```
   * use std::time::Duration;
   * use cicada_containers::Run;
   *
   * let run = Run::image("rust:1")
   *     .cmd(["cargo", "test"])
   *     .env("RUST_BACKTRACE", "1")
   *     .workdir("/work")
   *     .cpus(1.5)
   *     .memory_mib(512)
   *     .timeout(Duration::from_secs(600))
   *     .outputs("/work/out");
   * assert_eq!(serde_json::to_value(&run)?, serde_json::json!({
   *     "image": "rust:1", "cmd": ["cargo", "test"], "env": {"RUST_BACKTRACE": "1"}, "workdir": "/work",
   *     "cpuMillis": 1500, "memoryBytes": 536870912, "timeout": "PT10M", "outputs": "/work/out"}));
   * # Ok::<(), Box<dyn std::error::Error>>(())
   * ```
   */
  export type Run = {
    /** Replaces the image's command; absent or null: the image's. */
    cmd?: string[] | null;
    /** The CPU limit in thousandths of a CPU, above 0; absent or null: none. */
    cpuMillis?: number | bigint | null;
    /** Replaces the image's entrypoint; absent or null: the image's. */
    entrypoint?: string[] | null;
    /** The environment variables, which are saved in the store: no secrets. Absent: none. */
    env?: { [key: string]: string };
    /** The image, such as `alpine:3`. */
    image: string;
    /** The memory limit in bytes, above 0; absent or null: none. */
    memoryBytes?: number | bigint | null;
    /**
     * The absolute path of the folder, or of one file, in the container whose files are kept at the end, in the output
     * store of the node; absent or null: none. Of a folder at most 1000 files and 64 MiB. A node without an output
     * store keeps none.
     */
    outputs?: string | null;
    /**
     * How long the container may run before it is stopped and ends `timedOut`, as an ISO-8601 duration; absent or
     * null: the settings' `timeout`.
     */
    timeout?: string | null;
    /** The user, and group, the program runs as, such as `1000:1000`; absent or null: the image's. */
    user?: string | null;
    /** The working directory; absent or null: the image's. */
    workdir?: string | null;
  };

  /**
   * An entry a [`copy_out`](crate::ContainerRuntime::copy_out) left out, or a file an
   * [`OutputStore`](crate::OutputStore) refused; in an [`OutputsReport`](crate::OutputsReport) as
   * `{"path": …, "reason": …}`.
   */
  export type SkippedFile = {
    /** Its absolute path in the container, or the archive's name for an entry outside the folder. */
    path: string;
    /** Why it is left, such as its size and the bytes left. */
    reason: string;
  };
}

/** The actor of the type `cicada.dead-letters` with this key. */
export function cicadaDeadLetters(key: string): ActorRef<cicadaDeadLetters.State, cicadaDeadLetters.Messages> {
  return { type: "cicada.dead-letters", key };
}

export namespace cicadaDeadLetters {
  /**
   * The state of [`DeadLetters`]: the letters by the id of the failed message. The order of the keys means nothing (a
   * store may sort them); age is told by [`DeadLetter::recorded_at`] and then [`DeadLetter::seq`].
   */
  export type State = {
    /** The letters by the id of the failed message. */
    letters?: { [key: string]: DeadLetter };
  };

  /** The payload of each message. */
  export type Messages = {
    /** Forgets a letter. */
    Discard: {
      /** The id of the failed message. */
      messageId: string;
    };
    /**
     * Forgets every letter, or with `before` those recorded before that time. A letter that was sent again goes too. A
     * message ignores a field it does not know, so a misspelled `before` forgets every letter.
     */
    DiscardAll: {
      /** The time (store time) from which letters are kept; absent: none is kept. */
      before?: string | null;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /**
     * Sends the failed message of a letter again, once: to the same actor, with the same sender, type, payload and
     * correlation id. Once the outcome of the failed message is no longer kept, the sender is the dead-letters actor.
     */
    Redrive: {
      /** The id of the failed message. */
      messageId: string;
    };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
  };

  /**
   * One failed message, as the `Failed` of its watch told it, and what became of a redrive of it. It holds exactly one
   * of `payload` and `payloadJson`.
   */
  export type DeadLetter = {
    /** The actor the failed message was for. */
    actor: string;
    /** How often it was claimed. */
    attempts: number;
    /** What failed. */
    cause:
      /**
       * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
       * stored.
       */
      | "handler"
      /**
       * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
       * or a panic outside the handler.
       */
      | "node"
      /** The handler refused the message for good (a permanent failure). */
      | "refused"
      /** The turn ran past its maximum duration. */
      | "timeout"
      /** The message cannot be decoded. */
      | "message"
      /** The state or the address of the actor cannot be read by its type. */
      | "state"
      /** The effects of the turn were refused, or its commit was rejected or refused. */
      | "commit"
      /** The message reached the claim limit (ADR 0025). */
      | "claim-limit";
    /** Its correlation id; null when it has none. */
    correlationId?: string | null;
    /** The error it failed with. */
    error: string;
    /** Its sender; null for a message sent from outside a turn. */
    from?: string | null;
    /** Its type name. */
    messageType: string;
    /** Its payload, when it is at most 61 levels deep: any JSON value, null too. */
    payload?: unknown;
    /** The compact JSON text of its payload, when it is deeper than 61 levels. */
    payloadJson?: string;
    /** When the letter was recorded (store time). */
    recordedAt: string;
    /**
     * Why the last redrive sent nothing: the kept payload cannot be read or sent, or the type of the actor no longer
     * takes the message.
     */
    redriveError?: string | null;
    /** The id of the message a redrive sent; once set, the letter is not sent again. */
    redrivenAs?: string | null;
    /**
     * The `seq` of the notification that told of it: it grows with every message of the store, so it orders letters
     * recorded at the same store time.
     */
    seq: number | bigint;
  } & (
    | {
        payload: unknown;
      }
    | {
        payloadJson: unknown;
      }
  );
}

/** The actor of the type `cicada.debouncer` with this key. */
export function cicadaDebouncer(key: string): ActorRef<cicadaDebouncer.State, cicadaDebouncer.Messages> {
  return { type: "cicada.debouncer", key };
}

export namespace cicadaDebouncer {
  /**
   * The state of a [`Debouncer`]: its quiet period and longest wait, fixed at its create, and the burst it keeps. Build
   * it with `DebouncerState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"quiet":"PT2S","maxWait":"PT5S"}`, with `pending`, `firstAt` and `armed` while it keeps a burst.
   */
  export type State = {
    /** The id of the armed `Flush`; absent or null between bursts, and may be absent with `pending`. */
    armed?: string | null;
    /** The store time the first submission of the burst was handled; present exactly with `pending`. */
    firstAt?: string | null;
    /**
     * The longest time from the first submission of a burst to its scheduled flush, as an ISO-8601 duration; at
     * least `quiet` and at most `MAX_DELAY`.
     */
    maxWait: string;
    /** The latest submission of the burst; absent or null between bursts. */
    pending?: DebouncedMessage | null;
    /**
     * How long a burst must be quiet before its kept submission is sent, as an ISO-8601 duration; positive and at
     * most `maxWait`.
     */
    quiet: string;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Sends the kept submission to its target, cancels the armed flush and clears the burst, in one commit; with
     * nothing kept it does nothing. Anyone may send it: the armed timer, or an operator who delivers early or
     * recovers a flush that failed. It sends what is kept when it runs, not what was kept when it was sent.
     */
    Flush: { [key: string]: never };
    /**
     * Replaces the kept submission with this one, its target, message, retry policy and correlation id together, and
     * arms a `Flush` at the quiet period from now, capped by the longest wait from the first submission of the burst.
     * The target is not checked until the flush.
     */
    Submit: {
      /** The message for the target. */
      message: StoredMessage;
      /**
       * The retry policy of the message at the target; none: that of the target's type, one attempt unless it says
       * otherwise. A retry there does not pass the debouncer again.
       */
      retry?: RetryPolicy | null;
      /** The target. */
      to: string;
    };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  /** The submission a debouncer keeps: what a flush sends, where, and with which retry policy and correlation id. */
  export type DebouncedMessage = {
    /** The correlation id of the submission, which the target's message carries. */
    correlationId?: string | null;
    /** The message for the target. */
    message: StoredMessage;
    /**
     * The retry policy of the message at the target; none: that of the target's type, one attempt unless it says
     * otherwise.
     */
    retry?: RetryPolicy | null;
    /** The target. */
    to: string;
  };

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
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
}

/** The actor of the type `cicada.event` with this key. */
export function cicadaEvent(key: string): ActorRef<cicadaEvent.State, cicadaEvent.Messages> {
  return { type: "cicada.event", key };
}

export namespace cicadaEvent {
  /**
   * The state of an [`Event`]: the subscribed flow types, in the order they subscribed, each once.
   *
   * On the wire: `{"flows":["shop.email","shop.fulfil"]}`; `flows` defaults to empty. A decoded state is checked: at
   * most 100 unique type names.
   */
  export type State = {
    /** The type names of the subscribed flows, in the order they subscribed; at most 100, each once; absent: none. */
    flows?: string[];
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Creates one run of each subscribed flow type with `input`, keyed by this message's id, and sends each a
     * `Continue`, all in one commit.
     */
    Publish: {
      /** The input of each run: any JSON value, `null` included, but not absent. */
      input: unknown;
    };
    /**
     * A `Publish` whose input is `{"items": [...]}`: one run of each flow type for the whole batch, also an empty
     * one. A batcher whose message type is `PublishBatch` sends it as it is.
     */
    PublishBatch: {
      /** The items of the batch. */
      items: unknown[];
    };
    /**
     * Adds a flow type to the end of the list; a type held already changes nothing, also at the limit of 100. A name
     * that is no type name, or a 101st type, is refused for good. The registry is not read: the type is checked when
     * an event is published.
     */
    Subscribe: {
      /** The type name of the flow. */
      flow: string;
    };
    /**
     * Removes a flow type; one not held changes nothing. A name that is no type name is refused for good. The runs
     * it started stay.
     */
    Unsubscribe: {
      /** The type name of the flow. */
      flow: string;
    };
  };
}

/** The actor of the type `cicada.heartbeat-watch` with this key. */
export function cicadaHeartbeatWatch(key: string): ActorRef<cicadaHeartbeatWatch.State, cicadaHeartbeatWatch.Messages> {
  return { type: "cicada.heartbeat-watch", key };
}

export namespace cicadaHeartbeatWatch {
  /**
   * The state of a [`HeartbeatWatch`]: its allowed silence, target, alarm and retry policy, fixed at its create, and its
   * round. Build it with `HeartbeatWatchState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"silence":"P1D","target":"ops/_","alarm":{"type":…,"payload":…}}`, with `retry`, `status`,
   * `lastBeatAt` and `armed`.
   */
  export type State = {
    /** The alarm. */
    alarm: StoredMessage;
    /** The id of the armed `Expire`: present exactly while `alive`. */
    armed?: string | null;
    /** The store time of the last handled `Beat`: absent or null while `waiting`, present otherwise. */
    lastBeatAt?: string | null;
    /**
     * The retry policy of the alarm at the target; absent or null: that of the target's type, one attempt unless it
     * says otherwise.
     */
    retry?: RetryPolicy | null;
    /**
     * How long the watched thing may be silent before the alarm, as an ISO-8601 duration; positive and at most
     * `MAX_DELAY`.
     */
    silence: string;
    /** `waiting`, `alive` or `silent`; absent: `waiting`. */
    status?: HeartbeatStatus;
    /** Where the alarm goes. */
    target: string;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * A sign of life: sets `lastBeatAt` to the store time of this turn and the status to `alive`, and replaces the
     * armed timer with an `Expire` due after the allowed silence, in one commit. It starts a round in `waiting` and
     * in `silent`. A host may send one with the create, to detect a thing that never beats.
     */
    Beat: { [key: string]: never };
    /**
     * The timer: sent by the watch to itself, with a retry policy. Before the deadline it arms itself again at the
     * deadline; at or after it, it sends the alarm and sets the status to `silent`.
     */
    Expire: { [key: string]: never };
    /**
     * Arms the timer of the `alive` round again at its unchanged deadline, due at once when that has passed, and
     * keeps `lastBeatAt`: the recovery of a timer that was purged, cancelled or failed for good. In `waiting` and
     * `silent` it does nothing.
     */
    Rearm: { [key: string]: never };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  /** Where a heartbeat watch is in its round. */
  export type HeartbeatStatus =
    /** Created, with no `Beat` handled yet: no timer and no `lastBeatAt`. */
    | "waiting"
    /** A `Beat` was handled and its silence round runs: `lastBeatAt` and `armed` are set. */
    | "alive"
    /** The round's silence passed and its alarm was sent: `lastBeatAt` stays, `armed` is cleared. */
    | "silent";

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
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
}

/** The actor of the type `cicada.job-graph` with this key. */
export function cicadaJobGraph(key: string): ActorRef<cicadaJobGraph.State, cicadaJobGraph.Messages> {
  return { type: "cicada.job-graph", key };
}

export namespace cicadaJobGraph {
  /**
   * The state of a [`JobGraph`] run: its graph, in-flight limit and report target, given at its create, its status, and
   * per job its status, output and attempts. Build it with `JobGraphState::new`; a decoded state is checked the same
   * way, so a bad graph never becomes a run.
   *
   * On the wire: `{"maxInFlight":2,"reportTo":"ci/run-7","reportType":"GraphEnded","status":"running","endedAt":null,
   * "ends":0,"jobs":[{"name":"build","needs":[],"to":"builder/run-7","messageType":"Build","cancelType":null,"input":{},
   * "status":"waiting","output":null,"attempts":[]}]}`; `status`, `endedAt`, `ends` and a job's `cancelType`, `status`,
   * `output` and `attempts` may be left out of a create.
   */
  export type State = {
    /** The correlation id the run's messages carry: that of the same `Start`, at most 1,000 characters. Absent: none. */
    correlationId?: string | null;
    /** The store time it ended; set exactly when it ended. Absent: null. */
    endedAt?: string | null;
    /** How many times the run ended, the number of its current end; 1 or more on an ended run. Absent: 0. */
    ends?: number;
    /**
     * The headers the run's messages carry: those of its first `Start` with headers or a correlation id, without
     * trace context (`traceparent`, `tracestate`, `baggage`, `cicada-link-*`), at most 1,024 bytes of names and
     * values. Absent: none.
     */
    headers?: { [key: string]: string };
    /**
     * The jobs, in graph order, 1 through 100, without a cycle; at most `maxInFlight` run, a started job's needs all
     * succeeded, and a job is skipped, without an attempt, exactly when it did not start and a job it needs failed,
     * was skipped or cancelled.
     */
    jobs: JobEntry[];
    /** The most jobs that run at once, dispatched or not; 1 through 100. */
    maxInFlight: number;
    /** The target of the end report. */
    reportTo: string;
    /**
     * The message type of the end report, whose payload is a `JobGraphEnd`; not empty, at most 200 characters,
     * without NUL.
     */
    reportType: string;
    /**
     * The status of the run: ended exactly when no job runs and none can start, then `succeeded` when every job
     * succeeded, else `failed` when a job failed, else `cancelled`. Absent: `running`.
     */
    status?: JobGraphStatus;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Cancels `job`, or every job when it is absent: a waiting job becomes `cancelled`, and so does a running one, whose
     * attempt ends with outcome `cancelled` and reason `cancelled`; its worker is told when the job names a
     * `cancelType` and its job message was sent. Ended and skipped jobs, and an ended run, are left alone, so a
     * repeated `Cancel` changes nothing. A job name the run does not have is refused for good with the state unchanged.
     * Then, in its commit, the dependents of a cancelled job are skipped, ready jobs start in the freed slots and the
     * run may end: `cancelled` when no job failed.
     */
    Cancel: {
      /** The job; absent or null: every job. */
      job?: string | null;
    };
    /**
     * Sends the job message of `attempt` when it is still the job's current attempt, not yet dispatched, while the
     * job is running. Sent by the run to itself, with a retry policy.
     */
    Dispatch: {
      /** The attempt to dispatch. */
      attempt: number;
      /** The job. */
      job: string;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /**
     * Sends the end report of the run's current end to the report target when the run has ended; on a running run it
     * does nothing. The run sends it itself in the commit that ends it; anyone may send it again, for a report that was
     * lost or whose target was gone, so a report target can get the same report, with the same `end`, more than once.
     */
    Report: { [key: string]: never };
    /**
     * The result of one attempt of a job, from its worker or whoever the work was handed to: the sender is not
     * checked. Taken only when the job is `running` and `attempt` is its current attempt: the attempt ends with the
     * outcome and reason, the job takes the outcome and keeps `output`, and ready jobs start. Any other result is
     * refused for good with the reason and the state unchanged, so the store keeps it as a failed message of the run.
     */
    Result: {
      /** The attempt it reports, from the [`JobStart`]. */
      attempt: number;
      /** The job. */
      job: string;
      /** How the attempt ended. */
      outcome: JobOutcome;
      /** What the job made, any JSON value of at most 16 KiB and 32 levels; absent or null: none. */
      output?: unknown;
      /** Why it ended so, at most 2,000 characters; absent or null: none. */
      reason?: string | null;
    };
    /**
     * Puts `job` back to `waiting` when it is `failed` or `cancelled` and none of its needs is `failed`, `skipped` or
     * `cancelled`: its output is cleared and its attempts are kept. In the same commit every `skipped` job becomes
     * `waiting` and the skips are computed again, an ended run goes back to `running` with no end time, and ready jobs
     * start, the retried one with the next attempt number. Results and failures of a replaced attempt stay refused or
     * ignored, and its `SendCancel` still tells its worker. Refused for good with the state unchanged: an unknown job,
     * a job that is not `failed` or `cancelled`, a job with such a need, a job whose last attempt number is the
     * largest, and an ended run whose count of ends is the largest.
     */
    Retry: {
      /** The job. */
      job: string;
    };
    /**
     * Sends the job's `cancelType` with a [`JobCancel`] to its target while `attempt` is still kept, was dispatched
     * and ended `cancelled`, whatever the job's status is by then. Sent by the run to itself, with a retry policy, in
     * the commit of the `Cancel`; so a gone worker fails only this message.
     */
    SendCancel: {
      /** The cancelled attempt. */
      attempt: number;
      /** The job. */
      job: string;
    };
    /**
     * Starts every ready job, in graph order, while fewer jobs run than the in-flight limit. Send it with the create,
     * in one commit; once nothing more can start it does nothing, so a second one is harmless.
     */
    Start: { [key: string]: never };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
  };

  /** How an attempt ended, as the run keeps it: the outcome of its result, or `cancelled` by a `Cancel`. */
  export type AttemptOutcome =
    /** The job did its work. */
    | "succeeded"
    /** The job did not do its work. */
    | "failed"
    /** The job was cancelled while the attempt was open. */
    | "cancelled";

  /** One attempt of a job: the last one of a job is its current attempt. */
  export type JobAttempt = {
    /** Its number, per job from 1. */
    attempt: number;
    /**
     * The store time of the commit that sent its job message; null until then, and for good when that failed or when
     * a `Result` ended the attempt before its `Dispatch` ran (the sender of a result is not checked).
     */
    dispatchedAt?: string | null;
    /** The store time it ended; null while open. */
    endedAt?: string | null;
    /** How it ended; set exactly when it ended. */
    outcome?: AttemptOutcome | null;
    /** Why it ended so, at most 2,000 characters; only on an ended attempt. */
    reason?: string | null;
  };

  /** A job of a run: its definition, its status, its output and its attempts. */
  export type JobEntry = {
    /**
     * Its attempts, oldest first, at most 20, numbered consecutively; the last is the current one and the only one
     * that may be open. Absent: none.
     */
    attempts?: JobAttempt[];
    /**
     * The message type through which its running worker is told it was cancelled, whose payload is a [`JobCancel`]; not
     * empty, at most 200 characters, without NUL. Absent or null: the worker is not told.
     */
    cancelType?: string | null;
    /** Its input: any JSON value of at most 16 KiB and 32 levels. */
    input: unknown;
    /**
     * The message type of its job message, whose payload is a [`JobStart`]; not empty, at most 200 characters,
     * without NUL.
     */
    messageType: string;
    /** Its name: 1 through 64 ASCII letters, digits, `-`, `_` or `.`, unique in the graph. */
    name: string;
    /** The jobs that must succeed before it starts, each a job of the graph other than itself, named once. */
    needs: string[];
    /** The output of its last result; absent or null: none. */
    output?: unknown;
    /**
     * Its status, matching its last attempt: `running` has an open one, `succeeded` and `failed` one that ended so,
     * `skipped` none, and `waiting` and `cancelled` none or one that ended `failed` or `cancelled`. Absent: `waiting`.
     */
    status?: JobStatus;
    /** The target of its job message. */
    to: string;
  };

  /** The status of a run. */
  export type JobGraphStatus =
    /** A job runs or can start. */
    | "running"
    /** Ended: every job succeeded. */
    | "succeeded"
    /** Ended: a job failed. */
    | "failed"
    /** Ended: a job was cancelled, none failed. */
    | "cancelled";

  /** How an attempt ended, as its worker reports it in a `Result`: a worker cannot report `cancelled`. */
  export type JobOutcome =
    /** The job did its work. */
    | "succeeded"
    /** The job did not do its work. */
    | "failed";

  /** The status of a job. */
  export type JobStatus =
    /**
     * Not started: some job it needs has not succeeded, or no room was free. A retried job keeps its old attempts, the
     * last one ended `failed` or `cancelled`.
     */
    | "waiting"
    /** Its current attempt is open: dispatched or about to be. */
    | "running"
    /** Its last attempt succeeded. */
    | "succeeded"
    /** Its last attempt failed; the jobs that need it are skipped. */
    | "failed"
    /** Never run, without an attempt: a job it needs, directly or through other jobs, failed, was skipped or cancelled. */
    | "skipped"
    /**
     * Cancelled by a `Cancel` while waiting or running: its last attempt, when it has one, ended `cancelled`, or
     * `failed` when it was cancelled while waiting after a `Retry`.
     */
    | "cancelled";
}

/** The actor of the type `cicada.node-down` with this key. */
export function cicadaNodeDown(key: string): ActorRef<cicadaNodeDown.State, cicadaNodeDown.Messages> {
  return { type: "cicada.node-down", key };
}

export namespace cicadaNodeDown {
  /**
   * The state of a [`NodeDownMonitor`]: its topic, fixed at its create, the nodes it alerted, its timer and the result
   * of its last check. Build it with `NodeDownMonitorState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"topic":{"name":"ops"}}`, with `alerted`, `armed`, `nextPollAt`, `lastCheckedAt` and `lastProblem`.
   */
  export type State = {
    /**
     * The dead node rows alerted and still dead at the last successful check, by node id: the `startedAt` and
     * `lastSeen` of each; at most 1000, absent: none.
     */
    alerted?: { [key: string]: NodeDownWatermark };
    /** The id of the armed `Poll`: present exactly when `nextPollAt` is. */
    armed?: string | null;
    /** The sample time of the last successful check; absent or null before the first. */
    lastCheckedAt?: string | null;
    /**
     * `unavailable`, `timeout`, `invalid` or `tooManyNodes`: why the last check failed; absent or null after a
     * successful one.
     */
    lastProblem?: NodeReadProblem | null;
    /** When the armed `Poll` is due: present exactly when `armed` is. */
    nextPollAt?: string | null;
    /** The topic each `NodeDown` is published to: `cicada.topic/<name>`. */
    topic: RawTopic;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * The timer: sent by the monitor to itself, with a retry policy. Before `nextPollAt` it arms itself again at that
     * time; at or after it, it reads the node table, publishes what is new and arms the next `Poll`.
     */
    Poll: { [key: string]: never };
    /**
     * Starts the monitor, or arms its timer again after it was purged, cancelled or failed for good: cancels the
     * armed `Poll` and arms one at `nextPollAt`, due at once when that has passed or was never set. Keeps `alerted`, so
     * it never repeats an alert by itself.
     */
    Rearm: { [key: string]: never };
  };

  /** The row timestamps of a node that was alerted: the same pair seen dead again alerts no more. */
  export type NodeDownWatermark = {
    /** Store time of the row's latest heartbeat. */
    lastSeen: string;
    /** Store time of the row's first heartbeat. */
    startedAt: string;
  };

  /** Why the last check read no usable sample of the node table. Only the category is kept, never an error text. */
  export type NodeReadProblem =
    /** The source failed: the store could not be read. */
    | "unavailable"
    /** The read took longer than five seconds. */
    | "timeout"
    /**
     * The sample was refused: a node id twice, an id or detail out of bounds, times out of order or past
     * `9999-12-31`, a sample time before the last one, or a `lastSeen` before the alerted one of the same row.
     */
    | "invalid"
    /** The sample held more than 1000 node rows. */
    | "tooManyNodes";

  /** A topic in the state, as its ref: `cicada.topic/<name>`. */
  export type RawTopic = {
    /** The name of the topic. */
    name: string;
  };
}

/** The actor of the type `cicada.permits` with this key. */
export function cicadaPermits(key: string): ActorRef<cicadaPermits.State, cicadaPermits.Messages> {
  return { type: "cicada.permits", key };
}

export namespace cicadaPermits {
  /**
   * The state of a [`Permits`] pool: its capacity and queue bound, given at its create, its holders in the order they
   * were granted, its waiting requests in FIFO order, and the next grant number. Build it with `PermitsState::new`; a
   * decoded state is checked the same way.
   *
   * On the wire: `{"capacity":4,"maxWaiting":100,"nextGrant":1,"holders":[],"waiting":[]}`; `nextGrant`, `holders` and
   * `waiting` may be left out of a create.
   */
  export type State = {
    /**
     * The most holders that are granted at once; 0 through 1000, 0 pauses the pool. After a shrink more may hold
     * until they release.
     */
    capacity: number;
    /** The holders, in the order they were granted, each request ID once in the books; absent: none. */
    holders?: PermitHolder[];
    /** The most waiting requests; 0 through 1000. */
    maxWaiting: number;
    /** The number of the next grant, at least 1; it only goes up. Absent: 1. */
    nextGrant?: number | bigint;
    /** The waiting requests, in FIFO order, at most `maxWaiting`, each request ID once in the books; absent: none. */
    waiting?: WaitingRequest[];
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Asks one permit for `request`, and names where its notices go. With room it grants at once; otherwise the request
     * waits in FIFO order; with the queue full it is refused and nothing is recorded. The answer, `granted`, `queued` or
     * `refused`, goes to the target in this commit, so a target that is gone, and that a message does not
     * create, rejects it and nothing is recorded. A repeated `Acquire` of a holder answers `granted` with the same
     * number, one of a waiting request `queued` with its place kept; both keep the target of the first. A request ID
     * is forgotten at its release: use a fresh one per attempt.
     */
    Acquire: {
      /**
       * The message type of the notices, whose payload is a [`PermitNotice`]; not empty, at most 200 characters,
       * without NUL.
       */
      messageType: string;
      /** The request: names this attempt. */
      request: string;
      /** The target of the notices. */
      to: string;
    };
    /**
     * Asks one permit for `request` for a flow run (ADR 0091), which acts as `Acquire` with the run of `reply` as the
     * target, except as said here. Build it with [`PermitsMsg::acquire_with`]. The run gets exactly one answer, as
     * the `Reply` to its request: `granted` with the grant number, in this commit or later from the queue; `refused`,
     * in this commit; or `cancelled`, when a `Withdraw` or a `Cancel` ends the request before its grant. It never gets
     * `queued` nor a `check`. A request whose run is the pool itself is refused for good; so is one out of bounds,
     * built by hand: its run then never hears. The pool watches the run, and its deletion frees its permit or takes
     * its request out of the queue. A repeat keeps the first target: a holder is answered `granted` again through it,
     * a waiting route gets nothing.
     */
    AcquireWithReply: {
      /** The run and the request message the answer goes to. */
      reply: ReplyTo;
      /** The request: names this attempt. */
      request: string;
    };
    /**
     * Sends a `check` notice to every request of an actor in the books, holders with their grant number and waiting
     * requests without, each in a turn of its own; a request of a flow run gets none. A holder whose `granted` notice
     * has not committed yet gets none: its grant is on its way, and the next audit checks it; so a grant number
     * reaches a holder only through `granted`. It frees nothing: a holder whose work is confirmed stopped answers with
     * `Release`, a waiting request that gave up with `Cancel`.
     */
    Audit: { [key: string]: never };
    /**
     * Takes a waiting request out of the queue; ignored for a holder, which releases with its grant number instead,
     * and for a request the pool does not know, also one that still waits for its retry. For the request of an actor,
     * which needs no answer; a flow run, which waits for one, sends `Withdraw`. A waiting request of a flow run is
     * answered `cancelled` in this commit, with the headers and the correlation id of its request; if the run is
     * gone, this commit is rejected and the run's deletion frees the request.
     */
    Cancel: {
      /** The request. */
      request: string;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /**
     * Sends `request` what is true when it runs: its `granted` notice, or with `check` a `check` notice; nothing for a
     * request no longer in the books, and no `check` to a holder not yet told of its grant. Sent by the pool to itself,
     * with a retry policy.
     */
    Notify: {
      /** A `check` of an audit; false: a grant. */
      check: boolean;
      /** The request. */
      request: string;
    };
    /**
     * Frees the permit of `request` when it holds `grant`; ignored otherwise, so a late release of an earlier grant
     * frees nothing.
     */
    Release: {
      /** The grant number it releases. */
      grant: number | bigint;
      /** The request. */
      request: string;
    };
    /**
     * Sets the capacity, 0 through 1,000; 0 pauses the pool. A growth grants to the head of the queue; a shrink
     * revokes nothing, and new grants wait until fewer hold than the capacity.
     */
    Resize: {
      /** The new capacity. */
      capacity: number;
    };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
    /**
     * Ends the request of a flow run wherever it is, and always answers it (ADR 0111). In this commit, a waiting
     * request leaves the queue and is answered `cancelled`; a holder is answered `granted` with its number, also when
     * it was told before; and for a request the pool does not know, its message is cancelled when it still waits in
     * the pool's mailbox, as for its retry, and the run is answered `cancelled`, so nothing is granted later. The
     * pool finds the request by `reply`, so a run that repeated the request ID of another gets `cancelled`, never the
     * other's grant. A route to the pool itself is refused for good; if the run is gone, this commit is rejected.
     */
    Withdraw: {
      /** The route of its `AcquireWithReply`: [`Step::reply_to`](crate::Step::reply_to) of the request. */
      reply: ReplyTo;
      /** The request, which the answer to an unknown one names. */
      request: string;
    };
  };

  /** A holder of a permit. */
  export type PermitHolder = {
    /** The correlation id of its `Acquire`, given to its notices sent in later turns; absent: none. */
    correlationId?: string | null;
    /** Its grant number: at least 1, below the pool's `nextGrant`. */
    grant: number | bigint;
    /**
     * The headers of its `Acquire`, without trace context and within 1,024 bytes of names and values: the pool sets
     * them on its own `Notify` for this request, so `CopyHeaders` carries them on to the notice; absent: none.
     */
    headers?: { [key: string]: string };
    /**
     * The message type of its notices, for a request of an actor; not empty, at most 200 characters, without NUL.
     * Absent for a request of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
     */
    messageType?: string | null;
    /**
     * True once a `granted` notice to it committed; while false, a grant `Notify` that is refused or finds its target
     * gone frees the permit.
     */
    notified: boolean;
    /**
     * The id of the request message of the flow run `to`, for an `AcquireWithReply`: its notices go to the run as the
     * `Reply` to it. Absent for a request of an actor.
     */
    replyRequest?: string | null;
    /** The request; not empty, at most 200 characters, without NUL. */
    request: string;
    /**
     * When it got its permit: the store time of the turn that granted it. Absent when an
     * older version of Cicada granted it.
     */
    since?: string | null;
    /** The target of its notices: an actor, or the flow run of `replyRequest`. */
    to: string;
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

  /** A request waiting for a permit. */
  export type WaitingRequest = {
    /** The correlation id of its `Acquire`, given to its notices sent in later turns; absent: none. */
    correlationId?: string | null;
    /**
     * The headers of its `Acquire`, without trace context and within 1,024 bytes of names and values: the pool sets
     * them on its own `Notify` for this request, so `CopyHeaders` carries them on to the notice; absent: none.
     */
    headers?: { [key: string]: string };
    /**
     * The message type of its notices, for a request of an actor; not empty, at most 200 characters, without NUL.
     * Absent for a request of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
     */
    messageType?: string | null;
    /**
     * The id of the request message of the flow run `to`, for an `AcquireWithReply`: its notices go to the run as the
     * `Reply` to it. Absent for a request of an actor.
     */
    replyRequest?: string | null;
    /** The request; not empty, at most 200 characters, without NUL. */
    request: string;
    /**
     * When it joined the queue: the store time of the turn that queued it. Absent when an
     * older version of Cicada queued it.
     */
    since?: string | null;
    /** The target of its notices: an actor, or the flow run of `replyRequest`. */
    to: string;
  };
}

/** The actor of the type `cicada.placement` with this key. */
export function cicadaPlacement(key: string): ActorRef<cicadaPlacement.State, cicadaPlacement.Messages> {
  return { type: "cicada.placement", key };
}

export namespace cicadaPlacement {
  /**
   * The state of a [`Placement`] pool: its silence time, node limit, line limit and holder limit, given at its create
   * and changed by `Configure`, where its notices go, the nodes it knows by node id, the next grant number, its holders
   * in the order they were granted, its waiting asks in line order, the contests of resource keys, the `full` mark, and
   * the time and id of its armed check.
   * Build it with `PlacementState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"silence":"PT1M","maxNodes":1000,"maxWaiting":100,"maxHolders":1000,"alerts":null,"nodes":{},
   * "nextGrant":1,"holders":[],"waiting":[],"contested":[],"armed":null,"armedId":null}`; `full` is written only while
   * it is set, and `alerts`, `nodes`, `nextGrant`, `holders`, `waiting`, `contested`, `full`, `armed` and `armedId` may
   * be left out of a create.
   */
  export type State = {
    /** Where its notices go; absent or null: no notices. */
    alerts?: PlacementAlerts | null;
    /** The time of the armed `Check`: present exactly while a node is live, a contest is listed or `full` is set. */
    armed?: string | null;
    /** The id of the armed `Check`: present exactly with `armed`. */
    armedId?: string | null;
    /**
     * The offers of resource keys that another live node held, at most 1,000 (more than `maxNodes` after a lower
     * limit), each key and node once; absent: none.
     */
    contested?: PlacementContest[];
    /**
     * The last offer of a new node ignored because the pool knew `maxNodes` nodes or more, kept for one silence time
     * after its `at` or until an offer adds a node; absent or null: none.
     */
    full?: PlacementFull | null;
    /**
     * The holders, in the order they were granted, at most 1,000 (more than `maxHolders` after a lower limit), each on
     * a known node, each holder id once among the holders and waiting asks; absent: none.
     */
    holders?: PlacementHolder[];
    /** The most holders of the pool at once; 1 through 1000. */
    maxHolders: number;
    /** The most nodes the pool knows; 1 through 1000. */
    maxNodes: number;
    /** The most asks that wait in the line; 0 through 1000. */
    maxWaiting: number;
    /** The number of the next grant, at least 1; it only goes up. Absent: 1. */
    nextGrant?: number | bigint;
    /**
     * The nodes it knows, by node id (1 through 200 characters, not blank, without NUL), at most 1,000 (more than
     * `maxNodes` after a lower limit); absent: none.
     */
    nodes?: { [key: string]: PlacementNode };
    /** How long a node may go without an offer before it is silent, as an ISO-8601 duration; 1 second through 1 day. */
    silence: string;
    /**
     * The waiting asks, in line order, at most 1,000 (more than `maxWaiting` after a lower limit), each holder id once
     * among the holders and waiting asks; absent: none.
     */
    waiting?: PlacementAsk[];
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Sends the alert target a notice about `node`, in a turn of its own so that a failing target fails only this
     * alert; nothing without a target. Sent by the pool to itself.
     */
    Alert: {
      /** What happened to it. */
      kind: PlacementNoticeKind;
      /** The node it is about. */
      node: string;
    };
    /** Sets where the pool's notices go, replacing the target before. */
    Alerts: {
      /**
       * The message type of the notices, whose payload is a [`PlacementNotice`]; not empty, at most 200 characters,
       * without NUL.
       */
      messageType: string;
      /** The target of the notices. */
      to: string;
    };
    /**
     * Asks a place for `holder` on a node with every one of `needs` (sorted, each once), and names where its answer
     * goes. It is granted on the live node with a free place and every need that has the most free places, ties to
     * the smaller node id; queued when only silent or full nodes have the needs, or the pool holds `maxHolders` or
     * more; refused with `noNode` when no node of the pool has them, `lineFull` when it must wait and the line holds
     * `maxWaiting` asks or more, and `poolFull` when a place fits but the pool holds `maxHolders` or more and the line
     * is full. The [`PlacementAnswer`] goes to the target in this commit, so a target that is gone, and that a
     * message does not create, fails the ask and nothing is recorded. A repeated `Ask` of a holder answers `granted`
     * with the same grant and node, one of a waiting ask `queued`; both keep the first ask's needs and target. A
     * holder id is forgotten at its release: use a fresh one per attempt. The pool watches the target from the commit
     * that records the ask, and when it is deleted frees its places and takes its waiting asks out of the line; an ask
     * whose target is the pool itself is refused for good.
     */
    Ask: {
      /** The holder: names this attempt, unique among the holders and waiting asks of the pool. */
      holder: string;
      /**
       * The message type of the answer, whose payload is a [`PlacementAnswer`]; not empty, at most 200 characters,
       * without NUL.
       */
      messageType: string;
      /** The labels a node must have: at most 32, each 1 through 100 characters without NUL. */
      needs: string[];
      /** The target of the answer. */
      to: string;
    };
    /**
     * Asks a place for `holder` for a flow run (ADR 0091), which acts as `Ask` with the run of `reply` as the target,
     * except as said here. Build it with [`PlacementMsg::ask_with`]. The run gets exactly one answer, as the `Reply`
     * to its request: `granted` with the grant number and the node, in this commit or later from the line; `refused`
     * with its reason, in this commit; `cancelled`, when a `Withdraw` or a `Cancel` ends the ask first; or `gone`,
     * when its node is declared gone before it was told of its grant. It never gets `queued`, nor `gone` after its
     * `granted`. A route whose run is the pool itself is refused for good; so is an ask out of bounds, built by hand:
     * its run then never hears. The pool watches the run, and its deletion frees its places and takes its ask out of
     * the line. A repeat keeps the first target: a holder is answered `granted` again through it, a waiting route
     * gets nothing.
     */
    AskWithReply: {
      /** The holder: names this attempt, unique among the holders and waiting asks of the pool. */
      holder: string;
      /** The labels a node must have: at most 32, each 1 through 100 characters without NUL. */
      needs: string[];
      /** The run and the request message the answer goes to. */
      reply: ReplyTo;
    };
    /**
     * Takes a waiting ask out of the line; ignored for a holder, which releases with its grant number instead, and for
     * an ask the pool does not know, also one that still waits for its retry. For the ask of an actor, which needs no
     * answer; a flow run, which waits for one, sends `Withdraw`. A waiting ask of a flow run is answered `cancelled`
     * in this commit, with the headers and the correlation id of its ask; if the run is gone, this commit is rejected
     * and the run's deletion frees the ask.
     */
    Cancel: {
      /** The holder of the waiting ask. */
      holder: string;
    };
    /**
     * The silence timer: sent by the pool to itself, and counted only when it is the armed one (`armedId`). Marks each
     * live node not heard from for the silence time as silent, queues an `Alert` for each, removes each contest and
     * the `full` mark one silence time after its last offer, and arms the next check at the earliest end of a live
     * node's silence, of a contest or of the `full` mark, or clears `armed` when none is left. Run early (made due by
     * an operator) it arms itself again at `armed`;
     * any other `Check` the pool sent itself changes nothing, and one from another sender is refused for good.
     */
    Check: { [key: string]: never };
    /**
     * Changes the pool's settings, from anyone: each field set replaces its value, each absent one keeps it, within
     * the bounds of [`PlacementState::new`]. A limit below what the pool has removes nothing: the nodes, holders,
     * waiting asks and contests stay, and new ones are ignored, refused or queued until the count is below it. A
     * larger `maxHolders` grants waiting asks in this turn. A silence other than the current one, with a check armed,
     * arms the check at the new earliest end of a live node's silence, of a contest or of the `full` mark, at once
     * when that has passed, so a shorter one marks the quiet nodes silent in the next turn. Refused for good with the
     * state unchanged when no field is set, a value is out of bounds, or the silence of a node, a contest or the
     * `full` mark would end after the last representable instant. Unknown fields are ignored, as in every message of
     * the pool, so a misspelled field next to a valid one changes nothing.
     */
    Configure: {
      /** The most holders of the pool at once, 1 through 1,000. Absent: kept. */
      maxHolders?: number | null;
      /** The most nodes the pool knows, 1 through 1,000. Absent: kept. */
      maxNodes?: number | null;
      /** The most asks that wait in the line, 0 through 1,000. Absent: kept. */
      maxWaiting?: number | null;
      /**
       * How long a node may go without an offer before it is silent, as an ISO-8601 duration; 1 second through 1
       * day. Keep it above the members' offer interval. Absent: kept.
       */
      silence?: string | null;
    };
    /**
     * Stops new places on `node`: it keeps its holders, renews its offers and can go silent and come back, and an
     * offer does not clear the drain. Draining a draining node changes nothing; an unknown node is refused for good.
     */
    Drain: {
      /** The node. */
      node: string;
    };
    /**
     * A report, from anyone, such as a [`PlacementMember`] that found another host name in its node's row: another
     * machine, `host`, runs under the id of `node` (ADR 0071). For a live node it marks the node in `conflict` with
     * `host`, the node's own instance unless another instance marked it already, and the store time; a new mark is
     * told `conflict`. The node gets no new places while the mark has a `host`, which ends one silence time after the
     * last report (a mark set by an offer too ends as an offer's would, so when both would). Nothing for a silent
     * node, which gets no new places anyway; refused for good for an unknown node.
     */
    Duplicate: {
      /** The host name of the other machine, as the node table shows it. */
      host: string;
      /** The node id the other machine runs under. */
      node: string;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /**
     * Declares a silent node gone: removes it, frees all its places and tells each of its holders with a `gone`
     * answer, each in a turn of its own; a flow run only when it was not told of its grant yet. Refused for good for a
     * live node (it is heard from) and an unknown one. A later `Release` of those grants frees nothing; the node
     * offering again is a new node.
     */
    Gone: {
      /** The node; its status is `silent`. */
      node: string;
    };
    /**
     * Sends `holder` its `granted` answer when it still holds a place, and marks it as told; nothing otherwise. Sent
     * by the pool to itself for a grant from the line, in a turn of its own, with a retry policy.
     */
    Notify: {
      /** The holder. */
      holder: string;
    };
    /**
     * A node offers its places: replaces the node's entry with this instance, these labels (sorted, each once),
     * places and resource key, heard at the store time of this turn, and live. A silent node that offers is told
     * `back` to the alert target, whatever its instance. An offer of another instance than the recorded one while the
     * node is live changes no entry field: it marks the node in `conflict`, and a new mark is told `conflict`. An
     * offer of a resource key that another live node holds changes nothing for the node: it is recorded in
     * `contested`, and a new entry there is told `conflict` (ADR 0072). An offer of a node new to a pool that knows
     * `maxNodes` nodes or more changes no entry: it sets or moves the pool's `full` mark, and a new mark is told
     * `full` (ADR 0075). A new contest in a pool that lists `maxNodes` or more is refused for good. Send one at an
     * interval shorter than the silence time.
     */
    Offer: {
      /**
       * An id that tells two machines offering under one node id apart, kept across restarts, such as
       * `NodeIdentity::instance`. One drawn at each process start makes a restart within the silence time look
       * like a second machine.
       */
      instance: string;
      /** What the node offers, such as its processor kind: at most 32, each 1 through 100 characters without NUL. */
      labels: string[];
      /** The node id the member's node pins its actors under. */
      node: string;
      /** How many places the node offers, 0 through 1,000; 0 keeps the node known but full. */
      places: number;
      /**
       * The resource whose places these are, such as the Docker daemon's id (`RuntimeInfo::id` of
       * `cicada-containers`): 1 through 200 characters without NUL. One live node holds a key (ADR 0072). Absent:
       * none.
       */
      resource?: string | null;
    };
    /**
     * Cancels the armed check and arms a new one at its unchanged time, at once when that has passed: the recovery of
     * a check that was purged, cancelled or failed for good. Nothing when no node is live, no contest is listed and
     * the pool is not marked `full`.
     */
    Rearm: { [key: string]: never };
    /**
     * Frees the place of `holder` when it holds `grant`; ignored otherwise, so a late release of an older grant frees
     * nothing.
     */
    Release: {
      /** The grant number it releases. */
      grant: number | bigint;
      /** The holder. */
      holder: string;
    };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
    /**
     * Sends `holder` its `gone` answer for `grant` on `node`, to `to` as `messageType`, or to the flow run `to` as the
     * `Reply` to `replyRequest`: sent by the pool to itself for each holder of a node declared gone that is told, with
     * a retry policy, so a failing target fails only its own answer. It has exactly one of `messageType` and
     * `replyRequest`.
     */
    TellGone: {
      /** The grant number it held. */
      grant: number | bigint;
      /** The holder. */
      holder: string;
      /**
       * The message type of its answers, for an actor; not empty, at most 200 characters, without NUL. Absent for a
       * flow run.
       */
      messageType?: string | null;
      /** The node that is gone. */
      node: string;
      /** The id of the request message of the flow run `to`. Absent for an actor. */
      replyRequest?: string | null;
      /** The target of its answers: an actor, or the flow run of `replyRequest`. */
      to: string;
    };
    /**
     * Gives `node` new places again and grants the waiting asks that fit. Undraining a node that is not draining
     * changes nothing; an unknown node is refused for good.
     */
    Undrain: {
      /** The node. */
      node: string;
    };
    /**
     * Ends the ask of a flow run wherever it is, and always answers it (ADR 0111). In this commit, a waiting ask
     * leaves the line and is answered `cancelled`; a holder is answered `granted` with its number and node, also when
     * it was told before; and for an ask the pool does not know, its message is cancelled when it still waits in the
     * pool's mailbox, as for its retry, and the run is answered `cancelled`, so nothing is granted later. The pool
     * finds the ask by `reply`, so a run that repeated the holder id of another gets `cancelled`, never the other's
     * place. A route to the pool itself is refused for good; if the run is gone, this commit is rejected.
     */
    Withdraw: {
      /** The holder id of the ask, which the answer to an unknown one names. */
      holder: string;
      /** The route of its `AskWithReply`: [`Step::reply_to`](crate::Step::reply_to) of the request. */
      reply: ReplyTo;
    };
  };

  /** Where the notices of a pool go. */
  export type PlacementAlerts = {
    /** The message type of the notices; not empty, at most 200 characters, without NUL. */
    messageType: string;
    /** The target of the notices. */
    to: string;
  };

  /** An ask waiting in the line of a pool. */
  export type PlacementAsk = {
    /** The correlation id of its `Ask`, given to its answers sent in later turns; absent: none. */
    correlationId?: string | null;
    /**
     * The headers of its `Ask`, without trace context and within 1,024 bytes of names and values: the pool sets them
     * on its own `Notify` and `TellGone` for this holder, so `CopyHeaders` carries them on to the answer; absent: none.
     */
    headers?: { [key: string]: string };
    /** The holder; 1 through 200 characters without NUL. */
    holder: string;
    /**
     * The message type of its answers, for an ask of an actor; not empty, at most 200 characters, without NUL. Absent
     * for an ask of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
     */
    messageType?: string | null;
    /** The labels a node must have, sorted, each once; at most 32, each 1 through 100 characters without NUL. */
    needs: string[];
    /**
     * The id of the request message of the flow run `to`, for an `AskWithReply`: its answers go to the run as the
     * `Reply` to it. Absent for an ask of an actor.
     */
    replyRequest?: string | null;
    /**
     * When it joined the line: the store time of the turn that queued it. Absent when an
     * older version of Cicada queued it.
     */
    since?: string | null;
    /** The target of its answers: an actor, or the flow run of `replyRequest`. */
    to: string;
  };

  /**
   * An offer of another instance under a live node's id, which the pool ignored, or a report of another machine under
   * it (`Duplicate`, ADR 0071).
   */
  export type PlacementConflict = {
    /** The store time of the last conflicting offer or report. */
    at: string;
    /**
     * The host name of the other machine of the last report; set once a report marked the node, and the node gets no
     * new places while it is. 1 through 200 characters, not blank, without NUL. Absent: no report.
     */
    host?: string | null;
    /**
     * The other instance id: not the node's recorded one, except for a mark set only by reports, which names the
     * node's own; 1 through 200 characters, not blank, without NUL.
     */
    instance: string;
  };

  /**
   * An offer of a resource key that another live node held, which the pool ignored (ADR 0072): one per key and
   * offering node, kept for one silence time after the last such offer.
   */
  export type PlacementContest = {
    /** The store time of its last offer of the key while another live node held it. */
    at: string;
    /**
     * The node that offered it; 1 through 200 characters, not blank, without NUL. It may be one the pool does not
     * know.
     */
    node: string;
    /** The resource key; 1 through 200 characters without NUL. */
    resource: string;
  };

  /**
   * The mark of a full pool (ADR 0075): an offer of a node the pool did not know, ignored because the pool knew
   * `maxNodes` nodes or more. One per pool, kept for one silence time after the last such offer, or until an offer adds
   * a node.
   */
  export type PlacementFull = {
    /** The store time of the last ignored offer. */
    at: string;
    /** The node of the last ignored offer; 1 through 200 characters, not blank, without NUL. */
    node: string;
  };

  /** A holder of a place on a node of a pool. */
  export type PlacementHolder = {
    /** The correlation id of its `Ask`, given to its answers sent in later turns; absent: none. */
    correlationId?: string | null;
    /** Its grant number: at least 1, below the pool's `nextGrant`. */
    grant: number | bigint;
    /**
     * The headers of its `Ask`, without trace context and within 1,024 bytes of names and values: the pool sets them
     * on its own `Notify` and `TellGone` for this holder, so `CopyHeaders` carries them on to the answer; absent: none.
     */
    headers?: { [key: string]: string };
    /** The holder; 1 through 200 characters without NUL. */
    holder: string;
    /**
     * The message type of its answers, for an ask of an actor; not empty, at most 200 characters, without NUL. Absent
     * for an ask of a flow run. An entry has exactly one of `messageType` and `replyRequest`.
     */
    messageType?: string | null;
    /** The needs of its ask, sorted, each once; at most 32, each 1 through 100 characters without NUL. */
    needs: string[];
    /** The node id of its place: a node the pool knows. */
    node: string;
    /**
     * True once a `granted` answer to it committed; while false, a `Notify` that is refused or finds its target gone
     * frees the place.
     */
    notified: boolean;
    /**
     * The id of the request message of the flow run `to`, for an `AskWithReply`: its answers go to the run as the
     * `Reply` to it. Absent for an ask of an actor.
     */
    replyRequest?: string | null;
    /**
     * When it got its place: the store time of the turn that granted it. Absent when an
     * older version of Cicada granted it.
     */
    since?: string | null;
    /** The target of its answers: an actor, or the flow run of `replyRequest`. */
    to: string;
  };

  /** What a pool knows of a node: its last offer and whether it is heard from. */
  export type PlacementNode = {
    /**
     * The last offer of another instance, ignored, or the last report of another machine, while it was live; set only
     * while it is live. Absent: none.
     */
    conflict?: PlacementConflict | null;
    /** Whether an operator drained it: it gets no new places until `Undrain`. Absent: false. */
    draining?: boolean;
    /** The store time of the turn of its last offer. */
    heardAt: string;
    /** The instance id of its last offer; 1 through 200 characters, not blank, without NUL. */
    instance: string;
    /** The labels of its last offer, sorted, each once; at most 32, each 1 through 100 characters without NUL. */
    labels: string[];
    /** The places of its last offer, 0 through 1,000. */
    places: number;
    /**
     * The resource key of its last offer; 1 through 200 characters without NUL. While it is live no other live node
     * has this key. Absent: none.
     */
    resource?: string | null;
    /** Whether it is heard from. */
    status: PlacementNodeStatus;
  };

  /** Whether a node of a pool is heard from. */
  export type PlacementNodeStatus =
    /** Heard from within the silence time. */
    | "live"
    /** Not heard from for the silence time: it gets no new places until it offers again. */
    | "silent";

  /** What a notice of a pool says about a node. More kinds may come: a match on it needs a wildcard arm. */
  export type PlacementNoticeKind =
    /** The node was not heard from for the silence time: it gets no new places. Sent once per silence. */
    | "silent"
    /** A silent node offered again and is live. */
    | "back"
    /**
     * Another instance offered under the live node's id, whose offers are ignored, or a member reported another
     * machine under it (`Duplicate`). Sent once while the mark lasts; the node's `conflict` names the instance and,
     * for a report, the host. Or the node offered a resource key another live node holds, whose offers are ignored:
     * sent once while its entry in the pool's `contested` lasts, which names the key.
     */
    | "conflict"
    /**
     * The pool knows `maxNodes` nodes or more and ignored an offer of the node, which it does not know (ADR 0075).
     * Sent once while the pool's `full` mark lasts, about the first node it ignored then; raise `maxNodes` with
     * `Configure`, or declare silent nodes `Gone`.
     */
    | "full";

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
}

/** The actor of the type `cicada.rate-limiter` with this key. */
export function cicadaRateLimiter(key: string): ActorRef<cicadaRateLimiter.State, cicadaRateLimiter.Messages> {
  return { type: "cicada.rate-limiter", key };
}

export namespace cicadaRateLimiter {
  /**
   * The state of a [`RateLimiter`]: its rate, burst and longest delay, fixed at its create, and when its full burst is
   * free again. Build it with `RateLimiterState::new`; a decoded state is checked the same way.
   *
   * On the wire: `{"count":2,"period":"PT1S","burst":2,"maxDelay":"PT1S"}`, with `idleAt` once it forwarded.
   */
  export type State = {
    /**
     * The messages that may be due at once after enough idle time, the first included; positive. 1 spaces every
     * message.
     */
    burst: number;
    /** The messages per period; positive. */
    count: number;
    /** When the full burst is free again; absent or null for a limiter that has all of it. */
    idleAt?: string | null;
    /**
     * The longest time from handling a submission to its slot, as an ISO-8601 duration, at most `MAX_DELAY`; zero
     * takes only capacity that is free now. A submission whose slot is further away is refused for good.
     */
    maxDelay: string;
    /** The period of the rate, as an ISO-8601 duration; positive and at most `MAX_DELAY`. */
    period: string;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Reserves the next free slot and sends the message to the target, due at that slot, with the limiter as its
     * sender, the correlation id of the submission, and `retry` as its retry policy. Refused for good, reserving
     * nothing, when the slot is more than the longest delay away or the target does not take the message.
     */
    Submit: {
      /** The message for the target. */
      message: StoredMessage;
      /**
       * The retry policy of the message at the target; none: that of the target's type, one attempt unless it says
       * otherwise. A retry there does not pass the limiter again.
       */
      retry?: RetryPolicy | null;
      /** The target. */
      to: string;
    };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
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
}

/** The actor of the type `cicada.scheduler` with this key. */
export function cicadaScheduler(key: string): ActorRef<cicadaScheduler.State, cicadaScheduler.Messages> {
  return { type: "cicada.scheduler", key };
}

export namespace cicadaScheduler {
  /**
   * The state of a [`Scheduler`]: what it sends, where and when, and what it did. Build it with `SchedulerState::new`.
   * A scheduler is started when `armed_tick` is set.
   */
  export type State = {
    /** The id of the armed tick, which `Start` and `Update` cancel. It stays set when the tick goes without running. */
    armedTick?: string | null;
    /** The store's time of the run that sent the last of them. */
    lastRun?: string | null;
    /** What it sends. */
    message: StoredMessage;
    /** The slot of the armed tick. */
    nextRun?: string | null;
    /**
     * The retry policy of the delivered message; none: that of the target's type, one attempt unless it says
     * otherwise.
     */
    retry?: RetryPolicy | null;
    /** The deliveries that reached the mailbox of the target. */
    runs?: number | bigint;
    /** When it sends. */
    schedule: Schedule;
    /** Where it sends. */
    target: string;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Sends the stored message to the target, with the retry policy of the state, and keeps the armed tick. A tick sends
     * it with its slot, which the delivery carries in the header `cicada-slot`; a client sends it without one, to run
     * the schedule now, also on a scheduler that was never started.
     */
    Run: {
      /** The slot of the tick that sent it; none for a run now. */
      slot?: string | null;
    };
    /**
     * Cancels the armed tick, if there is one, and arms a `Tick` at the next slot of the schedule. An armed tick that
     * is already due runs first, unless it waits for a retry or was moved with a deliver-now. Safe to repeat: one tick
     * stays armed. It also arms a chain again that ended.
     */
    Start: { [key: string]: never };
    /**
     * One slot: arms the next tick and sends the scheduler a `Run` with the slot. Sent by the scheduler to itself, with
     * a retry policy.
     */
    Tick: {
      /** The slot. */
      slot: string;
    };
    /**
     * Replaces each field it gives and keeps the counts. A changed schedule on a started scheduler cancels the armed
     * tick and arms one at the new schedule's next slot; an armed tick that is already due runs first, as at a
     * `Start`, and the schedule it has already leaves the tick alone. A new target, message or retry policy counts from
     * the next `Run`, also one that is already waiting. With no field it changes nothing.
     */
    Update: {
      /**
       * Takes the retry policy away, so that the delivered message follows the one of the target's type. A `retry`
       * in the same update counts instead.
       */
      clearRetry?: boolean;
      /** The new message. */
      message?: StoredMessage | null;
      /**
       * The new retry policy of the delivered message, which wins over the one of the target's type; a policy of one
       * attempt asks for one run. None leaves the policy as it is.
       */
      retry?: RetryPolicy | null;
      /** The new schedule. */
      schedule?: Schedule | null;
      /** The new target. */
      target?: string | null;
    };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
  };

  /** The wire form, unchecked. */
  export type Schedule =
    /** Every `seconds`, aligned to multiples of the interval since the epoch. */
    | {
        seconds: number | bigint;
        type: "every";
      }
    /** Once a day at `hour`:`minute` UTC. */
    | {
        hour: number;
        minute?: number;
        type: "daily";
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
}

/** The actor of the type `cicada.supervisor` with this key. */
export function cicadaSupervisor(key: string): ActorRef<cicadaSupervisor.State, cicadaSupervisor.Messages> {
  return { type: "cicada.supervisor", key };
}

export namespace cicadaSupervisor {
  /**
   * The state of a [`Supervisor`]: its children, fixed for its life, and its restart limit. Build it with
   * `SupervisorState::new`.
   */
  export type State = {
    /** The children by address. */
    children?: { [key: string]: ChildEntry };
    /** The most restarts of one child within [`Self::within_seconds`]; one failure more gives the child up. */
    maxRestarts?: number;
    /** The window of the restart limit, in seconds. */
    withinSeconds?: number | bigint;
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Fails, so that the watchers of the supervisor are told: as a handler fails when `restart` is set (a supervisor
     * above restarts this one), else refused for good. Sent by the supervisor to itself when it gives up on a child;
     * it changes nothing once the child is no longer given up, so an old one that is sent again restarts nothing.
     */
    Escalate: {
      /** The child it gave up on. */
      actor: string;
      /** The error the message fails with. */
      error: string;
      /** True after too many restarts; false for a child that cannot be started or read. */
      restart: boolean;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /** Ends the restart of a child whose id the supervisor kept. Sent by the supervisor to itself in a restart. */
    Restarted: {
      /** The child. */
      actor: string;
    };
    /**
     * Starts every child of the state that is not running, each in a turn of its own; ends a restart that is under
     * way of every child that is running, and takes back one that was given up. A second `Start` starts what the
     * first could not.
     */
    Start: { [key: string]: never };
    /**
     * Starts one child: in one commit, creates it as a child of the supervisor with the state of its entry, watches
     * it, sends it its start message and marks it as running. Sent by the supervisor to itself, with a retry policy.
     */
    StartChild: {
      /** The child. */
      actor: string;
    };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
  };

  /** What a supervisor holds for one child: how to start it, and what it knows of it. */
  export type ChildEntry = {
    /** True when the supervisor gave up on the child. */
    givenUp?: boolean;
    /** Why it gave up. */
    lastError?: string | null;
    /** The id of the `Restarted` of a restart that is under way; while it is set, failures of the child are ignored. */
    restartId?: string | null;
    /** The times of its restarts (store time) within the window of the limit. */
    restarts?: string[];
    /** True while a life of the child that the supervisor started is running. */
    running?: boolean;
    /** The message sent to the child after each start and restart; none when absent. */
    start?: StoredMessage | null;
    /** The state the child is created with, at its start and at each restart. */
    state: unknown;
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
}

/** The actor of the type `cicada.tool-inbox` with this key. */
export function cicadaToolInbox(key: string): ActorRef<cicadaToolInbox.State, cicadaToolInbox.Messages> {
  return { type: "cicada.tool-inbox", key };
}

export namespace cicadaToolInbox {
  /** The state of a [`ToolInbox`]: the first reply, none yet when `null` or absent. */
  export type State = {
    /** The first reply the inbox got. */
    reply?: ToolReply | null;
  };

  /** The payload of each message. */
  export type Messages = {
    /** A target's error; kept when it is the inbox's first reply, else ignored. */
    error: {
      /** The error's text. */
      message: string;
    };
    /** Stops the inbox, which [`ActorTools`] sends it delayed by the tool's limit and ten minutes. */
    expire: { [key: string]: never };
    /** A target's value; kept when it is the inbox's first reply, else ignored. */
    result: {
      /** The tool's value. */
      value: unknown;
    };
  };

  /**
   * What a target answers a tool call with, sent through the [`ReplyRoute`] its message carries:
   * `{"type": "result", "value": …}` or `{"type": "error", "message": "…"}`.
   */
  export type ToolReply =
    /** The tool's value, which the agent gets as the tool's answer. */
    | {
        type: "result";
        /** Any JSON value: a string as text, an object also as structured content. */
        value: unknown;
      }
    /** The tool's error, which the agent gets as a tool error with its text. */
    | {
        /** What went wrong, for the agent to read; never a secret. */
        message: string;
        type: "error";
      };
}

/** The actor of the type `cicada.topic` with this key. */
export function cicadaTopic(key: string): ActorRef<cicadaTopic.State, cicadaTopic.Messages> {
  return { type: "cicada.topic", key };
}

export namespace cicadaTopic {
  /**
   * The state of a [`Topic`]: its subscribers, in the order they subscribed, each once, and the retry policy of each
   * that has one.
   */
  export type State = {
    /** The retry policy of each subscriber that gave one, at most one entry per subscriber. */
    retries?: SubscriberRetry[];
    /** The subscribers. */
    subscribers?: string[];
  };

  /** The payload of each message. */
  export type Messages = {
    /**
     * Sends the message to one subscriber, when it is still a subscriber. Sent by the topic to itself, with a retry
     * policy.
     */
    Deliver: {
      /** The message. */
      message: StoredMessage;
      /** The subscriber. */
      subscriber: string;
    };
    /**
     * The notification of a message to a watched actor that ended `failed`: what the failed message was and why it
     * failed. Its type name is `Failed`. A watcher's message family declares it as `Failed(cicada::Failed)`.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Failed: {
      /** The actor the failed message was for: the actor of the event, not the target of the watch. */
      actor: string;
      /** How often the message was claimed: its `attempt`. */
      attempts: number;
      /**
       * What failed, one of:
       * - `handler`: the handler returned an error or panicked and no retry is left, or it returned a state that cannot
       *   be stored;
       * - `node`: a read of the store the node needed failed, also one the handler passed on, or a panic outside the
       *   handler;
       * - `refused`: the handler refused the message for good;
       * - `timeout`: the turn ran past its maximum duration;
       * - `message`: the message cannot be decoded;
       * - `state`: the state or the address of the actor cannot be read by its type;
       * - `commit`: the effects of the turn were refused, or its commit was rejected or refused;
       * - `claim-limit`: the message reached the claim limit.
       */
      cause:
        /**
         * The handler returned an error or panicked, and no retry is left; or it returned a new state that cannot be
         * stored.
         */
        | "handler"
        /**
         * The node or the store failed around the turn: a read the node needed failed, also one the handler passed on,
         * or a panic outside the handler.
         */
        | "node"
        /** The handler refused the message for good (a permanent failure). */
        | "refused"
        /** The turn ran past its maximum duration. */
        | "timeout"
        /** The message cannot be decoded. */
        | "message"
        /** The state or the address of the actor cannot be read by its type. */
        | "state"
        /** The effects of the turn were refused, or its commit was rejected or refused. */
        | "commit"
        /** The message reached the claim limit (ADR 0025). */
        | "claim-limit";
      /** The correlation id of the failed message; null when it has none. */
      correlationId?: string | null;
      /** The error it failed with. */
      error: string;
      /** The sender of the failed message; null for a message sent from outside a turn. */
      from?: string | null;
      /** The id of the failed message. */
      messageId: string;
      /** The type name of the failed message. */
      messageType: string;
      /** The payload of the failed message. */
      payload: unknown;
    };
    /**
     * Sends the topic one `Deliver` for each subscriber, with the correlation id of the publish, and watches the topic
     * itself when it has a subscriber.
     */
    Publish: {
      /** The message for the subscribers. */
      message: StoredMessage;
    };
    /**
     * The notification of a watched actor that went away. Its type name is `Stopped`. A watcher's message family declares
     * it as `Stopped(cicada::Stopped)`. Only a watch on the actor's own address tells of it.
     *
     * Its schema is part of every watcher's contract; a snapshot test pins it.
     */
    Stopped: {
      /** The actor that went away. */
      actor: string;
      /**
       * The actor whose turn removed it: the actor itself when it stopped, the stopping ancestor when it went with it;
       * null for a removal from outside a turn.
       */
      by?: string | null;
      /** Why it went away. */
      cause:
        /** Its own turn stopped it. */
        | "stopped"
        /** It was deleted from outside a turn. */
        | "deleted"
        /** It was removed with its parent (ADR 0019). */
        | "parent";
    };
    /**
     * Adds a subscriber, and watches the topic itself. A subscriber already there keeps its place, and its retry policy
     * becomes this one.
     */
    Subscribe: {
      /**
       * The retry policy of each delivery to it; absent: that of its actor type, one attempt unless it says
       * otherwise.
       */
      retry?: RetryPolicy | null;
      /** The subscriber. */
      subscriber: string;
    };
    /** Removes a subscriber, with its retry policy. */
    Unsubscribe: {
      /** The subscriber. */
      subscriber: string;
    };
  };

  export type Backoff =
    | {
        factor?: number;
        initial: string | number | bigint;
        kind: "exponential";
        max: string | number | bigint;
      }
    | {
        delay: string | number | bigint;
        kind: "fixed";
      };

  export type RetryPolicy = {
    backoff: Backoff;
    maxAttempts: number;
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

  /** The retry policy of one subscriber's deliveries. */
  export type SubscriberRetry = {
    /** The retry policy of each delivery to it. */
    retry: RetryPolicy;
    /** The subscriber. */
    subscriber: string;
  };
}
