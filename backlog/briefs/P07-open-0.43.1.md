# P07 — Open version 0.43.1

## Problem

0.43.0 is released. Phase 11 changes crate internals without breaking consumers, so open a patch version before R01 and R02 (`docs/how-to/releasing.md`, Land a change).

## Change

Follow P05 for 0.43.1. Update the workspace and lockfile, both consumer skills, `.claude-plugin/plugin.json` and the TypeScript package (including its lockfile and `src/version.ts`). Regenerate the merged OpenAPI document and TypeScript output. Add `## 0.43.1 — unreleased` with Added, Changed and Fixed above the dated section in `CHANGELOG.md`.

## Done when

- [ ] The workspace, plugin, skills and TypeScript versions agree at 0.43.1; the skill and TypeScript version tests pass.
- [ ] OpenAPI differs only in the version and passes the drift check without the update variable. Check the generated TypeScript diff for unintended changes.
- [ ] The changelog opens 0.43.1 with the three headings. Existing release pins still name the published version.

## Check

```sh
cargo check --workspace --all-targets
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features
cargo test -p cicada --all-features
(cd typescript && npm ci && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

No refactors, changes to installation pins, publication, push, tag or release.
