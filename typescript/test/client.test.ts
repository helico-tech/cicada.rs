import assert from "node:assert/strict";
import { test } from "node:test";
import { inspect } from "node:util";
import {
  ApiError,
  Cicada,
  CicadaError,
  ConflictError,
  ConnectionError,
  InvalidError,
  NotFoundError,
  ResponseError,
  UnauthorizedError,
  UnavailableError,
  WaitTimeoutError,
} from "../src/index.ts";
import { blockProgram, empty, fake, hang, json, problem, refused, type Reply, type Seen, settle } from "./fake.ts";

const counter = { type: "counter", key: "a" };
const envelope = { id: "m1", to: "counter/a", type: "Add", payload: {}, deliverAt: "t", headers: {}, seq: 1, attempt: 1 };
const status = (status: string, more: object = {}) => json({ id: "m1", status, message: envelope, ...more });
const view = { address: "counter/a", type: "counter", state: { total: 5 }, version: 1, createdAt: "t" };
const node = { id: "n1", hosted: ["counter"], startedAt: "t", lastSeen: "t", status: "alive", runningTurns: 1 };
const worker = { id: "w1", hosted: ["counter"], firstSeen: "t", lastSeen: "t", status: "alive", runningTurns: 0 };
const serving = { id: "n1", operations: ["getServingNode"], caller: { auth: "tokens", scopes: ["read"], name: "shop" } };
const turn = { actor: "counter/a", messageId: "m1", node: "n1", leaseUntil: "t", cancelRequested: false };
const projection = { name: "code-findings", version: 2, servedVersion: 2, filters: [], sources: [], state: "ready", behind: 0, failing: null };
const counts = { actors: 2, paused: 1, running: 1, pending: 3, due: 2, oldestDue: "t", failed: 1, openFailed: 0 };
const undeclared = { name: "old", versions: [{ version: 1, complete: true, createdAt: "t" }] };
const listed = { run: "flows.a/k", type: "flows.a", key: "k", status: "failed", failure: "why", waiting: null, startedAt: "t", endedAt: "t", retries: 0, labels: {}, parent: null };
const read = async <T>(items: AsyncIterable<T>): Promise<T[]> => Array.fromAsync(items);

