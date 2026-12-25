import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { parseJson, writeJson } from "../src/json.ts";
import { typeText } from "../src/schema.ts";
import { type Codec, contractHash, defineActor, type Infer, notifications, t } from "../src/worker/index.ts";

/** True only when `A` and `B` are the same type: `any` is not the same as a type. */
type Same<A, B> = (<T>() => T extends A ? 1 : 2) extends <T>() => T extends B ? 1 : 2 ? true : false;

/** Checks one builder: its schema, its values as JSON with what they are read as, and what it refuses and why. */
function builds<T>(
  codec: Codec<T>,
  { schema, type, accepts, refuses }: {
    schema: unknown;
    /** What `cicada-ts gen` makes of the schema. */
    type: string;
    accepts: [json: string, value: T][];
    refuses: [json: string, why: string][];
  },
): void {
  assert.deepEqual(codec.schema, schema);
  assert.equal(typeText(codec.schema as never, () => undefined).replace(/\s+/g, " ").trim(), type);
  for (const [json, value] of accepts) assert.deepEqual(codec.parse(parseJson(json)), value, json);
  for (const [json, why] of refuses) assert.throws(() => codec.parse(parseJson(json)), { message: why }, json);
}

test("string, boolean and number", () => {
  builds(t.string(), {
    schema: { type: "string" },
    type: "string",
    accepts: [['""', ""], ['"é"', "é"]],
    refuses: [["1", "expected a text"], ["null", "expected a text"]],
  });
  builds(t.boolean(), {
    schema: { type: "boolean" },
    type: "boolean",
    accepts: [["true", true], ["false", false]],
    refuses: [["0", "expected true or false"], ['"true"', "expected true or false"]],
  });
  builds(t.number(), {
    schema: { type: "number" },
    type: "number",
    accepts: [["1", 1], ["-0.5", -0.5], ["1e300", 1e300], ["9007199254740993", 9007199254740992]],
    refuses: [['"1"', "expected a number"], ["null", "expected a number"]],
  });
  assert.throws(() => t.number().parse(Number.NaN), /a number/);
});

test("the integers that a number holds", () => {
  const range = (least: number, most: number) => `expected an integer from ${least} to ${most}`;
  const safe = Number.MAX_SAFE_INTEGER;
  for (const [codec, format, least, most] of [
    [t.int(), undefined, -safe, safe],
    [t.int32(), "int32", -2147483648, 2147483647],
    [t.uint32(), "uint32", 0, 4294967295],
  ] as const) {
    builds(codec, {
      schema: { type: "integer", ...(format && { format }), minimum: least, maximum: most },
      type: "number",
      accepts: [[`${least}`, least], [`${most}`, most], ["1.0", 1]],
      refuses: [`${BigInt(least) - 1n}`, `${BigInt(most) + 1n}`, "1.5", '"1"', "null"].map(json => [json, range(least, most)]),
    });
  }
});

test("the integers of 64 bits are a bigint, small ones too", () => {
  for (const [codec, format, least, most] of [
    [t.int64(), "int64", -9223372036854775808n, 9223372036854775807n],
    [t.uint64(), "uint64", 0n, 18446744073709551615n],
  ] as const) {
    const why = `expected an integer from ${least} to ${most}`;
    builds(codec, {
      schema: { type: "integer", format, minimum: least, maximum: most },
      type: "number | bigint",
      accepts: [[`${least}`, least], [`${most}`, most], ["7", 7n], ["1.0", 1n]],
      refuses: [`${least - 1n}`, `${most + 1n}`, "1.5", "1e300", '"1"', "null", "true"].map(json => [json, why]),
    });
  }
});

