// The container step of a flow, as `crates/cicada-containers/src/calls.rs` writes it (ADR 0116): a request to the
// ready-made job `cicada.container`, whose contract is `docs/reference/contracts/cicada.container.json`. TypeScript never
// talks to Docker: the node that hosts the job does.
import { type Duration, isoDuration } from "../duration.ts";
import type { Codec } from "../worker/actor.ts";
import { data, defaulted, expected, integer, nullable, object, optional, text } from "../worker/leases.ts";

/** The type of the ready-made container job. */
export const CONTAINER_TYPE = "cicada.container";
/** The longest id of a container step: 100 characters less its longest suffix, `:cancel`. */
export const MAX_CONTAINER_ID = 100 - ":cancel".length;
/** The most characters of the run's key, and of the step's id, in a container's key. */
const KEY_PART = 60;

/**
 * A container to run: an image and what a first run needs. It is saved in the store and shown to whoever may read
 * actors: **put no secret in it**. A container that needs secrets, mounts or networks is a job of your own in Rust.
 */
export interface ContainerRun {
  /** The image, such as `alpine:3`. */
  image: string;
  /** Replaces the image's entrypoint. */
  entrypoint?: string[];
  /** Replaces the image's command: the program and its arguments, without a shell. */
  cmd?: string[];
  /** The environment variables. */
  env?: Record<string, string>;
  /** The working directory. */
  workdir?: string;
  /** The user, and group, the program runs as, such as `1000:1000`. */
  user?: string;
  /** The CPU limit in thousandths of a CPU, above 0. */
  cpuMillis?: number;
  /** The memory limit in bytes, above 0. */
  memoryBytes?: number;
  /** How long the container may run before it is stopped and ends `timedOut`; the node's own setting where absent. */
  timeout?: Duration;
  /**
   * The absolute path of a folder, or of one file, in the container whose files are kept when it ends, also when it
   * failed: at most 1000 files and 64 MiB. A node without an output store keeps none.
   */
  outputs?: string;
}

/** How a container ended. */
export type ContainerOutcome = "exited" | "failed" | "timedOut" | "stopped";

/** Why a container ended `failed`. */
export type ContainerFailure = "notStarted" | "outOfMemory" | "runtimeEnded" | "missing" | "runtimeErrors";

/**
 * How a container ended, as the job writes it. **Every end is a reply**, also a program that exited with 1, an image
 * that is not found or not allowed, and a timeout: branch on it, or call {@link succeeded}.
 */
export interface ContainerEnd {
  /** How it ended. */
  outcome: ContainerOutcome;
  /** The exit code, when the runtime gave one. */
  code: number | null;
  /** Why it failed, on a `failed` end only. */
  kind?: ContainerFailure;
  /** Why, in words. */
  reason: string;
  /** The tail of its output, stdout and stderr together. */
  logs: string;
  /** What the job stored at the end, when the node has an output store. */
  outputs?: ContainerOutputs;
}

/** What the container actor stored of a container's log and files at its end. */
export interface ContainerOutputs {
  /** How many files were stored. */
  stored: number;
  /** Their bytes together. */
  bytes: number;
  /** How many entries were skipped. */
  skipped: number;
  /** The first 10 skipped entries, each with its path and reason. */
  firstSkipped: { path: string; reason: string }[];
  /** Why the outputs could not be stored, as `(no outputs: …)`. */
  error?: string | null;
  /** Whether the stored log is cut: the log had more than the node's cap, and only its first lines are stored. */
  logCut?: boolean;
}

/** Whether the program ran and exited with 0. */
export function succeeded(end: ContainerEnd): boolean {
  return end.outcome === "exited" && end.code === 0;
}

const oneOf =
  <const T extends string>(...values: T[]) =>
  (value: unknown): T =>
    values.includes(value as T) ? (value as T) : expected(`one of ${values.join(", ")}`);

/** The codec of the end of a container. */
export const containerEnd: Codec<ContainerEnd> = {
  schema: {},
  parse: object<ContainerEnd>(
    {
      outcome: oneOf("exited", "failed", "timedOut", "stopped"),
      code: defaulted(nullable(value => (typeof value === "number" ? integer(-(2 ** 53), 2 ** 53)(value) : expected("a code"))), null),
      kind: optional(oneOf("notStarted", "outOfMemory", "runtimeEnded", "missing", "runtimeErrors")),
      reason: text,
      logs: defaulted(text, ""),
      outputs: optional(data) as (value: unknown) => ContainerOutputs | undefined,
    },
    "ignored",
  ),
};

/** `run` as the job reads it: what is not given is not written. */
export function requestOf(run: ContainerRun): Record<string, unknown> {
  const { image, entrypoint, cmd, env, workdir, user, cpuMillis, memoryBytes, timeout, outputs } = run;
  return {
    image,
    ...(entrypoint !== undefined && { entrypoint }),
    ...(cmd !== undefined && { cmd }),
    ...(env !== undefined && Object.keys(env).length > 0 && { env }),
    ...(workdir !== undefined && { workdir }),
    ...(user !== undefined && { user }),
    ...(cpuMillis !== undefined && { cpuMillis }),
    ...(memoryBytes !== undefined && { memoryBytes }),
    ...(timeout !== undefined && { timeout: isoDuration(timeout) }),
    ...(outputs !== undefined && { outputs }),
  };
}

/** The first state of the container's actor: `ContainerState::new(run)`, as serde writes it. */
export function containerState(run: ContainerRun): Record<string, unknown> {
  return {
    ...{ request: requestOf(run), goal: null, phase: "new", target: null, reply: null, deadline: null },
    ...{ end: null, pending: null, undelivered: null, armed: null, due: null, errors: 0 },
    ...{ progressSeq: 0, progressHash: null, outputsUntil: null, logLinesRead: 0, logBytesRead: 0, logCut: false },
    ...{ name: null, startedAt: null, endedAt: null },
  };
}

/** `<run>-<id>-<8 hex digits of the request's id>`, with only the characters that a container's name may have. */
export function containerKey(run: string, id: string, message: string): string {
  const clean = (part: string): string =>
    [...part]
      .slice(0, KEY_PART)
      .map(c => (/^[A-Za-z0-9_.-]$/.test(c) ? c : "-"))
      .join("");
  return `${clean(run)}-${clean(id)}-${message.replaceAll("-", "").slice(0, 8)}`;
}
