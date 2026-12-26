# P03 — Open version 0.42.0

Source: the release procedure (`docs/how-to/releasing.md`, Land a change).

## Problem

The tasks after this one change public APIs and the HTTP contract, so the next version is a minor one.

## Change

Do steps 1 to 4 of `backlog/briefs/P01-open-0.41.0.md` with 0.42.0 in place of 0.41.0 and `## 0.41.0` in place of `##
0.40.2`. Regenerate `docs/openapi-flows.json` too (`CICADA_UPDATE_OPENAPI=true cargo test -p cicada-actors
--all-features`), and set the version of the TypeScript package with `npm version 0.42.0 --no-git-tag-version` in
`typescript/`, which its test `version.test.ts` checks. Leave every other `0.41.0` as it is: those are pins, history
or test data.

## Done when

- [ ] Every version place holds 0.42.0: the skill tests pass, and `version.test.ts` of the TypeScript package.
- [ ] Both OpenAPI drift tests pass without the update variable.
- [ ] `CHANGELOG.md` has `## 0.42.0 — unreleased` with its three headings.

## Check

```sh
cargo check --workspace --all-targets
CICADA_UPDATE_OPENAPI=true cargo test -p cicada-axum --test openapi
cargo test -p cicada-axum --test openapi
cargo test -p cicada-actors --all-features
cargo test -p cicada-examples --test docs --test skill
(cd typescript && npm ci && npm test)
```

## Out of scope

The pins in the README and the guides, a tag, a release.
