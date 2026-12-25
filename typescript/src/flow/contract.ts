// The JSON Schemas of a flow: those of a flow in Rust, without their descriptions, as the hash of a contract leaves
// those out. `test/flow.test.ts` compares them with the recorded contract of a flow in Rust.

const $schema = "https://json-schema.org/draft/2020-12/schema";
const text = { type: "string" };
const some = { type: "string", minLength: 1 };
const name = { type: "string", minLength: 1, maxLength: 100, pattern: "^[A-Za-z0-9._~:-]+$" };
const address = { type: "string", pattern: "^[a-z][a-z0-9._-]*/[^/]+$" };
const time = { type: "string", format: "date-time" };
const maybeTime = { type: ["string", "null"], format: "date-time" };
const no = { type: "boolean", default: false };
const count = { type: "integer", format: "uint32", minimum: 0, default: 0 };

const object = (properties: Record<string, unknown>, required = Object.keys(properties)) => ({
  type: "object",
  properties,
  ...(required.length > 0 && { required }),
});
const ref = (definition: string) => ({ $ref: `#/$defs/${definition}` });
const maybe = (definition: string) => ({ anyOf: [ref(definition), { type: "null" }] });
const enumOf = (...values: string[]) => ({ oneOf: values.map(value => ({ type: "string", const: value })) });
const list = (items: unknown, maxItems: number) => ({ type: "array", items, maxItems, default: [] });
const entry = (kind: string, needed: Record<string, unknown>, also: Record<string, unknown> = {}) =>
  object({ kind: { type: "string", const: kind }, id: name, ...needed, ...also, at: maybeTime }, [
    "kind",
    "id",
    ...Object.keys(needed),
  ]);

/** The schema of a `ReplyTo`: where the reply to a request of a flow goes. */
export const replyToSchema = object({ run: address, request: some });
const ReplyRoute = { oneOf: [ref("ReplyTo"), object({ actor: address, correlation: text }, ["actor"])] };

const message = (title: string, properties: Record<string, unknown> = {}) => ({ $schema, title, ...object(properties) });

/** The version of the engine, which raises the version of a flow's contract with it: `FLOW_VERSION` of the Rust engine. */
export const FLOW_VERSION = 3;

/** The schemas of the messages of a run. */
export const messageSchemas = {
  Cancel: message("Cancel"),
  Continue: message("Continue"),
  Remove: message("Remove"),
  Reply: message("Reply", { request: some, value: {} }),
  Retry: message("Retry"),
  Signal: message("Signal", { name, value: {} }),
  Start: { ...message("Start", { reply: ref("ReplyRoute") }), $defs: { ReplyRoute, ReplyTo: replyToSchema } },
};

/** The schema of the state of a run with this input and output. */
export const stateSchema = (input: unknown, output: unknown) => ({
  $schema,
  title: "FlowState",
  ...object(
    {
      input,
      journal: list(ref("JournalEntry"), 1000),
      status: { ...ref("FlowStatus"), default: "running" },
      armed: { type: ["string", "null"], minLength: 1 },
      replies: list(ref("FlowReply"), 2000),
      cleanup: list(ref("JournalEntry"), 1000),
      output,
      failure: { type: ["string", "null"], maxLength: 1000 },
      reply: maybe("ReplyRoute"),
      replied: no,
      rerun: no,
      tries: count,
      signals: list(ref("FlowSignal"), 100),
      removesAt: maybeTime,
      endedAt: maybeTime,
      mainFailed: no,
      failedStep: { type: ["string", "null"] },
      retries: count,
    },
    ["input"],
  ),
  $defs: {
    CreateKind: enumOf("independent", "child"),
    FlowReply: object({ request: some, value: {}, retry: { type: "boolean" } }, ["request", "value"]),
    FlowSignal: object({ name, value: {} }),
    FlowStatus: enumOf("running", "cancelling", "done", "cancelled", "failed"),
    JournalEntry: {
      oneOf: [
        entry("step", { result: {} }),
        entry("stepFailed", { error: { type: "string", maxLength: 1000 }, permanent: { type: "boolean" } }),
        entry("sleep", { until: time }),
        entry("send", { to: address, message: some }, { create: maybe("CreateKind"), reply: no, onCancel: maybe("StoredMessage") }),
        entry(
          "wait",
          { requests: { type: "array", items: some, minItems: 1, maxItems: 100 }, mode: ref("WaitMode") },
          { until: maybeTime, outcome: maybe("WaitOutcome"), received: list(some, 100) },
        ),
        entry(
          "signal",
          {},
          { until: maybeTime, outcome: maybe("WaitOutcome"), value: {}, dropped: { type: ["string", "null"], maxLength: 1000 } },
        ),
      ],
    },
    ReplyRoute,
    ReplyTo: replyToSchema,
    StoredMessage: object({ type: text, payload: {} }),
    WaitMode: enumOf("all", "first"),
    WaitOutcome: enumOf("received", "timedOut"),
  },
});
