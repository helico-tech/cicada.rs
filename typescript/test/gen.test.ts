import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type TestContext, test } from "node:test";
import { fileURLToPath } from "node:url";
import { type Contract, contractOf, generate } from "../src/gen.ts";
import { parseJson } from "../src/json.ts";
import { type Schema, typeText } from "../src/schema.ts";

const cli = fileURLToPath(new URL("../src/cli.ts", import.meta.url));
const contracts = fileURLToPath(new URL("contracts/", import.meta.url));
const kept = readFileSync(new URL("contracts.gen.ts", import.meta.url), "utf8");

/** Runs `cicada-ts`; not the synchronous way, as the fake server is in this process. */
function run(args: string[], env: Record<string, string> = {}) {
  return new Promise<{ code: unknown; stdout: string; stderr: string }>(resolve => {
    const all = { ...process.env, CICADA_TOKEN: "", ...env };
    execFile(process.execPath, [cli, ...args], { env: all }, (error, stdout, stderr) =>
      resolve({ code: error?.code ?? 0, stdout, stderr }),
    );
  });
}

function folder(t: TestContext): string {
  const path = mkdtempSync(join(tmpdir(), "cicada-gen-"));
  t.after(() => rmSync(path, { recursive: true, force: true }));
  return path;
}

const read = (file: string): Contract => contractOf(parseJson(readFileSync(join(contracts, file), "utf8")));

test("a folder of contracts gives the file kept in the tests", async t => {
  const out = join(folder(t), "new/cicada.gen.ts");
  const done = await run(["gen", "--contracts", contracts, "--out", out]);
  assert.deepEqual(done, { code: 0, stdout: `Wrote the types of 3 actor types to ${out}\n`, stderr: "" });
  assert.equal(
    readFileSync(out, "utf8"),
    kept,
    "to keep the new text: node src/cli.ts gen --contracts test/contracts --out test/contracts.gen.ts",
  );
});

test("a server with the same types gives the same file, and gets the token", async t => {
  const items = readdirSync(contracts).map(file => {
    const text = readFileSync(join(contracts, file), "utf8");
    // As text: JSON.parse would round the large integer. A type view has `name` where a contract has `type`.
    const name = JSON.stringify((JSON.parse(text) as { type: string }).type);
    return text.replace("{", `{ "hash": "sha256:0", "version": 1, "baseVersion": 0, "name": ${name},`);
  });
  const seen: unknown[] = [];
  const server = createServer(({ url, headers }, response) => {
    seen.push([url, headers.authorization]);
    if (headers.authorization !== "Bearer secret") response.statusCode = 401;
    response.setHeader("content-type", "application/json").end(`{"items":[${items.reverse().join()}]}`);
  });
  await new Promise<void>(resolve => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  const out = join(folder(t), "cicada.gen.ts");

  const refused = await run(["gen", "--server", url, "--out", out]);
  assert.equal(refused.code, 1);
  assert.match(refused.stderr, /^cicada-ts: .*401/);
  assert.deepEqual(readdirSync(join(out, "..")), [], "nothing is written after a failure");

  for (const _ of [1, 2]) {
    assert.equal((await run(["gen", "--server", url, "--out", out], { CICADA_TOKEN: "secret" })).code, 0);
    assert.equal(readFileSync(out, "utf8"), kept);
  }
  assert.deepEqual(seen, [["/types", undefined], ["/types", "Bearer secret"], ["/types", "Bearer secret"]]);
});

test("the command says what is wrong", async t => {
  const path = folder(t);
  const out = join(path, "out.ts");
  for (const args of [
    [],
    ["generate", "--contracts", contracts, "--out", out],
    ["gen", "--out", out],
    ["gen", "--contracts", contracts, "--server", "http://127.0.0.1:1", "--out", out],
    ["gen", "--contracts", contracts],
    ["gen", "--contract", contracts, "--out", out],
  ]) {
    const { code, stderr } = await run(args);
    assert.equal(code, 2, args.join(" "));
    assert.match(stderr, /^cicada-ts: .+\n\nWrites TypeScript types/);
  }
  assert.match((await run(["--help"])).stdout, /Usage: cicada-ts gen/);

  const gen = async (): Promise<string> => (await run(["gen", "--contracts", path, "--out", out])).stderr;
  // The snapshot of a projection is no contract, and no mistake.
  writeFileSync(join(path, "rows.json"), '{ "name": "rows", "version": 1, "row": {} }');
  assert.equal(await gen(), `cicada-ts: no contracts in ${path}\n`);
  writeFileSync(join(path, "a.json"), '{ "type": "a", "messages": {} }');
  assert.equal(await gen(), `cicada-ts: ${join(path, "a.json")}: not a contract: no schema of the state of a\n`);
  writeFileSync(join(path, "a.json"), "{");
  assert.match(await gen(), /a\.json: .*JSON/);
  const missing = await run(["gen", "--contracts", join(path, "none"), "--out", out]);
  assert.equal(missing.code, 1);
  assert.match(missing.stderr, /ENOENT/);
});

test("the order of the contracts and of what is in them does not matter", () => {
  const turned = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(turned);
    if (typeof value !== "object" || value === null) return value;
    return Object.fromEntries(Object.entries(value).reverse().map(([name, one]) => [name, turned(one)]));
  };
  const all = [read("flows.sign-up.json"), read("odd.json"), read("counter.json")];
  assert.equal(generate(all), kept);
  assert.equal(generate(all.map(turned).reverse() as Contract[]), kept);
});

