// The calls of a worker over `node:http` (ADR 0145): Bun runs at most 256 requests of `fetch` at once in a process, and
// a worker that waited for its own lease calls behind the slow calls of its handlers would lose its leases.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer, globalAgent } from "node:http";
import { type AddressInfo, createServer as createTcpServer, type Socket } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { promisify } from "node:util";
import { ApiError, ConnectionError } from "../src/errors.ts";
import { HttpTurnSource, requestFetch } from "../src/worker/source.ts";

const SOURCE = JSON.stringify(new URL("../src/worker/source.ts", import.meta.url).href);

/** A server that sends `answer` as it is, and leaves the connection open unless `end` says otherwise. */
async function raw(t: TestContext, answer: string, end = false) {
  const open = new Set<Socket>();
  const server = createTcpServer(socket => {
    open.add(socket);
    socket.on("error", () => {});
    socket.once("data", () => (end ? socket.end(answer, "latin1") : socket.write(answer, "latin1")));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => {
    for (const socket of open) socket.destroy();
    server.close();
  });
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

/** What `types()` over `requestFetch` rejects with, or `"pending"` when it does not end long after its time limit. */
async function failure(url: string, timeoutMs = 1_000): Promise<unknown> {
  const call = new HttpTurnSource(url, { fetch: requestFetch, timeoutMs }).types();
  const late = new Promise(resolve => setTimeout(resolve, timeoutMs + 2_000, "pending").unref());
  return Promise.race([call.catch((error: unknown) => error), late]);
}

/** What a program prints, run by the runtime of this test in a process of its own. */
async function run(t: TestContext, code: string, env: Record<string, string> = {}): Promise<string> {
  const folder = await mkdtemp(join(tmpdir(), "cicada-worker-http-"));
  t.after(() => rm(folder, { recursive: true }));
  await writeFile(join(folder, "program.mjs"), code);
  const { HTTP_PROXY, HTTPS_PROXY, NO_PROXY, http_proxy, https_proxy, no_proxy, ...clean } = process.env;
  const settings = { env: { ...clean, ...env }, timeout: 20_000 };
  return (await promisify(execFile)(process.execPath, [join(folder, "program.mjs")], settings)).stdout.trim();
}

/** A server that answers `/types` at once, `/hold` after 20 seconds or when the test ends, and the rest as told. */
async function serve(t: TestContext) {
  const held = new Set<() => void>();
  const server = createServer((request, response) => {
    const path = request.url ?? "/";
    if (path === "/types") {
      response.writeHead(200, { "content-type": "application/json" }).end('{"items":[],"replacesContracts":false}');
    } else if (path === "/hold") {
      const end = () => response.end("late");
      held.add(end);
      setTimeout(end, 20_000).unref();
    } else if (path === "/none") {
      response.writeHead(204).end();
    } else if (path === "/echo") {
      const parts: Buffer[] = [];
      request.on("data", (part: Buffer) => parts.push(part));
      request.on("end", () => {
        response.writeHead(409, "Conflict Here", { "x-method": request.method ?? "", "set-cookie": ["a=1", "b=2"] });
        response.end(Buffer.concat(parts));
      });
    }
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => {
    for (const end of held) end();
    server.close();
    server.closeAllConnections();
  });
  return `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
}

test("requestFetch answers as fetch does: status, headers, text and a body of no content", async t => {
  const url = await serve(t);
  const echoed = await requestFetch(`${url}/echo`, { method: "POST", headers: { "x-in": "1" }, body: '{"a":"é"}' });
  assert.deepEqual([echoed.status, echoed.statusText, echoed.headers.get("x-method")], [409, "Conflict Here", "POST"]);
  assert.deepEqual(echoed.headers.getSetCookie(), ["a=1", "b=2"]);
  assert.equal(await echoed.text(), '{"a":"é"}');
  const none = await requestFetch(`${url}/none`, { method: "GET" });
  assert.deepEqual([none.status, none.body, await none.text()], [204, null, ""]);
});

test("requestFetch fails when the node is not there, and when its signal aborts", async t => {
  const url = await serve(t);
  const refused = await requestFetch("http://127.0.0.1:1/types").catch((e: unknown) => e);
  assert.ok(refused instanceof Error && /ECONNREFUSED|connect/i.test(refused.message), String(refused));
  const stop = new AbortController();
  setTimeout(() => stop.abort(new Error("enough")), 50);
  await assert.rejects(requestFetch(`${url}/hold`, { signal: stop.signal }));
  await assert.rejects(requestFetch(`${url}/hold`, { signal: AbortSignal.abort() }));
});

test("a worker's own call does not wait behind 300 slow calls of fetch", async t => {
  const url = await serve(t);
  const stop = new AbortController();
  t.after(() => stop.abort());
  const slow = Array.from({ length: 300 }, () => fetch(`${url}/hold`, { signal: stop.signal }).catch(() => {}));
  await new Promise(resolve => setTimeout(resolve, 200));
  const start = performance.now();
  const types = await new HttpTurnSource(url).types();
  assert.deepEqual(types, { types: [], replacesContracts: false });
  assert.ok(performance.now() - start < 2_000, `it took ${Math.round(performance.now() - start)} ms`);
  stop.abort();
  await Promise.all(slow);
});

test("a status that no Response can be made with is an ApiError, as with fetch", async t => {
  const url = await raw(t, "HTTP/1.1 999 Denied\r\ncontent-length: 2\r\n\r\nno");
  const error = await failure(url);
  assert.ok(error instanceof ApiError, String(error));
  assert.deepEqual([error.status, error.problem.title], [999, "Denied"]);
});

test("an answer that ends in no way of HTTP is a ConnectionError, before the time limit", async t => {
  const answers = {
    upgrade: "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: x\r\n\r\n",
    "half a body": "HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\n{",
    "no answer": "",
    "no HTTP": "what?\r\n\r\n",
  };
  for (const [name, answer] of Object.entries(answers)) {
    const url = await raw(t, answer, name !== "upgrade");
    const start = performance.now();
    const error = await failure(url, 5_000);
    assert.ok(error instanceof ConnectionError, `${name}: ${error}`);
    assert.ok(performance.now() - start < 4_000, `${name} waited for the time limit`);
  }
});

test("an answer without a length ends with its connection", async t => {
  const url = await raw(t, 'HTTP/1.1 200 OK\r\n\r\n{"items":[],"replacesContracts":true}', true);
  const types = await new HttpTurnSource(url, { fetch: requestFetch }).types();
  assert.deepEqual(types, { types: [], replacesContracts: true });
});

test("the time limit ends a call in the middle of its answer", async t => {
  const url = await raw(t, "HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\n{");
  const error = await failure(url, 200);
  assert.ok(error instanceof ConnectionError, String(error));
});

test("the calls do not wait in the global agent of the program, and end with their signal", async t => {
  const url = await serve(t);
  const before = globalAgent.maxSockets;
  globalAgent.maxSockets = 1;
  t.after(() => {
    globalAgent.maxSockets = before;
  });
  const stop = new AbortController();
  const why = new Error("enough");
  const held = [1, 2, 3].map(() => requestFetch(`${url}/hold`, { signal: stop.signal }).catch((e: unknown) => e));
  const types = await failure(url);
  assert.deepEqual(types, { types: [], replacesContracts: false });
  stop.abort(why);
  const late = new Promise(resolve => setTimeout(resolve, 2_000, "pending").unref());
  assert.deepEqual(await Promise.race([Promise.all(held), late]), [why, why, why]);
});

test("a call asks for an answer that is not compressed", async t => {
  const server = createServer((request, response) => response.end(request.headers["accept-encoding"]));
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  const answer = await requestFetch(`http://127.0.0.1:${(server.address() as AddressInfo).port}`);
  assert.equal(await answer.text(), "identity");
});

test("a fetch that the program replaced before the import is the one a worker uses", async t => {
  const own = `const own = globalThis.fetch;
    const wrapped = (...args) => { calls++; return own(...args); };
    async function fetch(...args) { calls++; return own(...args); }`;
  const ways = {
    "a function": "wrapped",
    "a function with what fetch has": "Object.assign(wrapped, own)",
    "a bound function": "fetch.bind(null)",
    "a Proxy": "new Proxy(own, { apply(target, self, args) { calls++; return target.apply(self, args); } })",
  };
  const url = await serve(t);
  for (const [name, way] of Object.entries(ways)) {
    const out = await run(
      t,
      `let calls = 0;
      ${own}
      globalThis.fetch = ${way};
      const { HttpTurnSource } = await import(${SOURCE});
      await new HttpTurnSource(${JSON.stringify(url)}).types();
      console.log(calls);
      process.exit();`,
    );
    assert.equal(out, "1", name);
  }
});

test("a spy on the global fetch sees the call of a worker", async t => {
  const url = await serve(t);
  const own = globalThis.fetch;
  t.after(() => {
    globalThis.fetch = own;
  });
  // A mock of `bun:test` looks like the function that it wraps. Not a literal, as Node and tsc do not know the module.
  const kit = "bun:test";
  const mock: (inner: typeof fetch) => typeof fetch = process.versions["bun"]
    ? (await import(kit)).mock
    : (inner: typeof fetch) => t.mock.fn(inner);
  const spy = mock(own);
  globalThis.fetch = spy;
  await new HttpTurnSource(url).types();
  assert.equal((spy as unknown as { mock: { calls: unknown[] } }).mock.calls.length, 1);
});

test("the calls go through the proxy of the environment, but for the hosts of NO_PROXY", async t => {
  const url = await serve(t);
  const seen: string[] = [];
  const proxy = createServer((request, response) => {
    seen.push(`${request.method} ${request.url}`);
    response.writeHead(200, { "content-type": "application/json" }).end('{"items":[],"replacesContracts":true}');
  });
  // Enough for https: the proxy is asked for a tunnel, and refuses it.
  proxy.on("connect", (request, socket) => {
    seen.push(`${request.method} ${request.url}`);
    socket.end("HTTP/1.1 502 Bad Gateway\r\n\r\n");
  });
  proxy.listen(0, "127.0.0.1");
  await once(proxy, "listening");
  t.after(() => {
    proxy.close();
    proxy.closeAllConnections();
  });
  const at = `http://127.0.0.1:${(proxy.address() as AddressInfo).port}`;
  const code = `import { HttpTurnSource, requestFetch } from ${SOURCE};
    const types = url => new HttpTurnSource(url, { fetch: requestFetch, timeoutMs: 5000 }).types();
    const { replacesContracts } = await types(${JSON.stringify(url)});
    const tunnel = await types("https://127.0.0.1:1").catch(error => error.name);
    console.log(replacesContracts, tunnel);
    process.exit();`;
  assert.equal(await run(t, code, { HTTP_PROXY: at, HTTPS_PROXY: at }), "true ConnectionError");
  assert.deepEqual(seen, [`GET ${url}/types`, "CONNECT 127.0.0.1:1"]);
  assert.equal(await run(t, code, { HTTP_PROXY: at, HTTPS_PROXY: at, NO_PROXY: "127.0.0.1" }), "false ConnectionError");
  assert.equal(seen.length, 2, "a call to a host of NO_PROXY went to the proxy");
});
