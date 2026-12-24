import type { Codec } from "./actor.ts";
import { expected, fieldsOf, integer, part, text } from "./leases.ts";

/** The type of the values of a codec: `Infer<typeof state>`. */
export type Infer<C extends Codec<unknown>> = ReturnType<C["parse"]>;

/** A field that an object may leave out; `t.optional` makes it. It is no codec: a value alone cannot be absent. */
export interface Optional<T> {
  readonly optional: Codec<T>;
}

/** The fields of an object, by name. */
export type Fields = Record<string, Codec<unknown> | Optional<unknown>>;

type Flat<T> = { [K in keyof T]: T[K] };
type OptionalNames<F extends Fields> = {
  [Name in keyof F]: F[Name] extends Optional<unknown> ? Name : never;
}[keyof F];

/** The type of an object with the fields `F`. */
export type ObjectOf<F extends Fields> = keyof F extends never
  ? Record<string, never>
  : Flat<
      {
        [Name in Exclude<keyof F, OptionalNames<F>>]: F[Name] extends Codec<infer T> ? T : never;
      } & {
        [Name in OptionalNames<F>]?: F[Name] extends Optional<infer T> ? T | undefined : never;
      }
    >;

/** One of the objects of `V`, told apart by the field `Tag`. */
export type UnionOf<Tag extends string, V extends Record<string, Fields>> = {
  [Name in keyof V & string]: Flat<{ [K in Tag]: Name } & (keyof V[Name] extends never ? {} : ObjectOf<V[Name]>)>;
}[keyof V & string];

/** An object with `fields`; one of a union has the field `tag` with its name too. */
function object(fields: Fields, tag?: { name: string; value: string }): Codec<Record<string, unknown>> {
  const codecs = Object.entries(fields).map(([name, field]) => {
    const required = !("optional" in field);
    return { name, required, codec: required ? field : field.optional };
  });
  if (tag && Object.hasOwn(fields, tag.name)) {
    throw new TypeError(`The variant '${tag.value}' has a field '${tag.name}', which tells the variants apart`);
  }
  // In an order of its own: the place of a line in the source must not change the hash of a contract.
  const required = codecs.filter(field => field.required).map(field => field.name);
  if (tag) required.push(tag.name);
  required.sort();
  return {
    schema: {
      type: "object",
      properties: Object.fromEntries([
        ...(tag ? [[tag.name, { type: "string", const: tag.value }]] : []),
        ...codecs.map(({ name, codec }) => [name, codec.schema]),
      ]),
      ...(required.length > 0 && { required }),
    },
    parse(input) {
      const given = fieldsOf(input);
      const read: [string, unknown][] = tag ? [[tag.name, tag.value]] : [];
      for (const { name, required, codec } of codecs) {
        const value = Object.hasOwn(given, name) ? given[name] : undefined;
        if (value !== undefined) read.push([name, part(name, given => codec.parse(given), value)]);
        else if (required) part(name, () => expected("a value"), value);
      }
      return Object.fromEntries(read);
    },
  };
}

function small(least: number, most: number, format?: string): Codec<number> {
  return {
    schema: { type: "integer", ...(format && { format }), minimum: least, maximum: most },
    parse: integer(least, most),
  };
}

function large(least: bigint, most: bigint, format: string): Codec<bigint> {
  return {
    schema: { type: "integer", format, minimum: least, maximum: most },
    parse(input) {
      const value = typeof input === "bigint" || Number.isInteger(input) ? BigInt(input as bigint | number) : undefined;
      return value !== undefined && value >= least && value <= most
        ? value
        : expected(`an integer from ${least} to ${most}`);
    },
  };
}

/**
 * Builds codecs: the JSON Schema of a value, the function that reads it and its TypeScript type, from one definition.
 *
 * ```ts
 * const item = t.object({ sku: t.string(), count: t.int(), note: t.optional(t.string()) });
 * type Item = Infer<typeof item>; // { sku: string; count: number; note?: string | undefined }
 * ```
 *
 * The same definition gives the same schema, whatever the order of its fields, values and variants. A codec of your own,
 * `{ schema, parse }`, fits wherever one of these does; its schema must stand alone, without a `$ref`.
 */
