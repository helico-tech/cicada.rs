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

- [x] A test: `dev` in an empty folder starts, creates `./.cicada/dev.db` and answers `GET /health` on
      `127.0.0.1:8080`.
      Agreed with the design: the test starts it on a free port, and the default address is checked on the parsed
      settings, as a test that binds 8080 fails where something else runs there.
- [x] A test: a second start with a changed state type at the same `VERSION` starts and logs the warning with the
      type's name; the same change under `serve` is still refused with today's text.
- [x] A test: `dev --reset` starts on an empty store.
- [x] A test: a request with a foreign `Origin` is refused (A12 holds in dev mode).
- [x] `docs/guide/app.md` opens its start section with `dev`. `docs/operations.md` says that `dev` is not for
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

## Design

**As a user sees it.** A binary that hosts a type has `dev`, first in its help:

```console
$ myapp dev
Listening on http://127.0.0.1:8080
Store: /home/me/myapp/.cicada/dev.db
Types: counter, reports
Dev mode, not for production: no tokens, and a changed contract replaces the stored one
$ myapp send counter/a --type Add --payload '{"amount":5}' --create --wait     # another terminal, no setting
```

After a change of `CounterState` at the same `VERSION`, `dev` starts and logs one warning:

```text
WARN Type counter: the contract changed at version 1 and replaces the registered one (sha256:… by sha256:…). A stored
state or message that no longer fits it fails its turn; raise VERSION before a node with real data runs it
```

**The flags** are `--listen ADDRESS` (default `127.0.0.1:8080`) and `--reset`. `dev` reads no `CICADA_…` variable: a
shell set up for a real deployment (`CICADA_STORE=postgres://…`, `CICADA_LISTEN=0.0.0.0:8080`) must not get an open node
that replaces contracts. The host's `App::node_config`, hooks, tasks, projections and `App::quiet_turns` hold as in
`serve`, and `RUST_LOG` works. Who needs another setting or store uses `serve`.

**The start.** `dev` binds the address first, so a second `dev` on it stops before it touches the store. Then `--reset`
deletes `.cicada/dev.db` with its `-wal` and `-shm`, and nothing else in the folder. Then it creates the folder, with a
`.gitignore` that holds `*`, and opens the store. From there it is `serve` without auth, behind the check of ADR 0112.
An address in use adds to today's error: `` `dev --listen 127.0.0.1:0` takes a free port``. A build without the feature
`sqlite` gets today's error that names it.

**The builder's option**, the only way to it:

```rust
let system = ActorSystem::builder(store).host(CounterActor).replace_contracts().build();
```

It replaces *every* contract that `start` would refuse, also one with a lower version: a developer who goes back to
another branch has that case. It is on the builder and not in `NodeConfig`, which a host gives to `serve` too. `start`
returns what it does today; a replacement is the warning above. It covers the types the node hosts, not `PUT /types`.
Inside, `Backend` gets a second registration that skips the version rule in the same atomic step, in all three stores
and in the conformance suite. No schema, no wire format and no HTTP answer changes. S8 holds: a node that still runs
with the replaced contract claims no more turns of that type.

**A host with tokens.** `dev` checks none, and does not call the function of `App::tokens_with`, so it needs no secret
store. A layer of the host's own (`App::host_auth`) still runs, as `App` cannot see it: a new field `HttpContext::dev`
lets the host leave it out. The check for web pages covers both.

**No command** prints the help as today, exit code 2, under ``a command is missing; `myapp dev` starts a node on this
machine``. It does not run `dev`: an image that forgot its command would then serve without auth on an empty store.
`serve` without a store or without auth ends its error with ``on your own machine, `myapp dev` needs neither a store nor
auth``.

**The plain `cicada`** hosts no type and opens no store, so it has no `dev`, as it has no `serve`. The hint of D03 reads
``start a node with `myapp dev` `` in a binary with types, and ``start a node with your app's `dev` `` in one without.
The stock server of S01 hosts types, so it gets `dev` from this.

**`worker` gets no dev form.** On the store, a second process beside `dev` is refused as today. A worker over HTTP, in
Rust or TypeScript, compares the contracts itself before it registers, so a changed one at the same version still stops
it on a `dev` node. That needs a change of both workers and of what a node tells them: a task of its own, before S01.

**The record.** A new ADR (0114) that amends 0090 and 0100, its row, and the text in `docs/architecture.md`.
README, the core and app guides start with `dev`; `docs/operations.md` says why it is not for production.

**What breaks.** A host command named `dev` is refused (exit code 2), as for any new built-in command.
`cicada_app::node_command` answers yes for `dev`. No other user edits anything.

**The tests.** `dev` runs in an empty folder with `--listen 127.0.0.1:0`; that the default is `127.0.0.1:8080` is
checked on the parsed settings, because a test that binds 8080 fails wherever something else runs there.

**Not taken.**

- `dev` with the flags of `serve` and other defaults: two commands to keep apart, and `--store postgres://…` with
  contracts replaced.
- A field of `NodeConfig`, a flag of `serve` or a variable: each lets a deployment lose the check of ADR 0100.
- Only contracts at the same version, as the brief says: a switch of branches would still stop the start.
- Refusing `--listen` beyond loopback: containers sometimes need it. The start warning names the address.
- Migrating or deleting actors whose state no longer decodes: the turn log names them, and `--reset` is one flag away.
- A lock on the folder against a second `dev` on another port: it would lose dev data only.
