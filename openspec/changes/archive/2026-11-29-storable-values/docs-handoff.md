# Docs handoff for storable-values

Version: 0.28.2. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `cicada::runtime::limits::storable_text(&str) -> String` replaces every NUL with U+FFFD and changes nothing else;
  other control characters stay.
- `cicada::runtime::limits::storable_value(&Value, max_depth) -> Result<Value, NotStorable>` returns a copy with NUL
  replaced in every string and every object key, key order kept. `max_depth` counts as `MAX_DEPTH` counts (a scalar
  is 0, `{"a": 1}` is 1). A deeper value is refused with `NotStorable::TooDeep { max_depth }`, never cut; two keys that
  become equal (`"a\0"` beside `"a\u{FFFD}"`) are refused with `NotStorable::KeyClash { key }`. It walks once and
  stops at the first level beyond `max_depth`, so a value of any depth is refused without a stack overflow. The value
  is borrowed, so the caller keeps a refused value for its fallback.
- `NotStorable` is `#[non_exhaustive]`, implements `Display` ("The value is nested deeper than N levels") and
  `std::error::Error`.
- No limit, guarantee or wire format changes. The container actor's logs, reasons and progress and the core's failure
  reasons use `storable_text`, with the same output as before.

Proof: the unit tests `storable_*` in `crates/cicada/src/runtime/limits.rs` (NUL in strings, keys and array items, key
order, a value at its room and one level deeper, a key clash, 100,000 levels on a 256 KiB stack);
`a_handler_keeps_untrusted_json_in_its_state_through_storable_value` in `crates/cicada/tests/value_depth.rs`; the
rustdoc examples of both functions.

## 1. Untrusted text and JSON in the depth section

**Where.** `docs/guide/core.md`, `How deep a value can be`, after the sentence `Payloads and states can contain at most
**64 nested arrays/objects**, with no NUL in strings or keys.`

**Text.** For untrusted text and JSON (agent output, files, a repository's content), use
`cicada::runtime::limits::storable_text` and `storable_value`: they replace each NUL with U+FFFD, and
`storable_value(&value, max_depth)` refuses a value deeper than `max_depth` with `NotStorable::TooDeep`. Pass the room
left at the value's place, such as `MAX_DEPTH - 1` for a field of a struct state, and keep the JSON as text
(`value.to_string()`) when it is refused for depth. A Rust block can follow the rustdoc example of `storable_value` in
`crates/cicada/src/runtime/limits.rs`, or the handler `UntrustedActor` in `crates/cicada/tests/value_depth.rs`; no
file of `examples/` has it.

**Caveats.** Neither helper bounds length: the store does not bound the strings of a payload or a state. A value
nested inside other levels (a `Failed`, a field inside a field) has less room than `MAX_DEPTH`.

## Blocking

None. The API is added; no doctest, link, guarantee row or skill route changes.

## Status

Ran `cargo test -p cicada-examples --test docs` (11 passed). Item 1 is proposed text; no protected prose is
written.
