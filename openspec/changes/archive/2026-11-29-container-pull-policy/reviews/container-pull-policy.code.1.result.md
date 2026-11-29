Verdict: fix needed

## Blocking

1. `crates/cicada-containers/src/spec.rs` (`namespaced`, the `KERNEL` list), with the `sysctls` doc comment, the
   tests in `namespaced_sysctls_are_accepted`, CHANGELOG, design decision 3, the container-runtime spec delta and
   docs-handoff item 1: `kernel.hostname` is allowed, but Docker can never start a container that sets it. Docker always
   fills the OCI `hostname` field (by default the short container ID), and runc refuses the sysctl at start. Checked on
   Docker 29.4.0 (OrbStack) through the API: create returns 201, start returns 500 `runc create failed: sysctl
   "kernel.hostname" is not allowed as it conflicts with the OCI "hostname" field`. That maps to `Other`, which is
   exactly the start-time failure that decision 3 moves to `InvalidSpec` at create. (`kernel.domainname` works: it
   creates, starts and reads back.) Fixed: drop `kernel.hostname` from the allowed set in the code, the doc comment,
   the CHANGELOG line, the handoff and the spec/design text, and move it into the refused list of
   `other_sysctls_and_bad_names_or_values_are_invalid`.

## Notes

1. `crates/cicada-containers/src/docker/mod.rs:218-220`: the old doc paragraph of `pull_if_missing` ("Pulls `image`
   unless Docker has it ...") still sits above the new doc of `get_image`, so the function has two docs that disagree.
2. `crates/cicada-containers/src/docker/map.rs:3`: the module doc line is now 130 columns, over the 120 limit
   (rustfmt does not wrap comments, so `fmt --check` passes).
3. A `net.*` name that does not exist (such as `net.bogus`) still passes the check and fails at start with `Other`.
   The design accepts this (it checks the namespaced set only). A caveat line in the handoff would help users.

## Not checked

I did not run the unit, E2E or finishing checks myself (I relied on the builder's record). I tested only the two
`kernel.hostname`/`kernel.domainname` containers by hand against Docker, and removed them. I did not check the IPC
`kernel.*` and `fs.mqueue.*` names one by one against Docker, or Docker versions other than 29.4.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
