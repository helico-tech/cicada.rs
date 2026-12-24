import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { version } from "../src/index.ts";

const read = (path: string): string => readFileSync(new URL(path, import.meta.url), "utf8");

test("the package has the version of the workspace", () => {
  const [, workspace] = /^\[workspace\.package\]\nversion = "([^"]+)"$/m.exec(read("../../Cargo.toml")) ?? [];
  assert.ok(workspace, "no version under [workspace.package] in Cargo.toml");
  const lock = JSON.parse(read("../package-lock.json"));
  assert.deepEqual(
    {
      "package.json": JSON.parse(read("../package.json")).version,
      "package-lock.json": lock.version,
      "package-lock.json, packages": lock.packages[""].version,
      "src/version.ts": version,
    },
    {
      "package.json": workspace,
      "package-lock.json": workspace,
      "package-lock.json, packages": workspace,
      "src/version.ts": workspace,
    },
    `set the version with \`npm version ${workspace} --no-git-tag-version\` in typescript/`,
  );
});
