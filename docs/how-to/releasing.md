# Release Cicada

A change to the documentation alone lands on `main` after its checks, without a version bump, a release or a tag
(owner decision, 2026-11-14). Implementation changes use the procedure below.

A release is a tag `vX.Y.Z` on `main` (ADR 0016). All crates share the version in `[workspace.package]`.

Prerequisites: Python 3.11+, the Rust toolchain with fmt/clippy, local PostgreSQL, Docker for E2E, Node 26 or later
as `node` on PATH, Bun 1.5.0 or later as `bun` on PATH, `jq`, and `gh` signed in with release rights. The full gate's `client-tests` check runs the example
client's JavaScript tests with Node's built-in test runner, without npm packages. Its `typescript` check installs the
locked packages of `typescript/` with `npm ci`, which needs the network, and runs that package's type check and tests.
It starts a sample node for them, on SQLite in a temporary folder and on a free port: first with `serve` for all tests,
then with `dev` for the live tests (`typescript/test/live.test.ts`), and it does both once with Node and once with Bun
(`bun test`). A test that skips there fails the check. Last, it runs the package's worker through the
[referee](test-a-worker.md), on Node and on Bun. The oldest Bun is `engines.bun` of `typescript/package.json`, the
oldest Node `engines.node`. Missing or older Node fails both checks, and a missing or older Bun fails `typescript`. The Python script tests build that package too, also in the checks of a
documentation change; they take its npm packages from npm's cache or the network. With nvm, select Node 26+
in the shell running the gate and pre-push hook; the gate preserves PATH.
`CICADA_GATE_PG_URL` defaults to the compose database on port 55432. Only the
work loop installs the shared hook or publishes, each on the owner's word; the tests of the gate use temporary
repositories and fake publication tools. Automatic push, PR and tag Actions are disabled (ADR 0046).

## Land a change

Landing puts a built task on `main` as one commit; it does not release it
([ADR 0109](../adr/0109-work-is-a-task-list-in-the-repository.md)). The work loop (`/work`) has up to three builders
at once on tasks that touch different things, each in its own worktree, and a fresh reviewer for each built task.

Gates run once per batch ([ADR 0083](../adr/0083-one-gate-per-batch.md)):

- **Builders run no gate.** A builder runs `cargo fmt --all --check`, and `cargo clippy` and `cargo test` for the
  crates it touches, plus the checks its brief names, an E2E class among them when the brief asks for one.
- **The work loop lands the batch.** It lands each reviewed task one at a time, in the order they pass review, as
  one squashed commit that also marks the task done in `backlog/tasks.json`.
