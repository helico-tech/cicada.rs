import assert from "node:assert/strict";
import { test } from "node:test";
import {
  ConflictError,
  ConnectionError,
  NotFoundError,
  ResponseError,
  type RunRequest,
  type TranscriptEvent,
} from "../src/index.ts";
import { empty, fake, json, problem, refused, type Reply, settle, stream } from "./fake.ts";

// The calls of an agent run beside those of a flow: its transcript, its files and its stop.

const event = (seq: number, body: Record<string, unknown> = { kind: "progress", text: `line ${seq}`, stream: "out" }) =>
  `id: ${seq}\nevent: event\ndata: ${JSON.stringify({ seq, time: "2026-12-12T10:00:00.000Z", ...body })}\n\n`;
const end = (data = "{}") => `event: end\ndata: ${data}\n\n`;
const failed = 'event: failed\ndata: {"message":"the output store failed; see the node\'s log"}\n\n';
const notStarted = () => problem(409, "agent-run-not-started");

/** Reads `events` to their end: what they gave, and what the generator returns. */
async function read(events: AsyncGenerator<TranscriptEvent, unknown>) {
  const given: TranscriptEvent[] = [];
  for (;;) {
    const { done, value } = await events.next();
    if (done) return { given, returned: value };
    given.push(value);
  }
}

test("a run is a flow run of cicada.agent-run, and starts, reads and ends as one", async () => {
  const request: RunRequest = {
    author: { id: "app" },
    spec: { image: "scanner", prompt: "", harness: { kind: "command", argv: ["scan"] } },
  };
  const output = { outcome: "completed", outputs: "agent-1" };
  const { cicada, seen } = fake([
    json({ run: "cicada.agent-run/scan-42", created: true }, 201),
    json({ status: "done", retries: 0, startedAt: "2026-12-12T10:00:00Z", output }),
  ]);
  const run = cicada.agentRun("scan-42");
  assert.equal(run.address, "cicada.agent-run/scan-42");
  await run.start(request);
  const outcome = await run.result({ timeoutMs: 0 });
  assert.deepEqual(outcome, { status: "done", output });
  assert.deepEqual(
    seen.map(({ method, path }) => `${method} ${path.split("?")[0]}`),
    ["PUT /flows/cicada.agent-run/scan-42", "GET /flows/cicada.agent-run/scan-42"],
  );
  assert.deepEqual(JSON.parse(seen[0]?.body ?? ""), { input: request });
});

test("the transcript gives each event once, and ends with the run", async () => {
  const { cicada, seen } = fake(
    stream([event(1), 'event: notice\ndata: {"message":"cut"}\n\n', ": keep-alive\n\n", event(2), end()]),
  );
  const { given, returned } = await read(cicada.agentRun("a b").transcript());
  assert.deepEqual(given.map(({ seq }) => seq), [1, 2]);
  assert.deepEqual(returned, { cut: false });
  assert.equal(seen.length, 1);
  assert.equal(seen[0]?.path, "/agent-runs/cicada.agent-run/a%20b/transcript?from=1");
  assert.equal(seen[0]?.headers.accept, "text/event-stream");
});

test("a transcript that is cut says so", async () => {
  const { cicada } = fake(stream([event(1), end('{"cut":true}')]));
  assert.deepEqual((await read(cicada.agentRun("a").transcript({ from: 1 }))).returned, { cut: true });
});

test("an event of a kind that is not known reaches the program, and the reading goes on", async () => {
  const strange = { kind: "hologram", frames: [1, { deep: true }], text: "later" };
  const { cicada } = fake(
    stream([event(1), event(2, strange), "event: later\ndata: {}\n\n", event(3, { kind: "ended", exitCode: 0 }), end()]),
  );
  const { given } = await read(cicada.agentRun("a").transcript());
  assert.deepEqual(given.map(({ kind }) => kind), ["progress", "hologram", "ended"]);
  assert.deepEqual(given[1], { seq: 2, time: "2026-12-12T10:00:00.000Z", ...strange });
  const known = given[2];
  if (known?.kind === "ended") assert.equal(known.exitCode, 0);
});

test("a transcript that is lost goes on after the last event, at this node or at another one", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { cicada, seen } = fake([
    stream([event(1), event(2)], "break"),
    refused(),
    stream([event(2), event(3), failed]),
    stream([event(4), end()]),
  ]);
  const reading = read(cicada.agentRun("a").transcript());
  // 1 s after a connection that worked, and longer after each that did not.
  for (const wait of [1_000, 2_000, 1_000]) {
    await settle();
    t.mock.timers.tick(wait);
  }
  assert.deepEqual((await reading).given.map(({ seq }) => seq), [1, 2, 3, 4]);
  assert.deepEqual(seen.map(({ path }) => path.split("?")[1]), ["from=1", "from=3", "from=3", "from=4"]);
});

