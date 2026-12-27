//! The published description of an actor type and its stable hash.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::address::TypeName;
use crate::store::TypeDef;

/// JSON that is not a contract; it prints why, e.g. "Not a contract: no state schema".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ContractError(String);

/// The published description of an actor type: its name, the JSON Schema of its state and one JSON Schema per message
/// type name. It holds nothing of the type's ref: a key is one name (ADR 0021).
///
/// Its JSON form ([`Self::to_json`]) is what the TypeRegistry stores and `GET /types` serves:
/// `{"type": "sync", "state": {...}, "messages": {"FetchPage": {...}, "Run": {...}}}`, with `"version"` when the
/// version is not 1 and `"baseVersion"` when the base version is not 0 (ADR 0100), and with `"createOnSend"` when a
/// message creates an absent instance (ADR 0118).
/// It keeps the schemas' `description`s (doc comments). [`Self::hash`] is the SHA-256 of the canonical JSON without
/// them (ADR 0017), so a doc comment change keeps the hash; two nodes registering the same name must produce the same
/// hash. A contract at version 1 and base version 0 keeps the hash it had before versions existed, and one without a
/// first state the hash it had before those existed.
#[derive(Debug, Clone)]
pub struct Contract {
    type_name: TypeName,
    state_schema: Value,
    message_schemas: BTreeMap<String, Value>,
    create_on_send: Option<Value>,
    version: u32,
    base_version: u32,
    hash: String,
}

/// The highest version and base version, 2³¹−1: a PostgreSQL `integer` holds them.
pub(crate) const MAX_VERSION: u32 = i32::MAX as u32;

/// Checks a version (1 to [`MAX_VERSION`]) and a base version (0 to [`MAX_VERSION`]); the sentence names the first one
/// out of bounds.
pub(crate) fn check_versions(version: u32, base_version: u32) -> Result<(), String> {
    if !(1..=MAX_VERSION).contains(&version) {
        return Err(format!("VERSION {version} is out of bounds: it is 1 to {MAX_VERSION}"));
    }
    if base_version > MAX_VERSION {
        return Err(format!("BASE_VERSION {base_version} is out of bounds: it is 0 to {MAX_VERSION}"));
    }
    Ok(())
}

impl Contract {
    /// A contract of `type_name` with the given schemas, at version 1 and base version 0, whose instances are only
    /// created explicitly.
    pub fn new(type_name: TypeName, state_schema: Value, message_schemas: BTreeMap<String, Value>) -> Self {
        let mut contract = Self {
            type_name,
            state_schema,
            message_schemas,
            create_on_send: None,
            version: 1,
            base_version: 0,
            hash: String::new(),
        };
        contract.hash = canonical_sha256(&contract.hash_input());
        contract
    }

    /// This contract at `version` and `base_version`, with the hash of that form (ADR 0100). A node refuses to start
    /// with a version outside 1 to 2³¹−1 or a base version above 2³¹−1.
    pub fn versioned(mut self, version: u32, base_version: u32) -> Self {
        self.version = version;
        self.base_version = base_version;
        self.hash = canonical_sha256(&self.hash_input());
        self
    }

    /// This contract with the state in which a message to an absent instance creates it, or without one (`None` and
    /// JSON `null`), and with the hash of that form (ADR 0118).
    pub fn with_create_on_send(mut self, state: Option<Value>) -> Self {
        self.create_on_send = state.filter(|s| !s.is_null());
        self.hash = canonical_sha256(&self.hash_input());
        self
    }

    /// [`Self::to_json`] with every `description` keyword removed from the state and message schemas.
    fn hash_input(&self) -> Value {
        let mut json = self.to_json();
        if let Some(state) = json.get_mut("state") {
            strip_descriptions(state);
        }
        if let Some(Value::Object(messages)) = json.get_mut("messages") {
            messages.values_mut().for_each(strip_descriptions);
        }
        json
    }

    /// The type's name.
    pub fn type_name(&self) -> &TypeName {
        &self.type_name
    }

    /// The JSON Schema of the state.
    pub fn state_schema(&self) -> &Value {
        &self.state_schema
    }