/** Every call: what it sends, and what it makes of the answer. */
const calls: {
  name: string;
  call: (cicada: Cicada) => Promise<unknown>;
  request: string;
  body?: unknown;
  reply: Response;
  gives: unknown;
}[] = [
  {
    name: "create",
    call: c => c.create(counter, { total: 0 }, { labels: { repo: "mono" }, pinnedTo: "host-a" }),
    request: "PUT /actors/counter/a",
    body: { state: { total: 0 }, labels: { repo: "mono" }, pinnedTo: "host-a" },
    reply: json({ address: "counter/a", created: true }, 201),
    gives: { address: "counter/a", created: true },
  },
  {
    name: "create of an actor that exists",
    call: c => c.create(counter, { total: 0 }),
    request: "PUT /actors/counter/a",
    body: { state: { total: 0 } },
    reply: json({ address: "counter/a", created: false }),
    gives: { address: "counter/a", created: false },
  },
  { name: "get", call: c => c.get(counter), request: "GET /actors/counter/a", reply: json(view), gives: view },
  { name: "state", call: c => c.state(counter), request: "GET /actors/counter/a", reply: json(view), gives: { total: 5 } },
  { name: "delete", call: c => c.delete(counter), request: "DELETE /actors/counter/a", reply: empty(), gives: true },
  { name: "pause", call: c => c.pause(counter), request: "POST /actors/counter/a/mailbox/pause", reply: empty(), gives: true },
  { name: "resume", call: c => c.resume(counter), request: "POST /actors/counter/a/mailbox/resume", reply: empty(), gives: true },
  {
    name: "list",
    call: c => c.list({ prefix: "counter/", labels: { repo: "mono", expr: "a=b" }, limit: 5 }).page("c1"),
    request: "GET /actors?prefix=counter%2F&label=repo%3Dmono&label=expr%3Da%3Db&limit=5&cursor=c1",
    reply: json({ items: ["counter/a"], next: "c2" }, 200, { "cicada-label-filter": "applied" }),
    gives: { items: ["counter/a"], next: "c2" },
  },
  {
    name: "list of the paused actors",
    call: c => c.list({ paused: true }).page(),
    request: "GET /actors?paused=true",
    reply: json({ items: ["counter/a"] }, 200, { "cicada-paused-filter": "applied" }),
    gives: { items: ["counter/a"], next: null },
  },
  {
    name: "listWithState",
    call: c => read(c.listWithState()),
    request: "GET /actors/states",
    reply: json({ items: [view] }),
    gives: [view],
  },
  {
    name: "children",
    call: c => read(c.children(counter, { limit: 2 })),
    request: "GET /actors/counter/a/children?limit=2",
    reply: json({ items: ["counter/b"], next: null }),
    gives: ["counter/b"],
  },
  {
    name: "mailbox",
    call: c => read(c.mailbox(counter)),
    request: "GET /actors/counter/a/mailbox",
    reply: json({ items: [{ ...envelope, state: "pending" }] }),
    gives: [{ ...envelope, state: "pending" }],
  },
  {
    name: "send with every option",
    call: c =>
      c.send(counter, "Add", { amount: 5 }, {
        id: "m1",
        delay: "1.5h",
        correlationId: "c",
        headers: { h: "1" },
        retry: { maxAttempts: 4, backoff: { kind: "exponential", initial: "500ms", max: "1m" } },
        retention: { done: { kind: "remove" }, failed: { kind: "for", age: "7d" } },
      }),
    request: "POST /actors/counter/a/messages",
    body: {
      id: "m1",
      type: "Add",
      payload: { amount: 5 },
      delay: "PT5400S",
      correlationId: "c",
      headers: { h: "1" },
      retry: { maxAttempts: 4, backoff: { kind: "exponential", initial: "PT0.5S", max: "PT60S" } },
      retention: { done: { kind: "remove" }, failed: { kind: "for", age: "PT604800S" } },
    },
    reply: json({ id: "m1", deliverAt: "t" }, 202),
    gives: { id: "m1", deliverAt: "t", duplicate: false },
  },
  {
    name: "send at a time, of an id the node has",
    call: c =>
      c.send(counter, "Reset", undefined, {
        id: "m1",
        deliverAt: new Date(0),
        retry: { maxAttempts: 2, backoff: { kind: "fixed", delay: "PT1S" } },
        retention: { failed: { kind: "last", count: 3 } },
      }),
    request: "POST /actors/counter/a/messages",
    body: {
      id: "m1",
      type: "Reset",
      deliverAt: "1970-01-01T00:00:00.000Z",
      retry: { maxAttempts: 2, backoff: { kind: "fixed", delay: "PT1S" } },
      retention: { failed: { kind: "last", count: 3 } },
    },
    reply: json({ id: "m1" }),
    gives: { id: "m1", deliverAt: null, duplicate: true },
  },
  {
    name: "message",
    call: async c => (await c.message("m1"))?.status,
    request: "GET /messages/m1",
    reply: status("running"),
    gives: "running",
  },
  { name: "cancel", call: c => c.cancel("m/1"), request: "POST /messages/m%2F1/cancel", reply: empty(), gives: "cancelled" },
  {
    name: "retry",
    call: c => c.retry("m1"),
    request: "POST /messages/m1/retry",
    reply: json({ id: "m2", deliverAt: "t" }, 202),
    gives: { id: "m2", deliverAt: "t", duplicate: false },
  },
  {
    name: "deliverNow",
    call: c => c.deliverNow("m1"),
    request: "POST /messages/m1/deliver-now",
    reply: json(envelope),
    gives: envelope,
  },
  {
    name: "messages",
    call: c => read(c.messages({ prefix: "counter/" })),
    request: "GET /messages?prefix=counter%2F",
    reply: json({ items: [envelope] }),
    gives: [envelope],
  },
  {
    name: "messages by their filters",
    call: c => read(c.messages({ messageType: "Add", correlationId: "c 1", overdue: true })),
    request: "GET /messages?messageType=Add&correlationId=c+1&overdue=true",
    reply: json({ items: [{ ...envelope, type: "Add", correlationId: "c 1" }] }),
    gives: [{ ...envelope, type: "Add", correlationId: "c 1" }],
  },
  {
    name: "outcomes by their filters",
    call: c => read(c.outcomes({
      status: "failed",
      until: "2026-01-01T00:00:00Z",
      handled: false,
      messageType: "Add",
      errorContains: "refused",
      node: "n1",
      correlationId: "c",
    })),
    request:
      "GET /outcomes?status=failed&until=2026-01-01T00%3A00%3A00Z&handled=false&messageType=Add&errorContains=refused&node=n1&correlationId=c",
    reply: json({ items: [] }),
    gives: [],
  },
  {
    name: "outcomes",
    call: c => read(c.outcomes({ status: "failed", since: new Date(0), order: "desc", limit: 9 })),
    request: "GET /outcomes?status=failed&since=1970-01-01T00%3A00%3A00.000Z&order=desc&limit=9",
    reply: json({ items: [] }),
    gives: [],
  },
  {
    name: "outcomes of one actor",
    call: c => read(c.outcomes({ actor: counter, order: "desc", limit: 9 })),
    request: "GET /outcomes?address=counter%2Fa&order=desc&limit=9",
    reply: json({ items: [{ id: "m1", actor: "counter/a" }] }),
    gives: [{ id: "m1", actor: "counter/a" }],
  },
  { name: "types", call: c => c.types(), request: "GET /types", reply: json({ items: [{ name: "counter" }] }), gives: [{ name: "counter" }] },
  { name: "type", call: c => c.type("counter"), request: "GET /types/counter", reply: json({ name: "counter" }), gives: { name: "counter" } },
  {
    name: "rows",
    call: c => c.rows("code-findings", { filter: { repo: "mono", state: "new" }, order: "desc", limit: 50 }).page(),
    request: "GET /projections/code-findings?filter=repo%3Dmono&filter=state%3Dnew&order=desc&limit=50",
    reply: json({ version: 1, complete: true, items: [{ source: "a/b", key: "k", ord: 3, row: {} }] }),
    gives: { version: 1, complete: true, items: [{ source: "a/b", key: "k", ord: 3, row: {} }], next: null },
  },
  {
    name: "flows.list",
    call: c =>
      c.flows
        .list({
          type: ["flows.a", "flows.b"],
          status: "failed",
          parent: counter,
          labels: { team: "core" },
          endedSince: new Date(0),
          endedUntil: "2026-01-02T00:00:00Z",
          limit: 9,
        })
        .page(),
    request:
      "GET /flows?type=flows.a&type=flows.b&label=team%3Dcore&status=failed&parent=counter%2Fa&endedSince=1970-01-01T00%3A00%3A00.000Z&endedUntil=2026-01-02T00%3A00%3A00Z&limit=9",
    reply: json({ items: [listed], next: "c", complete: false }),
    gives: { items: [listed], next: "c", complete: false },
  },
  {
    name: "flows.list of stuck runs",
    call: c => c.flows.list({ stuck: true }).page(),
    request: "GET /flows?stuck=true",
    reply: json({ items: [listed], next: null, complete: true }),
    gives: { items: [listed], next: null, complete: true },
  },
  {
    name: "flows.stats",
    call: c => c.flows.stats({ type: "flows.a", startedSince: new Date(0) }),
    request: "GET /flows/stats?type=flows.a&startedSince=1970-01-01T00%3A00%3A00.000Z",
    reply: json({ total: { failed: 1 }, types: [], complete: true }),
    gives: { total: { failed: 1 }, types: [], complete: true },
  },
  {
    name: "flows.cancel by filter",
    call: c => c.flows.cancel({ labels: { team: "core" }, stuck: true }),
    request: "POST /flows/bulk-cancel",
    body: { labels: { team: "core" }, stuck: true },
    reply: json({ affected: 1000, more: true, complete: false }),
    gives: { affected: 1000, more: true, complete: false },
  },
  {
    name: "flows.retry by filter",
    call: c => c.flows.retry({ prefix: "flows.a/", endedSince: new Date(0), endedUntil: "2026-01-02T00:00:00Z" }),
    request: "POST /flows/bulk-retry",
    body: { prefix: "flows.a/", endedSince: "1970-01-01T00:00:00.000Z", endedUntil: "2026-01-02T00:00:00Z" },
    reply: json({ affected: 3, more: false, complete: true }),
    gives: { affected: 3, more: false, complete: true },
  },
  {
    name: "flows.stats by labels without a prototype",
    call: c => c.flows.stats({ labels: Object.assign(Object.create(null), { tenant: "acme" }) }),
    request: "GET /flows/stats?label=tenant%3Dacme",
    reply: json({ total: {}, types: [], complete: true }),
    gives: { total: {}, types: [], complete: true },
  },
  {
    name: "flows.retry by addresses",
    call: c => c.flows.retry({ runs: ["flows.a/1", { type: "flows.a", key: "2" }] }),
    request: "POST /flows/bulk-retry",
    body: { runs: ["flows.a/1", "flows.a/2"] },
    reply: json({ affected: 2, more: false, complete: true }),
    gives: { affected: 2, more: false, complete: true },
  },
  {
    name: "flows.types",
    call: c => c.flows.types(),
    request: "GET /flows/types",
    reply: json({ items: [{ type: "flows.a", input: { type: "string" } }] }),
    gives: [{ type: "flows.a", input: { type: "string" } }],
  },
  {
    name: "containers.list",
    call: c => c.containers.list({ type: "ci.build", status: ["failed", "timedOut"], labels: { team: "web" }, createdSince: new Date(0), limit: 9 }).page(),
    request:
      "GET /containers?type=ci.build&label=team%3Dweb&status=failed&status=timedOut&createdSince=1970-01-01T00%3A00%3A00.000Z&limit=9",
    reply: json({ items: [{ address: "ci.build/a" }], next: "c", complete: false }),
    gives: { items: [{ address: "ci.build/a" }], next: "c", complete: false },
  },
  {
    name: "containers.get",
    call: c => c.containers.get({ type: "ci.build", key: "a/b" }),
    request: "GET /containers/ci.build/a%2Fb",
    reply: json({ address: "ci.build/a%2Fb", status: "running" }),
    gives: { address: "ci.build/a%2Fb", status: "running" },
  },
  {
    name: "containers.get of none",
    call: c => c.containers.get("ci.build/a"),
    request: "GET /containers/ci.build/a",
    reply: problem(404, "no-such-instance"),
    gives: null,
  },
  {
    name: "containers.log",
    call: c => c.containers.log("ci.build/a", { cursor: "5.100:2", limit: 9 }),
    request: "GET /containers/ci.build/a/log?cursor=5.100%3A2&limit=9",
    reply: json({ items: [{ text: "one" }], next: "6.", position: "6.", source: "store", cut: false, ended: false }),
    gives: { items: [{ text: "one" }], next: "6.", position: "6.", source: "store", cut: false, ended: false },
  },
  {
    name: "containers.log of none",
    call: c => c.containers.log({ type: "ci.build", key: "a" }, { tail: 5 }),
    request: "GET /containers/ci.build/a/log?tail=5",
    reply: problem(404, "no-such-instance"),
    gives: null,
  },
  { name: "health", call: c => c.health(), request: "GET /health", reply: json({ status: "up" }), gives: true },
  {
    name: "stats",
    call: c => c.stats({ prefix: "counter/" }),
    request: "GET /stats?prefix=counter%2F",
    reply: json({ ...counts, types: [{ type: "counter", ...counts }] }),
    gives: { ...counts, types: [{ type: "counter", ...counts }] },
  },
  { name: "stats of everything", call: c => c.stats(), request: "GET /stats", reply: json({ ...counts, types: [] }), gives: { ...counts, types: [] } },
  { name: "node", call: c => c.node(), request: "GET /node", reply: json(serving), gives: serving },
  { name: "nodes.list", call: c => c.nodes.list(), request: "GET /nodes", reply: json({ items: [node] }), gives: [node] },
  { name: "nodes.get", call: c => c.nodes.get("host a"), request: "GET /nodes/host%20a", reply: json({ ...node, turns: [turn] }), gives: { ...node, turns: [turn] } },
  { name: "workers.list", call: c => c.workers.list(), request: "GET /workers", reply: json({ items: [worker] }), gives: [worker] },
  { name: "workers.get", call: c => c.workers.get("vm 1"), request: "GET /workers/vm%201", reply: json({ ...worker, turns: [turn] }), gives: { ...worker, turns: [turn] } },
  {
    name: "turns.list",
    call: c => read(c.turns.list({ node: "n1", prefix: "counter/", limit: 5 })),
    request: "GET /turns?node=n1&prefix=counter%2F&limit=5",
    reply: json({ items: [turn], next: null }),
    gives: [turn],
  },
  { name: "turns.get", call: c => c.turns.get(counter), request: "GET /actors/counter/a/turn", reply: json(turn), gives: turn },
  { name: "turns.cancel", call: c => c.turns.cancel(counter), request: "POST /actors/counter/a/turn/cancel", reply: empty(202), gives: true },
  {
    name: "replaceState",
    call: c => c.replaceState(counter, { count: 1 }, 4),
    request: "PUT /actors/counter/a/state",
    body: { state: { count: 1 }, expectedVersion: 4 },
    reply: json({ address: "counter/a", state: { count: 1 }, version: 5 }),
    gives: { address: "counter/a", state: { count: 1 }, version: 5 },
  },
  { name: "purgeMailbox", call: c => c.purgeMailbox(counter), request: "POST /actors/counter/a/mailbox/purge", reply: json({ purged: 4 }), gives: 4 },
  {
    name: "caused",
    call: c => read(c.caused("m1", { limit: 3 })),
    request: "GET /messages/m1/caused?limit=3",
    reply: json({ items: [{ id: "m2", status: "pending", message: envelope }], next: null }),
    gives: [{ id: "m2", status: "pending", message: envelope }],
  },
  {
    name: "bulkPauseActors by filter",
    call: c => c.bulkPauseActors({ prefix: "counter/", labels: { team: "core" } }),
    request: "POST /actors/bulk-pause",
    body: { prefix: "counter/", labels: { team: "core" } },
    reply: json({ affected: 1000, more: true }),
    gives: { affected: 1000, more: true },
  },
  {
    name: "bulkResumeActors by labels",
    call: c => c.bulkResumeActors({ labels: { team: "core" } }),
    request: "POST /actors/bulk-resume",
    body: { labels: { team: "core" } },
    reply: json({ affected: 1, more: false }),
    gives: { affected: 1, more: false },
  },
  {
    name: "bulkDeleteActors by addresses",
    call: c => c.bulkDeleteActors({ actors: [counter, "counter/b"] }),
    request: "POST /actors/bulk-delete",
    body: { addresses: ["counter/a", "counter/b"] },
    reply: json({ affected: 2, more: false }),
    gives: { affected: 2, more: false },
  },
  {
    name: "bulkCancel by ids",
    call: c => c.bulkCancel({ ids: ["m1", "m2"] }),
    request: "POST /messages/bulk-cancel",
    body: { ids: ["m1", "m2"] },
    reply: json({ affected: 2, more: false }),
    gives: { affected: 2, more: false },
  },
  {
    name: "bulkRetry by filter",
    call: c => c.bulkRetry({ prefix: "counter/", messageType: "Add" }),
    request: "POST /messages/bulk-retry",
    body: { prefix: "counter/", messageType: "Add" },
    reply: json({ affected: 1000, more: true }),
    gives: { affected: 1000, more: true },
  },
  {
    name: "bulkRetry by ids",
    call: c => c.bulkRetry({ ids: ["m1"] }),
    request: "POST /messages/bulk-retry",
    body: { ids: ["m1"] },
    reply: json({ affected: 1, more: false }),
    gives: { affected: 1, more: false },
  },
  {
    name: "bulkDismiss by the filters of outcomes",
    call: c =>
      c.bulkDismiss({ actor: counter, errorContains: "refused", since: new Date(0), until: "2026-01-02T00:00:00Z" }),
    request: "POST /messages/bulk-dismiss",
    body: {
      address: "counter/a",
      errorContains: "refused",
      since: "1970-01-01T00:00:00.000Z",
      until: "2026-01-02T00:00:00Z",
    },
    reply: json({ affected: 3, more: false }),
    gives: { affected: 3, more: false },
  },
  { name: "removeType", call: c => c.removeType("counter"), request: "DELETE /types/counter", reply: empty(), gives: true },
  { name: "pauseType", call: c => c.pauseType("counter"), request: "POST /types/counter/pause", reply: empty(), gives: true },
  { name: "resumeType", call: c => c.resumeType("counter"), request: "POST /types/counter/resume", reply: empty(), gives: true },
  { name: "projections.list", call: c => c.projections.list(), request: "GET /projections", reply: json({ items: [projection] }), gives: [projection] },
  {
    name: "projections.undeclared",
    call: c => c.projections.undeclared(),
    request: "GET /projections",
    reply: json({ items: [projection], undeclared: [undeclared] }),
    gives: [undeclared],
  },
  {
    name: "projections.schema",
    call: c => c.projections.schema("code-findings"),
    request: "GET /projections/code-findings/schema",
    reply: json({ version: 2, schema: { type: "object" } }),
    gives: { version: 2, schema: { type: "object" } },
  },
  { name: "projections.remove", call: c => c.projections.remove("old"), request: "DELETE /projections/old", reply: json({ versions: 2 }), gives: 2 },
  {
    name: "watches.list",
    call: c => read(c.watches.list({ watcher: counter, target: "billing", limit: 2 })),
    request: "GET /watches?watcher=counter%2Fa&target=billing&limit=2",
    reply: json({ items: [{ target: "billing", watcher: "counter/a" }], next: null }),
    gives: [{ target: "billing", watcher: "counter/a" }],
  },
  {
    name: "watches.remove",
    call: c => c.watches.remove(counter, "*"),
    request: "DELETE /watches?watcher=counter%2Fa&target=*",
    reply: empty(),
    gives: true,
  },
];

