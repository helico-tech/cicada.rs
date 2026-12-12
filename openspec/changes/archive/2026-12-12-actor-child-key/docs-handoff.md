# Docs handoff for actor-child-key

Version: 0.34.0, the batch `actor-labels` opened; this change is additive (under Added). Refresh the dependency pins of
`docs/how-to/install.md` once it is published. It builds on the handoffs of `actor-labels` and `actor-label-filter`
(`openspec/changes/archive/2026-12-12-actor-labels/docs-handoff.md`, `.../2026-12-12-actor-label-filter/docs-handoff.md`).

## What changed

- Rust: `ActorAddress::child_key(&self, name: &str) -> String`, pure and infallible. It gives a short, stable key for a
  child from the parent's address and a name the parent chooses: the first 60 bits of SHA-256 over the UTF-8 bytes of
  the address's canonical text (`ActorAddress::as_str`), one `0x00` byte and the UTF-8 bytes of the name, written as 12
  characters of lower-case base32 (`abcdefghijklmnopqrstuvwxyz234567`), most significant bits first (ADR 0099). The
  same address and name give the same key on every node and after a restart, so a turn that runs again reaches the
  same child. The rule never changes. Any name is taken, an empty one and one with `/` or `0x00` too; the key needs
  no percent-encoding, so it is the same in a ref, an address and a URL.
- Fixtures: `fixtures/canonical.json` gains the list `childKeys` (cases `name`, `address`, `child`, `key`: an ASCII
  child, an empty one, one with `/`, one with `0x00`, a non-ASCII one, a percent-encoded address and a singleton
  parent), and its `about` says how a port computes them. No new file; the release package is unchanged.
- No wire format, schema, guarantee, command line or HTTP change. Cicada never chooses a key on its own.

Proof: `a_child_key_is_twelve_base32_characters_and_the_same_for_the_same_input` and
`a_ref_with_one_string_field_takes_a_child_key_unchanged` in `crates/cicada/src/address/mod.rs`;
`every_child_key_case_gives_its_key_from_its_canonical_address_and_child_name` in `crates/cicada/tests/fixtures.rs`
(the keys were computed independently in Python and agree); the doctest on `ActorAddress::child_key`.

## 1. Child keys in the core guide

**Where.** `docs/guide/core.md`, `Child actors` (a short subsection after it, e.g. `A key for a child`, or a paragraph
in it).

**Text.** A child's key must be stable: a turn that runs again must reach the same child, so never use a random key.
Joining the parent's key and a name by hand makes keys grow at each level. `ActorAddress::child_key(name)` gives 12
characters from the parent's address and a name the parent chooses, the same on every node and after a restart:

```rust
// In a turn: turn.self_address().child_key("triage-3")
// In a flow: FlowRun::<RunFlow>::named(step.address().child_key("triage-3"))
let parent = cicada::ActorAddress::parse("runs.run/monorepo-5924").unwrap();
let key = parent.child_key("triage-3");
assert_eq!(key.len(), 12);
assert_eq!(key, parent.child_key("triage-3"));
```

(The three asserting lines are the doctest of `ActorAddress::child_key` in `crates/cicada/src/address/mod.rs`; the
fixture case `ascii-child` gives `ybstdfenyfhm` for this address and name.) Any ref whose key is one string takes it.
Give the child labels to say what it is about; the key no longer does.

**Caveats.** Keys of one type share one space: two children of one type collide with a chance of about n²/2⁶¹, one in
two million at a million children of one type. A collision across parents rejects the commit when both are made as
children (`create_child`, a flow's `Target::child`), as for any child create of an actor with another parent; an
independent create with a colliding key reaches the other actor silently, and two names of one parent that collide
reach one child. The name must be unique across every life of the parent's key: after the parent is deleted and
created again, the same name gives the same key. So a name holds something unique to the piece of work (a finding
id), not a counter that restarts.

## 2. Which key, in the design guide

**Where.** `docs/guide/design.md`, `Choose actors and identities`, after the paragraph `Use stable business keys. ...`.

**Text.** A thing from the business keeps its business key (`reviews.subject/monorepo-5924`). A piece of work a parent
starts gets a child key (`ActorAddress::child_key`) and labels that say what it is about. A child there is only one of
per parent, such as a run's fetch or its container, may keep its parent's key: the type tells them apart. A child
name must be unique across every life of the parent's key, as a `FlowRun` key is never reused, nor a key of a next
life: use something unique to the work, not a counter that restarts.

**Caveats.** As in 1: the collision bound and the silent case of an independent create.

## 3. The fixtures table of the HTTP guide

**Where.** `docs/guide/http.md`, the fixtures table, row `canonical.json`.

**Text.** "Canonical text and hashes, including parser refusals and the tested dependency baseline, and child keys
(`childKeys`, ADR 0099)".

## 4. The portable rule in the architecture

**Where.** `docs/architecture.md`, `Domain language`, row `Ref` (or a new row `Child key`).

**Text.** "A child key (`ActorAddress::child_key`, ADR 0099) is 12 characters of lower-case base32 of the first 60 bits
of SHA-256 over the parent's canonical address, a `0x00` byte and a name the parent chooses; the rule never changes,
and `fixtures/canonical.json` holds its cases. Cicada never chooses a key on its own."

## Blocking

None. No doctest, link, guarantee row or skill route changes.

## Status

Checks run, all passing: `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings` and
`cargo clippy -p cicada --all-targets --all-features -- -D warnings`; `cargo test -p cicada --lib address`;
`cargo test -p cicada --test fixtures` (10 passed; a changed expected key failed it, then was undone);
`python3 -m unittest discover -s scripts -p 'test_package_fixtures.py'` (11 passed); `cargo test -p cicada-examples
--doc` (81 passed) and `--test docs` (11 passed); `cargo test --workspace` with PostgreSQL (4481 passed, 0 failed);
`openspec validate actor-child-key --strict`. All four items above are proposed text; none is written yet.