test("array, record, nullable and any JSON", () => {
  builds(t.array(t.int64()), {
    schema: { type: "array", items: t.int64().schema },
    type: "(number | bigint)[]",
    accepts: [["[]", []], ["[1,2]", [1n, 2n]]],
    refuses: [["{}", "expected an array"], ['[1,"2"]', "1: expected an integer from -9223372036854775808 to 9223372036854775807"]],
  });
  builds(t.record(t.string()), {
    schema: { type: "object", additionalProperties: { type: "string" } },
    type: "{ [key: string]: string }",
    accepts: [["{}", {}], ['{"a":"b"}', { a: "b" }], ['{"__proto__":"b"}', JSON.parse('{"__proto__":"b"}')]],
    refuses: [["[]", "expected an object"], ["null", "expected an object"], ['{"a":1}', "a: expected a text"]],
  });
  builds(t.nullable(t.string()), {
    schema: { anyOf: [{ type: "string" }, { type: "null" }] },
    type: "string | null",
    accepts: [["null", null], ['"a"', "a"]],
    refuses: [["1", "expected a text"]],
  });
  builds(t.json(), {
    schema: {},
    type: "unknown",
    accepts: [["null", null], ['{"a":[1]}', { a: [1] }]],
    refuses: [],
  });
});

test("literal and enum", () => {
  builds(t.literal("a"), { schema: { const: "a" }, type: '"a"', accepts: [['"a"', "a"]], refuses: [["1", 'expected "a"']] });
  builds(t.literal(null), { schema: { const: null }, type: "null", accepts: [["null", null]], refuses: [["0", "expected null"]] });
  builds(t.literal(2), { schema: { const: 2 }, type: "2", accepts: [["2.0", 2]], refuses: [['"2"', "expected 2"]] });
  // An integer that a number does not hold exactly arrives as a bigint, so this value would never be read.
  for (const value of [2 ** 53, -(2 ** 53), 1e300, Number.NaN, Infinity]) assert.throws(() => t.literal(value), TypeError);
  builds(t.literal(0.5), { schema: { const: 0.5 }, type: "0.5", accepts: [["0.5", 0.5]], refuses: [["0", "expected 0.5"]] });
  builds(t.enum(["open", "closed", "open"]), {
    schema: { type: "string", enum: ["closed", "open"] },
    type: '"closed" | "open"',
    accepts: [['"open"', "open"]],
    refuses: [['"ajar"', "expected one of closed, open"], ["null", "expected one of closed, open"]],
  });
  assert.throws(() => t.enum([]), TypeError);
});

test("an object names the place of what does not fit, and drops what it does not know", () => {
  const item = t.object({ sku: t.string(), note: t.optional(t.string()), count: t.uint32() });
  builds(item, {
    schema: {
      type: "object",
      properties: { sku: { type: "string" }, note: { type: "string" }, count: t.uint32().schema },
      required: ["count", "sku"],
    },
    type: "{ count: number; note?: string; sku: string; }",
    accepts: [
      ['{"sku":"a","count":1}', { sku: "a", count: 1 }],
      ['{"sku":"a","count":1,"note":"b","more":true}', { sku: "a", count: 1, note: "b" }],
    ],
    refuses: [
      ["[]", "expected an object"],
      ['{"count":1}', "sku: expected a value"],
      ['{"sku":"a","count":1,"note":null}', "note: expected a text"],
    ],
  });
  assert.throws(() => t.object({ items: t.array(item) }).parse({ items: [{ sku: "a", count: -1 }] }), {
    message: "items: 0: count: expected an integer from 0 to 4294967295",
  });
  builds(t.object({}), { schema: { type: "object", properties: {} }, type: "{ [key: string]: unknown }", accepts: [["{}", {}]], refuses: [] });
  // A name that every object inherits is not a field that was given.
  assert.throws(() => t.object({ toString: t.json() } as never).parse({}), { message: "toString: expected a value" });
});

