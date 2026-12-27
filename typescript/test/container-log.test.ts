import assert from "node:assert/strict";
import { test } from "node:test";
import { ConnectionError, NotFoundError, ResponseError, type wire } from "../src/index.ts";
import { fake, problem, refused, type Reply, settle, stream } from "./fake.ts";

// The stream of a log: one that a node breaks goes on after the last line, at this node or at another one.

const source = (from: string) => `event: source\ndata: ${JSON.stringify({ source: from, pinnedTo: null })}\n\n`;
const line = (text: string, position: string | null) =>
  `event: line\ndata: ${JSON.stringify({ text, stream: position && "out", time: null, position })}\n` +
  `${position ? `id: ${position}\n` : ""}\n`;
const failed = 'event: failed\ndata: {"message":"the output store failed"}\n\n';
const end = 'event: end\ndata: {"status":"succeeded","cut":false}\n\n';

/** Reads `lines` to their end: the texts, and what the generator returns. */
async function read(lines: AsyncGenerator<wire.ContainerLogLine, unknown>) {
  const texts: string[] = [];
  for (;;) {
    const { done, value } = await lines.next();
    if (done) return { texts, returned: value };
    texts.push(value.text);
  }
}

test("a stream that ends, breaks off or fails goes on after the last line, and none comes twice", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const long = "\u0001".repeat(16 * 1024); // six times as long in JSON
  const { cicada, seen } = fake([
    stream([source("container"), line("one", "1.100:1"), line(long, "2.100:2")]),
    stream([source("store"), line("three", "3."), line("lost", "4.101:1").slice(0, -1)], "break"),
    refused(),
    stream([source("store"), failed]),
    stream([source("store"), "event: later\ndata: 1\n\n", line("four", "4.101:1"), end]),
  ]);
  const reading = read(cicada.containers.followLog("ci.build/a", { tail: 5 }));
  // 1 s after each connection that worked, and longer each time after those that did not.
  for (const wait of [1_000, 1_000, 2_000, 4_000]) {
    await settle();
    t.mock.timers.tick(wait);
  }
  const returned = { status: "succeeded", cut: false };
  assert.deepEqual(await reading, { texts: ["one", long, "three", "four"], returned });
  assert.deepEqual(
    seen.map(({ path }) => path.replace("/containers/ci.build/a/log/stream", "")),
    ["?tail=5", "?cursor=2.100%3A2", "?cursor=3.", "?cursor=3.", "?cursor=3."],
  );
});

test("the tail in a job's end has no positions, and a new connection repeats no line of it", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const tail = [source("tail"), line("one", null), line("two", null)];
  const { cicada } = fake([stream(tail.slice(0, 2)), stream([...tail, end])]);
  const reading = read(cicada.containers.followLog("ci.build/a"));
  await settle();
  t.mock.timers.tick(1_000);
  assert.deepEqual((await reading).texts, ["one", "two"]);
});

test("a stream that is lost before its first line goes on from there, and asks for no tail again", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const waiting = 'event: source\ndata: {"source":"none","pinnedTo":null,"position":"0."}\nid: 0.\n\n';
  const { cicada, seen } = fake([
    stream([waiting]),
    stream([source("container"), line("one", "1.100:1"), line("two", "2.100:2"), end]),
  ]);
  const reading = read(cicada.containers.followLog("ci.build/a", { tail: 1 }));
  await settle();
  t.mock.timers.tick(1_000);
  assert.deepEqual((await reading).texts, ["one", "two"]);
  assert.deepEqual(seen.map(({ path }) => path.split("?")[1]), ["tail=1", "cursor=0."]);
});

test("a node that gave new lines before it failed is asked again after 1 second", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const texts = ["1", "2", "3", "4"];
  const { cicada } = fake([
    ...texts.map(text => stream([source("store"), line(text, `${text}.`), failed])),
    stream([source("store"), end]),
  ]);
  const reading = read(cicada.containers.followLog("ci.build/a"));
  for (const _ of texts) {
    await settle();
    t.mock.timers.tick(1_000);
  }
  assert.deepEqual((await reading).texts, texts);
});

test("the first connection says what is wrong, and a signal ends the reading", async () => {
  const first = (reply: Reply) => read(fake(reply).cicada.containers.followLog("ci.build/a"));
  await assert.rejects(first(refused()), ConnectionError);
  await assert.rejects(first(problem(404, "no-such-instance")), NotFoundError);
  await assert.rejects(first(stream(["event: line\ndata: 1\n\n"])), ResponseError);
  const stop = new AbortController();
  const { cicada } = fake(stream([source("container"), line("one", "1.100:1")], "stay"));
  const texts: string[] = [];
  for await (const { text } of cicada.containers.followLog("ci.build/a", { signal: stop.signal })) {
    texts.push(text);
    stop.abort();
  }
  assert.deepEqual(texts, ["one"]);
});
