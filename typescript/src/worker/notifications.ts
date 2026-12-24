import { writeJson } from "../json.ts";
import type { Codec, MessageCodecs } from "./actor.ts";
import { canonicalContract } from "./canonical.ts";
import type { TurnFailure } from "./leases.ts";
import { type Infer, t } from "./t.ts";

// The schemas as Rust writes them, but for the descriptions: a node lets a type watch only when it has exactly these.
const $schema = "https://json-schema.org/draft/2020-12/schema";
const address = { pattern: "^[a-z][a-z0-9._-]*/[^/]+$", type: "string" };
const absentAddress = { ...address, type: ["string", "null"] };
const oneOf = (values: readonly string[]) => ({ oneOf: values.map(value => ({ const: value, type: "string" })) });

const FAILURES: readonly TurnFailure["cause"][] = [
  ...(["handler", "node", "refused", "timeout"] as const),
  ...(["message", "state", "commit", "claim-limit"] as const),
];
const STOPS = ["stopped", "deleted", "parent"] as const;

const failed = t.object({
  /** The address of the actor whose message failed. */
  actor: t.string(),
  messageId: t.string(),
  messageType: t.string(),
  payload: t.json(),
  correlationId: t.optional(t.nullable(t.string())),
  /** The address of the actor that sent the message; null for one from outside a turn. */
  from: t.optional(t.nullable(t.string())),
  error: t.string(),
  attempts: t.uint32(),
  cause: t.enum(FAILURES),
});
const stopped = t.object({
  /** The address of the actor that went away. */
  actor: t.string(),
  /** It stopped itself, it was deleted, or it went with its parent. */
  cause: t.enum(STOPS),
  /** The address of the actor whose turn removed it; null for a removal from outside a turn. */
  by: t.optional(t.nullable(t.string())),
});

/** A message to a watched actor failed. */
export type Failed = Infer<typeof failed>;
/** A watched actor went away. */
export type Stopped = Infer<typeof stopped>;

/**
 * The two messages that an actor which watches gets: `Failed` when a message to a watched actor failed, and `Stopped`
 * when a watched actor went away. Add them to its messages with `...notifications`.
 */
export const notifications: { Failed: Codec<Failed>; Stopped: Codec<Stopped> } = {
  Failed: {
    schema: {
      $schema,
      title: "Failed",
      type: "object",
      properties: {
        actor: address,
        messageId: { type: "string", minLength: 1 },
        messageType: { type: "string" },
        payload: {},
        correlationId: { type: ["string", "null"] },
        from: absentAddress,
        error: { type: "string" },
        attempts: { type: "integer", format: "uint32", minimum: 0 },
        cause: oneOf(FAILURES),
      },
      required: ["actor", "messageId", "messageType", "payload", "error", "attempts", "cause"],
    },
    parse: failed.parse,
  },
  Stopped: {
    schema: {
      $schema,
      title: "Stopped",
      type: "object",
      properties: { actor: address, cause: oneOf(STOPS), by: absentAddress },
      required: ["actor", "cause"],
    },
    parse: stopped.parse,
  },
};

/** Whether a type with `messages` may watch: it has the two notifications, compared as contracts are. */
export function mayWatch(messages: MessageCodecs): boolean {
  const text = ({ Failed, Stopped }: MessageCodecs): string => {
    const schemas = { Failed: Failed?.schema ?? null, Stopped: Stopped?.schema ?? null };
    return canonicalContract(writeJson({ type: "watcher", state: true, messages: schemas }));
  };
  return text(messages) === text(notifications);
}
