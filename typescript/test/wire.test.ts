import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";

const root = new URL("../", import.meta.url);

test("wire.gen.ts and wire-flows.gen.ts are what docs/openapi.json and docs/openapi-flows.json generate", () => {
  // The script's own command, so that the check and the generator cannot differ in their flags.
  const done = spawnSync("npm", ["run", "--silent", "gen", "--", "--check"], { cwd: root, encoding: "utf8" });
  assert.equal(
    done.status,
    0,
    `src/wire.gen.ts or src/wire-flows.gen.ts is not what docs/openapi.json or docs/openapi-flows.json generates; rewrite them with \`npm run gen\` in typescript/\n${done.error ?? done.stderr}`,
  );
});