- **One gate per batch.** After every five landed tasks, and when nothing is in work, the loop runs
  `python3 scripts/gate.py run --e2e` on the tip. It pushes `main` only on the owner's word. When the batch is to be
  released, the release preparation is committed before this gate (see [Release a batch](#release-a-batch)).

Landed implementation changes collect under one `## X.Y.Z — unreleased` heading in `CHANGELOG.md`:

- The first task that touches a crate after a release sets the next patch version, or the next minor for a breaking change while the
  version is 0.x; [installation](install.md#upgrade) says what counts as breaking. Later changes add entries under
  that heading. A breaking change raises an unreleased patch version to the next minor, renames the heading and
  rewrites the summary for the whole batch.
- When setting the batch version, the builder updates `Cargo.toml`, runs `cargo check` for `Cargo.lock`, regenerates
  `docs/openapi.json`, which holds the version (`CICADA_UPDATE_OPENAPI=true cargo test -p cicada --all-features`), and
  keeps `metadata.cicada-version` in both `skills/cicada/SKILL.md` and `skills/actor-design/SKILL.md`, and `version` in
  `.claude-plugin/plugin.json`, equal to the workspace version.
  `npm version X.Y.Z --no-git-tag-version` in `typescript/` sets the version of the TypeScript package, in
  `typescript/package.json`, `typescript/package-lock.json` and `typescript/src/version.ts`.
  README tag lines and installation pins wait for the release.
- A process or documentation change that touches no crate leaves versions and the changelog alone.

## Release a batch

The owner asks for a release. The work loop proposes one when a phase of the backlog is done and the gate is green,
or when a landed fix must reach users at once: a security fix, or a bug a user hits.

One release per batch: a few landed changes do not get a release of their own.

1. Fetch origin and confirm the local `main` contains `origin/main`. The batch's versions are already set. Before the
   batch gate, replace `unreleased` in that version's heading in `CHANGELOG.md` with today's date, as `YYYY-MM-DD`,
   and update the README's `tag = "vX.Y.Z"` lines. Commit these two files on `main`. The batch gate then runs on this tip, so the release reuses its evidence for the identical tree.
2. On the owner's approval, run:

   ```sh
   python3 scripts/gate.py release vX.Y.Z
   ```

   The command pins HEAD (or an explicit final `REV` argument), verifies versions and dated notes, obtains local
   checks and Docker E2E evidence, then pushes that commit to `origin/main` without force. It verifies main ancestry,
   creates or accepts a matching tag, packages and verifies the skill, the fixtures and the TypeScript package, and
   pushes the exact tag object. Building the TypeScript package runs `npm ci`, which needs the network. Finally it
   creates or resumes a matching draft GitHub Release in origin's repository, verifies its notes and all three assets,
   and publishes it. A conflicting main, tag or draft stops publication.
3. Confirm the published Release has `cicada-skill-vX.Y.Z.tar.gz`, `cicada-fixtures-vX.Y.Z.tar.gz` and
   `cicada-typescript-vX.Y.Z.tgz`.
   The skill archive contains the sibling folders `cicada/` and `actor-design/`, each with an identical `SOURCE.json`;
   the release driver checks provenance and every packaged file against the pinned commit.
   Then update the pins of [installation](install.md) to the published version; that change needs no release. The
   fixture archive starts at 0.18.12 and the TypeScript package at 0.41.0; older releases are not backfilled.

An E2E failure at release stops further landing. Find the cause in the batch's commits; land a fix before
anything else, or revert the commit that broke it. Nothing else lands until the release passes.

The skill test and release checker enforce matching versions; the release checker also requires
`scripts/skill-archive-format` to contain `2` followed by a newline.

The review of a change to the plugin's manifests also records the Claude CLI version, commands and warnings from
these checks of the manifests and layout:

```sh
claude plugin validate .claude-plugin/marketplace.json
claude plugin validate .claude-plugin/plugin.json
claude plugin validate .
```

The gate does not require the Claude CLI. Findings that are only about a public plugin directory, such as a missing
LICENSE or icon, do not block: the marketplace is this repository. Validation does not prove installation or skill loading
(see [ADR 0049](../adr/0049-consumer-skills-as-a-plugin.md)).

The tag's `scripts/skill-archive-format` selects the archive layout. A tag with neither that file nor
`skills/actor-design` keeps the earlier single-skill layout and bytes. Changing the format requires a new ADR and
packager support; never rewrite old tags, their archives or saved release digests.

### Publish the TypeScript package to GitHub Packages

This is the owner's step, and no script does it. Download the file of the published release, sign in to
`https://npm.pkg.github.com` with a token that has `write:packages`, and run:

```sh
npm publish ./cicada-typescript-vX.Y.Z.tgz
```

The registry comes from `publishConfig` in the package. A published version cannot be replaced. GitHub Packages asks for
a token to install a public package too, so the guides install the file of the release, which needs no account.

## Resume a release

Run the same `release vX.Y.Z` command again. State in `<git common dir>/cicada-gate/release/vX.Y.Z.json` pins its
commit; a retry refuses another commit or raw tag object, including a lightweight/annotated substitution at the same
commit. Its `assets` map pins the filenames and digests; a retry with a different map is refused. It rechecks remote
state and resumes only a draft with matching title, notes and asset hashes. The draft can hold any subset of the
assets: only missing assets are uploaded, uncertain uploads are re-read, and all must verify before publication.
Duplicate, extra or conflicting assets stop the command without overwrite. A published Release is reported as
already published and left untouched.

If an updated driver produces different archive digests, it refuses the retry. Resume with `scripts/gate.py`
from the pinned commit, whose packager and archive layout reproduce the saved digests; do not replace the digest map.

A release that was started with two assets, before the TypeScript package was one, is finished with those two by the
`scripts/gate.py` of its pinned commit. Any other driver refuses it.

A state file with the earlier single `asset_sha256` field is refused. Resume that interrupted release using
`scripts/gate.py` from its pinned commit; do not convert its state to the new format.

A failure before the initial tag push leaves no new remote tag. Main and tag pushes survive later failures;
publication is not atomic across Git and GitHub. **Never delete or move a remote version tag**, even without a
published Release or when checks fail. A correction uses a new version. If nothing was pushed and the pinned commit
must change, the owner must inspect actual remote state before manually removing the release state file.

`scripts/release-check.sh [--before-push] vX.Y.Z` checks the checked-out commit and requires an existing local tag to
point there. `--before-push` omits the fetch/main-ancestry check. It is a preflight, not check or E2E evidence.
After tagging, `python3 scripts/package-skill.py vX.Y.Z dist` reproduces the archive from tagged Git objects.
`python3 scripts/package-fixtures.py vX.Y.Z dist` reproduces the fixture archive the same way, with the six fixed
files and `SOURCE.json` identifying the repository, tag, commit and version under `cicada-fixtures/`.
`python3 scripts/package-typescript.py vX.Y.Z dist` builds the TypeScript package from the tag's `typescript/` with
`npm ci` and `npm pack`, adds both licences and writes the archive anew, so that the same tag gives the same bytes.

## Local checks and the pre-push gate

Check a committed tree before pushing main:

```sh
python3 scripts/gate.py run             # HEAD, or supply REV
python3 scripts/gate.py status          # inspect evidence for HEAD, or REV
python3 scripts/gate.py run --e2e       # also the unfiltered Docker suite
```

`run` uses the commit's [policy](../../scripts/gate-policy.json) and matching `gate.py`. Full checks cover all
Python script tests, fmt, clippy with warnings denied, workspace tests with PostgreSQL, isolated core/app features
with warnings denied, app-alone tests, driver/TLS/crypto-provider/terminal dependency checks, the example client's
JavaScript tests, the type check and tests of the TypeScript package against a sample node with its worker before the
referee, and RustSec advisories in `Cargo.lock`.

The full gate's `advisories` check runs `cargo deny check advisories` with the root [deny.toml](../../deny.toml).
Install the version its configuration expects:

```sh
cargo install cargo-deny --locked --version 0.20.2
```

The check fetches the RustSec advisory database each full run, so it needs network access; a missing tool or failed
fetch fails the check and produces no passing evidence. The gate passes no proxy environment variables, so this
check cannot run through an HTTPS proxy. Handle a new advisory as its own task: update the lockfile, and release at
once for a vulnerability, or accept the advisory in `deny.toml` with a reason. The current exception is the unmaintained
`chrono`, which has no fixed version and is used by the public API and `sqlx`.

A documentation-only push can reuse an eligible full pass. A batch release can reuse the full pass from landing:
an advisory published afterward is caught by the next full run, not necessarily by the release.

For an identical tree, passing evidence can be reused. Otherwise the nearest eligible direct full pass within
100 first-parent ancestors can support fresh docs checks: Python tests plus examples doctests, links/guarantees and
skill tests. Only regular non-executable files qualify: README.md, CHANGELOG.md and AGENTS.md, Markdown in the
folders below, and any file under backlog/ (ADR 0070, ADR 0109):

| Eligible paths | Full checks required |
| --- | --- |
| README.md, CHANGELOG.md, AGENTS.md | Crate READMEs and unknown paths |
| Markdown under docs/, skills/cicada/, .claude/skills/, .claude/agents/ | docs/reference/, non-Markdown files, symlinks and mode changes |
| Any file under backlog/ | Symlinks, executable files and mode changes |

So a commit that only changes a task's status or the notes of the loop reuses the full pass of the code it follows.
`scripts/test_backlog.py` reads `backlog/tasks.json`; it is one of the Python tests, which the docs checks run again.
Any other test or build step that reads files under backlog/ must move them out of this rule.

The cumulative diff is checked, including both sides of renames. A changed policy/runner or missing eligible full
base needs full checks; derived docs records never form a chain. E2E can reuse that same eligible full base's direct
E2E pass. `--force` reruns checks and any requested E2E; failure or interruption makes the previous record unusable.

Records under `<git common dir>/cicada-gate/records/<kind>-<tree>.json` name commit/tree, policy/runner, commands and
results, timestamps, tool versions and PostgreSQL host/port/database without credentials. They do not expire:
evidence describes the recorded environment, not every toolchain. Use `--force` to refresh it.

### Memory of Docker

Docker is often one virtual machine that several projects share, and when it runs out of memory its kernel kills
containers of any of them. So before the Docker suite the gate reads how much memory is available there, with
`scripts/docker_memory.py`. With too little it waits up to 15 minutes, then fails and says how much it needs. Make room
and run the gate again: the checks that passed are not repeated. It looks once, before the suite: do not start another
large build in the same machine while the suite runs.

### Hook and environment

The work loop installs `python3 scripts/gate.py install-hook` once with the owner's approval. It respects
`core.hooksPath`, leaves the other hooks in place and refuses a foreign pre-push hook with chaining instructions. The hook
requires checks for the pushed main tip and refuses deletion/non-fast-forward updates. New version tags need checks,
E2E and ancestry of the named remote's previously accepted main: fetch first and push main before the tag. Existing
remote version tags cannot change or disappear. Other refs pass.

Checks use the owned, ignored `.claude/worktrees/gate`, detached at the commit and cleaned except its real `target/`
cache. An existing unowned path is refused; caller worktrees stay untouched. The gate preserves normal path/home,
user/shell/temp/locale, Cargo/rustup/toolchain, Docker and SSH-agent settings, while stripping update flags, filters,
compiler flags/wrappers and target-directory overrides. External ancestor or Cargo-home Cargo configuration and
ancestor toolchain files are refused. A check that changes its source checkout fails.

### Interrupted or busy runs

All sessions share one lock and owned checkout. A busy gate refuses another run; wait for its owner to finish.
Only the work loop runs the gate: builders run none (ADR 0083). It retries `busy` in short
tries for at most 50 minutes; each try runs as a background command with a 2-hour limit, since the try that gets the
lock is the run. Never stop a run once it started.
After interruption, inspect `status`, then run the following. The work loop runs it itself when no gate process
runs:

```sh
python3 scripts/gate.py recover
```

Recovery takes the lock, verifies that the recorded gate process ended, stops an identified remaining command group,
and checks for processes working in the checkout (`lsof` required). Uncertain process identity or remaining users
block recovery. It clears only the marker; interrupted/failed evidence stays unusable until a new run passes.
Never manually clean the shared checkout or remove its marker to bypass this check.

Release subprocesses also hold the inherited lock, including remote Git, preflight, packaging and GitHub commands.
A killed parent cannot free the checkout while a child retains the lock. Docker containers are outside that lock;
the E2E harness removes its own stack.

### Manual Linux coverage

Actions → CI → Run workflow runs `python3 scripts/gate.py checks --scope full` with PostgreSQL. It creates no local
evidence and publishes nothing. A local macOS pass does not establish Linux coverage.

The gate is local workflow control. Another clone, old hook, forged record or `--no-verify` can bypass it; it provides
no server enforcement, signature or hermetic-build guarantee.