export const t = {
  /** An object. Fields that it does not name are allowed, and dropped when it is read. */
  object: <F extends Fields>(fields: F) => object(fields) as Codec<unknown> as Codec<ObjectOf<F>>,

  /** Text. */
  string: (): Codec<string> => ({ schema: { type: "string" }, parse: text }),

  /** `true` or `false`. */
  boolean: (): Codec<boolean> => ({
    schema: { type: "boolean" },
    parse: input => (typeof input === "boolean" ? input : expected("true or false")),
  }),

  /** A number, with or without a fraction. A larger integer than a `number` holds exactly is rounded. */
  number: (): Codec<number> => ({
    schema: { type: "number" },
    parse(input) {
      const value = typeof input === "bigint" ? Number(input) : input;
      return typeof value === "number" && Number.isFinite(value) ? value : expected("a number");
    },
  }),

  /** An integer that a `number` holds exactly: up to 2^53 - 1, and down to its negative. */
  int: () => small(Number.MIN_SAFE_INTEGER, Number.MAX_SAFE_INTEGER),

  /** An integer of 32 bits, an `i32` in Rust. */
  int32: () => small(-(2 ** 31), 2 ** 31 - 1, "int32"),

  /** An integer of 32 bits that is not negative, a `u32` in Rust. */
  uint32: () => small(0, 2 ** 32 - 1, "uint32"),

  /** An integer of 64 bits, an `i64` in Rust: always a `bigint` in a turn. */
  int64: () => large(-(2n ** 63n), 2n ** 63n - 1n, "int64"),

  /** An integer of 64 bits that is not negative, a `u64` in Rust: always a `bigint` in a turn. */
  uint64: () => large(0n, 2n ** 64n - 1n, "uint64"),

  /** A list. */
  array: <T>(item: Codec<T>): Codec<T[]> => ({
    schema: { type: "array", items: item.schema },
    parse: input =>
      Array.isArray(input) ? input.map((value, index) => part(index, given => item.parse(given), value)) : expected("an array"),
  }),

  /** An object with any names, whose values are all of one kind. */
  record: <T>(value: Codec<T>): Codec<Record<string, T>> => ({
    schema: { type: "object", additionalProperties: value.schema },
    parse(input) {
      const read = (given: unknown): T => value.parse(given);
      return Object.fromEntries(Object.entries(fieldsOf(input)).map(([name, item]) => [name, part(name, read, item)]));
    },
  }),

  /** A field of an object that may be absent. It may not be `null`: for that, wrap `t.nullable`. */
  optional: <T>(value: Codec<T>): Optional<T> => ({ optional: value }),

  /** A value, or `null`. */
  nullable: <T>(value: Codec<T>): Codec<T | null> => ({
    schema: { anyOf: [value.schema, { type: "null" }] },
    parse: input => (input === null ? null : value.parse(input)),
  }),

  /** Exactly this value. An integer must be one that a `number` holds exactly, as others are read as a `bigint`. */
  literal: <const T extends string | number | boolean | null>(value: T): Codec<T> => {
    if (typeof value === "number" && !(Number.isInteger(value) ? Number.isSafeInteger(value) : Number.isFinite(value))) {
      throw new TypeError(`A literal is a number that JSON holds exactly, not ${value}`);
    }
    return {
      schema: { const: value },
      parse: input => (input === value ? value : expected(JSON.stringify(value))),
    };
  },

  /** One of these texts. */
  enum: <const T extends string>(values: readonly T[]): Codec<T> => {
    const all: readonly string[] = [...new Set(values)].sort();
    if (all.length === 0) throw new TypeError("An enum has at least one value");
    return {
      schema: { type: "string", enum: all },
      parse: input => (all.includes(input as string) ? (input as T) : expected(`one of ${all.join(", ")}`)),
    };
  },

  /**
   * One of several objects, given by name with their fields. The field `tag` holds the name, and tells them apart:
   * `t.union("by", { card: { token: t.string() }, cash: {} })` is `{ by: "card", token }` or `{ by: "cash" }`.
   */
  union: <Tag extends string, V extends Record<string, Fields>>(tag: Tag, variants: V): Codec<UnionOf<Tag, V>> => {
    const names = Object.keys(variants).sort();
    if (names.length === 0) throw new TypeError("A union has at least one variant");
    const codecs = new Map<unknown, Codec<unknown>>(
      names.map(name => [name, object(variants[name] ?? {}, { name: tag, value: name })]),
    );
    return {
      schema: { oneOf: [...codecs.values()].map(codec => codec.schema) },
      parse(input) {
        const codec = codecs.get(fieldsOf(input)[tag]);
        return (codec ?? expected(`${tag} to be one of ${names.join(", ")}`)).parse(input) as UnionOf<Tag, V>;
      },
    };
  },

  /** Any JSON. */
  json: (): Codec<unknown> => ({
    schema: {},
    parse: input => (input === undefined ? expected("a value") : input),
  }),
};
