# L02 — A projection result belongs to one life of its actor

Source: the open proposal `projection-life-identity` of the old task list (found by the review of 0.40.1). This task
needs a design first.

## Problem

ADR 0102 requires a projection result to come from the actor's current life. The projection store's design notes an
exception when the creation time repeats. On the in-memory store and on SQLite with the clock held still, a late
result for version zero of a deleted actor was accepted for its replacement, and the lag scan found nothing.

## Change

Separate the identity of a life from the creation time that is shown. Compare a private identifier that is set at
creation and at restart and stays the same across claims. Keep the allowance for an older snapshot within the same
life. If the stored form changes, append a migration and plan for writers of the older version.

## Done when

- [x] Tests on every store: the same clock tick; a clock that steps back; a restart in place; a delayed write after
      the new life has already produced rows.
- [x] No new public field.

## Check

```sh
cargo test -p cicada --all-features projection
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
```

## Out of scope

Leases for projections, a change log, projection work inside turns.

## Design

**The rule.** Every life of an actor gets a number of its own from the store, when it is created and when a commit
restarts it in place. No later life gets the same number, whatever the clock says, and claims never change it. A
projection result carries the number of the life it was read from. The store writes the result only while the actor
still has it.

**What a user sees.** Nothing new to write or to set: no public field, setting, route or error. This projection could
keep a wrong row before:

```rust
impl Projection for OpenOrders {
    // ... name, version and sources as today
    async fn rows(&self, order: &SourceActor) -> Result<Rows<OrderRow>, HandlerError> {
        let state: OrderState = serde_json::from_value(order.state.clone())?;
        let photo = self.photos.find(&state.photo).await?;    // slow
        Ok(Rows::new().row("order", order.created_at.timestamp_millis(), OrderRow { photo }))
    }
}
```

While `find` runs, `order/7` is deleted and created again within the same clock reading. Both lives are at version 0.
Before: the row of the deleted order is stored for the new one, and no scan finds it until the new order changes. Now:
the late result is refused, and the new order gets its own row. `SourceActor::created_at` stays the time that is shown.

**What is stored.** Migration 18, additive, one column on two tables:

| Store | `actors.life` | `projection_sources.source_life` |
| --- | --- | --- |
| PostgreSQL | `bigint NOT NULL`, 0 for existing rows, then `DEFAULT nextval('epoch_seq')` (no new sequence, so no new grant); a restart in place sets `life = DEFAULT` | `bigint NOT NULL DEFAULT 0` |
| SQLite | `INTEGER NOT NULL DEFAULT 0`; a create writes the next value of the new row `life` in `sequences` | the same |
| In memory | a counter in the state | in the map |

Existing actors keep life 0 and so do their handled snapshots, so an upgrade rebuilds no projection. New lives start at
1. On PostgreSQL the column with a constant default rewrites no table; it needs a short exclusive lock on `actors`. That
migration runs in a transaction after the one of 15 to 17, which lock `outcomes`: in one, the upgrade from 0.40.2 and a
commit of a running node waited for each other (found while building, with a test).
Nothing changes on the wire.

**In the code.** All private to `cicada`:

```rust
/// One life of an actor, as a projection result names it. Compared, never shown.
pub(crate) struct Life { id: i64, created_at: Timestamp }

// Backend: the record and its life, in one read. Only the projection runner calls it.
async fn projection_source(&self, address: &ActorAddress) -> StoreResult<Option<(ActorRecord, Life)>>;
// `life` replaces `created_at` here:
async fn replace_rows(&self, name, version, source, life: Life, version_of_source, rows) -> StoreResult<ReplaceResult>;
```

`replace_rows` refuses another life as `Stale`; `projection_lag` lists an actor whose handled life differs. Within one
life nothing changes: an older snapshot than the actor's is written, one older than the last written is not. `Behind`
loses `created_at`, which nothing reads.

**Nodes of the version before (0.40.2) that still run.** They do not know the column, so `Life` also compares the
creation time, as today. That covers what only they can cause:

- They create an actor: a new number on PostgreSQL through the default, 0 on SQLite. They restart one in place on
  PostgreSQL: the number stays, the creation time changes.
- They write a projection result: the first for an actor is stored with life 0, so a new node does that actor once
  more. Their own check stays the old one, so the fault can still happen through them until they stop.

So: roll as for migrations 15 to 17 (new nodes first, then stop the old ones). Nothing breaks for users.

**Tests.** Conformance, on every store: the same creation time; a clock that steps back; a restart in place; a late
write after the new life has rows; claims and a reopen keep the life. The fixture gets `set_created_at`, which writes
past the store, as PostgreSQL's clock cannot be held. One test of the runner with `TestActors` on held virtual time, and one upgrade test per SQL
store from schema 17, with the statements of an old node.

**Docs.** `architecture.md` (migration 18, Projections), a dated amendment in ADR 0102 (no guarantee changes, so no new
ADR), the upgrade guide and the changelog.

**Not taken.**

- `actors.epoch`: it changes at every claim, so it does not name a life.
- A field on `ActorRecord`: the struct is public and can be built by hand; even a private field breaks that.
- The number alone, without the creation time: a restart by an old node would then pass for the same life.
- A strictly rising creation time: it changes the time that is shown, and needs a lookup of a deleted actor's time.
- A random id: the same column with more bytes, and SQLite cannot add a column with a random default.
- Dropping `source_created_at`: old nodes write it, so the migration would not be additive.
- Unique numbers for existing actors: rewrites the table and rebuilds every projection, for no gain.
