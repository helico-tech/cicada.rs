import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
      "actors",
      "actors.gen",
      "address",
      "agent-runs",
      "cli",
      "client",
      "duration",
      "errors",
      "events",
      "flows",
      "gen",
      "groups",
      "http",
      "index",
      "json",
      "pause",
      "schema",
      "send",
      "testing",
      "testing-flow",
      "testing-node",
      "turn-failed",
      "version",
      "wait",
      "wire",
      "wire.gen",
      ...["actor", "canonical", "index", "leases", "notifications", "source", "t", "worker"].map(name => `worker/${name}`),
      ...["containers", "contract", "definition", "engine", "index", "play", "pools", "state", "step", "time"].map(name => `flow/${name}`),
    ].flatMap(name => [`dist/${name}.d.ts`, `dist/${name}.js`]),
    "package.json",
  ].sort());

  const installed = join(project, "node_modules/@helico-tech/cicada");
  mkdirSync(installed, { recursive: true });
  execFileSync("tar", ["-xzf", join(project, archive.filename), "--strip-components=1", "-C", installed]);
  writeFileSync(join(project, "package.json"), '{ "type": "module" }');
  writeFileSync(
    join(project, "use.ts"),
    `import { Cicada, version, type wire } from "@helico-tech/cicada";
import { Permits } from "@helico-tech/cicada/actors";
import { defineFlow } from "@helico-tech/cicada/flow";
import { startDevNode, testFlow, testTurn } from "@helico-tech/cicada/testing";
import { defineActor, t, Worker } from "@helico-tech/cicada/worker";
const send: wire.SendRequest["type"] = "Add";
// @ts-expect-error: the types arrive, and are not \`any\`
const wrong: wire.SendRequest["type"] = 1;
// @ts-expect-error: the client's too
new Cicada("http://127.0.0.1:8080").send({ type: "counter", key: 1 }, "Add").catch(() => {});
// @ts-expect-error: a reference of a ready-made actor has them too
new Cicada("http://127.0.0.1:8080").send(Permits("builds"), "Resize", { capacity: "4" }).catch(() => {});
if (!Worker) throw new Error("no worker");
const counter = defineActor({
  type: "counter",
  state: t.object({ total: t.int() }),
  messages: { Add: t.object({ amount: t.int() }) },
  handle: (turn, message) => void (turn.state.total += message.payload.amount),
});
const { state } = await testTurn(counter, { state: { total: 1 }, message: { type: "Add", payload: { amount: 2 } } });
if (state.total !== 3) throw new Error("no turn");
const flow = defineFlow({ type: "flow", input: t.int(), output: t.int(), run: (step, n) => step.run("a", () => n + 1) });
const turn = { state: { ...flow.initial(1), armed: "m" }, message: { type: "Continue", id: "m" } } as const;
if ((await testTurn(flow, turn)).state.journal.length !== 1) throw new Error("no step");
const run = testFlow(flow, { input: 1 });
run.step("a").returns(7);
const end = await run.result();
if (end.status !== "done" || end.output !== 7 || !startDevNode) throw new Error("no test flow");
console.log(version);
`,
  );
  const tsc = join(root, "node_modules/typescript/bin/tsc");
  execFileSync(process.execPath, [tsc, "--strict", "--noEmit", "--module", "nodenext", "--lib", "esnext,dom", "use.ts"], {
    cwd: project,
    stdio: ["ignore", "inherit", "inherit"],
  });

  // The types of every contract of the ready-made actors and the sample service, by the command of the package.
  const { bin } = JSON.parse(readFileSync(join(installed, "package.json"), "utf8")) as { bin: Record<string, string> };
  const cli = join(installed, bin["cicada-ts"] ?? "");
  const gen = (contracts: string, out: string): string => {
    execFileSync(process.execPath, [cli, "gen", "--contracts", contracts, "--out", out], { cwd: project });
    return readFileSync(join(project, out), "utf8");
  };
  for (const [folder, out] of [
    ["docs/reference/contracts", "docs.gen.ts"],
    ["sample-service/tests/contracts", "sample.gen.ts"],
  ] as const) {
    const contracts = join(root, "..", folder);
    const text = gen(contracts, out);
    assert.equal(text.match(/^export function /gm)?.length, readdirSync(contracts).length, folder);
    assert.doesNotMatch(text, /unknown \/\*/, `${folder} has a keyword that the converter does not know`);
  }
  // Node runs the file as it is.
  const made = 'import { cicadaRateLimiter } from "./docs.gen.ts"; console.log(cicadaRateLimiter("a").type);';
  const evaluate = ["--input-type=module", "--eval", made];
  const ran = execFileSync(process.execPath, evaluate, { cwd: project, encoding: "utf8" });
  assert.equal(ran, "cicada.rate-limiter\n");

  // The blocks of the guide, in order as one program, and those of its section on typed actors as another.
  const guide = readFileSync(join(root, "../docs/guide/typescript.md"), "utf8");
  const blocks = Array.from(guide.matchAll(/^```ts\n(.*?)^```$/gms), ([, block = ""]) => block);
  const typed = blocks.filter(block => block.includes("cicada.gen.ts"));
  assert.ok(blocks.length > 5 && typed.length > 0);
  writeFileSync(join(project, "guide.ts"), blocks.filter(block => !typed.includes(block)).join("\n"));
  writeFileSync(join(project, "typed.ts"), typed.join("\n"));
  gen(join(root, "test/contracts"), "cicada.gen.ts");
  const node = ["--typeRoots", join(root, "node_modules/@types"), "--types", "node", "--lib", "esnext"];
  const strict = ["--strict", "--noEmit", "--erasableSyntaxOnly", "--isolatedModules"];
  const files = ["docs.gen.ts", "sample.gen.ts", "cicada.gen.ts", "typed.ts"];
  for (const program of [["--strict", "--noEmit", "guide.ts"], [...strict, "--allowImportingTsExtensions", ...files]]) {
    execFileSync(process.execPath, [tsc, "--module", "nodenext", ...node, ...program], {
      cwd: project,
      stdio: ["ignore", "inherit", "inherit"],
    });
  }
  // The quickstart, as a project that installed the package has it.
  const quickstart = ["flow.ts", "worker.ts", "start.ts"];
  for (const file of quickstart) copyFileSync(join(root, "examples/quickstart", file), join(project, `quickstart-${file}`));
  const imports = (text: string) => text.replaceAll('"./flow.ts"', '"./quickstart-flow.ts"');
  for (const file of quickstart) {
    const path = join(project, `quickstart-${file}`);
    writeFileSync(path, imports(readFileSync(path, "utf8")));
  }
  execFileSync(
    process.execPath,
    [tsc, "--module", "nodenext", ...node, ...strict, "--allowImportingTsExtensions", ...quickstart.map(file => `quickstart-${file}`)],
    { cwd: project, stdio: ["ignore", "inherit", "inherit"] },
  );
  // The dashboard is one file, which imports the package alone.
  copyFileSync(join(root, "examples/dashboard/dashboard.ts"), join(project, "dashboard.ts"));
  execFileSync(process.execPath, [tsc, "--module", "nodenext", ...node, ...strict, "dashboard.ts"], {
    cwd: project,
    stdio: ["ignore", "inherit", "inherit"],
  });
  assert.equal(execFileSync(process.execPath, ["use.ts"], { cwd: project, encoding: "utf8" }).trim(), version);
});
