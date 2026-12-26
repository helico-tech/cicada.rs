import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import * as generated from "../src/actors.gen.ts";
import * as actors from "../src/actors.ts";
import { DeadLetters, Permits } from "../src/actors.ts";
import { Cicada } from "../src/index.ts";
import { startDevNode } from "../src/testing.ts";

// Needs the binary of the stock server, as testing-node.test.ts says.
const bin = process.env.CICADA_SERVER_BIN || "cicada-server";
const found = !spawnSync(bin, ["--version"]).error;
const real = { skip: found ? false : "set CICADA_SERVER_BIN to the binary of cicada-server", timeout: 60_000 };

test("every generated reference has its name in the package", () => {
  assert.deepEqual(new Set(Object.values(actors)), new Set(Object.values(generated)), "add the new one to src/actors.ts");
  assert.deepEqual(Permits("builds"), { type: "cicada.permits", key: "builds" });
});

/** A script of an operator, whose names and payloads the compiler checks (`npm run check`). */
async function resize(cicada: Cicada): Promise<Permits.State | null> {
  const pool = Permits("builds");
  await cicada.create(pool, { capacity: 0, maxWaiting: 10 });
  // @ts-expect-error: a pool needs its capacity
  const wrong: Permits.State = { maxWaiting: 10 };
  // @ts-expect-error: the capacity is a number
  const text = () => cicada.send(pool, "Resize", { capacity: "4" });
  // @ts-expect-error: Resize needs its payload
  const none = () => cicada.send(pool, "Resize");
  // @ts-expect-error: no such message
  const other = () => cicada.send(pool, "Rezise", { capacity: 4 });
  void [wrong, text, none, other];

  const outcome = await cicada.sendAndWait(pool, "Resize", { capacity: 4 }, { timeoutMs: 10_000 });
  assert.equal(outcome?.status, "done", outcome?.error ?? "");
  const state = await cicada.state(pool);
  const since: (string | null | undefined)[] | undefined = state?.waiting?.map(request => request.since);
  assert.deepEqual(since, []);
  return state;
}

test("a script resizes a permit pool and clears the dead letters", real, async () => {
  await using node = await startDevNode();
  const cicada = new Cicada(node.url);
  assert.equal((await resize(cicada))?.capacity, 4);
  const letters = DeadLetters("_");
  await cicada.create(letters, {});
  for (const payload of [{ before: "2026-12-26T00:00:00Z" }, {}]) {
    assert.equal((await cicada.sendAndWait(letters, "DiscardAll", payload, { timeoutMs: 10_000 }))?.status, "done");
  }
});
