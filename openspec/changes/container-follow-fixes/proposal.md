# Proposal

## Why

The code review of `container-follow` (2026-12-12) found small faults in `follow_logs` that its first user,
`agent-transcripts`, does not hit but a later one may. Split from `agent-transcripts` (2026-12-12).

## What Changes

- The Docker follow is fused, so a read after its end returns the end, as the fake's does, instead of panicking.
- The rustdoc of `ErrorKind::Conflict` and `ErrorKind::Unsupported` names `follow_logs`; the rustdoc of the fake's
  `fail_follows` says that it skips an ended container's follow with unread lines.
- Not the cursor's `Counter`: keeping only the current second's count gives wrong cursors when Docker's stamps of
  stdout and stderr go back (the design review of `agent-transcripts`); one entry per second is a small cost.

## Decided

In the change loop on 2026-12-12, under the owner's standing yes: `.fuse()` and the rustdoc (`design.md`); no
design review, as the design is three small decisions in one crate with no API change.

## Order

After `agent-transcript-route`. Before `agent-inputs`.

## Impact

Crates: cicada-containers.

A bug fix and rustdoc; no API change.
