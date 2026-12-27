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

/** The settings of an {@link HttpTurnSource}. */
export interface HttpTurnSourceOptions {
  /** Sent as `Authorization: Bearer <token>`: a token with the scope `worker`, or `operator`. */
  token?: string | undefined;
  /** The time one request may take, its answer included; 10 seconds by default. */
  timeoutMs?: number;
  /** Used in place of the global `fetch`. */
  fetch?: typeof fetch;
}

/** The turns of a node, over its HTTP API. Each call is one request, never repeated. */
export class HttpTurnSource implements TurnSource {
  readonly #http: Http;

  /** The turns of the node whose API is at `url`. */
  constructor(url: string, options: HttpTurnSourceOptions = {}) {
    this.#http = new Http(url, options.token, options.timeoutMs ?? 10_000, options.fetch ?? fetch);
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
