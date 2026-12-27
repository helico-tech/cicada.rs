import assert from "node:assert/strict";
import { test } from "node:test";
import { ConnectionError, InvalidError, NotFoundError, UnavailableError } from "../src/index.ts";
import { bytes, fake, hang, json, problem, type Seen } from "./fake.ts";

// The stored files of a container job: their list, and one of them with its body left to the caller.

const report = { path: "/out/report.txt", size: 8, mode: 420 };

test("files gives the list, and null when nothing is there of the job", async () => {
  const list = { items: [report], complete: true, stored: true };
  const { cicada, seen } = fake([json(list), problem(404, "no-such-instance"), problem(404, "no-such-type")]);
  assert.deepEqual(await cicada.containers.files("ci.build/a"), list);
  assert.equal(await cicada.containers.files("ci.build/a"), null);
  await assert.rejects(cicada.containers.files("ci.build/a"), NotFoundError);
  assert.equal(seen[0]?.path, "/containers/ci.build/a/files");
});

test("download gives the bytes as they are, and the path as one parameter", async () => {
  const contents = new Uint8Array([0, 255, 10]);
  const { cicada, seen } = fake(new Response(contents), { token: "secret" });
  const file = await cicada.containers.download("ci.build/a", "/out/a&b é.bin");
  assert.deepEqual(new Uint8Array((await file?.arrayBuffer()) ?? []), contents);
  assert.equal(seen[0]?.path, "/containers/ci.build/a/files/content?path=%2Fout%2Fa%26b+%C3%A9.bin");
  assert.equal(seen[0]?.headers.authorization, "Bearer secret");
});

test("download gives null for a file or a job that is not there, and rejects with every other problem", async () => {
  const { cicada, seen } = fake([
    problem(404, "no-such-file"),
    problem(404, "no-such-instance"),
    problem(404, "no-such-type"),
    problem(400, "bad-request"),
    problem(503, "output-store-unavailable"),
  ]);
  const download = (path = "/out/a") => cicada.containers.download("ci.build/a", path);
  assert.equal(await download(), null);
  assert.equal(await download(), null);
  await assert.rejects(download(), NotFoundError);
  await assert.rejects(download(""), InvalidError);
  await assert.rejects(download(), UnavailableError);
  assert.match(seen[3]?.path ?? "", /\?path=$/, "the node refuses an empty path");
});

/** A file that begins with `one`; its next part comes when the test calls `more`. */
function slow() {
  let more = () => {};
  const reply = ({ init }: Seen) =>
    new Response(
      new ReadableStream({
        start(body) {
          body.enqueue(bytes("one"));
          init.signal?.addEventListener("abort", () => body.error(init.signal?.reason));
          more = () => {
            body.enqueue(bytes("two"));
            body.close();
          };
        },
      }),
    );
  return { reply, more: () => more() };
}

test("the time limit is for the start of a file, not for its contents", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { reply, more } = slow();
  const { cicada } = fake(reply, { timeoutMs: 50 });
  const file = await cicada.containers.download("ci.build/a", "/out/a");
  t.mock.timers.tick(60_000);
  more();
  assert.equal(await file?.text(), "onetwo");
});

test("a file that does not start in time is a ConnectionError", async () => {
  const { cicada } = fake(hang, { timeoutMs: 50 });
  const late = { name: ConnectionError.name, message: /nothing came within 50 ms/ };
  await assert.rejects(cicada.containers.download("ci.build/a", "/out/a"), late);
});

test("the signal of the caller ends a download before its start and while its body is read", async () => {
  const { cicada } = fake([hang, slow().reply]);
  const stop = new Error("enough");
  const waiting = cicada.containers.download("ci.build/a", "/out/a", { signal: AbortSignal.abort(stop) });
  await assert.rejects(waiting, stop);
  const controller = new AbortController();
  const first = cicada.containers.download("ci.build/a", "/out/a", { signal: controller.signal });
  controller.abort(stop);
  await assert.rejects(first, stop);
  const later = new AbortController();
  const file = await cicada.containers.download("ci.build/a", "/out/a", { signal: later.signal });
  later.abort(stop);
  await assert.rejects(file?.text() ?? Promise.resolve(), stop);
});
