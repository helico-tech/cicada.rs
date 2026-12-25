// Writes the wire types from the OpenAPI documents of the repository, or with `--check` finds out whether they are as
// written: `npm run gen`, which puts the binary of this package on the path. The flow routes have a document of their own, as a node serves them only with the routes.
import { spawnSync } from "node:child_process";

const documents = [
  ["../docs/openapi.json", "src/wire.gen.ts"],
  ["../docs/openapi-flows.json", "src/wire-flows.gen.ts"],
];
const flags = ["--default-non-nullable", "false", "--root-types", "--root-types-no-schema-prefix"];
const check = process.argv.slice(2).filter(argument => argument === "--check");
for (const [document, output] of documents) {
  const { status } = spawnSync("openapi-typescript", [document, ...flags, "--output", output, ...check], { stdio: "inherit" });
  if (status !== 0) process.exit(status ?? 1);
}
