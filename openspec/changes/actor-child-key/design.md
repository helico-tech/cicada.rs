# Design

One pure function gives a short, stable key for a child from its parent's address and a name the parent chooses. With
labels (`actor-labels`) a key need not describe its actor; it must only be stable, so that a turn that runs again
reaches the same child. The rule is portable and can never change: a new rule would give a repeated turn after an
upgrade another child. So an ADR, [ADR 0099](../../../docs/adr/0099-a-child-key-from-a-parent-and-a-name.md), and
fixture cases for other implementations. Additive public API; no wire format, schema or guarantee changes.

## Decisions

1. **The rule.** The key is the first 60 bits of SHA-256 over the UTF-8 bytes of the parent's address in its
   canonical text form (`ActorAddress::as_str`, the key as stored, percent-encoded in the one spelling of ADR 0021),
   one `0x00` byte, and the UTF-8 bytes of the name; written as 12 characters of lower-case base32 (`abcdefghijklmnopqrstuvwxyz234567`), most significant bits
   first. An address holds no NUL, so the first `0x00` ends it and the input is unambiguous for any name, an empty one
   included. The characters need no percent-encoding, so the key is the same in a ref, an address and a URL. Not
   taken: 16 hex characters (longer for 64 bits); 26 base32 characters (the full 128 bits of a UUID; longer than
   needed).

2. **Collisions.** Keys of one type share one space: two children of the same type collide with a chance of about
   n²/2⁶¹, one in two million at a million children of one type. A create of a child that exists with another parent
   rejects the commit (ADR 0019), so a collision across parents fails loudly when both are made as children
   (`create_child`, a flow's `Target::child`); an independent create with a colliding key reaches the other actor
   silently, and two names of one parent that collide reach one child. The ADR and the guide state the bound and
   these cases. Not taken: a check that the stored child was made for the same
   name (a stored name per actor for a one-in-a-million case).

3. **The API: `ActorAddress::child_key(&self, name: &str) -> String`.** Infallible and pure. In a turn,
   `turn.self_address().child_key("triage-3")`; in a flow, `step.address().child_key("triage-3")`, as in
   `FlowRun::<RunFlow>::named(step.address().child_key("triage-3"))`. Not taken: `Turn::child_key` and a `FlowRun`
   shortcut (one more method each for a one-line call); a free function (it belongs to an address).

4. **Fixtures.** `fixtures/canonical.json` gains a list `childKeys`, cases of `name` (a unique case label, as in
   every list), `address`, `child` (the child name) and `key`: an ASCII child name, an empty one, one with `/`,
   `0x00` and non-ASCII characters, and a percent-encoded address. Addresses are in canonical text only; `about` says
   a port hashes the canonical form (parse, then print as `ActorAddress` does) and names the list.
   `crates/cicada/tests/fixtures.rs` checks them; the conformance-fixtures spec names them. Not taken: a new file (the release package lists its
   files, so a new one changes `package-fixtures.py` and its tests).

5. **The rule for hosts, in the design guide.** A thing from the business keeps its business key
   (`reviews.subject/monorepo-5924`); a piece of work a parent starts gets a child key and labels; a child there is
   only one of per parent (a run's fetch) may keep its parent's key, as the type tells them apart. The child name must
   be unique across every life of the parent's key: the same address and name give the same key after the parent is
   deleted and created again, and a `FlowRun` key is never reused, nor a key of a next life (the design guide). So a
   name holds something unique to the piece of work (a finding id), not a counter that restarts. Through the handoff.

## Breakage

- Nothing breaks: a new method. No doctest, link, guarantee row or skill route changes.
- Generated: none. `fixtures/canonical.json` gains a list; existing cases stay.
- Handoff: the core guide (child keys, with the example), the design guide (decision 5), the `canonical.json` row of
  the fixtures table in `docs/guide/http.md`, and the addresses section of `docs/architecture.md` (the portable rule).

## Design review

Round 1 (`actor-child-key.design.1`, not yet): the fixture cases keep `name` as the unique case label and carry the
child name as `child`. Taken from the notes: an independent create collides silently, names unique across every life
of the parent's key, the handoff targets, a conformance-fixtures delta, canonical UTF-8 text in the rule and the
spec, and the proposal's open list closed.
