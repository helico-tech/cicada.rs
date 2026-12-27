# P04 — Open version 0.42.1

Source: the release procedure (`docs/how-to/releasing.md`, Land a change). 0.42.0 is released.

## Problem

The next landed change needs a version of its own. Support for Bun (T13) breaks nothing, so it is a patch version.

## Change

Set 0.42.1 in the places that P03 set (`backlog/briefs/P03-open-0.42.0.md`, and through it P01, steps 1, 2 and 4): the
workspace, `Cargo.lock`, both consumer skills, `.claude-plugin/plugin.json`, `CHANGELOG.md`, and the TypeScript package
with `npm version 0.42.1 --no-git-tag-version`. The OpenAPI document is one file since M03: regenerate `docs/openapi.json`
with `CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features`, then `npm run gen` in `typescript/`. Leave every
other `0.42.0` as it is: those are pins, history or test data.

## Done when

- [ ] Every version place holds 0.42.1: the skill tests pass, and `version.test.ts` of the TypeScript package.
- [ ] The OpenAPI drift test passes without the update variable.
- [ ] `CHANGELOG.md` has `## 0.42.1 — unreleased` with its three headings.

## Check

```sh
cargo check --workspace --all-targets
CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features   # writes docs/openapi.json, before npm run gen
cargo test -p cicada --all-features
(cd typescript && npm ci && npm run gen && npm run check && npm test)
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

The pins in the README and the guides, a tag, a release.
