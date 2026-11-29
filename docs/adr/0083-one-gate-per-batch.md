# 0083. One gate per batch

Date: 2026-11-29

## Status

Accepted. Amends [ADR 0055](0055-one-change-loop-a-fast-lane-and-batched-releases.md) and
[ADR 0073](0073-two-builders-in-the-change-loop.md) on gate runs, release preparation and change size; ADR 0046's gate
itself does not change.

## Context

On 2026-11-29 a full gate took up to two hours instead of about seven minutes, because builders' gates and the change
loop's gate competed for the machine. Each change was gated twice (by its builder and at landing), each docs push and
each release once more. Two builder runs hit the two-hour limit and left abandoned markers. The owner asked for faster
development and chose the rules below.

## Decision

- **Builders run no gate.** A builder's last task runs the checks of the crates it touches: `cargo fmt --all --check`,
  `cargo clippy` and `cargo test` for those crates, and the tests the tasks name (an E2E class when the tasks ask for
  one). It never runs `gate.py`.
- **One gate per batch.** The change loop lands every reviewed change on `main` (merge, archive), carries the docs
  session's ready prose in the same tip, and runs one `python3 scripts/gate.py run --e2e` on it, then pushes once.
- **The release is prepared before that gate.** When the batch is to be released, the changelog date and the README
  pins are committed before the gate, so `gate.py release` reuses the evidence of the identical tree and only tags,
  packages and publishes.
- **Siblings are grouped.** Changes in the same crate and area may go to one builder with one design and one review,
  past the five-task limit; unrelated work stays small.
- **Release per batch.** No release for a few changes; a batch is released when its gate passes and the change loop
  or the owner says so.
- The change loop may run `gate.py recover` itself when no gate process runs (owner, 2026-11-29).

## Consequences

- A cross-crate break shows at the batch gate instead of in the build; the change loop finds the change by bisecting
  the batch and sends it back to its builder.
- Fewer releases: consumers get changes in larger steps.
- The change-loop skill, the builder's brief and `openspec/config.yaml` follow these rules; the docs session updates
  AGENTS.md and the release guide.
