/** `JSON.parse` and `JSON.stringify` as Node 26 has them; TypeScript's library does not know the additions yet. */
const { parse: parseWithSource, rawJSON } = JSON as unknown as {
  parse(text: string, reviver: (key: string, value: unknown, context: { source?: string }) => unknown): unknown;
  rawJSON(text: string): unknown;
};

/** Reads JSON. An integer that a `number` cannot hold exactly becomes a `bigint`. */
export function parseJson(text: string): unknown {
  // The first integer outside the safe range has 16 digits: without such a run of digits no reviver is needed.
  if (!/\d{16}/.test(text)) return JSON.parse(text);
  return parseWithSource(text, (_key, value, { source }) =>
    typeof value === "number" && !Number.isSafeInteger(value) && source !== undefined && /^-?\d+$/.test(source)
      ? BigInt(source)
      : value,
  );
}

/** Writes JSON, a `bigint` as the integer it is. */
export function writeJson(value: unknown): string {
  return JSON.stringify(value, function (this: Record<string, unknown>, key, written: unknown) {
    // Not `written`: a program may have given BigInt.prototype a toJSON.
    const original = this[key];
    return typeof original === "bigint" ? rawJSON(String(original)) : written;
  });
}
