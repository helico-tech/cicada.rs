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

/** A number whose JSON text is a float although its value is whole: `1.0`, `1e3` or `-0`. */
export class Float {
  readonly value: number;

  constructor(value: number) {
    this.value = value;
  }
}

/**
 * Reads JSON as Rust's serde_json does, which tells the integer `1` from the float `1.0`: such a float is a
 * {@link Float}. What serde_json refuses and `JSON.parse` takes, half a surrogate pair and a number beyond a `number`,
 * is a `SyntaxError`.
 */
export function parseExact(text: string): unknown {
  return parseWithSource(text, (key, value, { source }) => {
    if (!key.isWellFormed() || (typeof value === "string" && !value.isWellFormed())) {
      throw new SyntaxError("The JSON has half a surrogate pair");
    }
    if (typeof value !== "number" || source === undefined) return value;
    if (!Number.isFinite(value)) throw new SyntaxError(`The JSON has a number out of range: ${source.slice(0, 40)}`);
    if (!Number.isInteger(value)) return value;
    if (source === "-0" || !/^-?\d+$/.test(source)) return new Float(value);
    return Number.isSafeInteger(value) ? value : BigInt(source);
  });
}

/** `value` of {@link parseExact} as {@link parseJson} gives it, with plain numbers. It changes `value` itself. */
export function plain(value: unknown): unknown {
  if (value instanceof Float) return value.value;
  if (typeof value === "object" && value !== null) {
    const fields = value as Record<string, unknown>;
    for (const key of Object.keys(fields)) {
      const field = fields[key];
      if (typeof field === "object" && field !== null) fields[key] = plain(field);
    }
  }
  return value;
}

/**
 * Writes JSON, a `bigint` as the integer it is. What JSON cannot hold is a `TypeError`: a number that is not finite,
 * which `JSON.stringify` would write as null, and half a surrogate pair, which a node refuses.
 */
export function writeJson(value: unknown): string {
  return JSON.stringify(value, function (this: Record<string, unknown>, key, written: unknown) {
    // Not `written`: a program may have given BigInt.prototype a toJSON.
    const original = this[key];
    if (typeof original === "bigint") return rawJSON(String(original));
    if (typeof written === "number" && !Number.isFinite(written)) {
      throw new TypeError(`JSON has no ${written}${key && `: '${key}'`}`);
    }
    if (!key.isWellFormed() || (typeof written === "string" && !written.isWellFormed())) {
      throw new TypeError(`Text with half a surrogate pair${key && `: '${key}'`}`);
    }
    return written;
  });
}