for (const { name, call, request, body, reply, gives } of calls) {
  test(`${name}: the request and the answer`, async () => {
    const { cicada, seen } = fake(reply, { token: "secret" });
    assert.deepEqual(await call(cicada), gives);
    assert.equal(seen.length, 1);
    const [sent] = seen as [Seen];
    assert.equal(`${sent.method} ${sent.path}`, request);
    assert.deepEqual(sent.body && JSON.parse(sent.body), body ?? null);
    assert.equal(sent.headers["content-type"], body ? "application/json" : undefined);
    assert.equal(sent.headers["authorization"], "Bearer secret");
    assert.equal(sent.init.redirect, "manual");
    assert.ok(sent.init.signal instanceof AbortSignal, "a time limit");
  });
}

test("one thing that is not there is a value, a listing of it an error, and any other 404 an error", async () => {
  const cases: [string, unknown, (c: Cicada) => Promise<unknown>][] = [
    ["no-such-instance", null, c => c.get(counter)],
    ["no-such-instance", null, c => c.state(counter)],
    ["no-such-instance", false, c => c.delete(counter)],
    ["no-such-instance", false, c => c.pause(counter)],
    ["no-such-instance", false, c => c.resume(counter)],
    ["no-such-message", null, c => c.message("m1")],
    ["no-such-message", "notFound", c => c.cancel("m1")],
    ["no-such-message", null, c => c.retry("m1")],
    ["no-such-message", null, c => c.deliverNow("m1")],
    ["no-such-type", null, c => c.type("counter")],
    ["no-such-message", null, c => c.waitOutcome("m1")],
    ["no-such-node", null, c => c.nodes.get("n1")],
    ["no-such-worker", null, c => c.workers.get("w1")],
    ["no-running-turn", null, c => c.turns.get(counter)],
    ["no-running-turn", false, c => c.turns.cancel(counter)],
    ["no-such-instance", null, c => c.purgeMailbox(counter)],
    ["no-such-instance", null, c => c.replaceState(counter, {}, 0)],
    ["no-such-type", false, c => c.removeType("counter")],
    ["no-such-type", false, c => c.pauseType("counter")],
    ["no-such-type", false, c => c.resumeType("counter")],
    ["no-such-projection", null, c => c.projections.schema("p")],
    ["no-such-projection", null, c => c.projections.remove("p")],
    ["no-such-watch", false, c => c.watches.remove(counter, "*")],
    ["no-such-instance", null, c => c.waitState(counter, () => true)],
  ];
  for (const [slug, value, call] of cases) {
    assert.equal(await call(fake(problem(404, slug)).cicada), value, `${call}`);
    await assert.rejects(call(fake(problem(404, "not-found")).cicada), NotFoundError, `${call}`);
  }
  await assert.rejects(read(fake(problem(404, "no-such-instance")).cicada.children(counter)), NotFoundError);
  await assert.rejects(read(fake(problem(404, "no-such-instance")).cicada.mailbox(counter)), NotFoundError);
  await assert.rejects(read(fake(problem(404, "no-such-projection")).cicada.rows("x")), NotFoundError);
  await assert.rejects(read(fake(problem(404, "no-such-message")).cicada.caused("m1")), NotFoundError);
  await assert.rejects(fake(problem(404, "no-such-instance")).cicada.send(counter, "Add"), NotFoundError);
});

