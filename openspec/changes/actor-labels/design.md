# Design

An actor gets labels: name and value pairs set at its create, fixed for its life, inherited by its children. They say
what an actor is about, so its key only has to identify it. Labels follow the path of the pin (ADR 0052): options of a
create, a column, the views, the remote report and the flow `Target`. Filtering the listings by labels is the next
change, `actor-label-filter`. A wire format and a schema change, so a new ADR:
[ADR 0098](../../../docs/adr/0098-names-labels-and-parents.md). No guarantee changes. **BREAKING**, 0.34.0.

## Decisions

1. **Bounds (L1).** A name follows the type-name rule, `[a-z][a-z0-9._-]*`, at most 100 characters. A value is 1 to
   100 characters with no control character (NUL included), so a table and a log line stay one line. An actor has at
   most 16 labels, its parent's included. A create with more than 16 of its own, or a bad name or value, fails at the
   call: `TurnError::Invalid` in a turn, `OpError::Invalid` (400 over HTTP, as a bad pin) outside one, and
   `StoreError::Invalid` for a commit or a remote report that carries them (checked before the store is read, with
   the pin's checks in `support::check_creates`). A child create whose own labels merged with its parent's are more
   than 16 makes the commit `CommitResult::Rejected`, as a child create of an actor with another parent does: the
   check reads the parent's row. It applies whether the child exists or not, so the answer does not depend on it.
   Not taken: an empty value (a filter `label=repo=` reads as a mistake); a separate limit for inherited labels (two
   numbers to explain); `StoreError::Invalid` for the merge (that error is for checks before the store is read).

2. **`cicada.` is reserved by a sentence, not a check (L2).** The ADR and the guide say names starting with `cicada.`
   are for Cicada's own actors. Not taken: refusing it (the ready-made actors in `cicada-actors` and later crates
   then need a way around the public API); no reservation (a ready-made actor's label could override a host's on
   inherit).

3. **Fixed at the create (L3).** A create of an actor that exists keeps its labels, as it keeps its state, parent and
   pin. Two creates of one address in one turn with different labels are invalid (`TurnError::Invalid` at the second
   call; `StoreError::Invalid` for a remote report), as for the pin. A delete and create is a new life with new labels.
   A restart in one commit (PostgreSQL resets the row in place) writes the new create's labels.

4. **A child inherits at commit, in the store (L8).** The commit merges the committing actor's stored labels with the
   child's own; its own value wins. The parent's labels are fixed, so the merge is the same on every attempt. A
   grandchild inherits through its parent's row. Every child create inherits: typed or raw (`create_child_raw`, which
   a flow's `Target::child` uses), local or in a remote report; the store sees only the `child` flag. An independent
   create and a create outside a turn inherit nothing. A supervisor's children inherit the supervisor's labels; labels
   per child entry of a supervisor are not in this change. Not taken: merging in the runtime (the claim and the lease body would carry the labels,
   and a worker over HTTP would merge too).

