import { writeJson } from "./json.ts";
import {
  after,
  docComment,
  fieldName,
  indent,
  isObject,
  type Refs,
  rootText,
  type Schema,
  sorted,
  typeText,
} from "./schema.ts";

/** The contract of an actor type: the JSON Schemas of its state and of its messages. */
export interface Contract {
  readonly type: string;
  readonly state: Schema;
  readonly messages: { readonly [name: string]: Schema };
}

/** The start of the file; `FlowRef` is imported only where a flow needs it. */
const header = (flows: boolean) => `/* eslint-disable */
// Written by \`cicada-ts gen\` from the contracts of actor types. Do not edit it: run the command again.
import type { ActorRef${flows ? ", FlowRef" : ""} } from "@helico-tech/cicada";
`;

/** What a function with a namespace cannot be called, of the names a type name can give. */
const RESERVED = new Set(
  (
    "arguments await break case catch class const continue debugger default delete do else enum eval export " +
    "extends false finally for function if implements import in infer instanceof interface keyof let new null " +
    "package private protected public readonly return static super switch this throw true try typeof undefined " +
    "unique var void while with yield"
  ).split(" "),
);
/** What a type cannot be called. */
const RESERVED_TYPES = new Set([
  ...RESERVED,
  ..."any as bigint boolean intrinsic never number object string symbol unknown".split(" "),
]);

/** Reads `value` as a contract, or throws and says what is wrong with it. */
export function contractOf(value: unknown): Contract {
  if (!isObject(value)) throw new Error("not a contract: not an object");
  const { type, state, messages } = value;
  if (typeof type !== "string" || !/^[a-z][a-z0-9._-]*$/.test(type)) throw new Error("not a contract: no type name");
  if (!isSchema(state)) throw new Error(`not a contract: no schema of the state of ${type}`);
  if (!isObject(messages) || !Object.values(messages).every(isSchema)) {
    throw new Error(`not a contract: no schemas of the messages of ${type}`);
  }
  return { type, state, messages: messages as Contract["messages"] };
}

/** The TypeScript file with the types of `contracts`. Its text depends on nothing else, not even on their order. */
export function generate(contracts: readonly Contract[]): string {
  const taken = new Set<string>();
  const byType = [...contracts].sort((a, b) => (a.type < b.type ? -1 : 1));
  for (const [i, { type }] of byType.entries()) {
    if (type === byType[i - 1]?.type) throw new Error(`two contracts of the type ${type}`);
  }
  const texts = byType.map(contract => {
    const name = free(functionName(contract.type), taken);
    return actor(contract, name, isFlow(contract) ? free(`${name}Flow`, taken) : undefined);
  });
  return [header(byType.some(isFlow)), ...texts].join("\n");
}

/**
 * Whether the contract is a flow's: the message `Continue`, and the state has an `input` and a `journal`. A node tells
 * the same (`GET /flows/...` is a `404` for a type that is not).
 */
function isFlow({ state, messages }: Contract): boolean {
  const properties = isObject(state) ? state.properties : undefined;
  return "Continue" in messages && isObject(properties) && "input" in properties && "journal" in properties;
}

/** The schema of the field `name` of the state, or `true` (anything) where it has none. */
function field(state: Schema, name: string): Schema {
  const properties = isObject(state) && isObject(state.properties) ? state.properties : {};
  const schema = properties[name];
  return typeof schema === "boolean" || isObject(schema) ? schema : true;
}

/**
 * The function that makes a reference, and a namespace of its name with the types. For a flow also the constant `flow`,
 * which `Cicada.flow` takes, with the types of its input and output.
 */
function actor(contract: Contract, name: string, flow?: string): string {
  const { defs, state, messages } = named(contract);
  const types = [
    `${docComment(describe(contract.state))}export type State =`,
    `/** The payload of each message. */\nexport type Messages =`,
    ...defs.map(def => `${docComment(describe(def.schema))}export type ${def.name} =`),
  ];
  const fields = messages.map(([message, schema, refs]) => {
    const head = `${docComment(describe(schema))}${fieldName(message)}:`;
    return `${after(head, rootText(schema, refs))};`;
  });
  const texts = [
    rootText(contract.state, state),
    fields.length === 0 ? "{}" : `{${indent(`\n${fields.join("\n")}`)}\n}`,
    ...defs.map(def => typeText(def.schema, def.refs)),
  ];
  const body = types.map((head, i) => `${after(head, texts[i] ?? "")};`).join("\n\n");
  const reference = `/** The actor of the type \`${contract.type}\` with this key. */
export function ${name}(key: string): ActorRef<${name}.State, ${name}.Messages> {
  return { type: ${JSON.stringify(contract.type)}, key };
}
`;
  const only = (suffix: string, schema: Schema) => `export type ${suffix} = ${typeText(schema, state)};`;
  const aliases = flow === undefined ? [] : [only("Input", field(contract.state, "input")), only("Output", field(contract.state, "output"))];
  const namespace = `export namespace ${name} {${indent(`\n${[body, ...aliases].join("\n\n")}`)}
}
`;
  if (flow === undefined) return `${reference}\n${namespace}`;
  return `${reference}
${namespace}
/** The flow of the type \`${contract.type}\`: \`cicada.flow(${flow}, key)\` starts and awaits a run of it. */
export const ${flow}: FlowRef<${name}.Input, ${name}.Output> = { type: ${JSON.stringify(contract.type)} };
`;
}

