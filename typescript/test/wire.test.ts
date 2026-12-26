import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";

const root = new URL("../", import.meta.url);

test("wire.gen.ts and actors.gen.ts are what docs/ generates", () => {
  // The script's own command, so that the check and the generator cannot differ in their flags.
  const done = spawnSync("npm", ["run", "--silent", "gen", "--", "--check"], { cwd: root, encoding: "utf8" });
  assert.equal(
    done.status,
    0,
    `a generated file is not what docs/openapi.json and docs/reference/contracts generate; rewrite it with \`npm run gen\` in typescript/\n${done.error ?? done.stderr}`,
  );
});
