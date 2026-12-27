// The files of ../fixtures, which every implementation reads (ADR 0047): each case is a test.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { nanoseconds } from "../src/duration.ts";
import {
  ApiError,
  apiError,
  ConflictError,
  ConnectionError,
  InvalidError,
  NotFoundError,
  ResponseError,
  UnavailableError,
} from "../src/errors.ts";
import { parseExact, parseJson, writeJson } from "../src/json.ts";
import { canonicalContract, canonicalJson } from "../src/worker/canonical.ts";
import { childKey, contractHash, HttpTurnSource, type TurnReport, type WorkerAbout } from "../src/worker/index.ts";
import { answers, requests } from "../src/worker/leases.ts";
import { fake } from "./fake.ts";

function fixture(name: string) {
  const file = JSON.parse(readFileSync(new URL(`../../fixtures/${name}.json`, import.meta.url), "utf8"));
  assert.equal(file.format, 1);
  return file;
}
type Case = Record<string, string>;
type Table = Record<string, { method: string; path: string; status: number }>;

describe("canonical.json", () => {
  const { valid, invalid, childKeys } = fixture("canonical");
  for (const { name, input = "", canonical, hash } of valid as Case[]) {
    it(`valid: ${name}`, () => {
      assert.equal(canonicalJson(input), canonical);
      assert.equal(`sha256:${createHash("sha256").update(canonicalJson(input)).digest("hex")}`, hash);
    });
  }
  for (const { name, input = "" } of invalid as Case[]) {
    it(`invalid: ${name}`, () => assert.throws(() => canonicalJson(input), SyntaxError));
  }
  for (const { name, address = "", child = "", key } of childKeys as Case[]) {
    it(`child key: ${name}`, async () => assert.equal(await childKey(address, child), key));
  }
});

describe("contracts.json", () => {
  for (const { name, input = "", canonical, hash } of fixture("contracts").cases as Case[]) {
    it(`${name}`, async () => {
      assert.equal(canonicalContract(input), canonical);
      assert.equal(await contractHash(input), hash);
    });
  }
});

const leases = fixture("leases");
type Operation = keyof typeof requests;
interface LeaseCase {
  name: string;
  operation: Operation;
  direction: "request" | "response";
  status: number;
  body: string;
  input: string;
  expected: string;
}
const bodies = new Map((leases.valid as LeaseCase[]).map(each => [each.name, each.body]));

/** A source whose node gives `replies` in turn, and the requests it got. */
function node(...replies: { status: number; body: string | null }[]) {
  const seen: { method: string; path: string; body: string | undefined }[] = [];
  const source = new HttpTurnSource("http://node:8080/api/", {
    token: "worker",
    fetch: async (url, init = {}) => {
      assert.equal(init.redirect, "manual");
      assert.equal(new Headers(init.headers).get("authorization"), "Bearer worker");
      const path = String(url).replace("http://node:8080/api", "");
      seen.push({ method: init.method ?? "", path, body: (init.body as string | null) ?? undefined });
      const reply = replies.shift();
      assert.ok(reply, "one request more than the case has");
      return new Response(reply.body, { status: reply.status });
    },
  });
  return { source, seen };
}

/** Sends the body of a request through the method of its operation. */
function call(source: HttpTurnSource, operation: string, body: unknown = undefined): Promise<unknown> {
  const { owner, types, limit, about, actor, epoch, messageId, report } = (body ?? {
    ...{ owner: "w", types: { counter: "h" }, limit: 1 },
    ...{ actor: "counter/a", epoch: 1, messageId: "m", report: { kind: "cancelled" } },
  }) as { owner: string; types: Record<string, string>; limit: number; about?: WorkerAbout; actor: string; epoch: bigint; messageId: string; report: TurnReport };
  switch (operation) {
    case "lease":
      return source.lease(owner, types, limit, undefined, about);
    case "renew":
      return source.renew(actor, epoch);
    case "release":
      return source.release(actor, epoch);
    case "complete":
      return source.complete(actor, epoch, messageId, report);
    case "register":
      return source.register("counter", { state: { type: "object" }, messages: { Add: true } });
    case "list-types":
      return source.types();
    default:
      throw new Error(`no operation ${operation}`);
  }
}

/** The body as the reader of its operation takes it. */
function decode({ operation, direction }: LeaseCase, text: string): unknown {
  const read = direction === "request" ? requests[operation] : answers[operation as keyof typeof answers];
  return read(parseExact(text));
}