test("a union tells its variants apart by the tag", () => {
  const pay = t.union("by", { cash: {}, card: { token: t.string(), tip: t.optional(t.int()) } });
  builds(pay, {
    schema: {
      oneOf: [
        {
          type: "object",
          properties: { by: { type: "string", const: "card" }, token: { type: "string" }, tip: t.int().schema },
          required: ["by", "token"],
        },
        { type: "object", properties: { by: { type: "string", const: "cash" } }, required: ["by"] },
      ],
    },
    type: '| { by: "card"; tip?: number; token: string; } | { by: "cash"; }',
    accepts: [
      ['{"by":"cash","token":1}', { by: "cash" }],
      ['{"by":"card","token":"x"}', { by: "card", token: "x" }],
    ],
    refuses: [
      ['{"by":"card"}', "token: expected a value"],
      ['{"by":"toString"}', "expected by to be one of card, cash"],
      ["{}", "expected by to be one of card, cash"],
      ["null", "expected an object"],
    ],
  });
  assert.throws(() => t.union("by", {}), TypeError);
  assert.throws(() => t.union("by", { card: { by: t.string() } }), /'card' has a field 'by'/);
});

test("a codec of your own fits in one of these", () => {
  const even: Codec<number> & { by: number } = {
    by: 2,
    schema: { type: "integer", multipleOf: 2 },
    parse(input) {
      if (typeof input !== "number" || input % this.by !== 0) throw new Error("not even");
      return input;
    },
  };
  const pair = t.object({ n: even });
  assert.deepEqual(pair.schema, { type: "object", properties: { n: even.schema }, required: ["n"] });
  assert.throws(() => pair.parse({ n: 1 }), { message: "n: not even" });
  assert.deepEqual([t.array(even).parse([2]), t.record(even).parse({ a: 2 })], [[2], { a: 2 }]);
});

const hashOf = (type: string, state: Codec<unknown>, messages: Record<string, Codec<unknown>>): Promise<string> =>
  contractHash(writeJson({ type, ...defineActor({ type, state, messages, handle() {} }).contract }));

test("the hash of a contract stays when lines move, and never changes for the same definition", async () => {
  const one = await hashOf(
    "order",
    t.object({ status: t.enum(["open", "paid"]), cents: t.int64() }),
    { Pay: t.union("by", { card: { token: t.string(), tip: t.int() }, cash: {} }), Expire: t.object({}) },
  );
  const other = await hashOf(
    "order",
    t.object({ cents: t.int64(), status: t.enum(["paid", "open"]) }),
    { Expire: t.object({}), Pay: t.union("by", { cash: {}, card: { tip: t.int(), token: t.string() } }) },
  );
  assert.equal(one, other);
  // As it was when this test was written: another one here would make every registered type a conflict.
  assert.equal(one, "sha256:6e9cf21c08ec319fd4fcc80e527c8842b7884e7a4f4f36f9cbce13ec1a7a511c");
});

test("the state in which a message creates an actor is checked, and is in the contract and its hash", async () => {
  const define = (createOnSend?: { total: number; note?: string }) =>
    defineActor({
      type: "tally",
      state: t.object({ total: t.int(), note: t.optional(t.string()) }),
      ...(createOnSend !== undefined && { createOnSend }),
      messages: { Add: t.object({}) },
      handle() {},
    }).contract;
  const given = { total: 0 };
  const { createOnSend, ...rest } = define(given);
  given.total = 9;
  assert.deepEqual(createOnSend, { total: 0 }, "a copy");
  assert.deepEqual(rest, define());
  assert.equal("createOnSend" in define(), false);
  assert.throws(() => define({ total: 1.5 }), { message: /^createOnSend: total: / });
  assert.throws(() => define(null as never), { message: "createOnSend: the state of an actor cannot be null" });

  const contract = { type: "sync", state: {}, messages: { Run: { type: "object" } } };
  const first = { total: 0, description: "x", ratio: 1.5 };
  // The same hash is in the test of `contract.rs`.
  assert.equal(
    await contractHash(JSON.stringify({ ...contract, createOnSend: first })),
    "sha256:b4fe4201c27f3f57992d55ee423827e588e49ef7ac88e4de63c359327b208a7b",
  );
  assert.equal(
    await contractHash(JSON.stringify({ ...contract, createOnSend: null })),
    await contractHash(JSON.stringify(contract)),
  );
});