test("a pause of a type that waited in vain says that the type is paused", async () => {
  const pausing = fake(problem(503, "claim-under-way")).cicada.pauseType("counter");
  await assert.rejects(pausing, (error: unknown) =>
    error instanceof UnavailableError && error.problem.type === "urn:cicada:problem:claim-under-way");
});

test("a replaced state is refused while a turn runs, over another version, and for a type that is not there", async () => {
  for (const slug of ["turn-running", "state-version-changed"]) {
    await assert.rejects(fake(problem(409, slug)).cicada.replaceState(counter, {}, 3), (error: unknown) =>
      error instanceof ConflictError && error.problem.type === `urn:cicada:problem:${slug}`);
  }
  await assert.rejects(fake(problem(422, "invalid-state")).cicada.replaceState(counter, {}, 3), InvalidError);
  await assert.rejects(fake(problem(404, "no-such-type")).cicada.replaceState(counter, {}, 3), NotFoundError);
});

test("a replaced state keeps its large integers on the wire", async () => {
  const { cicada, seen } = fake(json({ address: "counter/a", state: {}, version: 5 }));
  await cicada.replaceState(counter, { count: 2n ** 63n - 1n }, 4);
  assert.equal(seen[0]?.body, '{"state":{"count":9223372036854775807},"expectedVersion":4}');
});