    /// JSON Schema per message type name, sorted by name.
    pub fn message_schemas(&self) -> &BTreeMap<String, Value> {
        &self.message_schemas
    }

    /// True when the type accepts `message_type`.
    pub fn accepts(&self, message_type: &str) -> bool {
        self.message_schemas.contains_key(message_type)
    }

    /// Whether this is a flow's: it takes a `Continue`, and its state has an input and a journal. For the crates of
    /// this workspace: the flow routes and the limit of a token ask it.
    #[doc(hidden)]
    pub fn is_flow(&self) -> bool {
        let fields = &self.state_schema["properties"];
        self.accepts("Continue") && !fields["input"].is_null() && fields["journal"].is_object()
    }

    /// Whether this is a container job's. For the crates of this workspace: the list and the routes of container jobs
    /// and the limit of a token ask it.
    #[doc(hidden)]
    pub fn is_container_job(&self) -> bool {
        let fields = &self.state_schema["properties"];
        ["Start", "Stop", "Remove", "Poll"].iter().all(|message| self.accepts(message))
            && !fields["request"].is_null()
            && !fields["phase"].is_null()
    }

    /// The type's version ([`Actor::VERSION`](crate::Actor::VERSION)): a registration with a higher one replaces the
    /// registered contract (ADR 0100).
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The version of what Cicada writes into the type, such as a flow's journal
    /// ([`Actor::BASE_VERSION`](crate::Actor::BASE_VERSION)); 0 for an actor a host writes.
    pub fn base_version(&self) -> u32 {
        self.base_version
    }

    /// The state in which a message to an absent instance creates it
    /// ([`Actor::create_on_send`](crate::Actor::create_on_send)); `None` for a type whose instances are only created
    /// explicitly.
    pub fn create_on_send(&self) -> Option<&Value> {
        self.create_on_send.as_ref()
    }

    /// The stable hash: `sha256:` + hex of the canonical JSON, with the schemas' descriptions left out.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The contract as JSON.
    pub fn to_json(&self) -> Value {
        let mut json = json!({
            "type": self.type_name.as_str(),
            "state": self.state_schema,
            "messages": Value::Object(self.message_schemas.clone().into_iter().collect::<Map<_, _>>()),
        });
        if self.version != 1 {
            json["version"] = json!(self.version);
        }
        if self.base_version != 0 {
            json["baseVersion"] = json!(self.base_version);
        }
        if let Some(state) = &self.create_on_send {
            json["createOnSend"] = state.clone();
        }
        json
    }

    /// The registry entry for this contract.
    pub fn to_type_def(&self) -> TypeDef {
        TypeDef {
            name: self.type_name.clone(),
            contract: self.to_json(),
            contract_hash: self.hash.clone(),
            version: self.version,
            base_version: self.base_version,
        }
    }

    /// Parses a contract from its JSON form. A contract without a state schema (`state` absent or `null`) is refused.
    /// An absent `version` reads as 1 and an absent `baseVersion` as 0; one that is not a whole number from 0 to
    /// 2³²−1 is refused. An absent or `null` `createOnSend` reads as none. A `key` entry, which an earlier version
    /// wrote, is ignored, so such a contract reads as the same contract.
    pub fn from_json(json: &Value) -> Result<Self, ContractError> {
        let not = |why: &str| ContractError(format!("Not a contract: {why}"));
        let o = json.as_object().ok_or_else(|| not("not an object"))?;
        let type_name = o
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| not("no type"))
            .and_then(|t| TypeName::parse(t).map_err(|_| not("bad type name")))?;
        let state_schema = o.get("state").filter(|s| !s.is_null()).cloned().ok_or_else(|| not("no state schema"))?;
        let messages = o
            .get("messages")
            .and_then(Value::as_object)
            .ok_or_else(|| not("no messages"))?
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let number = |key: &str, default: u32| match o.get(key) {
            None => Ok(default),
            Some(v) => v.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| not(&format!("bad {key}"))),
        };
        let (version, base_version) = (number("version", 1)?, number("baseVersion", 0)?);
        Ok(Self::new(type_name, state_schema, messages)
            .with_create_on_send(o.get("createOnSend").cloned())
            .versioned(version, base_version))
    }

    /// Parses the contract of a registry entry, keeping its registered hash.
    pub fn of(def: &TypeDef) -> Result<Self, ContractError> {
        let mut contract = Self::from_json(&def.contract)?;
        contract.hash = def.contract_hash.clone();
        Ok(contract)
    }
}

