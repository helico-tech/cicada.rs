//! Limits on the envelope fields of a send and on a payload or a state. Within them every backend stores a message
//! without error; beyond them a send is refused before it reaches the store, the same way on every backend: from
//! outside an actor as a bad request (`400`), inside a turn with a [`crate::turn::TurnError::Invalid`] at the call. No
//! field, and no string or key of a payload or state, may contain a NUL character (PostgreSQL text and JSONB cannot
//! hold one), and a payload or a state holds at most [`MAX_DEPTH`] arrays and objects inside each other (ADR 0029).
//! [`storable_text`] and [`storable_value`] make untrusted text and JSON fit those two rules.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::address::TypeName;
use crate::store::{MessageId, NodeId};

/// Longest message id.
pub const MAX_ID_LENGTH: usize = 200;
/// Longest message type name.
pub const MAX_TYPE_LENGTH: usize = 200;
/// Longest correlation id.
pub const MAX_CORRELATION_ID_LENGTH: usize = 1_000;
/// Most headers on one message.
pub const MAX_HEADERS: usize = 64;
/// Longest header name.
pub const MAX_HEADER_NAME_LENGTH: usize = 200;
/// Longest header value.
pub const MAX_HEADER_VALUE_LENGTH: usize = 4_000;
/// Deepest payload or state: the most arrays and objects inside each other. `{"a": {"b": 1}}` is 2 deep, a scalar 0.
/// A view of a value at this depth is at most 69 levels deep, which every JSON parser that allows 128 reads (ADR 0029).
pub const MAX_DEPTH: usize = 64;
/// Deepest state or message schema that [`ActorSystem::register_contract`](super::ActorSystem::register_contract)
/// accepts, counted as [`MAX_DEPTH`] counts a value. The stored contract and a type view add at most two levels and the
/// type list four, so every JSON parser that allows 128 reads them. Not a limit on values, nor on local hosting.
pub const MAX_SCHEMA_DEPTH: usize = 120;
/// Most labels on one actor, its parent's included (ADR 0098).
pub const MAX_LABELS: usize = 16;
/// Longest label value. A label name follows the rule of a [`TypeName`], at most [`TypeName::MAX_LENGTH`] characters.
pub const MAX_LABEL_VALUE_LENGTH: usize = 100;

/// What is wrong with the text `name` that is only for display, if anything: more than `max` characters, or a NUL.
pub(crate) fn text_problem(name: &str, text: &str, max: usize) -> Option<String> {
    if text.contains('\0') {
        return Some(format!("{name} must not contain a NUL character"));
    }
    (text.chars().count() > max).then(|| format!("{name} must be at most {max} characters long"))
}

/// Checks the fields of one send, naming the first field that is out of bounds. Lengths count characters.
pub(crate) fn check(
    id: &MessageId,
    message_type: &str,
    correlation_id: Option<&str>,
    headers: &BTreeMap<String, String>,
) -> Result<(), String> {
    field("id", id.as_str(), MAX_ID_LENGTH)?;
    field("type", message_type, MAX_TYPE_LENGTH)?;
    if let Some(c) = correlation_id {
        field("correlationId", c, MAX_CORRELATION_ID_LENGTH)?;
    }
    if headers.len() > MAX_HEADERS {
        return Err(format!("At most {MAX_HEADERS} headers are allowed, got {}", headers.len()));
    }
    for (name, value) in headers {
        check_header(name, value)?;
    }
    Ok(())
}

/// Checks the name and the value of one header, naming the one that is out of bounds.
pub(crate) fn check_header(name: &str, value: &str) -> Result<(), String> {
    field("header name", name, MAX_HEADER_NAME_LENGTH)?;
    field(&format!("header '{name}'"), value, MAX_HEADER_VALUE_LENGTH)
}

/// Checks a send's envelope and payload.
pub(crate) fn check_envelope(
    id: &MessageId,
    message_type: &str,
    payload: &Value,
    correlation_id: Option<&str>,
    headers: &BTreeMap<String, String>,
) -> Result<(), String> {
    check(id, message_type, correlation_id, headers)?;
    check_json("payload", Some(payload))
}

