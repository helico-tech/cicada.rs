/** The payloads of an actor's messages, by message name. */
export type Messages = Record<string, unknown>;

/** The key of {@link ActorRef}'s mark. It exists in the types only. */
declare const types: unique symbol;

/**
 * An actor: its type and its key. The key is the plain text, such as `jan@example.com`: the client encodes it. The key
 * of a singleton is `_`.
 *
 * `State` and `M` are the types of its state and its messages, for a reference that knows them. A plain
 * `{ type, key }` leaves them unknown.
 */
export interface ActorRef<State = unknown, M extends Messages = Messages> {
  readonly type: string;
  readonly key: string;
  /** Never there: it only carries the types. A method, so that a plain reference fits where a typed one is asked. */
  [types]?(state: State, messages: M): void;
}

/** The values of the signals that a flow takes, by name. */
export type Signals = Record<string, unknown>;

/** The key of {@link FlowRef}'s mark. It exists in the types only. */
declare const flowTypes: unique symbol;

/**
 * A flow: its type name, with the types of its input, its output and its signals for a reference that knows them. A
 * flow of {@link defineFlow} is one, and so is the reference that `cicada-ts gen` writes for the flow of a contract; a
 * plain `{ type }` leaves the types unknown.
 */
export interface FlowRef<Input = unknown, Output = unknown, S extends Signals = Signals> {
  readonly type: string;
  /** Never there: it only carries the types. A method, so that a plain reference fits where a typed one is asked. */
  [flowTypes]?(input: Input, output: Output, signals: S): void;
}

/** The canonical address `type/key` of `actor`, which is also its path below `/actors/`. */
export function addressOf(actor: ActorRef | string): string {
  // Untyped code may give undefined, or null: those are refused below, and named.
  if (typeof actor === "object" && actor !== null) return canonical(actor.type, actor.key);
  const [, type = "", key = ""] = /^([^/]*)\/([^/]*)$/.exec(actor) ?? [];
  if (!/^(?:[A-Za-z0-9._~:-]|%[0-9A-Fa-f]{2})+$/.test(key)) {
    throw new TypeError(`An actor is { type, key }, or its address type/key with the key encoded: '${actor}'`);
  }
  let name: string;
  try {
    name = decodeURIComponent(key);
  } catch {
    throw new TypeError(`The key of '${actor}' is not encoded UTF-8`);
  }
  return canonical(type, name);
}

/** The text of what is watched: an actor's address, the start of type names, or `*`. */
export function watchTarget(target: ActorRef | string): string {
  return typeof target === "string" && !target.includes("/") ? target : addressOf(target);
}

function canonical(type: string, key: string): string {
  return `${typeName(type)}/${segment(key, `key of a ${type}`)}`;
}

/** `name`, which must be the name of an actor type. */
export function typeName(name: unknown): string {
  if (typeof name !== "string" || !/^[a-z][a-z0-9._-]{0,99}$/.test(name)) {
    throw new TypeError(`A type name is [a-z][a-z0-9._-]*, at most 100 characters: '${name}'`);
  }
  return name;
}

/** `text` as one segment of a path, encoded as the node writes keys: all but `A-Z a-z 0-9 . _ ~ - :`. */
export function segment(text: string, what: string): string {
  // URL parsing would remove `.` and `..`, also encoded, and so address something else.
  if (typeof text !== "string" || text === "" || text === "." || text === ".." || !text.isWellFormed()) {
    throw new TypeError(`The ${what} must be text, not empty and not '.' or '..': '${text}'`);
  }
  return encodeURIComponent(text)
    .replace(/[!'()*]/g, c => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
    .replaceAll("%3A", ":");
}
