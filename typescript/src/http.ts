import { apiError, CicadaError, ConnectionError, ResponseError, UnavailableError } from "./errors.ts";
import { parseJson, writeJson } from "./json.ts";
import { LONGEST_TIMER, pause } from "./pause.ts";

/** An answer with its body read. */
export interface Answer {
  readonly status: number;
  readonly headers: Headers;
  readonly text: string;
}

/** One request. */
export interface Call {
  readonly query?: URLSearchParams;
  readonly body?: unknown;
  /** The statuses that are its success; `[200]` when not given. */
  readonly expect?: readonly number[];
  /** Ends the request early; it then rejects with the signal's reason. */
  readonly signal?: AbortSignal | undefined;
  /** The time the request and its answer may take; that of the client when not given. */
  readonly timeoutMs?: number;
}

/** The requests to one node: the token, the time limit and the errors. */
export class Http {
  /** The time one request may take. */
  readonly timeoutMs: number;
  readonly #base: string;
  readonly #authorization: Record<string, string>;
  readonly #fetch: typeof fetch;

  constructor(base: string, token: string | undefined, timeoutMs: number, fetcher: typeof fetch) {
    const url = new URL(base);
    if (!/^https?:$/.test(url.protocol) || url.username || url.password || url.search || url.hash) {
      throw new TypeError("The URL of a node is http or https, without a user, a query or a fragment");
    }
    // Checked here, as the error of `fetch` would hold the token.
    if (token && !/^[\x21-\x7e]+$/.test(token)) throw new TypeError("The token has characters no header can hold");
    if (!(timeoutMs > 0 && timeoutMs <= LONGEST_TIMER)) {
      throw new TypeError(`timeoutMs is more than 0 and at most ${LONGEST_TIMER}: ${timeoutMs}`);
    }
    this.#base = url.href.replace(/\/+$/, "");
    this.#authorization = token ? { authorization: `Bearer ${token}` } : {};
    this.#fetch = fetcher;
    this.timeoutMs = timeoutMs;
  }

  /** Sends one request and reads its answer. An answer that is not a success rejects with an `ApiError`. */
  async request(method: string, path: string, call: Call = {}): Promise<Answer> {
    const body = call.body === undefined ? undefined : writeJson(call.body);
    const timeout = AbortSignal.timeout(Math.ceil(call.timeoutMs ?? this.timeoutMs));
    const signal = call.signal ? AbortSignal.any([call.signal, timeout]) : timeout;
    const { response, bytes } = await this.#attempt(method, path, call.signal, async () => {
      const headers = body === undefined ? {} : { "content-type": "application/json" };
      const response = await this.#send(method, path, call.query, { headers, body: body ?? null, signal });
      return { response, bytes: await response.arrayBuffer() };
    });
    const { status, headers } = response;
    if ((call.expect ?? [200]).includes(status)) {
      try {
        // Not `response.text()`: it puts U+FFFD for what is not UTF-8, and the state read would not be the one stored.
        return { status, headers, text: new TextDecoder("utf-8", { fatal: true }).decode(bytes) };
      } catch (cause) {
        throw new ResponseError(`${method} ${path} answered text that is not UTF-8`, { cause });
      }
    }
    if (response.ok) throw new ResponseError(`${method} ${path} answered an unexpected ${status}`);
    // The status says what is wrong, whatever a proxy wrote as its text.
    throw apiError(status, response.statusText, new TextDecoder().decode(bytes));
  }

  /** Opens a stream of server-sent events. `signal` ends it, also while its body is read. */
  async open(path: string, query: URLSearchParams, signal: AbortSignal): Promise<ReadableStream<Uint8Array>> {
    return this.#attempt("GET", path, undefined, async () => {
      const response = await this.#send("GET", path, query, { headers: { accept: "text/event-stream" }, signal });
      if (response.status !== 200) throw apiError(response.status, response.statusText, await response.text());
      const type = response.headers.get("content-type")?.split(";")[0]?.trim().toLowerCase();
      if (type !== "text/event-stream" || !response.body) {
        throw new ResponseError(`GET ${path} answered no stream of events`);
      }
      return response.body;
    });
  }

  /**
   * Opens the body of a `200` for the caller to read. The time limit of the client is for its start; `signal` ends it
   * also while the body is read.
   */
  async download(path: string, query: URLSearchParams, signal: AbortSignal | undefined): Promise<Response> {
    const late = new AbortController();
    const limit = setTimeout(() => late.abort(new Error(`nothing came within ${this.timeoutMs} ms`)), this.timeoutMs);
    try {
      return await this.#attempt("GET", path, signal, async () => {
        const either = signal ? AbortSignal.any([signal, late.signal]) : late.signal;
        const response = await this.#send("GET", path, query, { signal: either });
        if (response.status !== 200) throw apiError(response.status, response.statusText, await response.text());
        return response;
      });
    } finally {
      clearTimeout(limit);
    }
  }

  #send(method: string, path: string, query: URLSearchParams | undefined, init: RequestInit): Promise<Response> {
    const search = query?.size ? `?${query}` : "";
    return this.#fetch(`${this.#base}${path}${search}`, {
      ...init,
      method,
      headers: { ...init.headers, ...this.#authorization },
      // A followed redirect could send a POST twice, or the token elsewhere.
      redirect: "manual",
    });
  }

  /** Runs `send`; what fails in it is a `ConnectionError`, or the reason of `signal` when that ended it. */
  async #attempt<T>(method: string, path: string, signal: AbortSignal | undefined, send: () => Promise<T>): Promise<T> {
    signal?.throwIfAborted();
    try {
      return await send();
    } catch (cause) {
      if (cause instanceof CicadaError) throw cause;
      signal?.throwIfAborted();
      throw new ConnectionError(`${method} ${path} got no answer: ${reasonOf(cause)}`, { cause });
    }
  }
}

export type Query = Record<string, string | number | boolean | readonly string[] | null | undefined>;

/** The query of `values`: a list repeats its name, and what is absent or empty is left out. */
export function search(values: Query): URLSearchParams {
  const query = new URLSearchParams();
  for (const [name, value] of Object.entries(values)) {
    for (const one of Array.isArray(value) ? value : [value ?? ""]) if (one !== "") query.append(name, String(one));
  }
  return query;
}

/** The JSON object of an answer. */
export function decode<T>(answer: Answer): T {
  let value: unknown;
  try {
    value = parseJson(answer.text);
  } catch (cause) {
    throw new ResponseError(`The answer is not JSON: ${answer.text.slice(0, 200)}`, { cause });
  }
  if (typeof value !== "object" || value === null) {
    throw new ResponseError(`The answer is not a JSON object: ${answer.text.slice(0, 200)}`);
  }
  return value as T;
}

/** `fetch` says only "fetch failed" and keeps the reason, such as ECONNREFUSED, in its cause. */
function reasonOf(error: unknown): string {
  const { message, cause } = error as Error;
  return cause instanceof Error ? cause.message || String((cause as NodeJS.ErrnoException).code) : message;
}

/**
 * Runs `request` up to `attempts` times in all while the node cannot be reached or answers 503, with `delayMs` before
 * the second try and twice that before each further one. Only for a request that is safe to repeat.
 */
export async function repeated<T>(attempts: number, delayMs: number, request: () => Promise<T>): Promise<T> {
  for (let attempt = 1; ; attempt++) {
    try {
      return await request();
    } catch (error) {
      const again = error instanceof ConnectionError || (error instanceof UnavailableError && error.status === 503);
      if (!again || !(attempt < attempts)) throw error;
    }
    await pause(delayMs * 2 ** (attempt - 1));
  }
}