test("the conformance type built with t has its shape, and not its hash", async () => {
  const { app } = JSON.parse(readFileSync(new URL("../../fixtures/worker.json", import.meta.url), "utf8"));
  const fixture = JSON.parse(app.contract);
  const state = t.object({ pings: t.uint64() });
  const messages = {
    Ping: t.object({}),
    Sleep: t.object({ ms: t.uint64(), probe: t.string() }),
    Fail: t.object({ reason: t.string() }),
    Send: t.object({ to: t.string(), count: t.uint32() }),
  };
  const shape = (schema: { properties: Record<string, { type: string }>; required?: string[] }) => ({
    fields: Object.entries(schema.properties).map(([name, { type }]) => `${name}: ${type}`).sort(),
    required: [...(schema.required ?? [])].sort(),
  });
  assert.deepEqual(shape(state.schema as never), shape(fixture.state));
  assert.deepEqual(Object.keys(messages).sort(), Object.keys(fixture.messages).sort());
  for (const [name, { schema }] of Object.entries(messages)) {
    assert.deepEqual(shape(schema as never), shape(fixture.messages[name]), name);
  }
  // Rust writes `$schema`, a `title` and the ranges of its own; the plain form carries that text.
  assert.notEqual(await hashOf(fixture.type, state, messages), app.hash);
  const plain = (schema: unknown): Codec<unknown> => ({ schema, parse: input => input });
  const copied = Object.fromEntries(Object.entries(fixture.messages).map(([name, schema]) => [name, plain(schema)]));
  assert.equal(await hashOf(fixture.type, plain(fixture.state), copied), app.hash);
});

test("the notifications are those of Rust", async () => {
  const file = new URL("../../docs/reference/contracts/cicada.supervisor.json", import.meta.url);
  const { state, messages } = JSON.parse(readFileSync(file, "utf8"));
  const hash = ({ Failed, Stopped }: Record<string, unknown>) =>
    contractHash(writeJson({ type: "w", state, messages: { Failed, Stopped } }));
  const ours = { Failed: notifications.Failed.schema, Stopped: notifications.Stopped.schema };
  assert.equal(await hash(ours), await hash(messages));
  const failed = { actor: "a/b", messageId: "m", messageType: "Go", payload: null, error: "no", attempts: 1, cause: "claim-limit" };
  assert.deepEqual(notifications.Failed.parse({ ...failed, from: null }), { ...failed, from: null });
  assert.deepEqual(notifications.Stopped.parse({ actor: "a/b", cause: "parent", by: "a/c" }), { actor: "a/b", cause: "parent", by: "a/c" });
});

// Checked by `npm run check`: the types of every builder.
const types = () => {
  const all = t.object({
    string: t.string(),
    boolean: t.boolean(),
    number: t.number(),
    int: t.int(),
    int32: t.int32(),
    uint32: t.uint32(),
    int64: t.int64(),
    uint64: t.uint64(),
    array: t.array(t.string()),
    record: t.record(t.int()),
    optional: t.optional(t.string()),
    nullable: t.nullable(t.string()),
    literal: t.literal("a"),
    enum: t.enum(["a", "b"]),
    json: t.json(),
    union: t.union("by", { card: { token: t.string(), tip: t.optional(t.int()) }, cash: {} }),
    empty: t.object({}),
  });
  type All = Infer<typeof all>;
  const same: [
    Same<All["string"], string>,
    Same<All["boolean"], boolean>,
    Same<All["number"], number>,
    Same<All["int"], number>,
    Same<All["int32"], number>,
    Same<All["uint32"], number>,
    Same<All["int64"], bigint>,
    Same<All["uint64"], bigint>,
    Same<All["array"], string[]>,
    Same<All["record"], Record<string, number>>,
    Same<Pick<All, "optional">, { optional?: string | undefined }>,
    Same<All["nullable"], string | null>,
    Same<All["literal"], "a">,
    Same<All["enum"], "a" | "b">,
    Same<All["json"], unknown>,
    Same<All["union"], { by: "card"; token: string; tip?: number | undefined } | { by: "cash" }>,
    Same<All["empty"], Record<string, never>>,
  ] = [true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true];
  // @ts-expect-error: only a field of an object may be absent
  t.array(t.optional(t.string()));
  return same;
};
void types;
