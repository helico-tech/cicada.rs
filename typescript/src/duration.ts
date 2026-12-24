/** A length of time: milliseconds, a number with a unit such as `"30s"` or `"1.5h"`, or ISO-8601 such as `"PT30S"`. */
export type Duration = number | `${number}${"ms" | "s" | "m" | "h" | "d"}` | `P${string}`;

const MILLIS = { ms: 1, s: 1_000, m: 60_000, h: 3_600_000, d: 86_400_000 };

/** `duration` in ISO-8601, the one form the node reads. */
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
