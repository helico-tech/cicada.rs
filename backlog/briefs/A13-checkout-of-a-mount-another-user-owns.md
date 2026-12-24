# A13 — An agent run checks out of a repository that another user owns

Source: the first run of the Docker E2E suite on Colima, 2026-12-24. Of 109 tests one failed:
`AgentRunDockerTest::a_run_checks_out_of_a_reftable_mirror_on_both_images`. Until this lands, every gate on the
owner's machine is red on that test, so it is built before the other crate tasks.

## Problem

The run ended `Failed`, `BadInput`:

```text
cannot clone /mnt/mirror: fatal: detected dubious ownership in repository at '/mnt/mirror'
fatal: Could not read from remote repository.
```

The runner means to trust the mount. `check_out` (`crates/cicada-sandbox/src/runner.rs:443`) says "The mount may
belong to another user: trust it for the clone only" and passes `-c safe.directory=<mount>` and
`-c safe.directory=<mount>/.git` to `git clone` (`:452`). The step of the changes does the same for its clone of the
mirror (`crates/cicada-sandbox/src/changes.rs:254-255`).

That trust never reaches the process that checks. A clone of a local path starts `git-upload-pack` as a child, and
git removes the command line's config from that child's environment. The trace, from the `command` image
(git 2.47.3):

```text
trace: run_command: unset GIT_CONFIG_PARAMETERS GIT_DIR; GIT_PROTOCOL=version=2 'git-upload-pack '\''/mnt/m'\'''
fatal: detected dubious ownership in repository at '/mnt/m'
```

So the checkout works only where the repository's folder already looks like the run user's own (uid 10001):

- Docker Desktop and OrbStack show every mounted file as owned by whoever reads it. Nothing is checked, and the
  suite passed there.
- Colima shows the root of a mount as owned by root and what is inside it as owned by the reader. A work tree
  passes, because `.git` is inside the mount. A bare mirror is the mount's root, and fails.
- On a Linux host the mount keeps its real owner. With `GIT_TEST_ASSUME_DIFFERENT_OWNER=true`, git's own switch for
  that case, the clone of a work tree fails too: `detected dubious ownership in repository at '/mnt/s/.git'`.

What was tried in the image, on a bare mirror whose mount root is owned by root:

| Trust given as | Clone |
| --- | --- |
| `-c safe.directory=/mnt/m`, also with `*` | refused |
| `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_0`, `GIT_CONFIG_VALUE_0` in the environment | refused |
| `safe.directory` in the global config file | works |

`Git` (`changes.rs:36-76`) runs git with a cleared environment, an empty `HOME` of its own and
`GIT_CONFIG_GLOBAL=/dev/null`. So the one place that works is closed today.

## Change

The runner's trust reaches the child: for the two clones, git reads a global config file of the runner's own, in
the helper's private `HOME`, that holds `safe.directory` for the mount and nothing else. Every other call keeps
`GIT_CONFIG_GLOBAL=/dev/null`. The mount is trusted for those clones only, as the comments say: no `*`, and nothing
the run's program can read or change.

Check the other calls that read the mount, if any, the same way.

## Done when

- [ ] A test in `crates/cicada-sandbox` that fails today: a run checks out of a bare mirror while git treats every
      owner as foreign (`GIT_TEST_ASSUME_DIFFERENT_OWNER=true`), and completes with the commit as its result. The
      runner clears git's environment, so decide how the switch reaches git in the test alone, and say it in your
      report. No test may need root or Docker.
- [ ] The same for a work tree, and for the clone of the changes step: a run with `"changes": true` gives back its
      patch from a mount that another user owns.
- [ ] A test: the trust covers the mount alone. A second repository that another user owns, not the mount, is
      still refused in the same run.
- [ ] `docs/guide/agents.md` says in its section on mounts that a mounted repository may belong to any user.
- [ ] The changelog names the fix under Fixed.

## Check

```sh
cargo test -p cicada-sandbox --all-features
cargo test -p cicada-agents --all-features
```

On a machine whose Docker is Colima, also:

```sh
mkdir -p ~/.cache/cicada-tmp
TMPDIR=~/.cache/cicada-tmp CICADA_E2E=1 CICADA_E2E_ONLY=AgentRunDockerTest cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

The git version in the images. Mounts that the run user cannot read at all.