test("a cancel says why it did nothing", async () => {
  assert.equal(await fake(problem(409, "message-running")).cicada.cancel("m1"), "running");
  assert.equal(await fake(problem(409, "message-finished")).cicada.cancel("m1"), "finished");
  await assert.rejects(fake(problem(409, "other")).cicada.cancel("m1"), ConflictError);
  await assert.rejects(fake(problem(409, "type-in-use")).cicada.removeType("counter"), ConflictError);
  await assert.rejects(fake(problem(409, "projection-declared")).cicada.projections.remove("p"), ConflictError);
});

test("health is false on the 503 only", async () => {
  assert.equal(await fake(problem(503, "unhealthy")).cicada.health(), false);
  await assert.rejects(fake(json("", 502)).cicada.health(), UnavailableError);
  await assert.rejects(fake(refused()).cicada.health(), ConnectionError);
});

test("each status has its class, with the problem document", async () => {
  const classes = [
    [404, NotFoundError],
    [409, ConflictError],
    [400, InvalidError],
    [413, InvalidError],
    [422, InvalidError],
    [401, UnauthorizedError],
    [403, UnauthorizedError],
    [408, UnavailableError],
    [429, UnavailableError],
    [502, UnavailableError],
    [503, UnavailableError],
    [504, UnavailableError],
    [500, ApiError],
    [405, ApiError],
  ] as const;
  for (const [code, kind] of classes) {
    const error = await fake(problem(code, "some-kind", "the reason")).cicada.types().catch((e: unknown) => e);
    assert.ok(error instanceof ApiError && error instanceof CicadaError);
    assert.equal(error.constructor, kind);
    assert.equal(error.name, kind.name);
    assert.equal(error.status, code);
    assert.equal(error.problem.type, "urn:cicada:problem:some-kind");
    assert.equal(error.message, `${code} some-kind: the reason`);
  }
});

test("an error without a problem document gets one, and a redirect is not followed", async () => {
  const proxy = new Response("no upstream", { status: 502, statusText: "Bad Gateway" });
  const error = await fake(proxy).cicada.types().catch((e: unknown) => e);
  assert.ok(error instanceof UnavailableError);
  assert.deepEqual(error.problem, { type: "about:blank", title: "Bad Gateway", status: 502, detail: "no upstream" });

  const moved = new Response(null, { status: 302, headers: { location: "http://elsewhere/" } });
  const { cicada, seen } = fake(moved);
  await assert.rejects(cicada.types(), (e: unknown) => e instanceof ApiError && e.status === 302);
  assert.equal(seen.length, 1);
});

test("a success that is not the API's is a ResponseError", async () => {
  await assert.rejects(fake(json("<html>")).cicada.get(counter), ResponseError);
  await assert.rejects(fake(json("null")).cicada.get(counter), ResponseError);
  await assert.rejects(fake(json("{}")).cicada.list().page(), ResponseError);
  await assert.rejects(fake(json("<html>")).cicada.delete(counter), ResponseError);
  const latin1 = new Uint8Array([...new TextEncoder().encode('{"items":["a/'), 0xe9, ...new TextEncoder().encode('"]}')]);
  await assert.rejects(fake(new Response(latin1)).cicada.list().page(), (e: unknown) => {
    return e instanceof ResponseError && e.message === "GET /actors answered text that is not UTF-8";
  });
  // An error keeps its class: its status says enough.
  await assert.rejects(fake(new Response(latin1, { status: 502 })).cicada.list().page(), UnavailableError);
  // An old node ignores the filter and would list every actor.
  await assert.rejects(fake(json({ items: ["counter/a"] })).cicada.list({ labels: { a: "b" } }).page(), ResponseError);
  await assert.rejects(fake(json({ items: ["counter/a"] })).cicada.list({ paused: true }).page(), /ignored the filter `paused`; upgrade/);
  await assert.rejects(fake(json({ items: [view] })).cicada.listWithState({ paused: false }).page(), ResponseError);
  // It leaves out the counts per type and the undeclared projections, which must not read as none.
  const oldCounts = json({ actors: 3, pending: 1, oldestDue: null, failed: 2 });
  await assert.rejects(fake(oldCounts).cicada.stats(), (e: unknown) => e instanceof ResponseError && /0\.42\.0/.test(e.message));
  const oldList = fake(json({ items: [projection] })).cicada;
  await assert.rejects(oldList.projections.undeclared(), (e: unknown) => e instanceof ResponseError && /0\.42\.0/.test(e.message));
  // It ignores the address of an actor too.
  const others = fake(json({ items: [{ id: "m1", actor: "counter/ab" }] })).cicada;
  await assert.rejects(others.outcomes({ actor: "counter/a" }).page(), /ignored the address counter\/a; upgrade/);
  // And the filters of a listing, which it can answer with what they leave out.
  const message = { type: "Add", correlationId: "c" };
  const outcome = { id: "m1", error: "refused", finishedAt: "2026-01-01T00:00:00Z", node: "n1", retriedBy: "m2", message };
  const { cicada: old } = fake(() => json({ items: [outcome] }));
  for (const filter of [
    { messageType: "Step" },
    { correlationId: "d" },
    { errorContains: "Refused" },
    { node: "n2" },
    { handled: false },
    { until: "2025-01-01T00:00:00Z" },
  ]) {
    await assert.rejects(old.outcomes(filter).page(), /ignored a filter; upgrade/, inspect(filter));
  }
  const { cicada: oldMessages } = fake(() => json({ items: [message] }));
  await assert.rejects(oldMessages.messages({ messageType: "Step" }).page(), /ignored a filter; upgrade/);
  // It has no marks, so none of its outcomes shows whether somebody handled it.
  const { retriedBy: _, ...unmarked } = outcome;
  for (const handled of [true, false]) {
    await assert.rejects(fake(json({ items: [unmarked] })).cicada.outcomes({ handled }).page(), /ignored a filter/);
    const marked = { ...unmarked, retriedBy: handled ? "m2" : null };
    assert.equal((await fake(json({ items: [marked] })).cicada.outcomes({ handled }).page()).items.length, 1);
  }
  // It lists every message of every actor, actor by actor; the overdue ones are one of each, the longest overdue first.
  const waits = (to: string, second: string) => ({ ...message, to, deliverAt: `2026-01-01T00:00:${second}Z` });
  const overdue = (...items: unknown[]) => fake(json({ items })).cicada.messages({ overdue: true }).page();
  await assert.rejects(overdue(waits("a/1", "01"), waits("a/1", "02")), /ignored a filter/);
  await assert.rejects(overdue(waits("a/1", "02"), waits("a/2", "01")), /ignored a filter/);
  await assert.rejects(overdue(waits("a/2", "01"), waits("a/1", "01")), /ignored a filter/);
  const right = [waits("a/3", "01"), waits("a/4", "01"), waits("a/2", "01.0005"), waits("a/1", "01.0001")];
  assert.equal((await overdue(...right)).items.length, 4);
});

