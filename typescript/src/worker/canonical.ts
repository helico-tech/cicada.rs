import { addressOf, typeName } from "../address.ts";
import { Float, parseExact } from "../json.ts";

type Fields = Record<string, unknown>;

function isObject(value: unknown): value is Fields {
  return typeof value === "object" && value !== null && !Array.isArray(value) && !(value instanceof Float);
}

/** A float as Rust writes it: the shortest digits that read back the same, as JavaScript has them, in its notation. */
function float(value: number): string {
  if (value === 0) return Object.is(value, -0) ? "-0.0" : "0.0";
  const size = Math.abs(value);
  if (size < 1e-5 || size >= 1e16) return value.toExponential();
  return Number.isInteger(value) ? `${value}.0` : String(value);
}

function write(value: unknown): string {
  if (value instanceof Float) return float(value.value);
  if (typeof value === "number") return Number.isInteger(value) ? String(value) : float(value);
  // An integer that neither an i64 nor a u64 holds is a float in Rust.
  if (typeof value === "bigint") return value >= -(1n << 63n) && value < 1n << 64n ? `${value}` : float(Number(value));
  if (Array.isArray(value)) return `[${value.map(write).join(",")}]`;
  if (!isObject(value)) return JSON.stringify(value);
  // By the bytes of UTF-8: `sort` alone goes by UTF-16, which puts U+FFFF after the emoji.
  const keys = Object.keys(value).sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  return `{${keys.map(key => `${JSON.stringify(key)}:${write(value[key])}`).join(",")}}`;
}

/** The canonical form of a JSON text (ADR 0047): keys in the order of their bytes, no spaces, numbers as in Rust. */
export function canonicalJson(text: string): string {
  return write(parseExact(text));
}

/** The keywords of JSON Schema that hold schemas: by name, in a list or alone. Every other keyword holds data. */
const NAMED = new Set(["properties", "patternProperties", "$defs", "definitions", "dependentSchemas"]);
const DIRECT = new Set([
  ...["items", "prefixItems", "anyOf", "oneOf", "allOf"],
  ...["additionalProperties", "additionalItems", "unevaluatedProperties", "unevaluatedItems"],
  ...["not", "if", "then", "else", "contains", "propertyNames"],
]);

/** Removes the keyword `description` from a schema and the schemas in it. */
function strip(schema: unknown): void {
  if (!isObject(schema)) return;
  delete schema.description;
  for (const [keyword, held] of Object.entries(schema)) {
    if (NAMED.has(keyword) && isObject(held)) Object.values(held).forEach(strip);
    else if (DIRECT.has(keyword)) [held].flat().forEach(strip);
  }
}

/** The text a contract's hash is taken of: the canonical form of the contract without descriptions. */
export function canonicalContract(text: string): string {
  const contract = parseExact(text);
  if (!isObject(contract)) throw new TypeError("A contract is a JSON object");
  const { state, messages, version = 1, baseVersion = 0, createOnSend = null } = contract;
  if (state === undefined || !isObject(messages)) throw new TypeError("A contract has the schemas state and messages");
  strip(state);
  Object.values(messages).forEach(strip);
  return write({
    type: typeName(contract.type),
    state,
    messages,
    ...(version !== 1 && { version }),
    ...(baseVersion !== 0 && { baseVersion }),
    // A state, so data: its descriptions stay.
    ...(createOnSend !== null && { createOnSend }),
  });
}

/**
 * The hash of a contract, given as the JSON text of `{ type, state, messages }` with its other fields, if any: the same
 * as a node computes.
 */
export async function contractHash(text: string): Promise<string> {
  return `sha256:${(await sha256(canonicalContract(text))).toHex()}`;
}

/**
 * The key for the child `name` of an actor (ADR 0099): the same for the same parent and name, so that a repeated turn
 * creates the same child.
 */
export async function childKey(parent: string, name: string): Promise<string> {
  const digest = await sha256(`${addressOf(parent)}\0${name}`);
  let bits = new DataView(digest.buffer).getBigUint64(0) >> 4n;
  let key = "";
  for (; key.length < 12; bits >>= 5n) key = "abcdefghijklmnopqrstuvwxyz234567"[Number(bits & 31n)] + key;
  return key;
}

async function sha256(text: string): Promise<Uint8Array<ArrayBuffer> & { toHex(): string }> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  // Node 26 has `toHex`; TypeScript's library does not know it yet.
  return new Uint8Array(digest) as Uint8Array<ArrayBuffer> & { toHex(): string };
}