/// Checks that no string and no object key in `value` contains a NUL character, and that it is at most [`MAX_DEPTH`]
/// deep, naming the first problem it meets. One walk, which stops at the first level beyond the limit, so it refuses a
/// value of any depth without overflowing a stack.
pub(crate) fn check_json(what: &str, value: Option<&Value>) -> Result<(), String> {
    match value.map(|v| walk(v, 0, MAX_DEPTH, true)) {
        Some(Err(problem)) => Err(problem.text(what, MAX_DEPTH)),
        _ => Ok(()),
    }
}

/// Checks only that `value` is at most [`MAX_DEPTH`] deep: a stored payload that an operator retries was checked for a
/// NUL character when it was written.
pub(crate) fn check_depth(what: &str, value: &Value) -> Result<(), String> {
    walk(value, 0, MAX_DEPTH, false).map_err(|problem| problem.text(what, MAX_DEPTH))
}

/// Checks a contract that is registered without hosting: the state and each message schema is an object or a boolean,
/// at most [`MAX_SCHEMA_DEPTH`] deep and free of NUL characters, and each message name obeys the send limits of a type
/// name, its versions are within their bounds, and its first state can be stored. Names the first problem it meets.
pub(crate) fn check_contract(contract: &crate::contract::Contract) -> Result<(), String> {
    crate::contract::check_versions(contract.version(), contract.base_version())?;
    check_schema("state schema", contract.state_schema())?;
    for (name, schema) in contract.message_schemas() {
        field("message name", name, MAX_TYPE_LENGTH)?;
        check_schema(&format!("schema of message '{name}'"), schema)?;
    }
    contract.create_on_send().map_or(Ok(()), check_first_state)
}

/// Checks that an actor can be created with the first state of its type (ADR 0118): what a create checks of a state.
pub(crate) fn check_first_state(state: &Value) -> Result<(), String> {
    crate::message::check_not_null("first state", state)?;
    check_json("first state", Some(state))
}

fn check_schema(what: &str, schema: &Value) -> Result<(), String> {
    if !(schema.is_object() || schema.is_boolean()) {
        return Err(format!("The {what} is not an object or a boolean"));
    }
    walk(schema, 0, MAX_SCHEMA_DEPTH, true).map_err(|problem| problem.text(what, MAX_SCHEMA_DEPTH))
}

/// What [`walk`] found.
enum Problem {
    Nul,
    TooDeep,
}

impl Problem {
    fn text(&self, what: &str, max: usize) -> String {
        match self {
            Problem::Nul => format!("The {what} contains a NUL character"),
            Problem::TooDeep => format!("The {what} is nested deeper than {max} levels"),
        }
    }
}

/// Walks `value`, which is inside `depth` arrays and objects, looking for a NUL character when `nul` is set. It calls
/// itself at most `max` times: a container inside `max` others is refused before its items are walked.
fn walk(value: &Value, depth: usize, max: usize, nul: bool) -> Result<(), Problem> {
    let nested = |depth: usize| if depth < max { Ok(depth + 1) } else { Err(Problem::TooDeep) };
    match value {
        Value::Object(o) => {
            let inner = nested(depth)?;
            for (k, v) in o {
                if nul && k.contains('\0') {
                    return Err(Problem::Nul);
                }
                walk(v, inner, max, nul)?;
            }
            Ok(())
        }
        Value::Array(a) => {
            let inner = nested(depth)?;
            a.iter().try_for_each(|v| walk(v, inner, max, nul))
        }
        Value::String(s) if nul && s.contains('\0') => Err(Problem::Nul),
        _ => Ok(()),
    }
}

/// `text` with every NUL character replaced by U+FFFD and nothing else changed, so that it can go into a payload or a
/// state. Other control characters stay.
///
/// ```
/// use cicada::runtime::limits::storable_text;
///
/// assert_eq!(storable_text("bad\0name"), "bad\u{FFFD}name");
/// ```
pub fn storable_text(text: &str) -> String {
    text.replace('\0', "\u{FFFD}")
}