test("an empty text in a filter is refused, as it would list everything", () => {
  const { cicada, seen } = fake(json({ items: [] }));
  for (const name of ["messageType", "correlationId", "errorContains", "node", "until"]) {
    assert.throws(() => cicada.outcomes({ [name]: "" }), (e: unknown) => {
      return e instanceof TypeError && e.message.includes(`The filter ${name} is empty`);
    });
  }
  assert.throws(() => cicada.messages({ messageType: "" }), TypeError);
  assert.throws(() => cicada.messages({ correlationId: "" }), TypeError);
  assert.equal(seen.length, 0);
});

test("a bulk call refuses a filter that it would lose, before it sends anything", async () => {
  const { cicada, seen } = fake(json({ affected: 0, more: false }));
  const failures: [selection: object, field: string][] = [
    [{ prefix: "order/", node: "node-3" }, "node"],
    [{ prefix: "order/", errorContain: "refused" }, "errorContain"],
    [{ address: "order/7", messageType: "Pay" }, "address"],
    [{ ids: ["m1"], node: "node-3" }, "node"],
    [{ prefix: "order/", errorContains: undefined }, "errorContains"],
    [{ prefix: "order/", until: null }, "until"],
    [{ prefix: "order/", ids: undefined }, "ids"],
    [{ messageType: "Pay", actor: undefined }, "actor"],
    [{ prefix: "order/", messageType: () => "Pay" }, "messageType"],
  ];
  // Each selection is a variable, as in a program: `any` stands for one that comes from outside.
  type Bulk = "bulkRetry" | "bulkDismiss" | "bulkCancel" | "bulkPauseActors" | "bulkResumeActors" | "bulkDeleteActors";
  const refuses = async (method: Bulk, selection: any, field: string) =>
    assert.rejects(
      cicada[method](selection),
      (e: unknown) => e instanceof TypeError && e.message.includes(`${method}: `) && e.message.includes(`"${field}"`),
      `${method} ${inspect(selection)}`,
    );
  for (const [selection, field] of failures) {
    await refuses("bulkRetry", selection, field);
    await refuses("bulkDismiss", selection, field);
  }
  for (const method of ["bulkPauseActors", "bulkResumeActors", "bulkDeleteActors"] as const) {
    await refuses(method, { prefix: undefined, labels: { tenant: "acme" } }, "prefix");
    await refuses(method, { prefix: "order/", labels: undefined }, "labels");
    await refuses(method, { prefix: "order/", labels: { tenant: undefined } }, "tenant");
    await refuses(method, { prefix: "order/", labels: new Map([["tenant", "acme"]]) }, "labels");
    await refuses(method, { prefix: "order/", paused: true }, "paused");
    await refuses(method, { addresses: ["order/7"] }, "addresses");
    await refuses(method, { actors: null }, "actors");
  }
  await refuses("bulkCancel", { prefix: "order/", messageType: undefined }, "messageType");
  await refuses("bulkCancel", { prefix: "order/", messageType: null }, "messageType");
  await refuses("bulkCancel", { prefix: "order/", ids: undefined }, "ids");
  await refuses("bulkCancel", { prefix: "order/", errorContains: "refused" }, "errorContains");
  const refusesRuns = async (method: "cancel" | "retry", selection: any, field: string) =>
    assert.rejects(
      cicada.flows[method](selection),
      (e: unknown) =>
        e instanceof TypeError && [`flows.${method}: `, `"${field}"`].every(text => e.message.includes(text)),
      `flows.${method} ${inspect(selection)}`,
    );
  for (const method of ["cancel", "retry"] as const) {
    await refusesRuns(method, { prefix: "flows.a/", labels: undefined }, "labels");
    await refusesRuns(method, { prefix: "", stuck: null }, "stuck");
    await refusesRuns(method, { prefix: "", runs: undefined }, "runs");
    await refusesRuns(method, { prefix: "", type: "flows.a" }, "type");
    await refusesRuns(method, { prefix: "", status: "failed" }, "status");
  }
  await refusesRuns("retry", { prefix: "", endedSince: undefined }, "endedSince");
  await refusesRuns("cancel", { prefix: "", endedSince: new Date(0) }, "endedSince");
  await refusesRuns("retry", { prefix: "", endedUntil: undefined }, "endedUntil");
  await refusesRuns("cancel", { prefix: "", endedUntil: new Date(0) }, "endedUntil");

  // A label that JSON would leave out is one of every tenant.
  const tenants: Record<string, string> = {};
  const labels = { tenant: tenants.acme } as Record<string, string>;
  const lost: [any, string][] = [
    [labels, "tenant"],
    [{ team: "core", tenant: null }, "tenant"],
    [{ tenant: 7 }, "tenant"],
    [new Map([["tenant", "acme"]]), "labels"],
    [[["tenant", "acme"]], "labels"],
    [new (class { tenant = "acme"; })(), "labels"],
    ["tenant=acme", "labels"],
  ];
  const names = (field: string) => (e: unknown) => e instanceof TypeError && e.message.includes(`"${field}"`);
  for (const [labels, field] of lost) {
    await refusesRuns("cancel", { prefix: "flows.a/", labels }, field);
    await refusesRuns("retry", { prefix: "flows.a/", labels }, field);
    assert.throws(() => cicada.flows.list({ labels }), names(field), inspect(labels));
    await assert.rejects(cicada.flows.stats({ labels }), names(field), inspect(labels));
  }
  assert.equal(seen.length, 0);
});

