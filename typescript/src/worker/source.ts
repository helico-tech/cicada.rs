import { Agent as HttpAgent, type IncomingMessage, request as httpRequest } from "node:http";
import { Agent as HttpsAgent, request as httpsRequest } from "node:https";
import { buffer } from "node:stream/consumers";
import { typeName } from "../address.ts";
import { ApiError, ConflictError, InvalidError, NotFoundError, ResponseError, UnavailableError } from "../errors.ts";
import { type Answer, type Call, Http } from "../http.ts";
import { parseExact } from "../json.ts";
import type * as wire from "../wire.gen.ts";
import {
  answers,
  type CompleteResult,
  type Int64,
  type LeaseResult,
  type RegisteredType,
  type RenewResult,
  requests,
  type TurnReport,
  type WorkerAbout,
} from "./leases.ts";

/**
 * What a type registers: the JSON Schemas of its state and of each message, its version when it is not 1, and the state
 * in which a message creates an actor, when it has one.
 */
export type Contract = wire.RegisterTypeRequest;

/** The registered types of a {@link TurnSource}, and whether it replaces their contracts. */
export interface SourceTypes {
  types: RegisteredType[];
  /**
   * Whether a registration replaces another contract at the same or a lower version, as on a node of the command `dev`.
   * A worker then registers without comparing first. A source that wraps another passes its answer on; any other says
   * false.
   */
  replacesContracts: boolean;
}

/** What became of a registration. */
export type RegisterResult =
  | { result: "registered"; type: RegisteredType }
  | { result: "conflict"; existing: RegisteredType; reason: string }
  | { result: "invalidContract"; reason: string };

/**
 * Where a worker gets its turns. A call that fails rejects with an error of this package: with an `UnavailableError`
 * or a `ConnectionError` it may be asked again, with any other it may not.
 */
export interface TurnSource {
  /** The registered types, and whether a registration replaces their contracts. */
  types(signal?: AbortSignal): Promise<SourceTypes>;
  /** Registers a type. */
  register(name: string, contract: Contract, signal?: AbortSignal): Promise<RegisterResult>;
  /**
   * Leases at most `limit` turns of `types`, which has the hash of each contract by type name. `about` is what the
   * worker says about itself, for display. A source that wraps another passes it on; one that does not runs the same
   * turns.
   */
  lease(
    owner: string,
    types: Record<string, string>,
    limit: number,
    signal?: AbortSignal,
    about?: WorkerAbout,
  ): Promise<LeaseResult>;
  /** Renews the lease of an actor. */
  renew(actor: string, epoch: Int64, signal?: AbortSignal): Promise<RenewResult>;
  /** Gives a lease back whose handler did not end. */
  release(actor: string, epoch: Int64, signal?: AbortSignal): Promise<void>;
  /** Ends a turn with the report of its handler. */
  complete(
    actor: string,
    epoch: Int64,
    messageId: string,
    report: TurnReport,
    signal?: AbortSignal,
  ): Promise<CompleteResult>;
}

const NO_BODY = new Set([204, 205, 304]);

/** The connections of {@link requestFetch}: its own, so that a limit on the global agents holds up no lease. */
let agents: { http: HttpAgent; https: HttpsAgent } | undefined;

function agentFor(url: URL): HttpAgent {
  // `proxyEnv` reads `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY`, but not all that Bun's `fetch` does: no CIDR range, no
  // subdomain of a plain domain, no `ALL_PROXY` and no proxy without `http://`. `timeout` is for idle connections.
  const settings = { keepAlive: true, timeout: 5_000, proxyEnv: process.env };
  agents ??= { http: new HttpAgent(settings), https: new HttpsAgent(settings) };
  return url.protocol === "https:" ? agents.https : agents.http;
}

/**
 * A `fetch` over `node:http`, for the calls of a worker on Bun. Bun runs at most 256 requests of `fetch` at once in a
 * process, the others wait. A worker whose handlers hold many slow calls would wait for its own `/leases/renew` and
 * `/leases/complete` behind them, and lose its leases. `node:http` is outside that limit. It reads the whole answer, as
 * the lease routes need, asks for one that is not compressed, and follows no redirect.
 */
export const requestFetch: typeof fetch = (input, init = {}) => {
  const ended = new AbortController();
  return new Promise<Response>((resolve, reject) => {
    const signal = init.signal ?? undefined;
    signal?.throwIfAborted();
    // Not left to `node:http`, which ends no call whose connection it gave away or waits for.
    signal?.addEventListener("abort", () => reject(signal.reason), { signal: ended.signal });
    const url = new URL(input instanceof Request ? input.url : String(input));
    const open = url.protocol === "https:" ? httpsRequest : httpRequest;
    const headers = { "accept-encoding": "identity", ...(init.headers as Record<string, string>) };
    const call = open(url, { method: init.method, headers, signal, agent: agentFor(url) }, answer => {
      // `buffer` also rejects for an answer that breaks off.
      buffer(answer)
        .then(body => resolve(responseOf(answer, body)))
        .catch(reject);
    });
    call.on("error", reject);
    call.on("upgrade", (_answer, socket) => {
      socket.destroy();
      reject(new Error("the answer changes the protocol"));
    });
    call.end(typeof init.body === "string" ? init.body : undefined);
  }).finally(() => ended.abort());
};

