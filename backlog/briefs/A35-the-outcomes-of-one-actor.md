# A35 — The outcomes of one actor

Source: the build and the review of A21, 2026-12-24.

## Problem

`GET /outcomes` filters by a prefix of the address only (`OutcomesQuery` in `crates/cicada-axum/src/routes.rs`), so "the
last ten outcomes of `order/7`" also gives those of `order/71`. The terminal UI drops these itself: for a quiet actor
beside a busy one with a longer key it reads up to 10 pages of 1,000 full outcomes, every 2 s
(`crates/cicada-app/src/tui/fetch.rs`, `OUTCOME_PAGES`), and shows nothing when the busy one has more than that.

## Change

1. A filter on the exact address: `GET /outcomes?address=order/7`, `get outcomes --address`, the clients in Rust and
   TypeScript. With `prefix` as well it is an error with a reason.
2. In Rust the read takes its filters and its order as one options value with defaults, in place of five positional
   arguments of which most are `None` (`client.outcomes_newest_first(None, "counter/a", None, None, Some(10))`): one
   method for both orders. The project is before 1.0 and the owner allows breaking changes.
3. The terminal UI reads one page with it, and `OUTCOME_PAGES` goes.

## Done when

- [x] A test on every store: the outcomes of `order/7` without those of `order/71`, in both orders, with paging.
- [x] The plan tests on SQLite and PostgreSQL show that the read uses the index and no sort.
- [x] A test of the terminal UI: a quiet actor beside a busy one with a longer key shows its outcomes after one read.
- [x] `docs/guide/http.md`, `docs/guide/app.md`, `docs/guide/typescript.md`, the references and the changelog say it. A
      note in `docs/guide/app.md`: a server of before 0.41.0 answers oldest first.
- [x] The line of 144 characters in `docs/architecture.md` near `:214` is wrapped.

## Check

```sh
CICADA_PG_URL=postgres://cicada:cicada@localhost:55432/cicada cargo test -p cicada --all-features
cargo test -p cicada-axum -p cicada-client -p cicada-app --all-features
bash scripts/ci/typescript.sh
```

## Out of scope

The same filter for turns and messages, unless it comes for free.
