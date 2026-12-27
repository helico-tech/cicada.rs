import { parseJson } from "./json.ts";
import type { Problem } from "./wire.ts";

/** What every error of the client is. A wrong argument is a `TypeError` instead, before any request. */
export class CicadaError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = new.target.name;
  }
}

/**
 * The node answered with an error. Its subclasses name the common ones; this class itself is any other status, such as
 * a 500 or a redirect, which the client does not follow.
 */
export class ApiError extends CicadaError {
  /** The HTTP status of the answer. */
  readonly status: number;
  /** The node's problem document. One of type `about:blank` was made here, for an answer that had none. */
  readonly problem: Problem;

  constructor(status: number, problem: Problem) {
    super(`${status} ${problem.title}${problem.detail ? `: ${problem.detail}` : ""}`);
    this.status = status;
    this.problem = problem;
  }
}

/** 404: no such actor, type, projection or route; `problem.type` says which. */
export class NotFoundError extends ApiError {}
/** 409: the id, the contract, the cursor or the state of the message is in the way; `problem.type` says which. */
export class ConflictError extends ApiError {}
/** 400, 413 or 422: the node refused the request, for example a payload that does not fit its schema. */
export class InvalidError extends ApiError {}
/** 401 or 403: no token, an unknown one, or one without the scope of the route. */
export class UnauthorizedError extends ApiError {}
/** 408, 429, 502, 503 or 504: the node, or a proxy before it, cannot answer now. */
export class UnavailableError extends ApiError {}

/**
 * No whole answer came: the node cannot be reached, the connection broke or the time ran out; `cause` says which.
 * What the request asked for may have happened.
 */
export class ConnectionError extends CicadaError {}

/** The node answered with success, but not with what the API sends. */
export class ResponseError extends CicadaError {}

/** The time of a wait ran out. Nothing was changed by the wait. */
export class WaitTimeoutError extends CicadaError {
  /** What the last read gave: the message of `waitOutcome`, the state of `waitState`, the run of `result`; `undefined` when none did. */
  readonly last: unknown;

  /** `cause` is why the last read failed, when it did. */
  constructor(message: string, last: unknown, cause: unknown) {
    super(message, cause === undefined ? undefined : { cause });
    this.last = last;
  }
}

/** The error of an answer that is not a success. The class follows the HTTP status, as every problem type has one. */
export function apiError(status: number, statusText: string, text: string): ApiError {
  const problem = problemOf(text) ?? {
    type: "about:blank",
    title: statusText || "Unknown status",
    status,
    ...(text.trim() && { detail: text }),
  };
  return new (classOf(status))(status, problem);
}

/** True for a failure worth asking again: the node cannot be reached or cannot answer now. */
export function isUnavailable(error: unknown): boolean {
  return error instanceof ConnectionError || error instanceof UnavailableError;
}

/** True for an error of `kind` whose problem is the node's own `slug`, and not that of a proxy or a wrong URL. */
export function isProblem(error: unknown, kind: typeof NotFoundError | typeof ConflictError, slug: string): boolean {
  return error instanceof kind && error.problem.type === `urn:cicada:problem:${slug}`;
}

function problemOf(text: string): Problem | undefined {
  try {
    const value = parseJson(text) as Problem | null;
    return typeof value?.type === "string" && typeof value.title === "string" ? value : undefined;
  } catch {
    return undefined;
  }
}

function classOf(status: number): typeof ApiError {
  switch (status) {
    case 404:
      return NotFoundError;
    case 409:
      return ConflictError;
    case 400:
    case 413:
    case 422:
      return InvalidError;
    case 401:
    case 403:
      return UnauthorizedError;
    case 408:
    case 429:
    case 502:
    case 503:
    case 504:
      return UnavailableError;
    default:
      return ApiError;
  }
}
