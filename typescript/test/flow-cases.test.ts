// The rules of the flow engine as shared cases (ADR 0047, ADR 0108; `docs/flow-cases.md`): every case of
// `fixtures/flows.json` through the engine of this package. A case is one turn, played by a flow of `defineFlow` with
// the real steps. The Rust engine runs the same file in `crates/cicada-actors/tests/flow_cases.rs`.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test, type TestContext } from "node:test";
import { type Cleanup, defineFlow, type FlowType, type Request, type Step } from "../src/flow/index.ts";
import { nanoseconds } from "../src/duration.ts";
import type { Duration, RetryPolicy } from "../src/index.ts";
import { parseExact, writeJson } from "../src/json.ts";
import { answers } from "../src/worker/leases.ts";
import { PermanentFailure, t, type TurnLease, type TurnReport } from "../src/worker/index.ts";

type Json = null | boolean | number | string | Json[] | { [name: string]: Json };
type Fields = { [name: string]: Json };

/** The number of cases when the file was last changed: the Rust runner counts the same. */
const CASES = 387;
/** Cases that this engine cannot reach, by name with the reason. */
const UNREACHABLE: Record<string, string> = {};

// ---- the form of the file ----

const isFields = (value: Json | undefined): value is Fields =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The members of `value`, which has all of `needed` and nothing beyond those and `also`. */
function members(value: Json | undefined, what: string, needed: string[], also: string[] = []): Fields {
  if (!isFields(value)) throw new Error(`${what} is no object`);
  for (const name of Object.keys(value)) {
    if (!needed.includes(name) && !also.includes(name)) throw new Error(`${what}: unknown field \`${name}\``);
  }
  for (const name of needed) if (!Object.hasOwn(value, name)) throw new Error(`${what}: missing field \`${name}\``);
  return value;
}

/** The steps of a program: the member that names each, the others it needs, and those it may have. */
const OPS: Record<string, [needed: string[], also: string[]]> = {
  run: [[], ["retry", "as", "catch"]],
  all: [["count"], ["retry", "catch"]],
  sleep: [["for"], []],
  send: [["to", "message"], ["create"]],
  request: [["to", "message"], ["create", "onCancel", "as"]],
  requestFlow: [["key"], ["input", "child", "onCancel"]],
  wait: [["for"], ["mode", "timeout"]],
  signal: [[], ["timeout", "as"]],
  fail: [[], ["permanent", "cause"]],
  return: [[], []],
  mainResult: [[], ["as"]],
  mainReply: [[], []],
  cancelFlow: [["timeout"], []],
};

function checkProgram(ops: Json | undefined): void {
  for (const op of (ops ?? []) as Json[]) {
    const name = isFields(op) ? Object.keys(op).find(member => Object.hasOwn(OPS, member)) : undefined;
    if (!isFields(op) || name === undefined) throw new Error(`not a step: ${JSON.stringify(op)}`);
    const [needed, also] = OPS[name] ?? [[], []];
    members(op, `the step ${name}`, [name, ...needed], also);
    for (const message of [op.message, op.onCancel]) if (message) members(message, "a message", ["type"], ["payload"]);
    if (op.create) members(op.create, "a create", ["state"], ["child", "labels", "pinnedTo"]);
    if (op.as !== undefined && op.as !== "text") throw new Error(`no type ${JSON.stringify(op.as)}`);
    if (op.mode !== undefined && op.mode !== "all" && op.mode !== "first") throw new Error("no such mode");
    for (const asked of name === "wait" ? (op.for as Json[]) : []) {
      if (typeof asked !== "string") members(asked, "a request of a wait", ["main"]);
    }
    checkProgram(op.catch);
  }
}

