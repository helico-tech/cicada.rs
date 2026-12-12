# 0105. Changes come back as one patch

Date: 2026-12-12

## Status

Proposed (`sandbox-changes`). Supersedes the last sentence of [ADR 0097](0097-an-agent-sandbox.md) part 10 (a Git
bundle of the new commits and a patch of what was not committed); the rest of part 10 stays: the agent gets no
credential that can write, and a change comes back as files for the host to apply.

## Context

ADR 0097 planned that the runner gives back a run's changes in `/work` as a bundle of the agent's commits and a patch
of the rest. Both need git to read the agent's repository after the program, and the agent controls that repository:
two design reviews ran the agent's code through git's configuration, its extensions and the repository's discovery in
six ways, each after the list of things to block had been extended.

## Decision

- The runner gives back one binary patch of `/work` against the checked-out commit, untracked files included, built in
  a fresh bare clone of the checkout's read-only mirror with `/work` as its work tree: it runs nothing the agent's
  repository configures and uses none of its index; the checkout reads files as the step does, without the image's
  git config.
- After the step, the runner kills every other process again, so nothing that ran during it can do more than the
  agent's own program could. This holds because the runner has only the agent's rights: both run as the image's user.
- The record of the step is in `end.json`, which the runner writes last, and the node takes it only from an end it
  trusts; a file in `/out` can be the agent's.

## Consequences

- The agent's commits and their messages are not given back; an agent that should explain its change says so in its
  result. A nested repository is in the patch as a gitlink.
- The runner needs no check of who can write git: the second kill bounds what any code run during the step can do.
- A host applies the patch with `git apply` on the commit it asked for.