/// A copy of `value` that a payload or a state can hold: every NUL character in a string or an object key replaced by
/// U+FFFD, key order kept. A value deeper than `max_depth`, counted as [`MAX_DEPTH`] counts (a scalar is 0 deep,
/// `{"a": 1}` 1), is refused, never cut; so are two keys that become equal. The walk stops at the first level beyond
/// `max_depth`, so a value of any depth is refused without overflowing a stack.
///
/// A value is mostly a field inside a state or a payload: pass the room left at its place, such as `MAX_DEPTH - 1` for
/// a field of a struct state. When a value is refused for depth, `value.to_string()` keeps it as text, 0 levels deep.
///
/// ```
/// use cicada::runtime::limits::{MAX_DEPTH, NotStorable, storable_value};
/// use serde_json::json;
///
/// let untrusted = json!({"k\0": ["v\0"], "b": 1});
/// let field = storable_value(&untrusted, MAX_DEPTH - 1).unwrap();
/// assert_eq!(field, json!({"k\u{FFFD}": ["v\u{FFFD}"], "b": 1}));
///
/// let deep = json!([[[1]]]);
/// assert_eq!(storable_value(&deep, 2), Err(NotStorable::TooDeep { max_depth: 2 }));
/// let fallback = storable_value(&deep, 2).unwrap_or_else(|_| deep.to_string().into());
/// assert_eq!(fallback, json!("[[[1]]]"));
/// ```
pub fn storable_value(value: &Value, max_depth: usize) -> Result<Value, NotStorable> {
    storable(value, 0, max_depth)
}

/// Why [`storable_value`] refused a value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotStorable {
    /// The value is nested deeper than `max_depth` levels.
    TooDeep {
        /// The depth the value was given.
        max_depth: usize,
    },
    /// Two keys of one object are the same once their NUL characters are replaced.
    KeyClash {
        /// The key, with U+FFFD in place of each NUL.
        key: String,
    },
}

impl std::fmt::Display for NotStorable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotStorable::TooDeep { max_depth } => write!(f, "The value is nested deeper than {max_depth} levels"),
            NotStorable::KeyClash { key } => write!(f, "Two keys of an object become '{key}'"),
        }
    }
}

impl std::error::Error for NotStorable {}

/// [`storable_value`] of `value`, which is inside `depth` arrays and objects. It calls itself at most `max` times, as
/// [`walk`] does.
fn storable(value: &Value, depth: usize, max: usize) -> Result<Value, NotStorable> {
    let nested = |depth: usize| if depth < max { Ok(depth + 1) } else { Err(NotStorable::TooDeep { max_depth: max }) };
    Ok(match value {
        Value::Object(o) => {
            let inner = nested(depth)?;
            let mut out = Map::with_capacity(o.len());
            for (k, v) in o {
                let key = storable_text(k);
                if out.contains_key(&key) {
                    return Err(NotStorable::KeyClash { key });
                }
                out.insert(key, storable(v, inner, max)?);
            }
            Value::Object(out)
        }
        Value::Array(a) => {
            let inner = nested(depth)?;
            Value::Array(a.iter().map(|v| storable(v, inner, max)).collect::<Result<_, _>>()?)
        }
        Value::String(s) => Value::String(storable_text(s)),
        other => other.clone(),
    })
}

/// Checks the bounds of a pin ([`CreateOptions::pinned_to`](crate::CreateOptions::pinned_to)): at most
/// [`MAX_ID_LENGTH`] characters and no NUL, as a claim owner. A [`NodeId`] is never blank.
pub(crate) fn check_pin(pin: &NodeId) -> Result<(), String> {
    field("pinnedTo", pin.as_str(), MAX_ID_LENGTH)
}

