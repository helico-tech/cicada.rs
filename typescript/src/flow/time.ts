// Times as the store writes them: a flow keeps microseconds, which a `Date` does not have. An instant is the number of
// nanoseconds since 1970.

const MILLI = 1_000_000n;
const MICRO = 1_000n;
const SECOND = 1_000_000_000n;

/** The last instant that JSON can hold for every reader. */
export const MAX_INSTANT = parseInstant("9999-12-31T23:59:59.999999Z");
/** The longest wait: 365000 days. */
export const MAX_DELAY = 365_000n * 86_400n * SECOND;

/** The instant of an ISO-8601 text with a zone. */
export function parseInstant(text: string): bigint {
  const [, whole, fraction = "", zone] = /^(.{10}[Tt ][\d:]{8})(?:\.(\d+))?(Z|z|[+-]\d\d:\d\d)$/.exec(text) ?? [];
  const millis = Date.parse(`${whole?.replace(/[t ]/, "T")}${zone?.toUpperCase()}`);
  if (Number.isNaN(millis)) throw new TypeError(`expected an instant such as 2026-01-01T00:00:00Z, not '${text}'`);
  return BigInt(millis) * MILLI + BigInt(fraction.slice(0, 9).padEnd(9, "0"));
}

/** `instant` as a node writes it: with as many groups of three digits after the second as it needs, in UTC. */
export function formatInstant(instant: bigint): string {
  const nanos = ((instant % SECOND) + SECOND) % SECOND;
  // A year beyond 9999 has six digits in JavaScript.
  const base = new Date(Number((instant - nanos) / MILLI)).toISOString().slice(0, -".000Z".length).replace(/^\+0/, "+");
  return `${base}${fractionOf(nanos)}Z`;
}

/** `nanos` as a node writes a duration: `PT48H`, `PT1M30S`, `PT0.500S`. */
export function formatDuration(nanos: bigint): string {
  if (nanos === 0n) return "PT0S";
  const seconds = nanos / SECOND;
  const parts = [`${seconds / 3600n}H`, `${(seconds % 3600n) / 60n}M`, `${seconds % 60n}${fractionOf(nanos % SECOND)}S`];
  return `PT${parts.filter(part => !/^0[HMS]$/.test(part)).join("")}`;
}

function fractionOf(nanos: bigint): string {
  if (nanos === 0n) return "";
  return `.${String(nanos).padStart(9, "0").replace(/(?:000){1,2}$/, "")}`;
}

/** `instant`, or the first whole microsecond after it: a store keeps no less. */
export function ceil(instant: bigint): bigint {
  const rest = ((instant % MICRO) + MICRO) % MICRO;
  return rest === 0n ? instant : instant - rest + MICRO;
}

/** The nanoseconds of a number of milliseconds with a fraction, such as `performance.now()` counts. */
export const nanosOf = (millis: number): bigint => BigInt(Math.max(0, Math.round(millis * 1e6)));
