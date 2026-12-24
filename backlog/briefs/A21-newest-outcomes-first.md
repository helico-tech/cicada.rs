# A21 — The newest outcomes of a busy actor are shown

Source: the builder of A03, 2026-12-24; read in the code, not run.

## Problem

`GET /outcomes` and `GET /failures` list from old to new, a page at a time. The terminal UI shows an actor's outcomes
"newest first" by reading one page of 1,000 and turning it around (`actor_overview`,
`crates/cicada-app/src/tui/fetch.rs:189-201`). An actor with more than 1,000 outcomes in the 7 days of retention, one
message every 10 minutes, shows its oldest 1,000. What just happened is not on the screen, and nothing says so. The
page is also filtered to the exact address after it was read, so outcomes of longer addresses take places in it.

The other screens that list outcomes or failures read one page from the oldest as well: check each of them.

A user of the API has the same trouble: "the last ten outcomes of this actor" takes a walk through all pages.

## Change

1. The listings of outcomes and failures take an order: oldest first, as today, or newest first, with a cursor that goes
   on in the same direction. In the store on every backend, as a query parameter over HTTP, in the Rust client, in the
   TypeScript client and as a flag of `cicada get outcomes` and `get failures`. The default stays as it is.
2. The terminal UI asks for the newest, and says when there are more than it shows, as its other lists do.
3. With the index of A03 the first page of one actor in either order reads a page of rows, not the actor's all.

## Done when

- [x] Conformance tests on every store: newest first over several pages gives every outcome once, in reverse order of the
      default, also with several outcomes at one time.
- [x] A test: an actor with 1,001 outcomes shows its newest one at the top of its screen.
- [x] A test over HTTP for the parameter, and a bad value answers 400.
- [x] `docs/openapi.json`, `typescript/src/wire.gen.ts` and `docs/reference/cli.md` are regenerated; the HTTP, app and
      TypeScript guides name it.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
cargo test -p cicada-axum -p cicada-client && cargo test -p cicada-app --all-features
bash scripts/ci/typescript.sh
```

## Out of scope

An order for other listings.