/// Checks the labels of a create (ADR 0098), naming the first problem: at most [`MAX_LABELS`], each name matching
/// `[a-z][a-z0-9._-]*` and at most [`TypeName::MAX_LENGTH`] characters, each value 1 to [`MAX_LABEL_VALUE_LENGTH`]
/// characters with no control character.
pub(crate) fn check_labels(labels: &BTreeMap<String, String>) -> Result<(), String> {
    if labels.len() > MAX_LABELS {
        return Err(format!("At most {MAX_LABELS} labels are allowed, got {}", labels.len()));
    }
    for (name, value) in labels {
        if TypeName::parse(name).is_err() {
            return Err(format!(
                "Invalid label name '{}': use [a-z][a-z0-9._-]*, at most {} characters",
                name.escape_debug(),
                TypeName::MAX_LENGTH
            ));
        }
        let length = value.chars().count();
        if length == 0 || length > MAX_LABEL_VALUE_LENGTH {
            return Err(format!(
                "The value of label '{name}' has {length} characters; it needs 1 to {MAX_LABEL_VALUE_LENGTH}"
            ));
        }
        if value.chars().any(char::is_control) {
            return Err(format!("The value of label '{name}' contains a control character"));
        }
    }
    Ok(())
}

/// Refuses a text of more than `max` characters, and one with a NUL.
pub(crate) fn field(what: &str, value: &str, max: usize) -> Result<(), String> {
    let length = value.chars().count();
    if length > max {
        return Err(format!("The {what} is too long: {length} characters, at most {max}"));
    }
    if value.contains('\0') {
        return Err(format!("The {what} contains a NUL character"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn checks_fields() {
        let id = MessageId::new("x").unwrap();
        assert!(check(&id, "Run", None, &BTreeMap::new()).is_ok());
        assert!(check(&id, &"t".repeat(201), None, &BTreeMap::new()).is_err());
        assert!(check(&id, "a\0b", None, &BTreeMap::new()).is_err());
        let many: BTreeMap<String, String> = (0..65).map(|i| (format!("h{i}"), "v".to_owned())).collect();
        assert!(check(&id, "Run", None, &many).unwrap_err().contains("At most 64"));
        assert!(check_json("payload", Some(&json!({"a": ["x\u{0}"]}))).is_err());
        assert!(check_json("payload", Some(&json!({"a\u{0}": 1}))).is_err());
        assert!(check_json("payload", Some(&json!({"a": 1}))).is_ok());
    }

    /// Scenario: Reject labels beyond the bounds. The name rule, the value's length and control characters, and the
    /// count, each at its limit and one past it.
    #[test]
    fn labels_are_checked_against_their_bounds() {
        let one = |name: &str, value: &str| check_labels(&BTreeMap::from([(name.to_owned(), value.to_owned())]));
        assert_eq!(one("repo", "monorepo"), Ok(()));
        assert_eq!(one("a.b_c-9", &"v".repeat(100)), Ok(()));
        assert_eq!(one(&"n".repeat(100), "é"), Ok(()));
        for bad in ["", "Repo", "9repo", "re po", "repo/x", "rëpo", &"n".repeat(101)] {
            assert!(one(bad, "v").unwrap_err().starts_with("Invalid label name"), "{bad:?}");
        }
        assert!(one("repo", "").unwrap_err().contains("0 characters"));
        assert!(one("repo", &"v".repeat(101)).unwrap_err().contains("101 characters"));
        for bad in ["a\0b", "a\nb", "a\tb", "\u{7f}", "\u{85}"] {
            assert!(one("repo", bad).unwrap_err().contains("control character"), "{bad:?}");
        }
        let many = |n: usize| (0..n).map(|i| (format!("l{i}"), "v".to_owned())).collect::<BTreeMap<_, _>>();
        assert_eq!(check_labels(&many(16)), Ok(()));
        assert_eq!(check_labels(&many(17)).unwrap_err(), "At most 16 labels are allowed, got 17");
        assert_eq!(check_labels(&BTreeMap::new()), Ok(()));
    }

    /// A value `levels` deep: `wrap` puts one more level around the innermost value `leaf`, without recursion.
    fn nested(levels: usize, leaf: Value, wrap: impl Fn(usize, Value) -> Value) -> Value {
        (0..levels).fold(leaf, |inner, level| wrap(level, inner))
    }

    fn in_array(_: usize, inner: Value) -> Value {
        Value::Array(vec![json!(1), inner])
    }

    fn in_object(_: usize, inner: Value) -> Value {
        json!({"a": 1, "next": inner})
    }

    fn mixed(level: usize, inner: Value) -> Value {
        if level.is_multiple_of(2) { in_array(level, inner) } else { in_object(level, inner) }
    }

    /// Scenario of the limit (value-depth): 64 levels are accepted and 65 refused, in arrays, in objects and in both.
    #[test]
    fn a_value_of_64_levels_is_accepted_and_one_of_65_refused() {
        type Wrap = fn(usize, Value) -> Value;
        for (shape, wrap) in [("arrays", in_array as Wrap), ("objects", in_object), ("mixed", mixed)] {
            // The innermost level is a container of its own: `[]`, then 63 more around it.
            let at_limit = nested(MAX_DEPTH - 1, json!([]), wrap);
            assert_eq!(check_json("payload", Some(&at_limit)), Ok(()), "{shape}");
            assert_eq!(check_depth("state", &at_limit), Ok(()), "{shape}");
            let beyond = wrap(0, at_limit);
            let refused = "The payload is nested deeper than 64 levels";
            assert_eq!(check_json("payload", Some(&beyond)).unwrap_err(), refused, "{shape}");
            assert_eq!(check_depth("state", &beyond).unwrap_err(), "The state is nested deeper than 64 levels");
        }
        assert_eq!(check_json("payload", Some(&nested(MAX_DEPTH, json!(1), in_object))), Ok(()), "a scalar is 0 deep");
        assert!(check_json("payload", Some(&nested(MAX_DEPTH, json!({}), in_object))).is_err());
    }

    #[test]
    fn a_scalar_is_0_deep_and_an_empty_container_1() {
        for scalar in [json!(null), json!(true), json!(1.5), json!("x")] {
            assert_eq!(check_json("state", Some(&scalar)), Ok(()));
        }
        assert_eq!(check_json("state", None), Ok(()));
        let one_deep = |v: Value| nested(MAX_DEPTH - 1, v, in_array);
        assert_eq!(check_json("state", Some(&one_deep(json!([])))), Ok(()));
        assert!(check_json("state", Some(&one_deep(json!([[]])))).is_err());
    }

    /// A NUL character at the limit is found, in a string and in a key; the depth check alone ignores it.
    #[test]
    fn a_nul_character_at_depth_is_found() {
        for leaf in [json!(["x\u{0}"]), json!({"a\u{0}": 1})] {
            let deep = nested(MAX_DEPTH - 1, leaf, mixed);
            assert_eq!(check_json("payload", Some(&deep)).unwrap_err(), "The payload contains a NUL character");
            assert_eq!(check_depth("payload", &deep), Ok(()));
        }
    }

    /// Scenario: A very deep value. 100,000 levels are refused on a thread with a stack of 256 KiB, naming the limit.
    /// The value is built without recursion and leaked: serde_json drops it with a walk that calls itself, which would
    /// overflow.
    #[test]
    fn a_value_100000_levels_deep_is_refused_on_a_small_stack() {
        let check = || {
            let value = nested(100_000, json!(1), |_, inner| Value::Array(vec![inner]));
            let refused = (check_json("payload", Some(&value)), check_depth("payload", &value));
            std::mem::forget(value);
            refused
        };
        let refused = std::thread::Builder::new().stack_size(256 << 10).spawn(check).unwrap().join().unwrap();
        let expected = Err("The payload is nested deeper than 64 levels".to_owned());
        assert_eq!(refused, (expected.clone(), expected));
    }

    /// Scenario: Text with a NUL. The NUL becomes U+FFFD; other control characters stay.
    #[test]
    fn storable_text_replaces_only_nul() {
        assert_eq!(storable_text("bad\0name\u{1b}[0m"), "bad\u{FFFD}name\u{1b}[0m");
        assert_eq!(storable_text("tab\tline\n\u{7}"), "tab\tline\n\u{7}");
        assert_eq!(field("text", &storable_text("a\0b"), 10), Ok(()));
    }

    /// Scenario: A NUL in a key and a string. Both become U+FFFD, in an array item too, the key order is kept, and the
    /// result passes the store's check.
    #[test]
    fn storable_value_replaces_nul_in_strings_and_keys_and_keeps_key_order() {
        let value = json!({"k\u{0}": ["v\u{0}"], "b": 1, "a": {"x\u{0}y": "z"}});
        let stored = storable_value(&value, MAX_DEPTH).unwrap();
        assert_eq!(stored, json!({"k\u{FFFD}": ["v\u{FFFD}"], "b": 1, "a": {"x\u{FFFD}y": "z"}}));
        let keys: Vec<&str> = stored.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["k\u{FFFD}", "b", "a"]);
        assert_eq!(check_json("payload", Some(&stored)), Ok(()));
        for scalar in [json!(null), json!(true), json!(1.5), json!("x")] {
            assert_eq!(storable_value(&scalar, 0), Ok(scalar));
        }
    }

    /// Scenario: A value at its room and one level deeper, in arrays, in objects and in both.
    #[test]
    fn storable_value_returns_a_value_at_its_room_and_refuses_one_level_deeper() {
        type Wrap = fn(usize, Value) -> Value;
        let room = MAX_DEPTH - 1;
        for (shape, wrap) in [("arrays", in_array as Wrap), ("objects", in_object), ("mixed", mixed)] {
            let at_room = nested(room - 1, json!([]), wrap);
            assert_eq!(storable_value(&at_room, room).as_ref(), Ok(&at_room), "{shape}");
            let beyond = wrap(0, at_room);
            assert_eq!(storable_value(&beyond, room), Err(NotStorable::TooDeep { max_depth: 63 }), "{shape}");
        }
        let full = nested(MAX_DEPTH - 1, json!(["a\u{0}"]), mixed);
        assert_eq!(check_json("payload", Some(&storable_value(&full, MAX_DEPTH).unwrap())), Ok(()));
        assert_eq!(NotStorable::TooDeep { max_depth: 63 }.to_string(), "The value is nested deeper than 63 levels");
    }

    /// Scenario: A key clash. `"a\0"` beside `"a\u{FFFD}"` is refused with the cleaned key, in either order.
    #[test]
    fn storable_value_refuses_a_key_clash() {
        let clash = NotStorable::KeyClash { key: "a\u{FFFD}".to_owned() };
        assert_eq!(storable_value(&json!({"a\u{0}": 1, "a\u{FFFD}": 2}), MAX_DEPTH), Err(clash.clone()));
        assert_eq!(storable_value(&json!({"a\u{FFFD}": 1, "a\u{0}": 2}), MAX_DEPTH), Err(clash.clone()));
        assert_eq!(storable_value(&json!([{"b": {"a\u{0}": 1, "a\u{FFFD}": 2}}]), MAX_DEPTH), Err(clash));
    }

    /// Scenario: A very deep value. 100,000 levels are refused on a thread with a stack of 256 KiB. The value is
    /// leaked, as its drop would overflow.
    #[test]
    fn storable_value_refuses_a_value_100000_levels_deep_on_a_small_stack() {
        let check = || {
            let value = nested(100_000, json!("x\u{0}"), |_, inner| Value::Array(vec![inner]));
            let refused = storable_value(&value, MAX_DEPTH);
            std::mem::forget(value);
            refused
        };
        let refused = std::thread::Builder::new().stack_size(256 << 10).spawn(check).unwrap().join().unwrap();
        assert_eq!(refused, Err(NotStorable::TooDeep { max_depth: MAX_DEPTH }));
    }
}
