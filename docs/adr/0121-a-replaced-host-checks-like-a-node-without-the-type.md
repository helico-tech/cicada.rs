# 0121. A replaced host checks like a node without the type

Date: 2026-12-25

## Status

Accepted (2026-12-25, task L01). Amends [ADR 0026](0026-the-schema-check-at-the-http-door.md) (when a hosting node
decodes) and [ADR 0100](0100-a-version-per-type.md) (what an older node does after a replace). No guarantee, wire format
or schema changes.

## Context

After a newer version replaced a type, an older node claims none of its turns. It still checked creates and sends with
its own decoder and ref. So during a rolling upgrade it answered `422` to a message that only the new version knows,
although the registered contract has it, and a strict decoder refused a new optional field too. A load balancer cannot
see which node takes a request, so a client got `202` or `422` by luck.

## Decision

- A node, or a worker in its turns, checks an address, a state or a payload with its own code only while its contract
  hash of the type is the registered one. With another hash it checks like a node without the type.
- The hashes are compared, not the versions: a node with `replace_contracts()` registers a contract at the same or a
  lower version ([ADR 0114](0114-dev-starts-a-node-for-one-developer.md)).
- This holds for a create and a send from outside a turn, a raw create in a turn, and the check of every create at the
  end of a turn. The registered schema is checked over HTTP on every node, as before.
- The process logs once per type that its contract is not the registered one, and what follows from it.

## Consequences

- An older node answers `202` or `201` where it answered `422`, and the new node runs the message.
- A raw value from code that the new type cannot decode is accepted by the older node and fails in its turn, as from
  a node without the type.
- ADR 0114 names the old decoder as one reason to refuse a replace of a type that the node hosts. That reason is gone.
  The other one stays, a handler that gets no more turns, and so does the rule.
- A type replaced between the check and the insert is not handled: the turn decides, as for every message.

## Not chosen

- The old rule, with the advice to send new inputs to new nodes only: a load balancer cannot do that.
- To ignore a refusal of the old decoder: Cicada cannot tell a new field from a mistake.
- To refuse every create and send of the type on the older node: it can serve them, and clients would fail.
- To check raw values from code against the registered schema: the core has no validator (ADR 0026).
