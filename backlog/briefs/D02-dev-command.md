# D02 — `dev`: one command starts a node

Source: developer-experience review, 2026-12-24. This task needs a design first. It comes after A12 and D01.

## Problem

A newcomer's first start takes three refusals:

- no command: `a command is missing` (`crates/cicada-app/src/command.rs:236`);
- no store: `serve needs a store: pass --store or set CICADA_STORE` (`src/settings.rs:279`);
- no auth: `serve needs auth: …` (`src/settings.rs:328-331`).

The line that works is `serve --store actors.db --no-auth`, plus `export CICADA_SERVER=…` for every other command.

Then the first change to a state type stops the node: the start refuses a contract that changed at the same version
(`conflict_reason`, `crates/cicada/src/store/support.rs:28-41`; `start_conflicts` and `register_for_start`,
`crates/cicada/src/runtime/system.rs:244`, `:228`, called at `:689` and `:700`;
`StartProblem::ContractConflict`, `:206`). Adding one field cost the newcomer four restarts, two edits of `VERSION`
and one lost message. That check protects a fleet in a rolling upgrade. A developer alone at a desk pays for it and
gets nothing.

## Change

`myapp dev` starts a node for one developer:

- SQLite in `./.cicada/dev.db`, created with its folder;
- listening on `127.0.0.1:8080`, without tokens, behind the check of A12;
- the turn log on (D01);
- a contract that changed at the same version is replaced, with one warning line that names the type. This is an
  option of the node's builder that `dev` alone sets. `serve` never sets it, and no setting or variable turns it on
  for `serve`;
- at start it prints the URL, the store's path, the hosted types and one line that says this is dev mode: no
  tokens, contracts replaced.

Stored actors whose state no longer decodes into the new type fail their turns with a decode error, which the turn
log shows. `dev --reset` deletes the dev store first.

The design decides: the option's name on the builder and how the start reports a replacement; whether a binary run
without a command prints the help with `dev` first or runs `dev`; what `dev` does for a host that calls
`App::tokens`; whether `worker` needs a dev form.

From D03: without a server and with nothing on `127.0.0.1:8080`, the command line says to start a node with the app's
`serve` (`crates/cicada-app/src/operator.rs`, `run_or_at`; `docs/guide/app.md`). Make that `dev`. The plain binary
`cicada` hosts no actor types and has no `serve`: decide what `dev` does there, and keep the hint true for it.

## Done when

- [ ] A test: `dev` in an empty folder starts, creates `./.cicada/dev.db` and answers `GET /health` on
      `127.0.0.1:8080`.
- [ ] A test: a second start with a changed state type at the same `VERSION` starts and logs the warning with the
      type's name; the same change under `serve` is still refused with today's text.
- [ ] A test: `dev --reset` starts on an empty store.
- [ ] A test: a request with a foreign `Origin` is refused (A12 holds in dev mode).
- [ ] `docs/guide/app.md` opens its start section with `dev`. `docs/operations.md` says that `dev` is not for
      production and why. `docs/reference/cli.md` is regenerated. `.cicada/` is in `.gitignore`.

## Check

```sh
cargo test -p cicada-app --all-features
cargo test -p cicada --all-features
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs
```

## Out of scope

Reloading code without a restart. Replacing contracts outside `dev`.