/** Durations and instants by what they mean, as the fixtures spell them in more than one way. */
function meaning(value: unknown): unknown {
  if (typeof value === "string" && /^P(T|\d+D)/.test(value)) return nanoseconds(value);
  if (typeof value === "string" && /^2026-/.test(value)) return value.replace(/0+Z$/, "Z");
  if (Array.isArray(value)) return value.map(meaning);
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, meaning(item)]));
}

describe("leases.json", () => {
  const table = fixture("status").success as Record<Operation, Table[string]>;
  for (const each of leases.valid as LeaseCase[]) {
    const { name, operation, direction, body, status } = each;
    it(`valid: ${name}`, async () => {
      if (direction === "request") {
        const answer = (leases.valid as LeaseCase[]).find(a => a.operation === operation && a.direction === "response");
        const { source, seen } = node({ status: table[operation].status, body: answer?.body ?? null });
        await call(source, operation, parseJson(body));
        assert.deepEqual([seen.length, seen[0]?.path], [1, table[operation].path]);
        assert.deepEqual(parseJson(seen[0]?.body ?? ""), parseJson(body));
      } else {
        assert.equal(status, table[operation].status);
        const result = await call(node({ status, body }).source, operation);
        if (body === null) assert.equal(result, undefined);
        else assert.deepEqual(parseJson(writeJson(result)), parseJson(body));
      }
    });
  }
  for (const each of leases.accepted as LeaseCase[]) {
    it(`accepted: ${each.name}`, () => {
      const expected = decode(each, bodies.get(each.expected) ?? "");
      assert.deepEqual(meaning(decode(each, each.input)), meaning(expected));
    });
  }
  for (const each of leases.invalid as LeaseCase[]) {
    it(`invalid: ${each.name}`, async () => {
      assert.throws(() => decode(each, each.input), TypeError);
      if (each.direction === "request") return;
      const { source } = node({ status: 200, body: each.input });
      await assert.rejects(call(source, each.operation), ResponseError);
    });
  }
});

/** The three kinds of the fixture, by the classes of this package. The worker asks again for one of them alone. */
function kindOf(error: unknown): string {
  if (error instanceof UnavailableError || error instanceof ConnectionError) return "unavailable";
  return error instanceof InvalidError || error instanceof TypeError ? "invalid" : "fatal";
}
const problem = (type: string, status: number): string => JSON.stringify({ type, title: "T", status, detail: "why" });
const typeView = JSON.stringify({ name: "counter", hash: "sha256:a", state: true, messages: {}, version: 1, baseVersion: 0 });

