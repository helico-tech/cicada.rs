// The pool steps of a flow, as `crates/cicada-actors/src/flow/pools.rs` writes them: a permit or a place taken with one
// call, and given back from the journal alone (ADR 0091). The ids that are saved (`id`, `id:wait`, `id:cancel` and
// `id:release`), the request id (the request's own message id) and the retry policy of every message are those of the
// Rust steps: a run that one engine started goes on in the other.
import type { RetryPolicy } from "../send.ts";
import type { Codec } from "../worker/actor.ts";
import { expected, object, optional, text } from "../worker/leases.ts";

/** The longest id of a pool step: 100 characters less the longest suffix, `:release`. */
export const MAX_POOL_ID = 100 - ":release".length;

/** The retry policy of every message of a pool step: 7 attempts, the waits doubling from one second, 63 seconds in all. */
export const POOL_RETRY: RetryPolicy = {
  maxAttempts: 7,
  backoff: { kind: "exponential", initial: "1s", factor: 2, max: "32s" },
};

/** An integer that a pool numbers its grants with. */
type Grant = number | bigint;

/** What a notice of a permit pool says. */
export type PermitNoticeKind = "granted" | "queued" | "refused" | "check" | "cancelled";

/**
 * The answer of a permit pool to `takePermit`. `granted` holds the `grant` number, `refused` says that the queue was
 * full, and `cancelled` that a withdrawal or a cancel ended the request before its grant. It is never `queued` or
 * `check`: the run waits for the one answer.
 */
export interface PermitNotice {
  /** The key of the pool. */
  pool: string;
  /** The request the answer is about. */
  request: string;
  kind: PermitNoticeKind;
  /** The grant number, set for `granted`. */
  grant?: Grant;
}

/** What an answer of a placement pool says. */
export type PlacementAnswerKind = "granted" | "queued" | "refused" | "gone" | "cancelled";

/** Why a placement pool refused an ask. */
export type PlacementRefusal = "noNode" | "lineFull" | "poolFull";

/**
 * The answer of a placement pool to `takePlace`. `granted` holds the `grant` number and the `node` to pin the work to,
 * `refused` the `reason`, `cancelled` that the ask ended before its grant, and `gone` that the node of the place was
 * declared gone. It is never `queued`.
 */
export interface PlacementAnswer {
  /** The key of the pool. */
  pool: string;
  /** The holder the answer is about. */
  holder: string;
  kind: PlacementAnswerKind;
  /** The grant number, set for `granted` and `gone`. */
  grant?: Grant;
  /** The node of the place, set for `granted` and `gone`. */
  node?: string;
  /** Why, set for `refused`. */
  reason?: PlacementRefusal;
}

const oneOf =
  <const T extends string>(...values: T[]) =>
  (value: unknown): T =>
    values.includes(value as T) ? (value as T) : expected(`one of ${values.join(", ")}`);

const grant = (value: unknown): Grant =>
  typeof value === "bigint" || (typeof value === "number" && Number.isSafeInteger(value) && value >= 0)
    ? value
    : expected("a grant number");

const readPermit = object<PermitNotice>(
  {
    pool: text,
    request: text,
    kind: oneOf("granted", "queued", "refused", "check", "cancelled"),
    grant: optional(grant),
  },
  "ignored",
);

const readPlace = object<PlacementAnswer>(
  {
    pool: text,
    holder: text,
    kind: oneOf("granted", "queued", "refused", "gone", "cancelled"),
    grant: optional(grant),
    node: optional(text),
    reason: optional(oneOf("noNode", "lineFull", "poolFull")),
  },
  "ignored",
);

/** The codec of a permit pool's answer. */
export const permitNotice: Codec<PermitNotice> = { schema: {}, parse: readPermit };
/** The codec of a placement pool's answer. */
export const placementAnswer: Codec<PlacementAnswer> = { schema: {}, parse: readPlace };

/** The two kinds of pool, by the type of their address. */
export type Pool = "permits" | "placement";

const TYPES: Record<string, Pool> = { "cicada.permits": "permits", "cicada.placement": "placement" };

/** The pool at `to`, or undefined for an actor of another type. */
export function poolOf(to: string): Pool | undefined {
  return TYPES[to.slice(0, Math.max(0, to.indexOf("/")))];
}

/** The `Withdraw` of the request `request` of `run`, whose id is its request id too. */
export function withdraw(pool: Pool, run: string, request: string): { type: string; payload: unknown } {
  const reply = { run, request };
  return pool === "permits"
    ? { type: "Withdraw", payload: { request, reply } }
    : { type: "Withdraw", payload: { holder: request, reply } };
}

/**
 * The `Release` of the grant that the answer `value` holds, with the answer's own id and grant. Undefined for an
 * answer that holds none (refused, cancelled or gone); a text when `value` is not the pool's answer.
 */
export function release(pool: Pool, value: unknown): { type: string; payload: unknown } | undefined | string {
  try {
    if (pool === "permits") {
      const { kind, grant, request } = readPermit(value);
      return kind === "granted" && grant !== undefined ? { type: "Release", payload: { request, grant } } : undefined;
    }
    const { kind, grant, holder } = readPlace(value);
    return kind === "granted" && grant !== undefined ? { type: "Release", payload: { holder, grant } } : undefined;
  } catch (error) {
    return `the kept answer of the pool does not decode: ${error instanceof Error ? error.message : String(error)}`;
  }
}

/** Whether `value`, the kept reply of `target`, is a pool's `cancelled`: a later grant for that request goes back. */
export function isCancelled(target: string, value: unknown): boolean {
  const pool = poolOf(target);
  if (pool === undefined) return false;
  try {
    return (pool === "permits" ? readPermit(value) : readPlace(value)).kind === "cancelled";
  } catch {
    return false;
  }
}

/** The needs of an ask, checked as `PlacementMsg::ask_with` does, sorted and each once. */
export function checkedNeeds(needs: readonly string[]): string[] {
  if (needs.length > 32) throw new Error(`at most 32 needs, had ${needs.length}`);
  for (const need of needs) {
    const length = [...need].length;
    if (length === 0 || length > 100 || need.includes("\0")) {
      throw new Error(`a need must be 1 through 100 characters without NUL, had ${length}`);
    }
  }
  // Sorted as Rust sorts a `String`: by its UTF-8 bytes.
  return [...new Set(needs)].sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
}