test("a send is repeated with one id on a transport error and a 503, up to the limit", async () => {
  const cutOff: Reply = () =>
    new Response(new ReadableStream({ start: stream => stream.error(new Error("other side closed")) }), { status: 202 });
  const { cicada, seen } = fake([cutOff, problem(503, "store-unavailable"), json({ id: "x", deliverAt: "t" })]);
  assert.equal((await cicada.send(counter, "Add", { amount: 1 })).duplicate, true);
  assert.equal(seen.length, 3);
  const ids = seen.map(({ body }) => (JSON.parse(body ?? "") as { id: string }).id);
  assert.match(ids[0] ?? "", /^[0-9a-f-]{36}$/);
  assert.deepEqual(new Set(ids).size, 1);

  const down = fake(refused());
  await assert.rejects(down.cicada.send(counter, "Add"), /POST \/actors\/counter\/a\/messages .*ECONNREFUSED/);
  assert.equal(down.seen.length, 3);
  const once = fake(problem(503, "store-unavailable"), { sendAttempts: 1 });
  await assert.rejects(once.cicada.send(counter, "Add"), UnavailableError);
  assert.equal(once.seen.length, 1);
  for (const answer of [problem(500, "internal-error"), problem(422, "invalid-payload"), json("", 502)]) {
    const { cicada, seen } = fake(answer);
    await assert.rejects(cicada.send(counter, "Add"), ApiError);
    assert.equal(seen.length, 1);
  }
  const create = fake(refused());
  await assert.rejects(create.cicada.create(counter, {}), ConnectionError);
  assert.equal(create.seen.length, 1, "only a send is repeated");
});

test("the pause between the tries of a send doubles", async () => {
  const { cicada } = fake(refused(), { sendAttempts: 4, retryDelayMs: 20 });
  const start = performance.now();
  await assert.rejects(cicada.send(counter, "Add"), ConnectionError);
  assert.ok(performance.now() - start >= 20 + 40 + 80 - 5);
});

test("a call ends at its time limit", async () => {
  const { cicada } = fake(hang, { timeoutMs: 20 });
  const error = await cicada.get(counter).catch((e: unknown) => e);
  assert.ok(error instanceof ConnectionError);
  assert.equal((error.cause as Error).name, "TimeoutError");
});

test("addresses are encoded part by part, and a wrong one is refused before a request", async () => {
  const { cicada, seen } = fake(json(view));
  const paths: [{ type: string; key: string } | string, string][] = [
    [{ type: "files", key: "a/b c:d" }, "files/a%2Fb%20c:d"],
    [{ type: "users", key: "jan@x.nl" }, "users/jan%40x.nl"],
    [{ type: "users", key: "50%é!'()*~" }, "users/50%25%C3%A9%21%27%28%29%2A~"],
    [{ type: "cleanup", key: "_" }, "cleanup/_"],
    ["users/jan%40x.nl", "users/jan%40x.nl"],
    ["users/x%3a7", "users/x:7"],
  ];
  for (const [actor, path] of paths) {
    await cicada.get(actor);
    assert.equal(seen.pop()?.path, `/actors/${path}`);
  }
  const bad = [
    { type: "users", key: "" },
    { type: "users", key: ".." },
    { type: "users", key: "\ud800" },
    { type: "users", key: undefined as unknown as string },
    { type: "Users", key: "a" },
    { type: "../users", key: "a" },
    undefined as unknown as string,
    null as unknown as string,
    "users",
    "users/a/b",
    "users/jan@x.nl",
    "users/%2E%2e",
    "users/%C3",
    "users/%zz",
  ];
  for (const actor of bad) await assert.rejects(cicada.get(actor), TypeError, inspect(actor));
  await assert.rejects(cicada.message(".."), TypeError);
  await assert.rejects(cicada.send(counter, "Add", { amount: Number.NaN }), /JSON has no NaN: 'amount'/);
  assert.throws(() => cicada.rows(""), TypeError);
  assert.equal(seen.length, 0);
});

test("a wrong URL, token or duration is refused, and the token is not shown", async () => {
  for (const url of ["node:8080", "ftp://node", "http://user:pw@node", "http://node?x=1", "nonsense"]) {
    assert.throws(() => new Cicada(url), TypeError, url);
  }
  assert.throws(
    () => new Cicada("http://node", { token: "se\ncret" }),
    (e: unknown) => e instanceof TypeError && !e.message.includes("se\ncret"),
  );
  assert.doesNotMatch(inspect(new Cicada("http://node", { token: "secret" }), { depth: 9, showHidden: true }), /secret/);
  const { cicada, seen } = fake(json({ items: [] }), { token: "" });
  await cicada.types();
  assert.equal(seen.pop()?.headers["authorization"], undefined, "an empty token is none");
  for (const delay of [-1, NaN, Infinity, "5 s", "-5s", "soon"]) {
    await assert.rejects(cicada.send(counter, "Add", {}, { delay: delay as number }), TypeError, `${delay}`);
  }
  await assert.rejects(cicada.send(counter, "Add", {}, { deliverAt: new Date("x") }), TypeError);
  assert.throws(() => cicada.outcomes({ since: new Date("x") }), TypeError);
  assert.throws(() => cicada.outcomes({ until: new Date("x") }), TypeError);
  assert.equal(seen.length, 0);
  for (const timeoutMs of [0, -1, NaN, Infinity, 2 ** 31]) {
    assert.throws(() => new Cicada("http://node", { timeoutMs }), TypeError, `${timeoutMs}`);
  }
  assert.deepEqual(await fake(json({ items: [] }), { timeoutMs: 1500.5 }).cicada.types(), []);
});

test("a listing reads every page, each when the loop gets there", async () => {
  const { cicada, seen } = fake([json({ items: ["a/1", "a/2"], next: "c 1" }), json({ items: ["a/3"], next: null })]);
  const found: string[] = [];
  for await (const address of cicada.list({ prefix: "a/" })) {
    found.push(`${address} after ${seen.length}`);
  }
  assert.deepEqual(found, ["a/1 after 1", "a/2 after 1", "a/3 after 2"]);
  assert.deepEqual(seen.map(s => s.path), ["/actors?prefix=a%2F", "/actors?prefix=a%2F&cursor=c+1"]);
});

test("integers beyond a number are read as bigint and written back as they were", async () => {
  const state = '{"max":9223372036854775807,"min":-9223372036854775808,"safe":9007199254740991,"text":"9223372036854775807","real":0.1234567890123456,"exp":1e30}';
  const { cicada, seen } = fake([
    json(`{"address":"counter/a","type":"counter","version":1,"createdAt":"t","state":${state}}`),
    json({ address: "counter/b", created: true }, 201),
  ]);
  const read = await cicada.state<Record<string, unknown>>(counter);
  assert.deepEqual(read, {
    max: 2n ** 63n - 1n,
    min: -(2n ** 63n),
    safe: Number.MAX_SAFE_INTEGER,
    text: "9223372036854775807",
    real: 0.1234567890123456,
    exp: 1e30,
  });
  // A common way to make JSON.stringify take a bigint, which would write it as text.
  const prototype = BigInt.prototype as { toJSON?: () => string };
  prototype.toJSON = () => "text";
  try {
    await cicada.create({ type: "counter", key: "b" }, read);
  } finally {
    delete prototype.toJSON;
  }
  assert.equal(seen[1]?.body, `{"state":${state.replace("1e30", "1e+30")}}`);
});