function responseOf(answer: IncomingMessage, body: Buffer<ArrayBuffer>): Response {
  const headers = new Headers();
  for (const [name, value] of Object.entries(answer.headers)) {
    for (const one of [value ?? []].flat()) headers.append(name, one);
  }
  const status = answer.statusCode ?? 0;
  // Set after, as the constructor refuses a status such as 999, which `fetch` passes on.
  return Object.defineProperties(new Response(NO_BODY.has(status) ? null : body, { headers }), {
    status: { value: status },
    statusText: { value: answer.statusMessage ?? "" },
    ok: { value: status >= 200 && status < 300 },
  });
}

/**
 * Whether `fetch` is the one of Bun, and not one that the program put in its place, before this module loaded or after.
 * A function of the program shows its source in its text, a Proxy another name in it, a bound function has another
 * `name`, and a mock of `bun:test` has a `prototype`. In doubt it is the program's, and a worker uses it, as on Node.
 */
function isBunsFetch(fetch: typeof globalThis.fetch): boolean {
  const own = /^function fetch\(\) \{\s*\[native code\]\s*\}$/.test(Function.prototype.toString.call(fetch));
  return own && fetch.name === "fetch" && !("prototype" in fetch);
}

/** The `fetch` of a worker: {@link requestFetch} in place of Bun's own, else the global one. */
function workerFetch(): typeof fetch {
  return process.versions["bun"] && isBunsFetch(globalThis.fetch) ? requestFetch : globalThis.fetch;
}

/** The settings of an {@link HttpTurnSource}. */
export interface HttpTurnSourceOptions {
  /** Sent as `Authorization: Bearer <token>`: a token with the scope `worker`, or `operator`. */
  token?: string | undefined;
  /** The time one request may take, its answer included; 10 seconds by default. */
  timeoutMs?: number;
  /**
   * Used in place of the global `fetch`. On Bun the default is `node:http`, which has no limit of 256 requests, unless
   * the program replaced the global `fetch`.
   */
  fetch?: typeof fetch;
}

/** The turns of a node, over its HTTP API. Each call is one request, never repeated. */
export class HttpTurnSource implements TurnSource {
  readonly #http: Http;

  /** The turns of the node whose API is at `url`. */
  constructor(url: string, options: HttpTurnSourceOptions = {}) {
    this.#http = new Http(url, options.token, options.timeoutMs ?? 10_000, options.fetch ?? workerFetch());
  }

  async types(signal?: AbortSignal): Promise<SourceTypes> {
    const answer = await this.#http.request("GET", "/types", { signal });
    const { items, replacesContracts } = read(answer, answers.types);
    return { types: items, replacesContracts };
  }

  async register(name: string, contract: Contract, signal?: AbortSignal): Promise<RegisterResult> {
    const path = `/types/${typeName(name)}`;
    const type = async (method: string, call: Call): Promise<RegisteredType> => {
      const answer = await this.#http.request(method, path, { ...call, signal });
      const found = read(answer, answers.type);
      if (found.name !== name) throw new ResponseError(`${method} ${path} answered the type ${found.name}`);
      return found;
    };
    try {
      return { result: "registered", type: await type("PUT", { body: contract }) };
    } catch (error) {
      const reason = error instanceof ApiError ? (error.problem.detail ?? error.problem.title) : "";
      if (error instanceof InvalidError && error.status === 422 && isProblem(error, "invalid-contract")) {
        return { result: "invalidContract", reason };
      }
      if (!(error instanceof ConflictError && isProblem(error, "contract-conflict"))) throw error;
      try {
        return { result: "conflict", existing: await type("GET", {}), reason };
      } catch (gone) {
        // The type that was in the way is removed: the same registration may pass now.
        if (gone instanceof NotFoundError && isProblem(gone, "no-such-type")) {
          throw new UnavailableError(gone.status, gone.problem);
        }
        throw gone;
      }
    }
  }

  async lease(
    owner: string,
    types: Record<string, string>,
    limit: number,
    signal?: AbortSignal,
    about?: WorkerAbout,
  ): Promise<LeaseResult> {
    return this.#post("/leases", requests.lease({ owner, types, limit, about }), answers.lease, signal);
  }

  async renew(actor: string, epoch: Int64, signal?: AbortSignal): Promise<RenewResult> {
    return this.#post("/leases/renew", requests.renew({ actor, epoch }), answers.renew, signal);
  }

  async release(actor: string, epoch: Int64, signal?: AbortSignal): Promise<void> {
    await this.#http.request("POST", "/leases/release", {
      body: requests.release({ actor, epoch }),
      expect: [204],
      signal,
    });
  }

  async complete(
    actor: string,
    epoch: Int64,
    messageId: string,
    report: TurnReport,
    signal?: AbortSignal,
  ): Promise<CompleteResult> {
    const body = requests.complete({ actor, epoch, messageId, report });
    return this.#post("/leases/complete", body, answers.complete, signal);
  }

  async #post<T>(path: string, body: unknown, as: (value: unknown) => T, signal?: AbortSignal): Promise<T> {
    return read(await this.#http.request("POST", path, { body, signal }), as);
  }
}

function isProblem(error: ApiError, slug: string): boolean {
  return error.problem.type === `urn:cicada:problem:${slug}`;
}

/** The body of an answer that is a success. One that does not decode is a `ResponseError`: what it says is unknown. */
function read<T>(answer: Answer, as: (value: unknown) => T): T {
  try {
    return as(parseExact(answer.text));
  } catch (cause) {
    throw new ResponseError(`The answer does not decode: ${(cause as Error).message}`, { cause });
  }
}
