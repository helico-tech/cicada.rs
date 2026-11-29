## ADDED Requirements

### Requirement: Untrusted text can be made storable

`cicada::runtime::limits::storable_text` SHALL return its text with every NUL replaced by U+FFFD and nothing else
changed. The result SHALL pass the store's NUL check.

#### Scenario: Text with a NUL

- **WHEN** `storable_text` is given `"bad\0name\u{1b}[0m"`
- **THEN** it returns `"bad\u{FFFD}name\u{1b}[0m"`

### Requirement: An untrusted JSON value can be made storable

`storable_value(value, max_depth)` SHALL replace every NUL in a string or an object key by U+FFFD, keep key order, and
return the value when it is at most `max_depth` levels deep, counted as `MAX_DEPTH` counts. A deeper value SHALL be
refused with `NotStorable::TooDeep`, never cut. Two keys that become equal SHALL be refused with
`NotStorable::KeyClash`. The walk SHALL stop at the first level beyond `max_depth`.

#### Scenario: A NUL in a key and a string

- **WHEN** `storable_value` is given `{"k\0": ["v\0"], "b": 1}` with `max_depth` 64
- **THEN** it returns `{"k\u{FFFD}": ["v\u{FFFD}"], "b": 1}` with the keys in that order, and the result passes the
  store's check

#### Scenario: A value at its room and one level deeper

- **WHEN** `storable_value` is given nested arrays 63 levels deep and 64 levels deep (built in a loop), each with
  `max_depth` 63
- **THEN** the first is returned, and the second is `NotStorable::TooDeep` naming 63

#### Scenario: A very deep value

- **WHEN** `storable_value` is given a value 100,000 levels deep, on a thread with a stack of 256 KiB
- **THEN** it returns `NotStorable::TooDeep`, and the thread does not overflow

#### Scenario: A key clash

- **WHEN** `storable_value` is given an object with the keys `"a\0"` and `"a\u{FFFD}"`
- **THEN** it returns `NotStorable::KeyClash` with the key `"a\u{FFFD}"`

#### Scenario: A state field from untrusted JSON

- **WHEN** a handler sets a field of its struct state to `storable_value(untrusted, MAX_DEPTH - 1)`, where the
  untrusted value holds a NUL in a key and in a string
- **THEN** the message ends `done`, and the stored state holds U+FFFD in their place
