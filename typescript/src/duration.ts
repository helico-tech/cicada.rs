/** A length of time: milliseconds, a number with a unit such as `"30s"` or `"1.5h"`, or ISO-8601 such as `"PT30S"`. */
export type Duration = number | `${number}${"ms" | "s" | "m" | "h" | "d"}` | `P${string}`;

const MILLIS = { ms: 1, s: 1_000, m: 60_000, h: 3_600_000, d: 86_400_000 };

/** `duration` in ISO-8601, the one form a node of any version reads. */
export function isoDuration(duration: Duration): string {
  let millis = duration;
  if (typeof millis === "string") {
    if (millis.startsWith("P")) return millis;
    const [, count, unit] = /^(\d+(?:\.\d+)?)(ms|s|m|h|d)$/.exec(millis) ?? [];
    millis = Number(count) * MILLIS[unit as keyof typeof MILLIS];
  }
  if (!(millis >= 0 && millis <= Number.MAX_SAFE_INTEGER)) {
    throw new TypeError(`A duration is milliseconds, a number with ms, s, m, h or d, or ISO-8601: '${duration}'`);
  }
  return `PT${Math.round(millis) / 1_000}S`;
}

const NANOS_PER_SECOND = 1_000_000_000n;
const LONGEST = (1n << 64n) * NANOS_PER_SECOND - 1n;
const COUNT = "([+-]?(?:\\d+(?:\\.\\d*)?|\\.\\d+))";
const ISO = new RegExp(`^P(?=.)(?:${COUNT}D)?(?:T(?=.)(?:${COUNT}H)?(?:${COUNT}M)?(?:${COUNT}S)?)?$`, "i");

/** The nanoseconds of a duration in ISO-8601, as a node reads it: units may have a sign and a fraction. */
export function nanoseconds(iso: string): bigint {
  const counts = ISO.exec(iso.trim())?.slice(1);
  let total = 0n;
  for (const [index, seconds] of [86_400n, 3_600n, 60n, 1n].entries()) {
    const [, sign, whole = "", fraction = ""] = /^([+-]?)(\d*)\.?(\d*)$/.exec(counts?.[index] ?? "") ?? [];
    const digits = fraction.slice(0, 18);
    const unit = seconds * NANOS_PER_SECOND;
    const nanos = BigInt(whole) * unit + (BigInt(digits) * unit) / 10n ** BigInt(digits.length);
    total += sign === "-" ? -nanos : nanos;
  }
  if (!counts || total < 0n || total > LONGEST) throw new TypeError(`A duration in ISO-8601, not negative: '${iso}'`);
  return total;
}