test("waitOutcome reads until the message ended, over an outage, and gives a failure as an answer", async () => {
  const { cicada, seen } = fake([
    status("pending"),
    refused(),
    problem(503, "store-unavailable"),
    status("failed", { error: "boom", finishedAt: "t" }),
  ]);
  const outcome = await cicada.waitOutcome("m1", { timeoutMs: 5_000 });
  assert.equal(outcome?.status, "failed");
  assert.equal(outcome.error, "boom");
  assert.equal(seen.length, 4);
  await assert.rejects(fake(problem(401, "unauthorized")).cicada.waitOutcome("m1"), UnauthorizedError);
});

test("a wait has a deadline, with an error of its own that says how far it came", async () => {
  const pending = await fake(status("pending")).cicada.waitOutcome("m1", { timeoutMs: 120 }).catch((e: unknown) => e);
  assert.ok(pending instanceof WaitTimeoutError);
  assert.equal(pending.message, "Message m1 did not end within 120 ms");
  assert.equal((pending.last as { status: string }).status, "pending");
  assert.equal(pending.cause, undefined);

  const start = performance.now();
  const hung = await fake(hang).cicada.waitState(counter, () => true, { timeoutMs: 60 }).catch((e: unknown) => e);
  assert.ok(performance.now() - start < 2_900, "a request that hangs holds the wait up by 2 seconds at most");
  assert.ok(hung instanceof WaitTimeoutError);
  assert.equal(hung.last, undefined);
  assert.ok(hung.cause instanceof ConnectionError);
});

test("a wait reads one last time at its deadline, and gives that read time to answer", async () => {
  const start = performance.now();
  const endsLate = fake(() => (performance.now() - start < 200 ? status("pending") : status("done", { finishedAt: "t" })));
  // The reads are at 0, 50 and 150 ms, and the next would be at 350.
  assert.equal((await endsLate.cicada.waitOutcome("m1", { timeoutMs: 300 }))?.status, "done");

  const slow = fake(({ init }) =>
    new Promise((resolve, reject) => {
      setTimeout(() => resolve(status("done", { finishedAt: "t" })), 50);
      init.signal?.addEventListener("abort", () => reject(init.signal?.reason));
    }),
  );
  assert.equal((await slow.cicada.waitOutcome("m1", { timeoutMs: 0 }))?.status, "done");
  const never = fake(status("pending"));
  await assert.rejects(never.cicada.waitOutcome("m1", { timeoutMs: 0 }), WaitTimeoutError);
  assert.equal(never.seen.length, 1);
});

test("a wait reads one last time, also when the program was busy until long after its deadline", async () => {
  const start = performance.now();
  const { cicada } = fake(() => (performance.now() - start < 200 ? status("pending") : status("done", { finishedAt: "t" })));
  const wait = cicada.waitOutcome("m1", { timeoutMs: 300 });
  blockProgram();
  assert.equal((await wait)?.status, "done");
  assert.ok(performance.now() - start > 2_500, "the program was busy");
});

test("the pause between the reads of a wait doubles, up to a second", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { cicada, seen } = fake(status("pending"));
  const stop = new AbortController();
  const wait = assert.rejects(cicada.waitOutcome("m1", { timeoutMs: Infinity, signal: stop.signal }));
  for (const [reads, pause] of [50, 100, 200, 400, 800, 1_000, 1_000].entries()) {
    await settle();
    t.mock.timers.tick(pause - 1);
    await settle();
    assert.equal(seen.length, reads + 1, `not before ${pause} ms`);
    t.mock.timers.tick(1);
    await settle();
    assert.equal(seen.length, reads + 2, `after ${pause} ms`);
  }
  stop.abort();
  await wait;
});

test("a signal ends a wait with its reason, in a request and in a pause", async () => {
  for (const reply of [hang, status("pending")]) {
    const stop = new AbortController();
    const reason = new Error("enough");
    setTimeout(() => stop.abort(reason), 20);
    const error = await fake(reply).cicada.waitOutcome("m1", { signal: stop.signal }).catch((e: unknown) => e);
    assert.equal(error, reason);
  }
});

test("waitState gives the state that fits", async () => {
  const at = (total: number) => json({ ...view, state: { total } });
  const { cicada, seen } = fake([at(0), at(3), at(7)]);
  const state = await cicada.waitState<{ total: number }>(counter, s => s.total >= 5, { timeoutMs: 5_000 });
  assert.deepEqual(state, { total: 7 });
  assert.equal(seen.length, 3);
  await assert.rejects(
    fake(at(0)).cicada.waitState(counter, () => {
      throw new RangeError("mine");
    }),
    RangeError,
  );
});

test("sendAndWait sends, and then waits for that message", async () => {
  const { cicada, seen } = fake([json({ id: "m1", deliverAt: "t" }, 202), status("running"), status("done", { finishedAt: "t" })]);
  const outcome = await cicada.sendAndWait(counter, "Add", { amount: 5 }, { id: "m1", delay: 0, timeoutMs: 5_000 });
  assert.equal(outcome?.status, "done");
  assert.deepEqual(seen.map(s => `${s.method} ${s.path}`), [
    "POST /actors/counter/a/messages",
    "GET /messages/m1",
    "GET /messages/m1",
  ]);
  assert.deepEqual(JSON.parse(seen[0]?.body ?? ""), { id: "m1", type: "Add", payload: { amount: 5 }, delay: "PT0S" });

  const slow = fake([json({ id: "m1" }, 202), status("pending")]).cicada;
  await assert.rejects(slow.sendAndWait(counter, "Add", {}, { timeoutMs: 60 }), WaitTimeoutError);
  const stopped = fake(json({ id: "m1" }, 202));
  await assert.rejects(stopped.cicada.sendAndWait(counter, "Add", {}, { signal: AbortSignal.abort() }));
  assert.equal(stopped.seen.length, 0, "a signal that aborted already sends nothing");

  // An abort during the send: its reason, or the error of the send when that fails.
  const reason = new Error("enough");
  for (const [reply, expected] of [[json({ id: "m1" }, 202), reason], [problem(404, "no-such-instance"), NotFoundError]] as const) {
    const stop = new AbortController();
    const { cicada } = fake(() => (stop.abort(reason), reply));
    const thrown = await cicada.sendAndWait(counter, "Add", {}, { signal: stop.signal }).catch((e: unknown) => e);
    assert.ok(expected === reason ? thrown === reason : thrown instanceof NotFoundError, String(thrown));
  }
});
