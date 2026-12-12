Verdict: not yet

## Blocking

1. **An older server silently ignores `label`.** `Params::of` (`crates/cicada-axum/src/request.rs`) reads only known query names. So `GET /actors?label=…` to an older server, or an old node in a rolling deploy, answers 200 with every actor under the prefix. A 0.34 client or `cicada get actors --label` cannot tell. A host that deletes "every actor of finding X" from that list deletes them all. `design.md` decision 5 and Breakage cover only the database. Fix: a scenario, and in decision 5 and the upgrade and HTTP handoff: "upgrade every server before a client filters; an older server ignores `label`", as ADR 0098 did for creates.

## Notes

1. Breakage says "Not BREAKING", but calls stop compiling: `&Arc<str>`, and `p.as_ref()` in generic code (E0283). Put it on the 0.34.0 BREAKING line.
2. Decision 2: the client "does the same", which implies `OpError::Invalid`, but it returns `ClientError`, and the bounds check is `pub(crate)`. Simplest: the server's 400 refuses (my pick). Otherwise make `ActorFilter::check` public.
3. A `BTreeMap` cannot hold a name twice, so "each name at most once … `OpError::Invalid` in Rust" is untestable. Say `.label` replaces an existing name's value.
4. SQLite: bind the JSON path (`json_extract(labels, ?)`), not format it into SQL, so safety does not depend on callers checking. PostgreSQL: add `@>` only when labels are given.
5. The prelude is for defining actor types; export `ActorFilter` at the root only. Core-guide handoff: on SQLite a filter without a prefix scans the table on every page.

## Questions

- Q1: Older servers: docs only (my pick), or also a client guard that refuses `list_actors_with_state` views without the filtered labels?

## Not checked

No build or tests. Not checked: SQLite quoted JSON paths, the OpenAPI output for a repeated parameter, PostgreSQL's plan for GIN with `ORDER BY address LIMIT`.
