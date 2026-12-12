# 0099. A child key from a parent and a name

Date: 2026-12-12

## Status

Accepted for `actor-child-key` after its design review. Builds on [ADR 0098](0098-names-labels-and-parents.md): labels describe an actor, so
its key only identifies it. Adds a list to the fixtures of [ADR 0047](0047-canonical-json-and-conformance-fixtures.md).
No wire format, schema or guarantee changes.

## Context

A turn that runs again must reach the same child, so a child's key must come from what the turn knows: its own
address and a name it chooses. Hosts join the parent's key and a name by hand, so keys grow at each level
(`runs.run/sigrid-triage-monorepo-manual-543a2285-fafe3eb5`), and several hosts write the same small hash function. A
random key, as Kubernetes' `generateName`, would give a repeated turn a second child.

## Decision

- `ActorAddress::child_key(name)` is the first 60 bits of SHA-256 over the UTF-8 bytes of the address's canonical
  text form (as `ActorAddress` prints it),
  one `0x00` byte and the UTF-8 bytes of the name, written as 12 characters of lower-case base32
  (`abcdefghijklmnopqrstuvwxyz234567`), most significant bits first. An address holds no NUL, so the input is
  unambiguous for any name. This equals standard base32 (RFC 4648) of the digest's first 8 bytes, lower-cased and
  cut to 12 characters, so a port can use a stock encoder.
- The rule never changes. A new rule would be a new function with a new name.
- `fixtures/canonical.json` holds cases (`childKeys`: a case label `name`, `address`, `child`, `key`), so other
  implementations compute the same keys.
- The child name must be unique across every life of the parent's key: the same address and name give the same key
  after the parent is deleted and created again.
- Cicada never chooses a key on its own; a host calls the function.

## Consequences

Keys stay 12 characters at every level. Two children of one type collide with a chance of about n²/2⁶¹ (one in two
million at a million children of one type). Across parents a collision rejects the commit when both are made as
children, as a child create of an actor with another parent does (ADR 0019); an independent create with a colliding
key reaches the other actor silently, and two names of one parent that collide reach one child. A key no longer says
what its actor is about: hosts give it labels, and `cicada get actor` shows them.