impl PartialEq for Contract {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
    }
}

/// True when the schemas `a` and `b` are equal as [`Contract::hash`] compares them: with their `description`s left out.
pub(crate) fn same_schema(a: &Value, b: &Value) -> bool {
    let (mut a, mut b) = (a.clone(), b.clone());
    strip_descriptions(&mut a);
    strip_descriptions(&mut b);
    canonical_json(&a) == canonical_json(&b)
}

/// Removes the keyword `description` from `schema` and from every subschema in it. Only keywords that hold schemas are
/// walked: the keys of `properties` and the like are names (a property named `description` stays), and `const`, `enum`,
/// `default` and `examples` hold data.
fn strip_descriptions(schema: &mut Value) {
    let Value::Object(o) = schema else { return }; // a boolean schema has nothing to strip
    o.remove("description");
    crate::schema::for_each_subschema(o, &mut strip_descriptions);
}

/// Canonical JSON text: object keys sorted (by their bytes), no insignificant whitespace, array order kept.
/// Two equal JSON values always yield the same text, so the text is a stable input for hashing.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(o) => {
            let mut entries: Vec<(&String, &Value)> = o.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push('{');
            for (i, (k, v)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(v, out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(v, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Lower-case hex SHA-256 of the canonical text of `value`, prefixed with `sha256:`.
pub fn canonical_sha256(value: &Value) -> String {
    let digest = Sha256::digest(canonical_json(value).as_bytes());
    let mut hex = String::with_capacity(7 + 64);
    hex.push_str("sha256:");
    for byte in digest.iter() {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_text_sorts_keys() {
        let a = json!({"b": 1, "a": [3, {"d": null, "c": "x"}]});
        assert_eq!(canonical_json(&a), r#"{"a":[3,{"c":"x","d":null}],"b":1}"#);
        let b: Value = serde_json::from_str(r#"{"a":[3,{"c":"x","d":null}],"b":1}"#).unwrap();
        assert_eq!(canonical_sha256(&a), canonical_sha256(&b));
        assert!(canonical_sha256(&a).starts_with("sha256:"));
    }

    #[test]
    fn contract_round_trip() {
        let mut messages = BTreeMap::new();
        messages.insert("Run".to_owned(), json!({"type": "object"}));
        let c = Contract::new(TypeName::parse("sync").unwrap(), json!({}), messages);
        let parsed = Contract::from_json(&c.to_json()).unwrap();
        assert_eq!(parsed.hash(), c.hash());
        assert!(parsed.accepts("Run"));
        assert_eq!(c.to_json()["state"], json!({}));
    }

    /// type-registry, Scenarios: Existing hashes stay; A new version has a new hash.
    #[test]
    fn versions_are_in_the_json_form_and_the_hash_only_when_not_the_defaults() {
        let c = contract(json!({}), json!({"type": "object"}));
        assert_eq!((c.version(), c.base_version()), (1, 0));
        let defaults = c.clone().versioned(1, 0);
        assert_eq!(defaults.hash(), c.hash(), "the defaults keep the hash");
        assert_eq!(defaults.to_json(), c.to_json());
        let hashes: Vec<String> =
            [(1, 0), (2, 0), (1, 1), (2, 1)].map(|(v, b)| c.clone().versioned(v, b).hash().to_owned()).into();
        assert_eq!(hashes.iter().collect::<std::collections::BTreeSet<_>>().len(), 4, "each has its own hash");

        let both = c.clone().versioned(2, 1);
        assert_eq!((both.to_json()["version"].clone(), both.to_json()["baseVersion"].clone()), (json!(2), json!(1)));
        let read = Contract::from_json(&both.to_json()).unwrap();
        assert_eq!((read.version(), read.base_version(), read.hash()), (2, 1, both.hash()));
        let def = both.to_type_def();
        assert_eq!((def.version, def.base_version, def.contract_hash.as_str()), (2, 1, both.hash()));
        assert_eq!(Contract::of(&def).unwrap().version(), 2);

        let absent = Contract::from_json(&c.to_json()).unwrap();
        assert_eq!((absent.version(), absent.base_version()), (1, 0));
        for bad in [json!(-1), json!(1.5), json!("2"), json!(u64::from(u32::MAX) + 1)] {
            let mut json = c.to_json();
            json["version"] = bad.clone();
            assert_eq!(Contract::from_json(&json).unwrap_err().to_string(), "Not a contract: bad version", "{bad}");
        }
    }

    /// ADR 0118.
    #[test]
    fn a_first_state_is_in_the_json_form_and_the_hash_only_when_there_is_one() {
        let c = contract(json!({}), json!({"type": "object"}));
        for none in [None, Some(Value::Null)] {
            let same = c.clone().with_create_on_send(none);
            assert_eq!((same.hash(), same.to_json()), (c.hash(), c.to_json()));
        }
        // A property named `description` in the state is data: it counts.
        let states = [json!({}), json!({"total": 0}), json!({"total": 0, "description": ""})];
        let hashes: std::collections::BTreeSet<String> =
            states.iter().map(|s| c.clone().with_create_on_send(Some(s.clone())).hash().to_owned()).collect();
        assert!(hashes.len() == 3 && !hashes.contains(c.hash()), "{hashes:?}");

        let shared = json!({"total": 0, "description": "x", "ratio": 1.5});
        // The same hash is in the test of `typescript/test/t.test.ts`.
        let hash = "sha256:b4fe4201c27f3f57992d55ee423827e588e49ef7ac88e4de63c359327b208a7b";
        assert_eq!(c.clone().with_create_on_send(Some(shared)).hash(), hash);

        let with = c.clone().versioned(2, 0).with_create_on_send(Some(states[1].clone()));
        assert_eq!(with.hash(), c.clone().with_create_on_send(Some(states[1].clone())).versioned(2, 0).hash());
        assert_eq!(with.to_json()["createOnSend"], states[1]);
        let read = Contract::from_json(&with.to_json()).unwrap();
        assert_eq!((read.create_on_send(), read.hash()), (Some(&states[1]), with.hash()));
        let mut null = c.to_json();
        null["createOnSend"] = Value::Null;
        assert_eq!(Contract::from_json(&null).unwrap().hash(), c.hash());
    }

    #[test]
    fn versions_are_checked_against_their_bounds() {
        assert!(check_versions(1, 0).is_ok());
        assert!(check_versions(MAX_VERSION, MAX_VERSION).is_ok());
        assert_eq!(check_versions(0, 0).unwrap_err(), "VERSION 0 is out of bounds: it is 1 to 2147483647");
        assert!(check_versions(MAX_VERSION + 1, 0).unwrap_err().starts_with("VERSION 2147483648"));
        assert!(check_versions(1, MAX_VERSION + 1).unwrap_err().starts_with("BASE_VERSION 2147483648"));
    }

    #[test]
    fn the_json_form_holds_no_key() {
        let json = contract(json!({}), json!({"type": "object"})).to_json();
        let mut keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["messages", "state", "type"]);
    }

    #[test]
    fn a_contract_of_an_earlier_version_with_key_fields_reads_as_the_same_contract() {
        let c = contract(json!({}), json!({"type": "object"}));
        let mut earlier = c.to_json();
        earlier["key"] = json!(["tenant"]);
        let read = Contract::from_json(&earlier).unwrap();
        assert_eq!(read.hash(), c.hash());
        assert_eq!(read.to_json(), c.to_json());
    }

    #[test]
    fn a_contract_without_a_state_schema_is_refused() {
        let mut json = contract(json!({"type": "object"}), json!({"type": "object"})).to_json();
        json["state"] = Value::Null;
        assert_eq!(Contract::from_json(&json).unwrap_err().to_string(), "Not a contract: no state schema");
        json.as_object_mut().unwrap().remove("state");
        assert_eq!(Contract::from_json(&json).unwrap_err().to_string(), "Not a contract: no state schema");
    }

    /// Scenario: A contract that is not an object.
    #[test]
    fn a_contract_that_is_not_an_object_is_a_contract_error() {
        let e: ContractError = Contract::from_json(&json!(5)).unwrap_err();
        assert_eq!(e.to_string(), "Not a contract: not an object");
    }

    #[test]
    fn the_json_form_of_a_type_that_keeps_no_data_has_its_state_schema() {
        let schema = crate::schema::root_schema::<crate::NoState>();
        let c = contract(schema.clone(), json!({"type": "object"}));
        assert_eq!(c.to_json()["state"], schema);
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(Contract::from_json(&c.to_json()).unwrap().state_schema(), &schema);
    }

    fn contract(state: Value, message: Value) -> Contract {
        let messages = BTreeMap::from([("Run".to_owned(), message)]);
        Contract::new(TypeName::parse("sync").unwrap(), state, messages)
    }

    /// A state schema with a description at every place where schemars nests schemas, all set to `text`.
    fn documented(text: &str) -> Value {
        json!({
            "title": "State",
            "description": text,
            "type": "object",
            "properties": {
                "note": {"description": text, "type": "string"},
                "inner": {"type": "object", "properties": {"deep": {"description": text, "type": "integer"}}},
                "list": {"type": "array", "items": {"description": text, "type": "string"}},
                "either": {"anyOf": [{"description": text, "type": "string"}, {"type": "null"}]},
                "tuple": {"type": "array", "prefixItems": [{"description": text}]},
                "map": {"type": "object", "additionalProperties": {"description": text, "type": "string"}},
                "pick": {"oneOf": [{"description": text, "const": "a"}], "allOf": [{"description": text}]},
                "neg": {"not": {"description": text}},
                "cond": {"if": {"description": text}, "then": {"description": text}, "else": {"description": text}},
                "shared": {"$ref": "#/$defs/Shared"}
            },
            "patternProperties": {"^x-": {"description": text}},
            "$defs": {"Shared": {"description": text, "type": "object"}}
        })
    }

    #[test]
    fn descriptions_do_not_count_in_the_hash_but_stay_in_the_json() {
        let message = |text: &str| json!({"title": "Run", "description": text, "type": "object", "properties": {}});
        let old = contract(documented("old"), message("old"));
        let new = contract(documented("new, reworded"), message("new"));
        assert_eq!(old.hash(), new.hash());
        assert_eq!(old.to_json()["state"]["properties"]["inner"]["properties"]["deep"]["description"], "old");
        assert_eq!(new.to_json()["messages"]["Run"]["description"], "new");
        let mut bare = documented("x");
        strip_descriptions(&mut bare);
        assert!(!canonical_json(&bare).contains("description"), "{bare}");
        let without = contract(bare, json!({"title": "Run", "type": "object", "properties": {}}));
        assert_eq!(without.hash(), old.hash());
    }

    #[test]
    fn a_property_definition_or_message_named_description_still_counts() {
        let base = contract(json!({"type": "object", "properties": {}}), json!({"type": "object"}));
        let property = contract(
            json!({"type": "object", "properties": {"description": {"type": "string"}}}),
            json!({"type": "object"}),
        );
        let property_typed = contract(
            json!({"type": "object", "properties": {"description": {"type": "integer"}}}),
            json!({"type": "object"}),
        );
        let definition = contract(
            json!({"type": "object", "properties": {}, "$defs": {"description": {"type": "string"}}}),
            json!({"type": "object"}),
        );
        let in_default = contract(
            json!({"type": "object", "properties": {}, "default": {"description": "x"}}),
            json!({"type": "object"}),
        );
        let mut hashes: Vec<&str> =
            [&base, &property, &property_typed, &definition, &in_default].iter().map(|c| c.hash()).collect();
        hashes.sort();
        hashes.dedup();
        assert_eq!(hashes.len(), 5, "each contract has its own hash");

        let named = |schema: Value| {
            let messages = BTreeMap::from([("description".to_owned(), schema)]);
            Contract::new(TypeName::parse("sync").unwrap(), json!({}), messages)
        };
        assert_ne!(named(json!({"type": "object"})).hash(), named(json!({"type": "string"})).hash());
        assert!(named(json!({"type": "object"})).accepts("description"));
    }
}
