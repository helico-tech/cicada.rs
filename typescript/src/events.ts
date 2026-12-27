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
/**
 * The longest event of a transcript, in characters: the node reads a file of at most 32 MiB and sends each line whole,
 * with the framing of its event around it.
 */
const LONGEST_TRANSCRIPT_EVENT = 32 * 1024 * 1024 + 4 * 1024;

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

/** The kinds of event that an agent's transcript has; its other fields are those of each. */
interface EventBase {
  /** The event's number in its run: from 1, rising, with gaps where the live `delta`s were. */
  seq: number;
  /** When the harness read the event, as RFC 3339 in UTC with milliseconds. */
  time: string;
  /** The id of what the event is about: a message id, or the id of a tool use. */
  item?: string;
  /** The `item` of the subagent call that the event runs inside. */
  parent?: string;
  /**
   * True when its long fields, `text`, `input` and `output`, are cut to the start of their text, to fit a line of the
   * container's log. The whole event is in `transcript.jsonl` of the run's files.
   */
  cut?: boolean;
}

/** The `kind` of an {@link UnknownEvent}: no name of a kind that this version knows, so that a test of one narrows. */
declare enum OtherKind {
  Other = "other",
}

/**
 * One event of what an agent does. Test its `kind` and the fields of that kind have their own types:
 *
 * ```ts
 * switch (event.kind) {
 *   case "message": console.log(event.role, event.text); break;
 *   case "toolCall": console.log(event.name, event.input); break;
 *   default: console.log(String(event.kind)); // an UnknownEvent, or a kind that you do not handle
 * }
 * ```
 *
 * A kind that this version does not know, as a newer agent writes it, is an {@link UnknownEvent}. A run whose catalog
 * has `keepThoughts = false` has no `thought` events.
 */
export type TranscriptEvent =
  | (EventBase & { kind: "started"; program: string })
  | (EventBase & { kind: "message"; role: "assistant" | "user"; text: string })
  | (EventBase & { kind: "thought"; text: string })
  | (EventBase & { kind: "toolCall"; name: string; input: unknown })
  | (EventBase & { kind: "toolResult"; output: unknown; isError: boolean })
  | (EventBase & { kind: "progress"; text: string; stream: "out" | "err" })
  | (EventBase & {
      kind: "usage";
      inputTokens: number;
      outputTokens: number;
      cacheReadTokens: number;
      cacheWriteTokens: number;
      costUsd?: number;
    })
  | (EventBase & { kind: "delta"; text: string; of: "message" | "thought" })
  | (EventBase & { kind: "ended"; exitCode?: number; reason?: string; session?: string; model?: string })
  | UnknownEvent;

/**
 * An event of a kind that this version does not know, kept as it came: the agent's other fields are there, as
 * `unknown`. Its `kind` is a string at run time, but its type is no string, so that a typo in the kind of a test is an
 * error: read it with `String(event.kind)`.
 */
export type UnknownEvent = EventBase & { kind: OtherKind; [field: string]: unknown };

/** How a transcript ended: the run did. */
export interface TranscriptEnd {
  /** True when events are missing, as the stored log reached its cap or the outputs of the run were removed. */
  cut: boolean;
}

/**
 * The events of the transcript at `path` from `seq` `from`, to its end or until `signal` aborts, over as many
 * connections as it takes, each from the event after the last one given.
 */
export async function* followTranscript(
  http: Http,
  path: string,
  from: number,
  signal: AbortSignal | undefined,
): AsyncGenerator<TranscriptEvent, TranscriptEnd | undefined, undefined> {
  let next = from;
  const query = () => new URLSearchParams({ from: String(next) });
  const isEvent = ([type]: Transcript) => type === "event";
  for await (const [type, data] of follow(http, path, query, signal, transcriptEvent, isEvent, LONGEST_TRANSCRIPT_EVENT)) {
    if (type === "end") return data;
    // A node gives each event once, from where it was asked; one that came before is skipped all the same.
    if (data.seq < next) continue;
    next = data.seq + 1;
    yield data;
  }
  return undefined;
}

type Transcript = ["event", TranscriptEvent] | ["end", TranscriptEnd];

/** One event of the stream of a transcript; undefined for a `notice` or an event of a type that is not known here. */
function transcriptEvent({ type, data }: ServerEvent): Transcript | undefined {
  if (type !== "event" && type !== "end" && type !== "failed") return undefined;
  let value: unknown;
  try {
    value = parseJson(data);
  } catch {
    // Reported below, but for the end, which says nothing more than whether events are missing.
  }
  const object = typeof value === "object" && value !== null;
  if (type === "end") return ["end", { cut: object && (value as { cut?: unknown }).cut === true }];
  if (!object) throw new ResponseError(`The transcript has an event that is no JSON object: ${data.slice(0, 200)}`);
  if (type === "failed") {
    const detail = String((value as { message?: unknown }).message);
    const title = "The node could not read the transcript";
    throw new UnavailableError(503, { type: "about:blank", title, status: 503, detail });
  }
  const { seq } = value as { seq?: unknown };
  if (typeof seq !== "number" || !Number.isSafeInteger(seq) || seq < 1) {
    throw new ResponseError(`The transcript has an event without a seq: ${data.slice(0, 200)}`);
  }
  return ["event", value as unknown as TranscriptEvent];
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
  longest: number = LONGEST_EVENT,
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
      for await (const event of readEvents(body, () => giveUpAfter(IDLE_MS, "bytes"), longest)) {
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

/**
 * Parses server-sent events. `idle` starts the timer of one read. An event that the end cuts off is dropped. An event
 * over `longest` characters is a `ResponseError`. Only what a read brings is searched for line ends, so a long event in
 * many reads costs no more than its length.
 */
export async function* readEvents(
  body: ReadableStream<Uint8Array>,
  idle: () => ReturnType<typeof setTimeout>,
  longest: number = LONGEST_EVENT,
): AsyncGenerator<ServerEvent, void, undefined> {
  const reader = body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  // The start of the line that has no end yet, in the pieces that the reads brought.
  let pending: string[] = [];
  let pendingLength = 0;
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
    let from = 0;
    for (const end of text.matchAll(/\r\n|\r|\n/g)) {
      const piece = text.slice(from, end.index);
      from = end.index + end[0].length;
      const complete = pending.length > 0 ? pending.join("") + piece : piece;
      pending = [];
      pendingLength = 0;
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
    if (from < text.length) {
      pending.push(from === 0 ? text : text.slice(from));
      pendingLength += text.length - from;
    }
    if (pendingLength + size > longest) {
      throw new ResponseError(`The change stream has an event over ${longest / 1024} KiB`);
    }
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
