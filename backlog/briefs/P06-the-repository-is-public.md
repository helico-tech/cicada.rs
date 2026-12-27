# P06 — The repository is public

Source: the owner, 2026-12-27: "Cicada is public".

## Problem

The documents call this repository private and make a reader sign in for what anyone can fetch: `README.md`,
`docs/how-to/install.md`, `docs/guide/agents.md`, `docs/guide/typescript.md`, `docs/how-to/releasing.md`, and the READMEs
of `typescript/examples/quickstart` and `typescript/examples/dashboard`.

## Change

- Say it as it is, and take out the steps that a public repository does not need: `gh auth login`, a token in CI, Git
  credentials for the plugin, credentials for an image build from the tag's URL.
- The shortest way to install the TypeScript package without an account, such as the URL of the release's file in
  `npm install` and `bun add`, when that works.
- Look for the same in `skills/`, `images/`, `e2e/`, `.claude-plugin/`, the crates' docs and the messages of the programs.
- What still needs an account stays, with its reason. An accepted ADR is not rewritten.

## Done when

- [ ] No document says or implies that the repository is private.
- [ ] Each way to install was run without credentials, in an empty folder with an empty home and no `gh` login: Cargo
      from the tag, the TypeScript package on npm and Bun from the release v0.42.1, and the resolver of the skills.
- [ ] The docs and skill tests pass.

## Check

```sh
cargo test -p cicada-examples --test docs --test skill
bash scripts/ci/typescript.sh
```

## Out of scope

Publishing the package or an image to a registry; a change of the visibility.