5. **Rust API.** `CreateOptions` gains `labels: BTreeMap<String, String>` and `label(name, value)`, and becomes
   `#[non_exhaustive]`: every literal of it breaks now anyway, and the next option will not break hosts again.
   `ActorRecord`, `ActorSnapshot` and `ActorView` gain `labels: BTreeMap<String, String>` (empty for none), after
   `pinned_to`. `ActorCreate` (the commit's create) carries the own labels. A flow's `Target` gains `label(name,
   value)`, chained after `create` or `child` like `pinned_to`; on `Target::existing` it fails the turn permanently,
   and the labels are not saved in the journal, as the pin is not. Not taken: a `LabelName` type (one more type for a
   string with a checked rule; the call checks it).

6. **Wire (L5).** `labels`, a JSON object of name to value: on `ActorCreateView` of a remote report and on the body of
   `PUT /actors/{type}/{key}`, optional and left out when empty, so every existing fixture keeps its bytes; on
   `ActorView`, always written, `{}` for none, and `{}` when read from an older server. `ActorCreateView` keeps
   `deny_unknown_fields`: an older server refuses a report with labels, so servers are upgraded before workers that
   send them, as for the pin. On a create, `"labels": {}` and `"labels": null` mean none, as an absent field does.
   `fixtures/leases.json` gains a `valid` report with labels, `accepted` cases with `{}` and `null` that name the
   valid report without labels, and `invalid` ones (a bad name, an empty value, a control character, 17 labels); other
   workers check them (ADR 0047).

7. **Storage (L7).** Migration 11 adds `actors.labels`: `jsonb NOT NULL DEFAULT '{}'` on PostgreSQL, `TEXT NOT NULL
   DEFAULT '{}'` on SQLite; the memory store keeps a map. No index here: the filter change adds the one it needs.
   `get` and `list_records` read the column. Not taken: a table `actor_labels(address, name, value)` (a join on every
   read and a cleanup on every delete, in three backends).

8. **Upgrade (L4).** The migration is additive: a node of version 10 that keeps running inserts actors without labels
   (the default `{}`) and cannot open the migrated database. A rolling deploy works; a child that an old node creates
   in it inherits nothing, and a restart in one commit by an old node on PostgreSQL (its row reset in place) keeps
   the old life's labels; the migration-11 module docs say so, as those of migration 10 do for `last_turn_at`.
   Upgrade servers before clients and workers: an older server answers a `PUT` with labels with 400 (its
   `CreateActorRequest` refuses unknown fields) and refuses a remote report with labels. No maintenance window.

9. **Outside creates and the CLI (L9).** `PUT /actors/{type}/{key}` takes `labels`; the client's
   `create_actor_with` sends them; `cicada create actor` takes `--label name=value`, repeated, split at the first
   `=`, and a bad one is a usage error (exit 2), as a bad pin is. They show as 0.33.0 showed `lastTurnAt`, with no new
   output code: `describe actor`, `get actor -o json|yaml` and the TUI's describe screen print the whole view; the
   tables and the TUI's actor facts leave them out. Not taken: a table column (a cell of up to 16 pairs); printing
   them in `TurnLog` (L6; every claim and lease body would carry them).

## Design review

Round 1 (`actor-labels.design.1`, not yet): the merge refusal became `Rejected` for every child create, and
"a create by address inherits nothing" went (`create_child_raw` inherits). Taken from the notes: the CLI follows
`lastTurnAt`, a bad `--label` exits 2, the upgrade names the old node's in-place restart and the `PUT` refusal,
`{}` and `null` mean none, and `ActorCreate` breaks too. The reviewer's question on labels per supervisor child entry
was decided in the loop: not in this change.

## Breakage

- Code: `CreateOptions { pinned_to }` literals in `cicada-axum/src/handlers.rs` and `cicada-app/src/operator.rs`
  become builder calls; `ActorView` literals in `cicada-app` tests add `labels`. Hosts' literals and exhaustive
  patterns break for `CreateOptions`, `ActorRecord`, `ActorSnapshot`, `ActorView` and `ActorCreate`
  (`cicada::store::ActorCreate`, which hosts build for `ActorSystem::complete_turn`, as `tests/completion.rs` does):
  **BREAKING**, 0.34.0, with an upgrade note in the handoff.
- No doctest, link, guarantee row or skill route breaks: no doc block builds these structs. The builder confirms with
  the `cicada-examples` doc, docs and skill tests.
- Generated: `docs/openapi.json` (`ActorView`, `CreateActorRequest`), `docs/reference/cli.md` (`create actor`).
  `fixtures/leases.json` gains cases; contracts stay.
- Handoff: the core guide (labels on a create, inheritance, bounds, the reserved prefix), the HTTP guide (`labels` on
  create and view, upgrade order), the design guide (a key identifies, labels describe, the parent owns), the upgrade
  guide (0.34.0: the breaking structs, migration 11), `docs/architecture.md` (the actor's labels, from the ADR).