test("types whose names give one function name get a number, and a type twice is refused", () => {
  const contract = (type: string): Contract => ({ type, state: true, messages: {} });
  const text = generate(["a.b", "a-b", "a_b", "keyof"].map(contract));
  const names = Array.from(text.matchAll(/function (\w+)/g), ([, name]) => name);
  assert.deepEqual(names, ["aB", "aB2", "aB3", "keyof_"]);
  assert.throws(() => generate([contract("a"), contract("a")]), /two contracts of the type a/);
});

test("each form of a schema gives its type", () => {
  const cases: [Schema, string][] = [
    [true, "unknown"],
    [{}, "unknown"],
    [{ description: "any" }, "unknown"],
    [false, "never"],
    [{ type: "string", format: "date-time", minLength: 1 }, "string"],
    [{ type: ["boolean", "null"] }, "boolean | null"],
    [{ type: "number", format: "double" }, "number"],
    ...["int8", "int16", "int32", "uint8", "uint16", "uint32"].map(
      (format): [Schema, string] => [{ type: "integer", format }, "number"],
    ),
    ...["int64", "uint64", "int", "uint", "int128", "uint128"].map(
      (format): [Schema, string] => [{ type: "integer", format }, "number | bigint"],
    ),
    [{ type: "integer" }, "number | bigint"],
    [{ type: "integer", minimum: 1, maximum: 100 }, "number"],
    [{ type: "integer", format: "uint64", maximum: 100 }, "number"],
    [{ type: "integer", format: "int64", maximum: 100 }, "number | bigint"],
    [{ type: "string", const: "a\"b" }, '"a\\"b"'],
    [{ const: { a: [1, null] } }, "{ a: [1, null] }"],
    [{ type: ["string", "null"], enum: ["a", "b", null] }, '"a" | "b" | null'],
    [{ type: "array", items: { type: ["string", "null"] } }, "(string | null)[]"],
    [{ type: "array" }, "unknown[]"],
    [{ type: "array", items: { type: "string" }, minItems: 3, maxItems: 3 }, "string[]"],
    [
      { prefixItems: [{ type: "string" }, { type: "integer" }], minItems: 1 },
      "[string, (number | bigint)?, ...unknown[]]",
    ],
    [{ prefixItems: [{ type: "string" }], items: false, minItems: 1 }, "[string]"],
    [{ type: "object" }, "{ [key: string]: unknown }"],
    [{ type: "object", additionalProperties: true }, "{ [key: string]: unknown }"],
    [{ type: "object", additionalProperties: false }, "{ [key: string]: never }"],
    [{ type: "object", additionalProperties: { type: "string" } }, "{ [key: string]: string }"],
    [
      { type: "object", additionalProperties: { oneOf: [{ const: "a", description: "First." }, { const: "b" }] } },
      '{\n  [key: string]:\n    /** First. */\n    | "a"\n    | "b";\n}',
    ],
    [
      { type: "object", additionalProperties: false, patternProperties: { "^-?\\d+$": { type: "boolean" } } },
      "{ [key: string]: boolean }",
    ],
    [
      { type: "object", properties: { a: true, "b-c": true }, required: ["a"] },
      '{\n  a: unknown;\n  "b-c"?: unknown;\n}',
    ],
    [{ type: ["object", "null"], properties: { a: true } }, "{\n  a?: unknown;\n} | null"],
    [{ allOf: [{ $ref: "#/$defs/A" }, { $ref: "#/$defs/B" }] }, "A & B"],
    [{ $ref: "#/$defs/A", description: "more", default: null }, "A"],
    [{ type: "object", $ref: "#/$defs/A", unevaluatedProperties: false }, "A"],
    [{ anyOf: [{ $ref: "#/$defs/A" }, { type: "null" }, { type: "null" }] }, "A | null"],
    [{ $ref: "https://example.com/other" }, "unknown /* $ref */"],
    [{ type: "string", not: { const: "" } }, "unknown /* not */"],
    [{ type: "object", if: {}, then: {}, "*/ x": 1 }, "unknown /* *\\/ x, if, then */"],
    [{ type: "text" }, "unknown /* type */"],
    [{ type: "string", "x-mine": 1 }, "string"],
  ];
  const refs = (ref: string): string | undefined => /^#\/\$defs\/([AB])$/.exec(ref)?.[1];
  for (const [schema, text] of cases) assert.equal(typeText(schema, refs), text, JSON.stringify(schema));
});
