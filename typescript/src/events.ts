import { ConnectionError, isUnavailable, ResponseError, UnavailableError } from "./errors.ts";
import type { Http } from "./http.ts";
import { parseJson } from "./json.ts";
import { pause } from "./pause.ts";
import type * as wire from "./wire.ts";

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
/** The longest event read, in characters: a line of a log has at most 16 KiB, and JSON up to six for each byte. */
const LONGEST_EVENT = 256 * 1024;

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
  return follow(http, "/changes", () => query, signal, event => hintOf(event, "address"));
}

/** The hints of `GET /projections/{name}/changes`, as {@link followChanges} reads those of `GET /changes`. */
export function followProjection(
  http: Http,
  path: string,
  signal: AbortSignal | undefined,
): AsyncGenerator<ProjectionChange, void, undefined> {
  return follow(http, path, () => new URLSearchParams(), signal, event => hintOf(event, "source"));
}

/** How the log of a container ended, as `followLog` returns it. */
export interface ContainerLogEnd {
  /** How the job ended; null when its actor is gone. */
  status: wire.ContainerStatus | null;
  /** Whether lines can be missing after the last one. */
  cut: boolean;
}

/** The lines of the log at `path`, to its end or until `signal` aborts, over as many connections as it takes. */
export async function* followLog(
  http: Http,
  path: string,
  query: URLSearchParams,
  signal: AbortSignal | undefined,
): AsyncGenerator<wire.ContainerLogLine, ContainerLogEnd | undefined, undefined> {
  // The lines given without a position, those of the tail in the job's end, which a new connection gives again.
  let given = 0;
  let seen = 0;
  const from = () => {
    seen = 0;
    return query;
  };
  for await (const [type, data] of follow(http, path, from, signal, logEvent, ([type]) => type === "line")) {
    if (type === "end") return data;
    if (type === "source") {
      // Where the log goes on before its first line: a `tail` that is asked for again drops lines that came meanwhile.
      if (data.position != null) query = new URLSearchParams({ cursor: data.position });
      continue;
    }
    if (data.position != null) query = new URLSearchParams({ cursor: data.position });
    else if (++seen <= given) continue;
    else given = seen;
    yield data;
  }
  return undefined;
}

type LogEvent = ["source", { position?: string | null }] | ["line", wire.ContainerLogLine] | ["end", ContainerLogEnd];

/** One event of the stream of a log; undefined for an unknown one. Its `failed` is thrown, so it connects again. */
function logEvent({ type, data }: ServerEvent): LogEvent | undefined {
  if (type !== "source" && type !== "line" && type !== "end" && type !== "failed") return undefined;
  let value: unknown;
  try {
    value = parseJson(data);
  } catch {
    // Reported below.
  }
  if (typeof value !== "object" || value === null) {
    throw new ResponseError(`The log has an event that is no JSON object: ${data.slice(0, 200)}`);
  }
  if (type === "failed") {
    const detail = String((value as { message?: unknown }).message);
    const title = "The node could not read the log";
    throw new UnavailableError(503, { type: "about:blank", title, status: 503, detail });
  }
  return [type, value] as LogEvent;
}

/**
 * The hints of the stream at `path`, over as many connections as it takes, each with the query of then; `hint` reads an
 * event, and `isNew` says whether it is one that the reader waits for.
 */
async function* follow<T>(
  http: Http,
  path: string,
  query: () => URLSearchParams,
  signal: AbortSignal | undefined,
  hint: (event: ServerEvent) => T | undefined,
  isNew: (change: T) => boolean = () => true,
): AsyncGenerator<T, void, undefined> {
  let connected = false;
  let wait = FIRST_PAUSE_MS;
  while (!signal?.aborted) {
    const before = wait;
    let gave = false;
    const connection = new AbortController();
    const ended = signal ? AbortSignal.any([signal, connection.signal]) : connection.signal;
    const giveUpAfter = (ms: number, what: string) =>
      setTimeout(() => connection.abort(new Error(`no ${what} within ${ms} ms`)), ms);
    try {
      const opening = giveUpAfter(http.timeoutMs, "answer");
      const body = await http.open(path, query(), ended).finally(() => clearTimeout(opening));
      connected = true;
      for await (const event of readEvents(body, () => giveUpAfter(IDLE_MS, "bytes"))) {
        const change = hint(event);
        if (!change) continue;
        wait = FIRST_PAUSE_MS;
        gave ||= isNew(change);
        yield change;
        if (signal?.aborted) return;
      }
    } catch (error) {
      if (signal?.aborted) return;
      // The first connection tells a wrong URL or token at once; after it, a node that restarts is waited for.
      if (!connected || !isUnavailable(error)) throw error;
      // A node that connects and then says that it cannot go on is no better than one that does not answer.
      if (error instanceof UnavailableError && !gave) wait = before;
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
    if (line.length + size > LONGEST_EVENT) throw new ResponseError("The change stream has an event over 256 KiB");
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
