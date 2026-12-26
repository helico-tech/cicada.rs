// Writes the wire types from the OpenAPI document of the repository, or with `--check` finds out whether they are as
// written: `npm run gen`, which puts the binary of this package on the path.
import { spawnSync } from "node:child_process";

const flags = ["--default-non-nullable", "false", "--root-types", "--root-types-no-schema-prefix"];
const check = process.argv.slice(2).filter(argument => argument === "--check");
const files = ["../docs/openapi.json", "--output", "src/wire.gen.ts"];
const { status } = spawnSync("openapi-typescript", [...files, ...flags, ...check], { stdio: "inherit" });
process.exitCode = status ?? 1;
