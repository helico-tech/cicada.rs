# Design

A user who puts untrusted text or JSON into a state or a payload must today copy the container actor's NUL
replacement and write their own depth walk, or the turn fails at the store's check (a NUL, ADR 0029's 64 levels). Two
Factory actors stalled that way. This change adds two public helpers next to the limits they serve. The owner's
standing autonomy covers these picks.

## Decisions

1. **In `cicada::runtime::limits`**, next to `MAX_DEPTH` and the private `check_json` they mirror. The module is
   already public and is where a user finds the limits. Not taken: `cicada::message` (it encodes typed values and
   holds no limit; the proposal's guess predates a look at the code).
2. **`pub fn storable_text(text: &str) -> String`**: every NUL replaced by U+FFFD, nothing else changed. Other
   control characters stay, as in the container actor. Not taken: `Cow<str>` (saves one allocation, but every caller
   stores an owned `String`, and `text::plain` and `completion::sanitize` return one too).
3. **`pub fn storable_value(value: &Value, max_depth: usize) -> Result<Value, NotStorable>`**: builds a new value with
   NUL replaced by U+FFFD in every string and every object key, key order kept (serde_json's `preserve_order`, on for
   the workspace). It walks once and stops at the first level beyond `max_depth`, as `check_json` does, so a value of
   any depth gets an error, not a stack overflow. It borrows (design review 1): a refused value is never dropped inside
   the call, whose recursive drop could overflow, the caller keeps it for decision 5's fallback, and nothing is ever
   half cleaned. The cost is one copy of the strings. Not taken: by move (drops a refused deep value inside the call
   and loses the fallback); `&mut Value` (a refusal leaves it half cleaned); a check-only `is_storable`.
4. **`max_depth` is a parameter, counted as `MAX_DEPTH` counts** (a scalar is 0, `{"a": 1}` is 1). A value is almost
   always a field inside a state or a payload, so its room is `MAX_DEPTH` minus the levels around it; the doc comment
   shows `MAX_DEPTH - 1` for a field of a struct state. Not taken: always `MAX_DEPTH` (a value that passes would
   still fail at save when nested in a field, which is the bug this change removes).
5. **Refuse on depth, never cut.** A value deeper than `max_depth` is `NotStorable::TooDeep { max_depth }`. Cutting
   deeper levels to `null` or to a marker string changes the value's shape without a word: a typed reader then fails
   to decode it, or reads a marker as data. The caller picks its own fallback; the doc comment names the simple one:
   keep `value.to_string()`, a string, which is 0 levels deep. Not taken: cut to `null`; cut to a marker such as
   `"…"` (both silent loss).
6. **A key clash is refused.** Two keys that become the same after the replacement (`"a\0"` beside `"a\u{FFFD}"`)
   are `NotStorable::KeyClash { key }`, with the cleaned key. Not taken: last one wins (silent loss of a value).
7. **`NotStorable`** is `#[non_exhaustive]`, derives `Clone, Debug, PartialEq, Eq`, and implements `Display` and
   `std::error::Error`. `TooDeep` reads "The value is nested deeper than {max_depth} levels", in the words of the
   store's own refusal. A typed error lets a caller match `TooDeep` for its fallback. Not taken: `String` errors like
   the private checks (a public API should be matchable).
8. **No length bound.** The store bounds the envelope fields, not the strings of a payload or a state, so length is
   not a matter of storability. A user who wants a bound, like the container actor's logs and reasons, cuts it
   themselves. Not taken: a `max_chars` parameter (a policy, not a limit; it would not fit logs, which keep the end).
9. **The container actor's `text::plain` goes, its callers use `storable_text`**; `logs` and `reason` keep their
   bounds and tests. The core's `completion::sanitize` calls `storable_text` too. Same output, no contract change.
   Not taken: moving `logs` and `reason` into the core (bounds are the actor's policy, decision 8). **The flow stays
   as it is**: its `reason` cut and its own `check_depth` have their own limits and error words in stored results
   (ADR 0080); a one-line `replace` gains nothing from the helper, and leaving it keeps `cicada-actors` out of this
   change.
10. **No ADR, no wire change.** No guarantee, limit or format changes; two functions and a type are added.
    CHANGELOG: an Added line.

## Tests

- Unit tests in `limits.rs`: a NUL in a string, in a key and in an array item becomes U+FFFD; key order is kept; a
  value exactly `max_depth` deep is returned, one level deeper is `TooDeep`; a key clash is `KeyClash`; the output of
  `storable_value(v, MAX_DEPTH)` passes `check_json`; `storable_text` leaves other control characters alone.
- The deep-value test of `check_json`'s spec, for `storable_value`: 100,000 levels built iteratively on a 256 KiB
  stack, refused; the test leaks its own value (`std::mem::forget`), whose drop would overflow.
- A runtime test on virtual time with `TestActors`: a handler stores `storable_value(untrusted, MAX_DEPTH - 1)` of a
  value with a NUL in a key and a string in a field of its state; the message ends `done` and the state holds U+FFFD.
- The container actor's `text.rs` tests and `tests/actor.rs` pass unchanged.

## Docs this breaks

None: the API is added, no doctest, link, guarantee row or skill route changes. The docs handoff asks for two
sentences after "Payloads and states can contain at most 64 nested arrays/objects" in `docs/guide/core.md`: use
`storable_text` and `storable_value` for untrusted text and JSON, pass the room left at the value's place, and keep
the JSON as text when it is refused for depth.
