import assert from "node:assert/strict";
import { test } from "node:test";
import { type Change, ConnectionError, NotFoundError, ResponseError, UnauthorizedError } from "../src/index.ts";
import type { ProjectionChange } from "../src/events.ts";
import { readEvents } from "../src/events.ts";
import { fake, hang, json, problem, refused, type Reply, type Seen, settle } from "./fake.ts";

const bytes = (text: string) => new TextEncoder().encode(text);

/** An event stream that gives `chunks`, then ends, breaks off, or stays open until the request is aborted. */
function stream(chunks: string[], then: "end" | "break" | "stay" = "end"): Reply {
  return ({ init }: Seen) => {
    let cut = () => {};
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        init.signal?.addEventListener("abort", () => controller.error(init.signal?.reason));
        cut = () => controller.error(new Error("other side closed"));
      },
      pull(controller) {
        const chunk = chunks.shift();
        if (chunk !== undefined) controller.enqueue(bytes(chunk));
        else if (then === "end") controller.close();
        else if (then === "break") cut();
      },
    }, { highWaterMark: 0 });
    return new Response(body, { headers: { "content-type": "text/event-stream; charset=utf-8" } });
  };
}

/** Reads `count` hints and then breaks out of the loop. */
async function take<T = Change>(changes: AsyncIterable<T>, count: number): Promise<T[]> {
  const taken: T[] = [];
  for await (const change of changes) if (taken.push(change) === count) break;
  return taken;
}

test("the stream is asked for with fetch and the token, and an event cut in two is read whole", async () => {
  const { cicada, seen } = fake(
    stream(["event: res", "ync\ndata: {}\n\n: keep-alive\n\neve", 'nt: changed\ndata: {"address":"coun', 'ter/a"}\n', "\n"], "stay"),
    { token: "secret" },
  );
  assert.deepEqual(await take(cicada.changes({ prefix: "counter/" }), 2), [
    { type: "resync" },
    { type: "changed", address: "counter/a" },
  ]);
  assert.equal(seen[0]?.path, "/changes?prefix=counter%2F");
  assert.equal(seen[0]?.headers["authorization"], "Bearer secret");
  assert.equal(seen[0]?.headers["accept"], "text/event-stream");
  assert.equal(seen[0]?.init.redirect, "manual");
  assert.ok(seen[0]?.init.signal?.aborted, "a break closes the connection");
});

test("it connects again after an end, a broken connection and an outage, and drops the event that was cut", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const cut = 'event: changed\ndata: {"address":"counter/lost"}\n';
  const { cicada, seen } = fake([
    stream(["event: resync\ndata: {}\n\n", cut], "break"),
    refused(),
    problem(503, "store-unavailable"),
    stream(["event: resync\ndata: {}\n\n"]),
    stream(['event: resync\ndata: {}\n\nevent: changed\ndata: {"address":"counter/b"}\n\n'], "stay"),
  ]);
  const taken = take(cicada.changes(), 4);
  // The pauses are 1, 2 and 4 seconds, and 1 again after a hint.
  for (const [pause, requests] of [[1_000, 2], [2_000, 3], [4_000, 4], [1_000, 5]] as const) {
    await settle();
    t.mock.timers.tick(pause - 1);
    await settle();
    assert.equal(seen.length, requests - 1, `not before ${pause} ms`);
    t.mock.timers.tick(1);
    await settle();
    assert.equal(seen.length, requests, `after ${pause} ms`);
  }
  assert.deepEqual(await taken, [
    { type: "resync" },
    { type: "resync" },
    { type: "resync" },
    { type: "changed", address: "counter/b" },
  ]);
});

test("a silent connection is given up after 45 seconds", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { cicada, seen } = fake([stream(["event: resync\ndata: {}\n\n"], "stay"), stream(["event: resync\ndata: {}\n\n"], "stay")]);
  const taken = take(cicada.changes(), 2);
  await settle();
  t.mock.timers.tick(44_999);
  await settle();
  assert.equal(seen[0]?.init.signal?.aborted, false);
  t.mock.timers.tick(1);
  await settle();
  assert.equal(seen[0]?.init.signal?.aborted, true);
  t.mock.timers.tick(1_000);
  assert.deepEqual(await taken, [{ type: "resync" }, { type: "resync" }]);
});

test("a signal ends the loop without an error: before it, while it connects, in a read, in a pause and between two hints", async () => {
  const none = fake(stream([]));
  assert.deepEqual(await Array.fromAsync(none.cicada.changes({ signal: AbortSignal.abort() })), []);
  assert.equal(none.seen.length, 0);
  const connecting = fake(hang).cicada.changes({ signal: AbortSignal.timeout(10) });
  assert.deepEqual(await Array.fromAsync(connecting), []);

  const resync = "event: resync\ndata: {}\n\n";
  for (const reply of [stream([resync], "stay"), stream([resync]), stream([resync + resync + resync], "stay")]) {
    const { cicada, seen } = fake(reply);
    const stop = new AbortController();
    const alive = setTimeout(() => {}, 3_000);
    const got: Change[] = [];
    for await (const change of cicada.changes({ signal: stop.signal })) {
      got.push(change);
      if (got.length === 1) setTimeout(() => stop.abort(), 10);
    }
    clearTimeout(alive);
    assert.ok(got.length >= 1);
    assert.equal(seen.length, 1);
  }
  const { cicada } = fake(stream([resync + resync], "stay"));
  const stop = new AbortController();
  let hints = 0;
  for await (const _ of cicada.changes({ signal: stop.signal })) {
    hints++;
    stop.abort();
  }
  assert.equal(hints, 1, "no hint after the abort");
});

