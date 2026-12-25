# X01 — A quickstart and a tutorial in Rust

Source: developer-experience review, 2026-12-24. It comes after D02, F01, C02 and K05.

## Problem

There is no page that takes a new user from nothing to a running system. The guides are reference by layer; the
examples are many and none is "the first one". The newcomer in the review needed three guides to start a node.

## Change

1. **`examples/` gets a quickstart**: one file, an actor, a flow with two steps and a sleep, and a container step,
   in the shortest form the library allows after the tasks before this one (the macros of K04 if they have landed).
   It runs with `dev`.
2. **`docs/tutorial.md`**: about ten minutes, top to bottom, every command and its output:
   - one dependency line, a `main` of a few lines, `dev`;
   - an actor: send to it from the command line with `send --wait`, read its state;
   - change its state type and start again;
   - a flow: start it with `run … --wait`, see it sleep and finish, see a step fail and be tried again;
   - a container step;
   - a test of the actor and of the flow on virtual time;
   - where to go next: one line for each guide.
   Its Rust blocks are doctests, like those of the guides: add it to `examples/src/lib.rs` and to the list in
   `AGENTS.md`.
3. **`README.md`**: the first screen is what Cicada is in three sentences, the quickstart's code, and the three
   commands that run it. What is there now moves below it or into the guides.
4. `docs/README.md` and the consumer skill (`skills/cicada/SKILL.md`) route a new reader to the tutorial first.

## Done when

- [x] The quickstart runs: `cargo run -p cicada-examples --example quickstart -- dev`, and the commands of the
      tutorial work against it. Paste the real output into the tutorial.
- [x] A reader who does only what the tutorial says needs no other page: check by following it in an empty folder
      outside the repository, and say in your report where you had to look elsewhere. Fix each such place.
- [x] The doctests, links and skill routes pass.

## Check

```sh
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
cargo build -p cicada-examples --examples
```

## Out of scope

Rewriting the guides.
