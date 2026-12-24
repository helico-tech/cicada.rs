# K06 — A node takes the durations its schema promises

Source: the builder of T02, 2026-12-24. Confirmed by reading.

## Problem

`duration_schema` (`crates/cicada/src/retry.rs:228`) describes the durations of a retry policy and of a retention as
"an ISO-8601 or short-form string, or whole milliseconds": `anyOf` string and integer. So do `docs/openapi.json`, the
contracts that hold a policy, and the TypeScript wire types generated from them.

The decoder (`time::serde_duration`, `crates/cicada/src/time.rs:267`, through `parse_duration`, `:133`) takes only an
ISO-8601 string. `{"initial": 1000}` and `{"initial": "1s"}` fit the schema and get a 400. A person at a terminal has
to know `PT1S`.

## Change

Make the decoder keep the promise; do not narrow the schema, which would change the hash of every contract that holds
a policy.

1. A duration field reads an ISO-8601 string, a short form (`500ms`, `30s`, `5m`, `2h`, `7d`; one number and one
   unit), or a whole number of milliseconds. A negative one, a fraction as a number, and anything else is refused with
   an error that names the three forms.
2. It is still written as ISO-8601. What the store holds does not change.
3. Look for other duration fields of the HTTP API, such as the delay of a send, and give them the same rule, and
   their schema with it when that changes no contract hash. The command line has a parser of its own for short forms:
   use one parser if that is simple.
4. An older node refuses the new forms. The upgrade guide says so in one line. The wire format gets wider, so it
   needs an ADR, or an amendment of the one that covers durations.

## Done when

- [ ] A test: each form decodes to the same policy, and it is written back as ISO-8601.
- [ ] A test over HTTP: a send whose retry has `"initial": "1s"` and one with `1000` are accepted.
- [ ] A test: `-1`, `1.5`, `"1 week"` and `""` are refused, and the answer names what is accepted.
- [ ] No contract hash in `docs/reference/contracts/` changes, and the fixtures pass as they are.
- [ ] `docs/guide/http.md` names the forms where it first shows a duration.

## Check

```sh
cargo test -p cicada --all-features
cargo test -p cicada-axum --all-features
cargo test -p cicada --test fixtures
```

## Out of scope

Durations inside a user's own state and messages, unless they use `time::serde_duration`, which gets wider with this.
