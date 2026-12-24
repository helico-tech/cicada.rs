/** A JSON Schema (draft 2020-12), as `schemars` writes them. */
export type Schema = boolean | { readonly [keyword: string]: unknown };

/** The TypeScript type a `$ref` of the schema points to, or undefined when there is none. */
export type Refs = (ref: string) => string | undefined;

/** The keywords that change the type. */
const TYPED = ["$ref", "type", "const", "enum", "oneOf", "anyOf", "allOf", "properties", "required"].concat(
  ["additionalProperties", "patternProperties", "items", "prefixItems"],
);
/** The keywords that say something TypeScript has no type for, such as the length of a text, or only describe. */
const IGNORED = ["$schema", "$id", "$defs", "$comment", "title", "description", "default", "examples"].concat(
  ["deprecated", "readOnly", "writeOnly", "format", "pattern", "minLength", "maxLength", "minimum", "maximum"],
  ["exclusiveMinimum", "exclusiveMaximum", "multipleOf", "minItems", "maxItems", "uniqueItems", "minProperties"],
  ["maxProperties", "propertyNames", "contentEncoding", "contentMediaType", "contentSchema"],
);
const KNOWN = new Set([...TYPED, ...IGNORED]);

const ANY_OBJECT = "{ [key: string]: unknown }";
const NO_FIELDS = "{ [key: string]: never }";

/** The text of a type. `loose` when it has a `|` or `&` outside brackets, and so needs parentheses in some places. */
interface Type {
  readonly text: string;
  readonly loose?: boolean;
}

const UNKNOWN: Type = { text: "unknown" };

/** The TypeScript type of the values of `schema`. */
export function typeText(schema: Schema, refs: Refs): string {
  return convert(schema, refs).text;
}

/** As {@link typeText}, for a whole state or payload: one without fields takes none. */
export function rootText(schema: Schema, refs: Refs): string {
  const text = typeText(schema, refs);
  // Not for a schema inside another: there the fields of the other one may come on top of it.
  const empty = typeof schema === "object" && "properties" in schema && !("additionalProperties" in schema);
  return empty && text === ANY_OBJECT ? NO_FIELDS : text;
}

/** `text` as a doc comment with a line break after it, or nothing. */
export function docComment(text: unknown): string {
  if (typeof text !== "string" || text.trim() === "") return "";
  const lines = text.trim().replaceAll("*/", "*\\/").split(/\r\n|[\n\r\u2028\u2029]/);
  if (lines.length === 1) return `/** ${lines[0]} */\n`;
  return `/**\n${lines.map(line => ` * ${line}`.trimEnd()).join("\n")}\n */\n`;
}

/** `text` with every line but the first moved to the right. */
export function indent(text: string): string {
  return text.replaceAll(/\n(?!\n)/g, "\n  ");
}

/** `head` and then the type `text`, which may start on a line of its own. */
export function after(head: string, text: string): string {
  return text.startsWith("\n") ? head + text : `${head} ${text}`;
}

/** `name` as the name of a field. */
export function fieldName(name: string): string {
  return /^[A-Za-z_$][\w$]*$/.test(name) ? name : JSON.stringify(name);
}

/** The entries of an object in an order that does not depend on how it was written. */
export function sorted<T>(object: { readonly [name: string]: T }): [string, T][] {
  return Object.entries(object).sort(([a], [b]) => (a < b ? -1 : 1));
}

function convert(schema: unknown, refs: Refs): Type {
  if (schema === true) return UNKNOWN;
  if (schema === false) return { text: "never" };
  if (!isObject(schema)) return unknown("not a schema");
  const strange = Object.keys(schema).filter(
    // A `false` there forbids more fields, as the types do.
    key => !KNOWN.has(key) && !key.startsWith("x-") && !(key === "unevaluatedProperties" && schema[key] === false),
  );
  if (strange.length > 0) return unknown(strange.sort().join(", "));

  const parts: Type[] = [];
  if (typeof schema.$ref === "string") {
    const text = refs(schema.$ref);
    parts.push(text === undefined ? unknown("$ref") : { text });
  }
  if ("const" in schema) parts.push(literal(schema.const));
  else if (Array.isArray(schema.enum)) parts.push(union(schema.enum.map(value => ({ type: literal(value) }))));
  else parts.push(ofType(schema, refs));
  for (const part of list(schema.allOf)) parts.push(convert(part, refs));
  for (const key of ["anyOf", "oneOf"]) {
    if (!Array.isArray(schema[key])) continue;
    parts.push(union(list(schema[key]).map(one => ({ type: convert(one, refs), doc: describe(one) }))));
  }
  return intersection(parts);
}

/** The type that `type` and the keywords of objects and arrays give. */
function ofType(schema: Record<string, unknown>, refs: Refs): Type {
  let types = [schema.type].flat();
  if (schema.type === undefined) {
    const has = (...keys: string[]): boolean => keys.some(key => key in schema);
    types = [];
    if (has("properties", "required", "additionalProperties", "patternProperties")) types.push("object");
    if (has("items", "prefixItems")) types.push("array");
    if (types.length === 0) return UNKNOWN;
  }
  return union(types.map(type => ({ type: ofOneType(type, schema, refs) })));
}