test("the first connection says what is wrong, and a signal ends the reading", async () => {
  const first = (reply: Reply) => read(fake(reply).cicada.agentRun("a").transcript());
  await assert.rejects(first(refused()), ConnectionError);
  await assert.rejects(first(problem(404, "no-such-instance")), NotFoundError);
  await assert.rejects(first(stream(["event: event\ndata: 1\n\n"])), ResponseError);
  await assert.rejects(first(stream(['event: event\ndata: {"kind":"x"}\n\n'])), ResponseError);
  assert.throws(() => fake(refused()).cicada.agentRun("a").transcript({ from: 0 }), TypeError);
  const stop = new AbortController();
  const { cicada } = fake(stream([event(1)], "stay"));
  const seqs: number[] = [];
  for await (const { seq } of cicada.agentRun("a").transcript({ from: 1, signal: stop.signal })) {
    seqs.push(seq);
    stop.abort();
  }
  assert.deepEqual(seqs, [1]);
});

test("the transcript starts where it is asked to", async () => {
  const { cicada, seen } = fake(stream([event(7), end()]));
  assert.deepEqual((await read(cicada.agentRun("a").transcript({ from: 7 }))).given.length, 1);
  assert.equal(seen[0]?.path.split("?")[1], "from=7");
});

test("files gives the list, and null for a run that is not there", async () => {
  const list = { items: [{ path: "report.json", size: 8 }], complete: true };
  const { cicada, seen } = fake([json(list), problem(404, "no-such-instance"), problem(404, "no-such-type")]);
  assert.deepEqual(await cicada.agentRun("a").files(), list);
  assert.equal(await cicada.agentRun("a").files(), null);
  await assert.rejects(cicada.agentRun("a").files(), NotFoundError);
  assert.equal(seen[0]?.path, "/agent-runs/cicada.agent-run/a/files");
});

test("download gives the bytes as they are, and null for a file or a run that is not there", async () => {
  const contents = new Uint8Array([0, 255, 10]);
  const { cicada, seen } = fake([new Response(contents), problem(404, "no-such-file"), problem(404, "no-such-instance")]);
  const run = cicada.agentRun("a");
  assert.deepEqual(new Uint8Array((await (await run.download("data/a&b.bin"))?.arrayBuffer()) ?? []), contents);
  assert.equal(await run.download("nope.txt"), null);
  assert.equal(await run.download("report.json"), null);
  assert.equal(seen[0]?.path, "/agent-runs/cicada.agent-run/a/files/content?path=data%2Fa%26b.bin");
});

test("stop is one request, and a run that has ended is no error", async () => {
  const { cicada, seen } = fake(empty());
  await cicada.agentRun("a").stop();
  assert.equal(`${seen[0]?.method} ${seen[0]?.path}`, "POST /agent-runs/cicada.agent-run/a/stop");
  assert.equal(seen.length, 1);
});

test("stop tries again while the run has no container, and then names cancel", async () => {
  const { cicada, seen } = fake([notStarted(), notStarted(), empty()]);
  await cicada.agentRun("a").stop();
  assert.equal(seen.length, 3);

  const waiting = fake(notStarted());
  const error = await waiting.cicada.agentRun("a").stop({ timeoutMs: 300 }).catch((error: unknown) => error);
  assert.ok(error instanceof ConflictError);
  assert.match(error.problem.detail ?? "", /cancel\(\)/);
  assert.equal(error.problem.type, "urn:cicada:problem:agent-run-not-started");
  assert.ok(waiting.seen.length >= 2);
});

test("stop does not try again for other problems, and a signal ends it", async () => {
  const missing = fake(problem(404, "no-such-instance"));
  await assert.rejects(missing.cicada.agentRun("a").stop(), NotFoundError);
  assert.equal(missing.seen.length, 1);
  const forbidden = fake(problem(409, "state-version-changed"));
  await assert.rejects(forbidden.cicada.agentRun("a").stop(), ConflictError);
  assert.equal(forbidden.seen.length, 1);
  const stop = new AbortController();
  const { cicada } = fake(notStarted());
  const stopping = cicada.agentRun("a").stop({ signal: stop.signal });
  await settle();
  stop.abort(new Error("enough"));
  await assert.rejects(stopping, /enough/);
});

test("an event of 4 MiB in pieces of 16 KiB is read whole, and the events around it", async () => {
  const text = "é".repeat(4 * 1024 * 1024 / 2);
  const long = event(2, { kind: "toolResult", output: text, isError: false });
  const pieces = Array.from({ length: Math.ceil(long.length / 16_384) }, (_, i) => long.slice(i * 16_384, (i + 1) * 16_384));
  const { cicada } = fake(stream([event(1), ...pieces, event(3), end()]));
  const started = performance.now();
  const { given, returned } = await read(cicada.agentRun("a").transcript());
  assert.deepEqual(given.map(({ seq }) => seq), [1, 2, 3]);
  const second = given[1];
  assert.equal(second?.kind === "toolResult" ? (second.output as string).length : -1, text.length);
  assert.deepEqual(returned, { cut: false });
  // A quadratic read of such an event takes seconds.
  assert.ok(performance.now() - started < 2_000, `${performance.now() - started} ms`);
});

test("an event over the longest that a node sends is a ResponseError", async () => {
  const piece = `data: ${"x".repeat(1024 * 1024)}`;
  const chunks = ["event: event\n", ...Array.from({ length: 34 }, () => piece)];
  await assert.rejects(read(fake(stream(chunks)).cicada.agentRun("a").transcript()), ResponseError);
});
