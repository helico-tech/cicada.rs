# T01 — The TypeScript package and its checks

Source: ADR 0108. Read it first: it fixes the package's name, entries and rules.

## Change

A package in `typescript/` that holds nothing yet but its wire types, and the checks that keep it honest.

1. **`typescript/package.json`**: name `@helico-tech/cicada`; the workspace's version; `"type": "module"`;
   `"engines": { "node": ">=26" }`; license `MIT OR Apache-2.0`; an `exports` map with `.` for now (the entries
   `./worker`, `./flow` and `./testing` come with their tasks); `publishConfig.registry` set to
   `https://npm.pkg.github.com`, so that a publish by mistake cannot reach the public registry; no dependencies;
   `devDependencies` pinned to exact versions: `typescript`, `@types/node`, `openapi-typescript`. Commit
   `package-lock.json`.
2. **`tsconfig.json`**: strict, `erasableSyntaxOnly`, `verbatimModuleSyntax`, `noEmit`, so that Node runs every
   source and test file as it is. A second config builds `dist/` with declarations for the packed package.
3. **Scripts**: `check` (`tsc --noEmit`), `test` (`node --test`), `gen` (writes `src/wire.gen.ts` from
   `../docs/openapi.json` with `openapi-typescript`), `build`, and `prepack` that builds.
4. **`src/wire.gen.ts`**, generated and committed, and **`src/index.ts`**, which exports the wire types and the
   version.
5. **Tests** (`typescript/test/*.test.ts`):
   - `wire.gen.ts` is what `docs/openapi.json` generates now. On drift it fails and names the command that rewrites
     the file.
   - The version in `package.json` equals `[workspace.package] version` of the root `Cargo.toml`.
   - The packed package holds `dist/` and no test or source it should not.
6. **The gate**: `scripts/ci/typescript.sh`, in the style of `scripts/ci/client-tests.sh` (it refuses a missing or
   older Node): `npm ci`, `npm run check`, `npm test` in `typescript/`. Add it as the check `typescript` to
   `kinds.full` in `scripts/gate-policy.json`, and update the tests of the policy if they list the checks. The gate
   fails a check that changes its source checkout: `node_modules/` is ignored already; add `typescript/dist/` to
   `.gitignore`.
7. **Version places**: `scripts/release-check.sh` checks `typescript/package.json` against the tag, and
   `docs/how-to/releasing.md` (Land a change) names the file with the other version places.
8. **Docs**: `AGENTS.md` gets the commands under Build and test and a row in the map; `docs/guide/typescript.md`
   starts with what the package is, what it needs and what exists so far; `docs/README.md` links it.

## Done when

- [x] `bash scripts/ci/typescript.sh` passes from the repository root, from a clone without `node_modules`.
- [x] Changing a schema in a copy of the OpenAPI document makes the drift test fail; show the output in your report.
- [x] `python3 -m unittest discover -s scripts -p 'test_gate_policy.py'` passes (Python 3.11 or later).
- [x] `npm pack --dry-run` in `typescript/` lists only what a user needs.
- [x] The script tests and the docs tests pass.

## Check

```sh
bash scripts/ci/typescript.sh
python3 -B -m unittest discover -s scripts -p 'test_*.py'
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Any client code: T02. The release asset: T11.