/** Refuses a member that the runner does not know: it would run another case than the file says. */
function checkCase(given: Fields): void {
  const fields = members(given, "a case", ["name", "rule", "flow", "now", "state", "message", "expect"], ["calls"]);
  const flow = members(fields.flow, "a flow", [], ["run", "onCancel", "retry", "keep"]);
  checkProgram(flow.run);
  checkProgram(flow.onCancel);
  members(fields.message, "a message", ["id", "type"], ["payload", "from", "correlationId", "retry", "attempt", "failures"]);
  for (const call of (fields.calls ?? []) as Json[]) {
    const { fails, ...rest } = members(call, "a call", ["key"], ["returns", "fails", "takes"]);
    if (Object.hasOwn(rest, "returns") === (fails !== undefined)) throw new Error("a call either returns or fails");
    if (fails !== undefined) members(fails, "a failure", ["reason"], ["permanent"]);
  }
  const expect = members(fields.expect, "an expectation", [], ["state", "stop", "sends", "creates", "cancels", "fails"]);
  if (expect.fails !== undefined) members(expect.fails, "a failed turn", ["reason", "retryable"]);
}

/** Writes out the short forms of a case. */
function expand(value: Json, defaultRetry: Json): Json {
  const again = (item: Json) => expand(item, defaultRetry);
  if (Array.isArray(value)) {
    return value.flatMap(item => {
      const count = form(item, "$repeat", ["of"]);
      const { of } = Object(item) as Fields;
      if (count === undefined || of === undefined) return [again(item)];
      return Array.from({ length: count }, (_, n) => texts(again(of), text => text.replaceAll("{n}", String(n))));
    });
  }
  if (!isFields(value)) return value;
  const chars = form(value, "$chars", ["before", "then"]);
  if (chars !== undefined) return `${value.before ?? ""}${"x".repeat(chars)}${value.then ?? ""}`;
  const depth = form(value, "$deep", ["of"]);
  if (depth !== undefined) {
    let inner = value.of === undefined ? [] : [again(value.of)];
    for (let left = depth; left > 1; left--) inner = [inner];
    return inner;
  }
  return Object.fromEntries(
    Object.entries(value).map(([name, item]) => [name, name === "retry" && item === "default" ? defaultRetry : again(item)]),
  );
}

/** The number of the short form `name`, when `value` is one: it has no member but that one and `others`. */
function form(value: Json, name: string, others: string[]): number | undefined {
  if (!isFields(value) || !Object.keys(value).every(key => key === name || others.includes(key))) return undefined;
  const count = value[name];
  return typeof count === "number" ? count : undefined;
}

/** `value` with every text in it, the names of members aside, replaced. */
function texts(value: Json, of: (text: string) => string): Json {
  if (typeof value === "string") return of(value);
  if (Array.isArray(value)) return value.map(item => texts(item, of));
  if (!isFields(value)) return value;
  return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, texts(item, of)]));
}

/** The first member with a `$` in `value`, or in anything in it, that is not `allowed`. */
function dollar(value: Json | undefined, allowed?: string): string | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  if (!Array.isArray(value)) {
    const unknown = Object.keys(value).find(name => name.startsWith("$") && name !== allowed);
    if (unknown) return unknown;
  }
  for (const item of Object.values(value)) {
    const found = dollar(item, allowed);
    if (found) return found;
  }
  return undefined;
}

// ---- the flow that plays a program ----

/** The calls a case lists, and the keys of those that were made. */
interface World {
  script: Fields[];
  made: string[];
  /** The time that the calls take. */
  clock: { now: number };
}

const child = { type: "flows.child", input: t.json(), output: t.json() };

/** One run of a program: what its steps gave so far. */
class Player {
  readonly #world: World;
  readonly #input: Json;
  /** The main code has the steps, a cleanup these with a look into the main journal. */
  readonly #step: Cleanup;
  readonly #results = new Map<string, Json>();
  readonly #asked = new Map<string, Request<unknown>>();
  readonly #errors = new Map<string, unknown>();

  constructor(world: World, input: unknown, step: Step) {
    this.#world = world;
    this.#input = input as Json;
    this.#step = step as Cleanup;
  }

  /** Plays `ops` in order, to the first `return`: its value, in a list. */
  async play(ops: Json | undefined): Promise<[Json] | undefined> {
    for (const op of (ops ?? []) as Fields[]) {
      const output = await this.#op(op);
      if (output) return output;
    }
    return undefined;
  }