describe("status.json", () => {
  const status = fixture("status");
  const kindIn = (table: typeof status.unexpected, code: number): string =>
    table.invalid.includes(code) ? "invalid" : table.unavailable.includes(code) ? "unavailable" : table.default;

  it("unexpected: the class of every status from 100 to 599, whatever the body claims", () => {
    for (let code = 100; code < 600; code++) {
      for (const body of [problem("about:blank", kindIn(status.unexpected, code) === "fatal" ? 503 : 500), "no JSON", ""]) {
        assert.equal(kindOf(apiError(code, "", body)), kindIn(status.unexpected, code), `${code}`);
      }
    }
  });
  for (const [operation, { method, path, status: success }] of Object.entries(status.success as Table)) {
    it(`success: ${operation} at ${success} alone, by one request`, async () => {
      const good: Record<string, string | null> = {
        register: typeView,
        "list-types": `{"items":[${typeView}]}`,
        lease: '{"result":"leased","leases":[]}',
        renew: '{"result":"leaseLost"}',
        release: null,
        complete: '{"result":"leaseLost"}',
      };
      const { source, seen } = node({ status: success, body: good[operation] ?? null });
      await call(source, operation);
      assert.deepEqual([seen.length, seen[0]?.method, seen[0]?.path], [1, method, path.replace("{name}", "counter")]);
      for (const code of [200, 201, 202, 204, 302, 307, 400, 401, 403, 404, 409, 413, 422, 429, 500, 503].filter(c => c !== success)) {
        const other = node({ status: code, body: code === 204 ? null : problem("about:blank", 503) });
        await assert.rejects(call(other.source, operation), error => {
          assert.equal(kindOf(error), kindIn(status.unexpected, code), `${code}`);
          return true;
        });
        assert.equal(other.seen.length, 1);
      }
    });
    if (success === 200) {
      it(`malformedSuccess: ${operation}`, async () => {
        for (const body of ["", "no JSON", "[]", "{}", '{"result":"done"}']) {
          const error = await call(node({ status: 200, body }).source, operation).catch(e => e);
          assert.ok(error instanceof ResponseError);
          assert.equal(kindOf(error), status.malformedSuccess);
        }
      });
    }
  }
  for (const { name, status: code, problemType, followUp, result } of status.registration) {
    it(`registration: ${name}`, async () => {
      const second = followUp && { status: followUp.status, body: problem(followUp.problemType, 500) };
      if (followUp?.status === 200) second.body = typeView;
      const { source, seen } = node({ status: code, body: problem(problemType, 500) }, ...(second ? [second] : []));
      const answer = await source.register("counter", { state: true, messages: {} }).catch(kindOf);
      assert.equal(typeof answer === "string" ? answer : answer.result, result);
      assert.deepEqual(
        seen.slice(1).map(({ method, path }) => [method, path]),
        followUp ? [[followUp.method, "/types/counter"]] : [],
      );
    });
  }

  const { actorApi } = status;
  const actor = { type: "counter", key: "a" };
  const starts = {
    createActor: { path: "/actors/counter/a", good: '{"address":"counter/a","created":true}' },
    readState: { path: "/actors/counter/a", good: '{"address":"counter/a","state":{"total":1}}' },
    sendMessage: { path: "/actors/counter/a/messages", good: '{"id":"m","deliverAt":null}' },
    setWatch: { path: "/watches", good: '{"target":"billing","watcher":"counter/a"}' },
  };
  it("actorApi: every call of the fixture is checked", () => {
    assert.deepEqual(Object.keys(actorApi.success).sort(), Object.keys(starts).sort());
  });
  for (const [operation, { path, good }] of Object.entries(starts)) {
    const start = (status: number, body: string) => {
      const { cicada, seen } = fake(new Response(status === 304 ? null : body, { status }), { sendAttempts: 1 });
      if (operation === "createActor") return { seen, done: cicada.create(actor, {}) };
      if (operation === "readState") return { seen, done: cicada.state(actor) };
      if (operation === "sendMessage") return { seen, done: cicada.send(actor, "Add", {}) };
      return { seen, done: cicada.watch(actor, "billing") };
    };
    it(`actorApi: ${operation}`, async () => {
      const { method, statuses } = actorApi.success[operation];
      for (const [index, code] of statuses.entries()) {
        const { seen, done } = start(code, good);
        const answer = await done;
        assert.deepEqual([seen.length, seen[0]?.method, seen[0]?.path], [1, method, path]);
        // The first status says that it is new.
        if (typeof answer === "boolean") assert.equal(answer, index === 0);
        if (operation === "readState") assert.deepEqual(answer, { total: 1 });
      }
      const malformed = await start(statuses[0], "no JSON").done.catch(kindOf);
      assert.equal(malformed, actorApi.malformedSuccess);
      for (let code = 300; code < 600; code++) {
        const error = await start(code, problem("about:blank", 503)).done.catch(e => e);
        assert.ok(error instanceof ApiError);
        const kind = error instanceof ConflictError ? "invalid" : kindOf(error);
        assert.equal(kind, kindIn(actorApi.unexpected, code), `${code}`);
      }
      for (const [type, meant] of Object.entries(actorApi.notFound)) {
        const error = await start(404, problem(type, 404)).done.catch(e => e);
        if (operation === "readState" && meant === "noSuchInstance") {
          assert.equal(error, null, "an actor that does not exist has no state");
          continue;
        }
        assert.ok(error instanceof NotFoundError);
        const slug = error.problem.type;
        const names: Record<string, string> = {
          "urn:cicada:problem:no-such-type": "noSuchType",
          "urn:cicada:problem:no-such-instance": "noSuchInstance",
        };
        assert.equal(names[slug] ?? "fatal", meant);
      }
    });
  }
});

describe("worker.json", () => {
  const { rules, app } = fixture("worker");
  it("the contract of the conformance app has its hash", async () => {
    assert.equal(await contractHash(app.contract), app.hash);
    const { type, state, messages } = JSON.parse(app.contract);
    assert.equal(await contractHash(writeJson({ type, state, messages })), app.hash, "as the app registers it");
    assert.deepEqual(Object.keys(messages).sort(), Object.keys(app.messages).sort());
  });
  it("has the rules that the referee runs conformance/main.ts by (scripts/ci/typescript.sh)", () => {
    assert.deepEqual(rules.map((rule: { id: string }) => rule.id), Array.from({ length: 12 }, (_, i) => `W${i + 1}`));
  });
});
