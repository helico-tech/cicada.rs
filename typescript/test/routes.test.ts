import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import type { Cicada, Listing } from "../src/index.ts";
import { empty, fake, json, type Reply, type Seen } from "./fake.ts";

// The routes of docs/openapi.json and the methods of the client. A route needs a method in `methods`, which is called
// against a fake node, or a line in `exceptions` with the reason. A new route without either fails here, and so does a
// method that is taken out, or that calls another route.

type Operation = { parameters?: { name: string; in: string }[]; responses: Record<string, { content?: Record<string, unknown> }> };
const document = JSON.parse(readFileSync(new URL("../../docs/openapi.json", import.meta.url), "utf8")) as {
  paths: Record<string, Record<string, Operation & { operationId: string }>>;
};

const counter = { type: "counter", key: "a" };
const first = async (items: AsyncIterable<unknown>) => {
  for await (const item of items) return item;
  return undefined;
};
const page = (listing: Listing<unknown>) => listing.page();

/** The call of each route, with every parameter it can take: the fake checks their names against the document. */
const methods: Record<string, (c: Cicada) => Promise<unknown>> = {
  listActors: c => page(c.list({ prefix: "counter/", labels: { a: "b" }, paused: true, limit: 1 })),
  listActorStates: c => page(c.listWithState({ prefix: "counter/", paused: false, limit: 1 })),
  getActor: c => c.get(counter),
  createActor: c => c.create(counter, {}),
  deleteActor: c => c.delete(counter),
  listChildren: c => page(c.children(counter, { limit: 1 })),
  listMailbox: c => page(c.mailbox(counter, { limit: 1 })),
  getTurn: c => c.turns.get(counter),
  streamActorChanges: c => first(c.changes({ prefix: "counter/" })),
  listMessages: c => page(c.messages({ prefix: "counter/", messageType: "Add", correlationId: "c", overdue: true, limit: 1 })),
  getMessage: c => c.message("m1"),
  listCaused: c => page(c.caused("m1", { limit: 1 })),
  listOutcomes: c => page(c.outcomes({
    actor: counter,
    status: "done",
    since: "2026-01-01T00:00:00Z",
    until: "2026-02-01T00:00:00Z",
    handled: false,
    messageType: "Add",
    errorContains: "refused",
    node: "n1",
    correlationId: "c",
    order: "desc",
    limit: 1,
  })),
  getStats: c => c.stats({ prefix: "counter/" }),
  getServingNode: c => c.node(),
  listNodes: c => c.nodes.list(),
  getNode: c => c.nodes.get("n1"),
  listWorkers: c => c.workers.list(),
  getWorker: c => c.workers.get("w1"),
  listTurns: c => page(c.turns.list({ node: "n1", prefix: "counter/", limit: 1 })),
  listTypes: c => c.types(),
  getType: c => c.type("counter"),
  removeType: c => c.removeType("counter"),
  pauseType: c => c.pauseType("counter"),
  resumeType: c => c.resumeType("counter"),
  listProjections: c => c.projections.list(),
  listProjectionRows: c => page(c.rows("p", { filter: { a: "b" }, order: "desc", limit: 1 })),
  removeProjection: c => c.projections.remove("p"),
  getProjectionSchema: c => c.projections.schema("p"),
  streamProjectionChanges: c => first(c.projections.changes("p")),
  listWatches: c => page(c.watches.list({ watcher: counter, target: "*", limit: 1 })),
  setWatch: c => c.watch(counter, "*"),
  removeWatch: c => c.watches.remove(counter, "*"),
  getHealth: c => c.health(),
  sendMessage: c => c.send(counter, "Add"),
  cancelTurn: c => c.turns.cancel(counter),
  pauseMailbox: c => c.pause(counter),
  resumeMailbox: c => c.resume(counter),
  purgeMailbox: c => c.purgeMailbox(counter),
  replaceActorState: c => c.replaceState(counter, {}, 0),
  bulkPauseActors: c => c.bulkPauseActors({ prefix: "counter/" }),
  bulkResumeActors: c => c.bulkResumeActors({ labels: { team: "core" } }),
  bulkDeleteActors: c => c.bulkDeleteActors({ actors: [counter] }),
  bulkCancelMessages: c => c.bulkCancel({ ids: ["m1"] }),
  bulkRetryMessages: c => c.bulkRetry({ prefix: "counter/" }),
  bulkDismissMessages: c => c.bulkDismiss({ prefix: "counter/" }),
  cancelMessage: c => c.cancel("m1"),
  retryMessage: c => c.retry("m1"),
  deliverMessageNow: c => c.deliverNow("m1"),
  listFlowRuns: c =>
    page(
      c.flows.list({
        type: ["a", "b"],
        prefix: "a/",
        labels: { a: "b" },
        startedSince: "2026-01-01T00:00:00Z",
        startedUntil: "2027-01-01T00:00:00Z",
        status: "failed",
        parent: counter,
        endedSince: "2026-01-01T00:00:00Z",
        endedUntil: "2027-01-01T00:00:00Z",
        order: "asc",
        limit: 1,
      }),
    ),
  getFlowStats: c => c.flows.stats({ type: "a", prefix: "a/", labels: { a: "b" }, startedSince: "2026-01-01T00:00:00Z", startedUntil: "2027-01-01T00:00:00Z" }),
  bulkCancelFlowRuns: c => c.flows.cancel({ prefix: "a/", labels: { a: "b" }, stuck: true }),
  bulkRetryFlowRuns: c =>
    c.flows.retry({
      prefix: "a/",
      labels: { a: "b" },
      endedSince: "2026-01-01T00:00:00Z",
      endedUntil: "2027-01-01T00:00:00Z",
    }),
  listFlowTypes: c => c.flows.types(),
  listContainers: c =>
    page(
      c.containers.list({
        type: ["a", "b"],
        prefix: "a/",
        labels: { a: "b" },
        status: "failed",
        createdSince: "2026-01-01T00:00:00Z",
        createdUntil: "2027-01-01T00:00:00Z",
        order: "asc",
        limit: 1,
      }),
    ),
  getContainer: c => c.containers.get(counter),
  readContainerLog: c => c.containers.log(counter, { cursor: "5.100:2", tail: 1, limit: 1 }),
  listContainerFiles: c => c.containers.files(counter),
  downloadContainerFile: c => c.containers.download(counter, "/out/a.txt"),
  streamContainerLog: c => first(c.containers.followLog(counter, { cursor: "5.100:2", tail: 1 })),
  startFlowRun: c => c.flow({ type: "flow" }, "a").start(1),
  getFlowRun: c => c.flow({ type: "flow" }, "a").get({ include: ["input", "steps", "results"] }),
  signalFlowRun: c => c.flow({ type: "flow" }, "a").signal("go", true),
  cancelFlowRun: c => c.flow({ type: "flow" }, "a").cancel(),
  retryFlowRun: c => c.flow({ type: "flow" }, "a").retry(),
};