test("the first connection throws, and so does a refusal later", async t => {
  await assert.rejects(take(fake(refused()).cicada.changes(), 1), ConnectionError);
  await assert.rejects(take(fake(hang, { timeoutMs: 20 }).cicada.changes(), 1), {
    name: "ConnectionError",
    message: "GET /changes got no answer: no answer within 20 ms",
  });
  await assert.rejects(take(fake(problem(401, "unauthorized")).cicada.changes(), 1), UnauthorizedError);
  await assert.rejects(take(fake(json({})).cicada.changes(), 1), ResponseError);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const taken = take(fake([stream(["event: resync\ndata: {}\n\n"]), problem(401, "unauthorized")]).cicada.changes(), 2);
  const refusal = assert.rejects(taken, UnauthorizedError);
  await settle();
  t.mock.timers.tick(1_000);
  await refusal;
});

test("an unknown event is skipped, a hint without an address is an error", async () => {
  const { cicada } = fake(stream(["event: new\ndata: 1\n\nevent: resync\ndata: {}\n\n"], "stay"));
  assert.deepEqual(await take(cicada.changes(), 1), [{ type: "resync" }]);
  for (const data of ["{}", "null", "nonsense"]) {
    await assert.rejects(take(fake(stream([`event: changed\ndata: ${data}\n\n`])).cicada.changes(), 1), ResponseError);
  }
});

test("a stream that is not UTF-8 is an error, as an answer is; a character that the end cuts off is not", async () => {
  const latin1 = Uint8Array.of(...bytes('event: changed\ndata: {"address":"a/'), 0xe9, ...bytes('"}\n\n'));
  const answer = new Response(latin1, { headers: { "content-type": "text/event-stream" } });
  await assert.rejects(take(fake(answer).cicada.changes(), 1), (e: unknown) => {
    return e instanceof ResponseError && e.message === "The change stream has text that is not UTF-8";
  });
  const cut = ReadableStream.from([bytes("data: 1\n\ndata: é").slice(0, -1)]) as ReadableStream<Uint8Array>;
  assert.deepEqual(await Array.fromAsync(readEvents(cut, () => setTimeout(() => {}, 0))), [{ type: "", data: "1" }]);
});

test("the parser reads any cut of any line end, and bounds an event", async () => {
  const text = "\ufeffevent: a\r\ndata: 1\r\ndata:2 é\r\n\r\nevent: b\rdata\r\rid: 7\ndata: 3\n\nevent: none\n\ndata: cut";
  const expected = [
    { type: "a", data: "1\n2 é" },
    { type: "b", data: "" },
    { type: "", data: "3" },
  ];
  const whole = bytes(text);
  const events = (chunks: Uint8Array[]) =>
    Array.fromAsync(readEvents(ReadableStream.from(chunks) as ReadableStream<Uint8Array>, () => setTimeout(() => {}, 0)));
  for (let cut = 0; cut <= whole.length; cut++) {
    assert.deepEqual(await events([whole.slice(0, cut), whole.slice(cut)]), expected, `cut at ${cut}`);
  }
  assert.deepEqual(await events(Array.from(whole, byte => Uint8Array.of(byte))), expected);
  await assert.rejects(events([bytes(`data: ${"x".repeat(70_000)}`)]), ResponseError);
  await assert.rejects(events([bytes(`data: ${"x".repeat(40_000)}\n`), bytes(`data: ${"x".repeat(40_000)}\n`)]), ResponseError);
});

test("the changes of a projection are read from its own stream, by their source, and connect again as those of actors do", async t => {
  const { cicada, seen } = fake(
    [
      stream(['event: resync\ndata: {}\n\nevent: changed\ndata: {"source":"repo/a"}\n\n']),
      stream(["event: resync\ndata: {}\n\n"], "stay"),
    ],
    { token: "secret" },
  );
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const taken = take<ProjectionChange>(cicada.projections.changes("code findings"), 3);
  await settle();
  t.mock.timers.tick(1_000);
  assert.deepEqual(await taken, [{ type: "resync" }, { type: "changed", source: "repo/a" }, { type: "resync" }]);
  assert.deepEqual(seen.map(s => s.path), ["/projections/code%20findings/changes", "/projections/code%20findings/changes"]);
  assert.equal(seen[0]?.headers["authorization"], "Bearer secret");
  assert.equal(seen[0]?.headers["accept"], "text/event-stream");
});

test("a projection the node does not declare is an error at the first connection, and a hint without a source is one", async () => {
  await assert.rejects(take(fake(problem(404, "no-such-projection")).cicada.projections.changes("x"), 1), NotFoundError);
  // The hint of an actor's stream names an address, which a projection's does not.
  for (const data of ["{}", '{"address":"a/b"}', "nonsense"]) {
    await assert.rejects(
      take(fake(stream([`event: changed\ndata: ${data}\n\n`])).cicada.projections.changes("x"), 1),
      ResponseError,
    );
  }
  const { cicada } = fake(stream(["event: resync\ndata: {}\n\n"], "stay"));
  const controller = new AbortController();
  const hints = cicada.projections.changes("x", { signal: controller.signal });
  for await (const hint of hints) {
    assert.deepEqual(hint, { type: "resync" });
    controller.abort();
  }
});