  async #op(op: Fields): Promise<[Json] | undefined> {
    const step = this.#step;
    const as = op.as === "text" ? t.string() : t.json();
    const retry = op.retry === undefined ? {} : { retry: op.retry as unknown as RetryPolicy };
    const timeout = op.timeout === undefined ? undefined : { timeout: op.timeout as Duration };
    const { type = "", payload = {} } = (op.message ? this.#message(op.message) : {}) as { type?: string; payload?: Json };
    const onCancel = op.onCancel === undefined ? {} : { onCancel: this.#message(op.onCancel) as never };
    const make = (op.create === undefined ? {} : this.#create(op.create as Fields)) as {};
    if (typeof op.run === "string") {
      const saved = step.run(op.run, key => this.#call(key), { ...retry, ...(op.as !== undefined && { as }) } as {});
      return this.#caught(op.run, saved, op.catch);
    }
    if (typeof op.all === "string") {
      const calls = Array.from({ length: op.count as number }, () => (key: string) => this.#call(key));
      return this.#caught(op.all, step.all(op.all, calls, retry), op.catch);
    }
    if (typeof op.sleep === "string") await step.sleep(op.sleep, op.for as Duration);
    else if (typeof op.send === "string") await step.send(op.send, op.to as string, type, payload, make);
    else if (typeof op.request === "string") {
      const body = (reply: unknown) => ({ ...(payload as Fields), reply });
      const options = { ...make, ...onCancel };
      this.#asked.set(op.request, await step.request(op.request, op.to as string, type, body, as, options));
    } else if (typeof op.requestFlow === "string") {
      const input = this.#value(op.input ?? null);
      const options = { ...(op.child !== undefined && { child: op.child as boolean }), ...onCancel };
      this.#asked.set(op.requestFlow, await step.requestFlow(op.requestFlow, child, op.key as string, input, options));
    } else if (typeof op.wait === "string") this.#results.set(op.wait, await this.#wait(op, timeout));
    else if (typeof op.signal === "string") {
      const value = await (timeout ? step.signal(op.signal, as, timeout) : step.signal(op.signal, as));
      this.#results.set(op.signal, waited(value, timeout));
    } else if (Object.hasOwn(op, "fail")) {
      const text = this.#value(op.fail ?? null);
      if (typeof text !== "string") throw new Error(`an error has a text, not ${JSON.stringify(text)}`);
      if (typeof op.cause === "string") throw new Error(text, { cause: this.#errors.get(op.cause) });
      throw op.permanent ? new PermanentFailure(text) : new Error(text);
    } else if (Object.hasOwn(op, "return")) return [this.#value(op.return ?? null)];
    else if (typeof op.mainResult === "string") {
      this.#results.set(op.mainResult, (step.mainResult(op.mainResult, as) ?? null) as Json);
    } else if (typeof op.mainReply === "string") {
      const request = step.mainRequest(op.mainReply, t.json());
      const reply = request && step.mainReply(request);
      const value = reply?.status === "replied" ? { replied: reply.value as Json } : (reply?.status ?? null);
      this.#results.set(op.mainReply, value);
    } else if (typeof op.cancelFlow === "string") {
      const end = await step.cancelFlow(op.cancelFlow, child, op.timeout as Duration);
      this.#results.set(op.cancelFlow, end === undefined || end === "timedOut" ? (end ?? null) : { received: end as Json });
    } else throw new Error(`no such step: ${JSON.stringify(op)}`);
    return undefined;
  }

  async #wait(op: Fields, timeout: { timeout: Duration } | undefined): Promise<Json> {
    const step = this.#step;
    const id = op.wait as string;
    const requests = (op.for as Json[]).map(asked => {
      const request = isFields(asked) ? step.mainRequest(asked.main as string, t.json()) : this.#asked.get(asked as string);
      return request ?? assert.fail(`no request ${JSON.stringify(asked)}`);
    });
    if (op.mode === "all") {
      if (!timeout) return (await step.waitAll(id, requests)) as Json;
      return (await step.waitAll(id, requests, timeout)).map(value => waited(value, timeout));
    }
    if (op.mode === "first") {
      const first = await (timeout ? step.waitFirst(id, requests, timeout) : step.waitFirst(id, requests));
      return waited(first, timeout);
    }
    const request = requests[0] ?? assert.fail("a wait without a mode has one request");
    return waited(await (timeout ? step.wait(id, request, timeout) : step.wait(id, request)), timeout);
  }

  /** The result of the step `id`, or, with a `catch`, what that does about its error. */
  async #caught(id: string, result: Promise<unknown>, ops: Json | undefined): Promise<[Json] | undefined> {
    try {
      this.#results.set(id, (await result) as Json);
      return undefined;
    } catch (error) {
      if (ops === undefined) throw error;
      this.#results.set(id, (error as Error).message);
      this.#errors.set(id, error);
    }
    return this.play(ops);
  }

  /** The call of a step with `key`: what the case says it gives, when it is the next call that the case lists. */
  #call(key: string): Json {
    const next = this.#world.script[this.#world.made.push(key) - 1];
    if (next?.key !== key) throw new PermanentFailure(`the case does not list the call ${key} here`);
    if (next.takes !== undefined) this.#world.clock.now += Number(nanoseconds(next.takes as string)) / 1e6;
    if (next.fails === undefined) return next.returns as Json;
    const { reason, permanent } = next.fails as Fields;
    throw permanent ? new PermanentFailure(reason as string) : new Error(reason as string);
  }

  /** `value` with its references written out. */
  #value(value: Json): Json {
    if (Array.isArray(value)) return value.map(item => this.#value(item));
    if (!isFields(value)) return value;
    const [[name = "", id = null] = [], ...more] = Object.entries(value);
    if (more.length > 0 || !name.startsWith("$")) {
      return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, this.#value(item)]));
    }
    switch (name) {
      case "$":
        return this.#results.get(id as string) ?? (this.#results.has(id as string) ? null : assert.fail(`no result of ${id}`));
      case "$input":
        return this.#input;
      case "$mayHaveRun":
        return this.#step.mayHaveRun;
      case "$failure":
        return this.#step.failure ?? null;
      case "$mainKey":
        return this.#step.mainKey(id as string);
      default:
        throw new Error(`no reference ${name}`);
    }
  }

  #message(message: Json): { type: string; payload: Json } {
    const { type, payload = {} } = message as { type: string; payload?: Json };
    return { type, payload: this.#value(payload) };
  }

  #create({ state = null, child, labels, pinnedTo }: Fields): object {
    return { [child ? "child" : "create"]: this.#value(state), ...(labels && { labels }), ...(pinnedTo && { pinnedTo }) };
  }
}

const waited = (value: unknown, timeout: unknown): Json => {
  if (!timeout) return value as Json;
  return value === undefined ? "timedOut" : { received: value as Json };
};

// ---- running the cases ----

type File = { format: Json; about: Json; run: string; defaultRetry: Json; rules: Fields[]; cases: Fields[] };

/** Runs every case of the file and gives how many there are, with all that is wrong. */
async function check(t: TestContext, given: Json): Promise<{ count: number; problems: string[] }> {
  const problems: string[] = [];
  let file: File;
  try {
    file = members(given, "the file", ["format", "about", "run", "defaultRetry", "rules", "cases"]) as File;
    for (const rule of file.rules) members(rule, "the file", ["id", "title"]);
  } catch (error) {
    return { count: 0, problems: [(error as Error).message] };
  }
  if (file.format !== 1 || !file.about) problems.push("the file has format 1 and says what it is about");
  const rules = new Set<Json>();
  for (const { id, title } of file.rules as { id: Json; title: Json }[]) {
    if (rules.has(id) || !title) problems.push(`the rule ${id} is listed once, with a title`);
    rules.add(id);
  }
  const names = new Set<Json>();
  const covered = new Set<Json>();
  const clock = { now: 0 };
  // Restored here: a test calls this more than once, and a method that a test mocks twice stays mocked after the test,
  // on Node as on Bun; Bun runs the next file in this process.
  const now = t.mock.method(performance, "now", () => clock.now);
  for (const one of file.cases) {
    const { name = "", rule = "" } = one;
    if (!name || names.has(name)) problems.push(`a case has a name of its own, not ${JSON.stringify(name)}`);
    names.add(name);
    if (!rules.has(rule)) problems.push(`${name}: there is no rule ${JSON.stringify(rule)}`);
    covered.add(rule);
    if (Object.hasOwn(UNREACHABLE, String(name))) continue;
    try {
      await run(file, one, clock);
    } catch (error) {
      problems.push(`${name}: ${(error as Error).message}`);
    }
  }
  for (const rule of rules) if (!covered.has(rule)) problems.push(`the rule ${rule} has no case`);
  for (const name of Object.keys(UNREACHABLE)) if (!names.has(name)) problems.push(`there is no case ${name}`);
  now.mock.restore();
  return { count: file.cases.length, problems };
}

/** Runs one case: throws what differs. */
async function run(file: File, given: Fields, clock: { now: number }): Promise<void> {
  const one = expand(given, file.defaultRetry) as Fields;
  // A program checks its references when it plays them.
  for (const [part, allowed] of [["state"], ["message"], ["calls"], ["expect", "$starts"]] as const) {
    const name = dollar(one[part], allowed);
    if (name) throw new Error(`not a case: ${part} has no form ${name}`);
  }
  checkCase(one);
  const { flow: program, now, state, message, calls = [], expect } = one as Record<string, Fields>;
  const world: World = { script: calls as unknown as Fields[], made: [], clock };
  const flow = defineFlow({
    ...{ type: "flows.case", input: t.json(), output: t.json() },
    ...(program?.retry && { retry: program.retry as unknown as RetryPolicy }),
    ...(program?.keep && { keep: program.keep as unknown as Duration }),
    run: async (step, input) => (await new Player(world, input, step).play(program?.run))?.[0] ?? null,
    async onCancel(cleanup, input) {
      await new Player(world, input, cleanup).play(program?.onCancel);
    },
  });
  known(flow, state as Fields, message as Fields);
  const lease = {
    ...{ actor: file.run, epoch: 1, version: 1, state, claimedAt: now, leaseUntil: now, ttl: "PT1H" },
    message: {
      ...{ payload: {}, from: null, deliverAt: now, correlationId: null, headers: {}, seq: 1, attempt: 1, failures: 0 },
      ...{ lostClaims: 0, lastError: null, retry: null, causedBy: null, retention: null, notification: false },
      ...message,
      to: file.run,
    },
  };
  // Read as the answer of a node.
  const answer = answers.lease(parseExact(writeJson({ result: "leased", leases: [lease] })));
  const [leased] = answer.result === "leased" ? answer.leases : [];
  const { report } = await flow.execute(leased as TurnLease, "w", new AbortController().signal);
  const listed = world.script.map(call => call.key);
  if (writeJson(world.made) !== writeJson(listed)) {
    throw new Error(`the turn made the calls ${writeJson(world.made)}, and the case lists ${writeJson(listed)}`);
  }
  const [gave, wanted] = [found(report, state as Json), expected(expect as Fields, state as Json)];
  if (!matches(gave, wanted)) {
    const text = (value: Json) => JSON.stringify(value, undefined, 2);
    throw new Error(`the turn gave\n${text(gave)}\nand the case expects\n${text(wanted)}`);
  }
}

/** Refuses a member of the state or the payload that the engine does not know: it would read it as absent. */
function known(flow: FlowType<unknown, unknown>, state: Fields, message: Fields): void {
  const read = JSON.parse(writeJson(flow.state.parse(structuredClone(state)))) as Json;
  if (!holds(read, state)) throw new Error(`the engine reads the state as ${JSON.stringify(read)}`);
  const codec = flow.messages[message.type as keyof typeof flow.messages];
  const payload = message.payload ?? {};
  const heard = JSON.parse(writeJson(codec.parse(structuredClone(payload)))) as Json;
  if (!holds(heard, payload)) throw new Error(`the engine reads the payload as ${JSON.stringify(heard)}`);
}

/** Whether `whole` has every member that `part` has, in every object in it. */
function holds(whole: Json | undefined, part: Json): boolean {
  if (Array.isArray(part)) {
    return Array.isArray(whole) && whole.length === part.length && part.every((item, n) => holds(whole[n], item));
  }
  if (!isFields(part)) return whole === part;
  return isFields(whole) && Object.entries(part).every(([name, item]) => Object.hasOwn(whole, name) && holds(whole[name], item));
}

/**
 * A report in the form of `expect`, with the ids of its sends as `new:1`, `new:2` and so on. A state that is the one
 * before is no new state.
 */
function found(report: TurnReport, before: Json): Json {
  if (report.kind === "failed") {
    const cause = report.retryable ? "handler" : "refused";
    if (report.cause !== cause) throw new Error(`a case knows no such failure: ${writeJson(report)}`);
    return { fails: { reason: report.reason, retryable: report.retryable } };
  }
  if (report.kind !== "returned") throw new Error(`a case knows no such end: ${report.kind}`);
  const { state, effects } = JSON.parse(writeJson(report)) as { state: Fields; effects: Record<string, Fields[]> };
  assert.deepEqual([effects.watches, effects.controls], [[], []], "a flow has no such effects");
  const { sends = [], creates = [], cancels = [] } = effects;
  const ids = sends.map(send => send.id);
  const out: Fields = {
    ...(state.kind === "set" && writeJson(sorted(state.value ?? null)) !== writeJson(sorted(before)) && { state: state.value }),
    ...(state.kind === "stop" && { stop: true }),
    ...{ sends, creates, cancels },
  };
  return texts(out, text => (ids.includes(text) ? `new:${ids.indexOf(text) + 1}` : text));
}

const sorted = (value: Json): Json => {
  if (Array.isArray(value)) return value.map(sorted);
  if (!isFields(value)) return value;
  return Object.fromEntries(Object.keys(value).sort().map(name => [name, sorted(value[name] ?? null)]));
};

/** An expectation in the form that {@link found} gives, with what is left out of its sends and its creates. */
function expected({ fails, state, stop, sends = [], creates = [], cancels = [] }: Fields, before: Json): Json {
  const effects = [sends, creates, cancels] as Json[][];
  if (fails !== undefined) {
    if (state !== undefined || stop || effects.some(list => list.length > 0)) {
      throw new Error("a turn that fails has no state and no effects");
    }
    return { fails };
  }
  if (state !== undefined && writeJson(sorted(state)) === writeJson(sorted(before))) {
    throw new Error("a state that does not change is left out");
  }
  return {
    ...(state !== undefined && { state }),
    ...(stop && { stop: true }),
    sends: (sends as Fields[]).map(send => ({ payload: {}, headers: {}, ...send })),
    creates: (creates as Fields[]).map(create => ({ child: false, ...create })),
    cancels,
  };
}

/** Whether `found` is `expected`, in which `{"$starts": "text"}` is any text that starts so. */
function matches(found: Json | undefined, expected: Json): boolean {
  if (typeof found === "string" && isFields(expected)) {
    const start = expected.$starts;
    return typeof start === "string" && Object.keys(expected).length === 1 && found.startsWith(start);
  }
  if (Array.isArray(expected)) {
    return Array.isArray(found) && found.length === expected.length && expected.every((item, n) => matches(found[n], item));
  }
  if (!isFields(expected)) return found === expected;
  const names = Object.keys(expected);
  return (
    isFields(found) &&
    Object.keys(found).length === names.length &&
    names.every(name => Object.hasOwn(found, name) && matches(found[name], expected[name] ?? null))
  );
}

const readFile = () =>
  JSON.parse(readFileSync(new URL("../../fixtures/flows.json", import.meta.url), "utf8")) as Fields & File;

test("every case of the flow engine passes", async t => {
  const { count, problems } = await check(t, readFile());
  assert.equal(problems.length, 0, `${problems.length} problems:\n${problems.join("\n")}`);
  assert.equal(count, CASES, "the number of cases that the Rust engine runs");
});

/** What the runner says about a file with the one case `replay-calls-only-the-new-step`, after `edit`. */
async function problemsOf(t: TestContext, edit: (file: File, one: Record<string, Fields>) => void): Promise<string> {
  const file = readFile();
  file.rules = file.rules.filter(rule => rule.id === "replay");
  file.cases = file.cases.filter(one => one.name === "replay-calls-only-the-new-step");
  assert.deepEqual([file.rules.length, file.cases.length], [1, 1]);
  edit(file, file.cases[0] as Record<string, Fields>);
  return (await check(t, file as unknown as Json)).problems.join("\n");
}

/** The value in `file` at a path such as `/cases/0/flow`. */
const at = (file: unknown, path: string): Fields =>
  path.split("/").slice(1).reduce((value, name) => (value as Fields)[name], file as Json | undefined) as Fields;

test("the runner refuses a member it does not know", async t => {
  assert.equal(await problemsOf(t, () => {}), "", "the case passes as it is");
  for (const [place, says] of [
    ["", "the file: unknown field `more`"],
    ["/rules/0", "the file: unknown field `more`"],
    ["/cases/0", "a case: unknown field `more`"],
    ["/cases/0/flow", "a flow: unknown field `more`"],
    ["/cases/0/flow/run/0", "the step run: unknown field `more`"],
    ["/cases/0/message", "a message: unknown field `more`"],
    ["/cases/0/calls/0", "a call: unknown field `more`"],
    ["/cases/0/expect", "an expectation: unknown field `more`"],
    ["/cases/0/expect/sends/0", "and the case expects"],
    ["/cases/0/expect/state", "and the case expects"],
    ["/cases/0/state", "the engine reads the state as"],
    ["/cases/0/state/journal/0", "the engine reads the state as"],
  ] as const) {
    const problems = await problemsOf(t, file => void (at(file, place).more = 1));
    assert.ok(problems.includes(says), `${place}: ${problems}`);
  }
  const payload = await problemsOf(t, (_, one) => void ((one.message as Fields).payload = { more: 1 }));
  assert.ok(payload.includes("the engine reads the payload as {}"), payload);
  const form = await problemsOf(t, file => void (at(file, "/cases/0/calls/0").returns = { $more: 1 }));
  assert.ok(form.includes("calls has no form $more"), form);
});

test("the runner refuses calls that are not those of the case", async t => {
  const mail = { key: "flows.case/r1/mail", returns: true };
  const more = { key: "flows.case/r1/more", returns: true };
  for (const calls of [[], [more], [mail, more], [more, mail], [mail, mail]]) {
    const problems = await problemsOf(t, file => void (at(file, "/cases/0").calls = calls));
    assert.ok(problems.includes('the turn made the calls ["flows.case/r1/mail"]'), `${writeJson(calls)}: ${problems}`);
  }
});

test("the runner refuses a rule without a case and a case without a rule", async t => {
  const rule = { id: "other", title: "Another rule" };
  assert.equal(await problemsOf(t, file => void file.rules.push(rule)), "the rule other has no case");
  const strange = await problemsOf(t, file => void (at(file, "/cases/0").rule = "other"));
  assert.ok(strange.includes('there is no rule "other"') && strange.includes("the rule replay has no case"), strange);
  const twice = await problemsOf(t, file => void file.cases.push(...file.cases));
  assert.ok(twice.includes("a case has a name of its own"), twice);
});

test("the runner refuses an expectation that the turn does not meet", async t => {
  const differs = "and the case expects";
  const no = { reason: "no", retryable: true };
  for (const [parent, name, value, says] of [
    ["/cases/0/expect/state", "armed", null, differs],
    ["/cases/0/expect/state/journal/1", "at", "2027-01-01T00:00:01Z", differs],
    ["/cases/0/expect", "sends", [], differs],
    ["/cases/0/expect/sends/0", "id", "new:2", differs],
    ["/cases/0", "expect", {}, differs],
    ["/cases/0", "expect", { fails: no }, differs],
    ["/cases/0", "expect", { stop: true, fails: no }, "no effects"],
  ] as const) {
    const problems = await problemsOf(t, file => void (at(file, parent)[name] = value as unknown as Json));
    assert.ok(problems.includes(says), `${parent}/${name} = ${writeJson(value)}: ${problems}`);
  }
  const same = await problemsOf(t, (_, one) => void ((one.expect as Fields).state = structuredClone(one.state as Fields)));
  assert.ok(same.includes("a state that does not change is left out"), same);
});