function ofOneType(type: unknown, schema: Record<string, unknown>, refs: Refs): Type {
  switch (type) {
    case "string":
    case "boolean":
    case "null":
    case "number":
      return { text: type };
    case "integer":
      return fitsNumber(schema) ? { text: "number" } : { text: "number | bigint", loose: true };
    case "array":
      return array(schema, refs);
    case "object":
      return object(schema, refs);
    default:
      return unknown("type");
  }
}

/** True when a `number` holds every integer of `schema`; the client reads the others as a `bigint`. */
function fitsNumber({ format, minimum, maximum }: Record<string, unknown>): boolean {
  if (/^u?int(8|16|32)$/.test(String(format))) return true;
  const low = String(format).startsWith("uint") ? 0 : -Infinity;
  const least = typeof minimum === "number" ? Math.max(minimum, low) : low;
  return least >= Number.MIN_SAFE_INTEGER && typeof maximum === "number" && maximum <= Number.MAX_SAFE_INTEGER;
}

function array({ items, prefixItems, minItems, maxItems }: Record<string, unknown>, refs: Refs): Type {
  const rest = `${tight(items === undefined ? UNKNOWN : convert(items, refs))}[]`;
  if (!Array.isArray(prefixItems)) return { text: rest };
  const least = typeof minItems === "number" ? minItems : 0;
  const slots = prefixItems.map((item, i) => (i < least ? convert(item, refs).text : `${tight(convert(item, refs))}?`));
  const closed = items === false || (typeof maxItems === "number" && maxItems <= prefixItems.length);
  if (!closed) slots.push(`...${rest}`);
  return { text: `[${slots.join(", ")}]` };
}

function object(schema: Record<string, unknown>, refs: Refs): Type {
  const properties = isObject(schema.properties) ? schema.properties : {};
  const required = new Set(list(schema.required).map(String));
  const { additionalProperties: more } = schema;
  const others = Object.values(isObject(schema.patternProperties) ? schema.patternProperties : {});
  if (more !== undefined && more !== false) others.push(more);

  // A field that is required without a schema of its own is any value.
  const fields = sorted({ ...Object.fromEntries([...required].map(name => [name, true])), ...properties });
  if (fields.length === 0) {
    if (others.length === 0) return { text: more === false ? NO_FIELDS : ANY_OBJECT };
    const { text } = union(others.map(other => ({ type: convert(other, refs) })));
    if (text.startsWith("\n")) return { text: `{${indent(`\n[key: string]:${text};`)}\n}` };
    return { text: `{ [key: string]: ${indent(text)} }` };
  }
  const lines = fields.map(([name, field]) => {
    const head = `${docComment(describe(field))}${fieldName(name)}${required.has(name) ? "" : "?"}:`;
    return `${after(head, convert(field, refs).text)};`;
  });
  // The named fields must fit the type of the others in TypeScript, though not in JSON Schema: so any value.
  if (others.length > 0) lines.push("[key: string]: unknown;");
  return { text: `{${indent(`\n${lines.join("\n")}`)}\n}` };
}

/** The type of exactly `value`. */
function literal(value: unknown): Type {
  if (typeof value === "bigint") return { text: `${value}n` };
  if (Array.isArray(value)) return { text: `[${value.map(item => literal(item).text).join(", ")}]` };
  if (!isObject(value)) return { text: JSON.stringify(value) };
  const fields = sorted(value).map(([name, field]) => `${fieldName(name)}: ${literal(field).text}`);
  return { text: fields.length === 0 ? NO_FIELDS : `{ ${fields.join("; ")} }` };
}

function union(all: { type: Type; doc?: unknown }[]): Type {
  const variants = all.filter(({ type }, i) => all.findIndex(other => other.type.text === type.text) === i);
  const [first] = variants;
  if (!first) return { text: "never" };
  if (variants.length === 1) return first.type;
  const docs = variants.map(({ doc }) => docComment(doc));
  const texts = variants.map(({ type }) => type.text);
  const inline = texts.join(" | ");
  const long = texts.filter(text => text.includes("\n")).length;
  const short = long === 1 || (long === 0 && inline.length <= 100);
  if (short && docs.every(doc => doc === "") && !texts.some(text => text.startsWith("\n"))) {
    return { text: inline, loose: true };
  }
  const lines = variants.map(({ type }, i) => {
    return `${docs[i]}| ${indent(type.text.startsWith("\n") ? tight(type) : type.text)}`;
  });
  return { text: indent(`\n${lines.join("\n")}`), loose: true };
}

function intersection(all: Type[]): Type {
  const parts = all.filter(({ text }) => text !== "unknown");
  // `type: object` beside the fields of another part says nothing, and would let every field pass.
  const telling = parts.filter(({ text }) => text !== ANY_OBJECT && text !== NO_FIELDS);
  const used = telling.length > 0 ? telling : parts.slice(0, 1);
  const [first] = used;
  if (!first) return UNKNOWN;
  return used.length === 1 ? first : { text: used.map(tight).join(" & "), loose: true };
}

/** The text of `type`, in parentheses when it needs them beside `&`, `[]` or `?`. */
function tight({ text, loose }: Type): string {
  if (!loose) return text;
  return text.startsWith("\n") ? `(${text}\n)` : `(${text})`;
}

function unknown(why: string): Type {
  return { text: `unknown /* ${why.replaceAll("*/", "*\\/")} */` };
}

function describe(schema: unknown): unknown {
  return isObject(schema) ? schema.description : undefined;
}

function list(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

/** True for a JSON object. */
export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
