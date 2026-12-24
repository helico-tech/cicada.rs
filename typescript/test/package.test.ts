import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { version } from "../src/index.ts";

const root = fileURLToPath(new URL("../", import.meta.url));

test("the packed package holds what a user needs, and a project can use it", t => {
  const project = mkdtempSync(join(tmpdir(), "cicada-pack-"));
  t.after(() => rmSync(project, { recursive: true, force: true }));
  // Packing builds dist/ first (prepack).
  const packed = execFileSync("npm", ["pack", "--json", "--pack-destination", project], { cwd: root, encoding: "utf8" });
  const [archive] = JSON.parse(packed) as [{ filename: string; files: { path: string }[] }];
  assert.deepEqual(archive.files.map(file => file.path).sort(), [
    ...[
      "address",
      "client",
      "duration",
      "errors",
      "events",
      "http",
      "index",
      "json",
      "pause",
      "version",
      "wire.gen",
    ].flatMap(name => [`dist/${name}.d.ts`, `dist/${name}.js`]),
    "package.json",
  ]);

  const installed = join(project, "node_modules/@helico-tech/cicada");
  mkdirSync(installed, { recursive: true });
  execFileSync("tar", ["-xzf", join(project, archive.filename), "--strip-components=1", "-C", installed]);
  writeFileSync(join(project, "package.json"), '{ "type": "module" }');
  writeFileSync(
    join(project, "use.ts"),
    `import { Cicada, version, type wire } from "@helico-tech/cicada";
const send: wire.SendRequest["type"] = "Add";
// @ts-expect-error: the types arrive, and are not \`any\`
const wrong: wire.SendRequest["type"] = 1;
// @ts-expect-error: the client's too
new Cicada("http://127.0.0.1:8080").send({ type: "counter", key: 1 }, "Add").catch(() => {});
console.log(version);
`,
  );
  const tsc = join(root, "node_modules/typescript/bin/tsc");
  execFileSync(process.execPath, [tsc, "--strict", "--noEmit", "--module", "nodenext", "--lib", "esnext,dom", "use.ts"], {
    cwd: project,
    stdio: ["ignore", "inherit", "inherit"],
  });

  // The blocks of the guide, in order as one program.
  const guide = readFileSync(join(root, "../docs/guide/typescript.md"), "utf8");
  const blocks = Array.from(guide.matchAll(/^```ts\n(.*?)^```$/gms), ([, block]) => block);
  assert.ok(blocks.length > 5);
  writeFileSync(join(project, "guide.ts"), blocks.join("\n"));
  const node = ["--typeRoots", join(root, "node_modules/@types"), "--types", "node", "--lib", "esnext"];
  execFileSync(process.execPath, [tsc, "--strict", "--noEmit", "--module", "nodenext", ...node, "guide.ts"], {
    cwd: project,
    stdio: ["ignore", "inherit", "inherit"],
  });
  assert.equal(execFileSync(process.execPath, ["use.ts"], { cwd: project, encoding: "utf8" }).trim(), version);
});
