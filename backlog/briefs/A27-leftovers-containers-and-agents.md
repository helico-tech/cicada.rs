# A27 — Small leftovers: containers, agents and the sandbox

Source: the notes of the reviewers, 2026-12-24, split from A19 so that they can be done beside other tasks; the numbers
are those of A19. Each is a sentence, a comment or a few lines. Line numbers are those of the day: search for the text.

## Change

6. `docs/guide/agents.md:162`: a program that clones a work-tree mount itself also needs `<mount>/.git` in
   `safe.directory`.
7. `docs/guide/agents.md`: the door's 512 MiB hold with the few worker threads its CPU limit gives; a host that sets a
   high `cpuMillis` may need more.
8. `docs/guide/containers.md`: "A job without a `VERSION` keeps its hash" holds while `CONTAINER_VERSION` stays as it is.
14. `crates/cicada-sandbox/src/changes.rs:4` and `:38`: `HOME` is not empty after `clone`.
16. `crates/cicada-containers/src/actor/mod.rs:59` and `:65`: version notes (0.22.1, 0.34.0) in doc comments.
20. `crates/cicada-sandbox/src/changes.rs:102`: a trust file that cannot be written ends the checkout `badInput`; the
    guide's table gives the runner's own faults `runnerFailed`.
25. `crates/cicada-agents/src/llm.rs:198`: the hint of an unknown key under `llm` lists the moved keys (`doorLimits`,
    `egressNetwork`, `image`) as valid. `:725`: `LlmError` says "the LLM section" for a door without one.
26. Prose of L03 to wrap again: `crates/cicada-agents/src/catalog.rs:251` and `:269`, `run.rs:557`,
    `docs/operations.md:294`, `e2e/tests/suite/agent_run_docker.rs:101` and `:517`.
27. Two warnings of cargo: `cicada-agents` belongs under `dev-dependencies` in `e2e/Cargo.toml:22`, and
    `workspace.package.repository` (`Cargo.toml:26`) is used by no crate.
33. `e2e/README.md:136`: a run removes leftovers before it builds the images, not after; `:143`: a run takes about 8
    minutes here, not 3 (AGENTS.md says 3 min 20 s too). Wrap `:136` and `e2e/src/lib.rs:6` again.
42. `ChildDoor::all_ready` in `crates/cicada-sandbox/tests/door.rs`: a door that dies between "listening on" and ready
    shows no exit code.
44. Containers, after A08 (`crates/cicada-containers/src/actor/mod.rs`): when another job takes the name after this job's
    end was recorded, the output retention can still delete the other job's stored outputs; one sentence in "Rules for
    hosts" of `docs/guide/containers.md` says so. `give_up` checks no label, so its report can count the other job's
    files; the doc comment of `output_retention` ("before its outputs were collected") is too broad there.

Add what `backlog/progress.md` names under Found since for this area, when it is of this size.

## Done when

- [x] Each point is done, or the report says why not.
- [x] A test for 20 and 25; the others change no behaviour.

## Check

```sh
cargo test -p cicada-containers --all-features
cargo test -p cicada-agents
cargo test -p cicada-sandbox --all-features
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Anything that needs a design or changes a contract hash.