/** The routes that the client has no method for, and why. */
const exceptions: Record<string, string> = {
  getOpenapiDocument: "a generator of clients reads the document; the types of `wire` come from it",
  registerType: "a node registers the contracts of the types it hosts; a script does not",
  leaseTurns: "the worker of `@helico-tech/cicada/worker` has the lease routes",
  renewTurn: "the worker of `@helico-tech/cicada/worker` has the lease routes",
  releaseTurn: "the worker of `@helico-tech/cicada/worker` has the lease routes",
  completeTurn: "the worker of `@helico-tech/cicada/worker` has the lease routes",
  streamAgentRunTranscript: "no method yet: a script reads the route with `fetch`",
  listAgentRunFiles: "no method yet: a script reads the route with `fetch`",
  downloadAgentRunFile: "no method yet: a script reads the route with `fetch`",
  stopAgentRun: "no method yet: a script calls the route with `fetch`",
};

const operations = Object.entries(document.paths).flatMap(([path, item]) =>
  Object.entries(item).map(([method, operation]) => ({ ...operation, method: method.toUpperCase(), path })),
);

test("every route of the document has a method of the client, or an exception with its reason", () => {
  const ids = operations.map(operation => operation.operationId);
  assert.deepEqual(ids.filter(id => !(id in methods) && !(id in exceptions)), [], "a route without a method or an exception");
  assert.deepEqual(Object.keys(methods).filter(id => !ids.includes(id)), [], "a method of a route that is gone");
  assert.deepEqual(Object.keys(exceptions).filter(id => !ids.includes(id)), [], "an exception of a route that is gone");
  assert.deepEqual(Object.keys(exceptions).filter(id => id in methods), [], "an exception that has a method");
  assert.deepEqual(Object.entries(exceptions).filter(([, reason]) => reason.trim() === ""), [], "an exception without a reason");
});

for (const operation of operations.filter(({ operationId }) => operationId in methods)) {
  test(`${operation.operationId}: its method sends ${operation.method} ${operation.path}`, async () => {
    const success = Object.keys(operation.responses).find(status => /^2/.test(status)) ?? "200";
    const stream = operation.responses[success]?.content?.["text/event-stream"] !== undefined;
    const reply: Reply = stream
      ? new Response("event: resync\ndata: {}\n\nevent: end\ndata: {}\n\n", {
          headers: { "content-type": "text/event-stream" },
        })
      : success === "204"
        ? empty()
        : json({ items: [], types: [], next: null, version: 1, complete: true, id: "m1", status: "pending", message: {}, created: true }, Number(success), { "cicada-label-filter": "applied", "cicada-paused-filter": "applied" });
    const { cicada, seen } = fake(reply);
    await methods[operation.operationId]?.(cicada);
    const [sent] = seen as [Seen];
    assert.equal(seen.length, 1, "one request");
    const [path = "", query = ""] = sent.path.split("?");
    assert.equal(sent.method, operation.method);
    const template = new RegExp(`^${operation.path.replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\{[^}]+\}/g, "[^/]+")}$`);
    assert.match(path, template);
    const named = (operation.parameters ?? []).filter(parameter => parameter.in === "query").map(parameter => parameter.name);
    for (const name of new URLSearchParams(query).keys()) assert.ok(named.includes(name), `the query parameter ${name}`);
  });
}
