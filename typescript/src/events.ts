import { ConnectionError, isUnavailable, ResponseError } from "./errors.ts";
import type { Http } from "./http.ts";
import { parseJson } from "./json.ts";
import { pause } from "./pause.ts";

/**
 * A hint of the change stream: it says what to read again, never what changed.
 *
 * - `changed`: read this actor again; it may be gone.
 * - `resync`: read everything you follow again. Each connection starts with one, also after a lost connection.
 */
export type Change = { type: "changed"; address: string } | { type: "resync" };

/**
 * A hint of a projection's change stream: it says what to read again, never what changed.
 *
 * - `changed`: the rows of this source actor changed, or it is gone; read the rows again.
 * - `resync`: read all rows again. Each connection starts with one, also after a lost connection.
 */
export type ProjectionChange = { type: "changed"; source: string } | { type: "resync" };

/** The node sends a comment every 15 seconds, so a stream silent for this long is a dead connection. */
const IDLE_MS = 45_000;
const FIRST_PAUSE_MS = 1_000;
const LONGEST_PAUSE_MS = 30_000;
/** The longest event read, in characters. */
const LONGEST_EVENT = 64 * 1024;

/** One server-sent event. */
interface ServerEvent {
  type: string;
  data: string;
}

/** The hints of `GET /changes`, over as many connections as it takes. It ends when `signal` aborts. */
export function followChanges(
  http: Http,
  query: URLSearchParams,
  signal: AbortSignal | undefined,
): AsyncGenerator<Change, void, undefined> {
  return follow(http, "/changes", query, signal, event => hintOf(event, "address"));
}

/** The hints of `GET /projections/{name}/changes`, as {@link followChanges} reads those of `GET /changes`. */
export function followProjection(
  http: Http,
  path: string,
  signal: AbortSignal | undefined,
): AsyncGenerator<ProjectionChange, void, undefined> {
  return follow(http, path, new URLSearchParams(), signal, event => hintOf(event, "source"));
}

/** The hints of the stream at `path`, over as many connections as it takes; `hint` reads an event. */
async function* follow<T>(
  http: Http,
  path: string,
  query: URLSearchParams,
  signal: AbortSignal | undefined,
  hint: (event: ServerEvent) => T | undefined,
): AsyncGenerator<T, void, undefined> {
  let connected = false;
  let wait = FIRST_PAUSE_MS;
  while (!signal?.aborted) {
    const connection = new AbortController();
    const ended = signal ? AbortSignal.any([signal, connection.signal]) : connection.signal;
    const giveUpAfter = (ms: number, what: string) =>
      setTimeout(() => connection.abort(new Error(`no ${what} within ${ms} ms`)), ms);
    try {
      const opening = giveUpAfter(http.timeoutMs, "answer");
      const body = await http.open(path, query, ended).finally(() => clearTimeout(opening));
      connected = true;
      for await (const event of readEvents(body, () => giveUpAfter(IDLE_MS, "bytes"))) {
        const change = hint(event);
        if (!change) continue;
        wait = FIRST_PAUSE_MS;
        yield change;
        if (signal?.aborted) return;
      }
    } catch (error) {
      if (signal?.aborted) return;
      // The first connection tells a wrong URL or token at once; after it, a node that restarts is waited for.
      if (!connected || !isUnavailable(error)) throw error;
    } finally {
      connection.abort();
    }
    await pause(wait, signal);
    wait = Math.min(wait * 2, LONGEST_PAUSE_MS);
  }
}

/** Parses server-sent events. `idle` starts the timer of one read. An event that the end cuts off is dropped. */
export async function* readEvents(
  body: ReadableStream<Uint8Array>,
  idle: () => ReturnType<typeof setTimeout>,
): AsyncGenerator<ServerEvent, void, undefined> {
  const reader = body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let line = "";
  let afterCr = false;
  let type = "";
  let data: string[] = [];
  let size = 0;
  for (;;) {
    const timer = idle();
    const { done, value } = await reader
      .read()
      .catch((cause: unknown) => {
        throw new ConnectionError("The change stream broke off", { cause });
      })
      .finally(() => clearTimeout(timer));
    if (done) return;
    let text: string;
    try {
      text = decoder.decode(value, { stream: true });
    } catch (cause) {
      throw new ResponseError("The change stream has text that is not UTF-8", { cause });
    }
    // A CRLF cut in two by a read is one line end.
    const cut = afterCr && text.startsWith("\n");
    if (text) afterCr = text.endsWith("\r");
    if (cut) text = text.slice(1);
    const lines = (line + text).split(/\r\n|\r|\n/);
    line = lines.pop() ?? "";
    for (const complete of lines) {
      if (complete === "") {
        if (data.length > 0) yield { type, data: data.join("\n") };
        type = "";
        data = [];
        size = 0;
        continue;
      }
      const [, field, content = ""] = /^([^:]*)(?:: ?(.*))?$/s.exec(complete) ?? [];
      if (field === "event") type = content;
      if (field === "data") {
        data.push(content);
        size += content.length;
      }
    }
    if (line.length + size > LONGEST_EVENT) throw new ResponseError("The change stream has an event over 64 KiB");
  }
}

/** The hint of an event whose `changed` names its subject in the field `field`; undefined for an unknown event. */
function hintOf<F extends string>(
  { type, data }: ServerEvent,
  field: F,
): ({ type: "changed" } & Record<F, string>) | { type: "resync" } | undefined {
  if (type === "resync") return { type };
  if (type !== "changed") return undefined;
  let subject: unknown;
  try {
    subject = (parseJson(data) as Record<string, unknown>)[field];
  } catch {
    // Reported below.
  }
  if (typeof subject !== "string") throw new ResponseError(`The change stream has a hint without ${field === "address" ? "an address" : `a ${field}`}: ${data}`);
  return { type, [field]: subject } as { type: "changed" } & Record<F, string>;
}
