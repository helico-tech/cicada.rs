// Writes what the package generates from the docs of the repository: the wire types from the OpenAPI document, and the
// references of the ready-made actors from their contracts, as `cicada-ts gen` does. With `--check` it finds out whether
// both are as written. Run it as `npm run gen`, which puts the binaries of this package on the path.
import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { contractOf, generate } from "./src/gen.ts";
import { parseJson } from "./src/json.ts";

const check = process.argv.includes("--check");

const flags = ["--default-non-nullable", "false", "--root-types", "--root-types-no-schema-prefix"];
const files = ["../docs/openapi.json", "--output", "src/wire.gen.ts"];
const { status } = spawnSync("openapi-typescript", [...files, ...flags, ...(check ? ["--check"] : [])], {
  stdio: "inherit",
});
process.exitCode = status ?? 1;

const contracts = "../docs/reference/contracts";
const out = "src/actors.gen.ts";
const names = readdirSync(contracts).filter(name => name.endsWith(".json"));
const text = generate(names.map(name => contractOf(parseJson(readFileSync(`${contracts}/${name}`, "utf8")))));
if (!check) {
  writeFileSync(out, text);
} else if (readFileSync(out, "utf8") !== text) {
  console.error(`${out} is not what ${contracts} generates`);
  process.exitCode = 1;
}
