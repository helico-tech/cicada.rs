Verdict: not yet

## Blocking

1. **`/out` is lost under runsc** (design.md; `container.rs`). gVisor's default `--overlay2=root:self` keeps rootfs
   writes inside the sandbox. `copy_out` reads the host's rootfs, so the agent's `/out` comes
   back without its files: every run ends `failed` `noEndFile`. `PROGRESS_FILE` too. Decide: require
   `--overlay2=none` in the daemon's `runsc` entry (my pick: a rustdoc line and the handoff), or `/out` on a volume.
2. **Dotted names skip Docker's check** (decision 1). Docker 23+ hands any unconfigured name with a `.` to containerd
   as a shim name (`isPermissibleC8dRuntimeName`), so `runsc.v1` passes `create` and fails at start; "SHALL fail
   create" is false. Drop `.` from the form (my pick), or add the start failure as a scenario.
3. **Read-only root undecided.** agent-run's design (decision 4) and container.rs:62 leave it "to
   `container-runsc`"; this design is silent. Say out (my pick: `/in`, `/out`, `/work`, `/tmp` need writable mounts,
   and `copy_in` cannot write a tmpfs) and reword that line, or in.
4. **Contradiction and gap.** Proposal Impact: "a Docker test needs gVisor and is skipped without it"; design 4: "no
   step runs under it". Also no scenario for decision 3's `CatalogError`.

## Notes

- "`AGENTS_VERSION` 0 to 1": `agent-inputs` may raise it in the same release. Write "by one, unless this release
  already did".
- The form check is `pub(crate)`; name the one place the catalog shares it.
- "`FakeRuntime` accepts any name" reads two ways: say it runs the form check.
- "A spec SHALL NOT name one" lacks a scenario; `deny_unknown_fields` makes it cheap.

## Questions

- Q1: Is there a Linux machine with gVisor for one real agent run before release? Otherwise nothing proves the Why.
  My pick: yes, a manual check, noted in the handoff.

## Not checked

Nothing run; gVisor and Docker behaviour from their docs and source. Door proposals and guide doc blocks.