interface Definition {
  readonly name: string;
  readonly schema: Schema;
  readonly refs: Refs;
}

/**
 * Names the `$defs` of a contract. Each schema has its own, and most are in several of them: one that is the same
 * everywhere gets one type, and another one of the same name gets a number.
 */
function named({ state, messages }: Contract) {
  const defs = new Map<string, Definition>();
  const contents = new Map<string, string>();
  // `Input` and `Output` are the names that a flow's namespace has besides these.
  const taken = new Set(["State", "Messages", "Input", "Output"]);

  const refsOf = (root: Schema, self: string): Refs => {
    const own = definitions(root);
    const names = new Map<string, string>();
    const refs: Refs = ref => (ref === "#" ? self : names.get(target(ref) ?? ""));
    for (const [def, schema] of sorted(own)) {
      const base = typeName(def);
      const content = writeJson([base, schema, reachable(schema, own, root)]);
      let name = contents.get(content);
      if (name === undefined) {
        name = free(base, taken);
        contents.set(content, name);
        defs.set(name, { name, schema, refs });
      }
      names.set(def, name);
    }
    return refs;
  };

  const stateRefs = refsOf(state, "State");
  const messageRefs = sorted(messages).map(
    ([name, schema]) => [name, schema, refsOf(schema, `Messages[${JSON.stringify(name)}]`)] as const,
  );
  return { defs: sorted(Object.fromEntries(defs)).map(([, def]) => def), state: stateRefs, messages: messageRefs };
}

/** What the references in `schema` lead to, so that two definitions with equal text but other targets differ. */
function reachable(schema: Schema, own: Record<string, Schema>, root: Schema): unknown[] {
  const found = new Map<string, unknown>();
  const visit = (value: unknown): void => {
    if (Array.isArray(value)) value.forEach(visit);
    if (!isObject(value)) return;
    if (typeof value.$ref === "string" && !found.has(value.$ref)) {
      const name = target(value.$ref);
      const next = value.$ref === "#" ? root : name !== undefined && Object.hasOwn(own, name) ? own[name] : undefined;
      found.set(value.$ref, next ?? null);
      visit(next);
    }
    Object.values(value).forEach(visit);
  };
  visit(schema);
  return sorted(Object.fromEntries(found));
}

function definitions(schema: Schema): Record<string, Schema> {
  const defs = isObject(schema) ? schema.$defs : undefined;
  return isObject(defs) ? (defs as Record<string, Schema>) : {};
}

/** The name in `#/$defs/<name>`, or undefined for another reference. */
function target(ref: string): string | undefined {
  const [, name] = /^#\/\$defs\/([^/]+)$/.exec(ref) ?? [];
  if (name === undefined) return undefined;
  try {
    return decodeURIComponent(name).replaceAll("~1", "/").replaceAll("~0", "~");
  } catch {
    return undefined;
  }
}

/** `base`, or `base` with the first number from 2 that is free; takes it. */
function free(base: string, taken: Set<string>): string {
  let name = base;
  for (let i = 2; taken.has(name); i++) name = `${base}${i}`;
  taken.add(name);
  return name;
}

/** `cicada.rate-limiter` as `cicadaRateLimiter`. */
function functionName(type: string): string {
  const name = type.replace(/[._-]+(.?)/g, (_, next: string) => next.toUpperCase());
  return RESERVED.has(name) ? `${name}_` : name;
}

function typeName(def: string): string {
  const name = def.replace(/[^\w$]+/g, "_").replace(/^(?=\d|$)/, "_");
  return RESERVED_TYPES.has(name) ? `${name}_` : name;
}

function describe(schema: Schema): unknown {
  return isObject(schema) ? schema.description : undefined;
}

function isSchema(value: unknown): value is Schema {
  return typeof value === "boolean" || isObject(value);
}
