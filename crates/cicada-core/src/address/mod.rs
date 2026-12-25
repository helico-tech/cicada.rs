//! Actor addresses: a type name plus a key, written `sync/acme`, and the typed refs that build them.

mod actor_ref;
pub mod percent;
mod reader;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

pub use actor_ref::{ActorRef, RefBinding};

/// A malformed type name or actor address.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct AddressError(String);

impl AddressError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// The name of an actor type, e.g. `sync` or `billing.v2.invoices`: it matches `[a-z][a-z0-9._-]*`, at most
/// [`Self::MAX_LENGTH`] characters. It is the type's identity in the store.
///
/// Serialized as its string.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TypeName(String);

impl TypeName {
    /// The longest type name.
    pub const MAX_LENGTH: usize = 100;

    /// Checks `name`.
    pub fn parse(name: &str) -> Result<Self, AddressError> {
        let valid = name.len() <= Self::MAX_LENGTH
            && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
        if valid {
            Ok(Self(name.to_owned()))
        } else {
            Err(AddressError::new(format!(
                "Invalid type name '{name}': use [a-z][a-z0-9._-]*, at most {} characters",
                Self::MAX_LENGTH
            )))
        }
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for TypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TypeName({})", self.0)
    }
}

impl FromStr for TypeName {
    type Err = AddressError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for TypeName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TypeName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// The address of one actor instance: its type name and its key, written `type/key` (`sync/acme`) and always held in
/// canonical form.
///
/// A key is one name (ADR 0021), or [`Self::SINGLETON_KEY`] for a singleton. A name is any non-empty text. In the key
/// it keeps `A-Z a-z 0-9 . _ ~ -` and `:` as they are and percent-encodes every other character (see [`percent`]), so
/// a key never holds a `/`. A `:` separates nothing: `account/acme:7` is the address of the name `acme:7`. Two
/// addresses are equal exactly when their canonical strings are equal, so `a/%7e` and `a/~` denote the same instance.
/// The key `.` or `..` is refused, because URL parsing would remove it.
///
/// Serialized as its text form; ordered by it. The text form is also the address's path below `/actors/` over HTTP.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ActorAddress {
    // `value` first: the derived ordering compares canonical strings.
    value: String,
    type_name: TypeName,
}

impl ActorAddress {
    /// The key of a singleton: the instance of a type whose ref is a unit struct.
    pub const SINGLETON_KEY: &'static str = "_";

    /// Parses `type/key` into its canonical address.
    pub fn parse(text: &str) -> Result<Self, AddressError> {
        let (type_name, key) = text
            .split_once('/')
            .ok_or_else(|| AddressError::new(format!("An actor address is type/key, was '{text}'")))?;
        let type_name = TypeName::parse(type_name)?;
        let name = percent::decode(key)?;
        Self::of(&type_name, &name).map_err(|e| AddressError::new(format!("Invalid address '{text}': {e}")))
    }

    /// Builds the address of the actor `name` of `type_name`, percent-encoding the name as needed. The singleton is
    /// the name [`Self::SINGLETON_KEY`].
    pub fn of(type_name: &TypeName, name: &str) -> Result<Self, AddressError> {
        if name.is_empty() {
            return Err(AddressError::new("The key must not be empty"));
        }
        let key = percent::encode(name);
        if key == "." || key == ".." {
            return Err(AddressError::new(format!("The key must not be '{key}'")));
        }
        Ok(Self { value: format!("{type_name}/{key}"), type_name: type_name.clone() })
    }

    /// The canonical text form, e.g. `sync/acme`.
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// The type name.
    pub fn type_name(&self) -> &TypeName {
        &self.type_name
    }

    /// The canonical key, e.g. `acme` or `jan%40example.com`.
    pub fn key(&self) -> &str {
        &self.value[self.type_name.as_str().len() + 1..]
    }

    /// The decoded name, e.g. `acme` or `jan@example.com`; [`Self::SINGLETON_KEY`] for a singleton.
    pub fn name(&self) -> String {
        percent::decode(self.key()).expect("a canonical key decodes")
    }

    /// True when this address's text form starts with `prefix`: `sync/` is one type, `sync/ac` a key prefix.
    pub fn has_prefix(&self, prefix: &str) -> bool {
        self.value.starts_with(prefix)
    }

    /// A short, stable key for a child of this actor, from this address and a `name` the parent chooses (ADR 0099):
    /// the same address and name give the same key on every node and after every restart, so a turn that runs again
    /// reaches the same child.
    ///
    /// The key is the first 60 bits of SHA-256 over the UTF-8 bytes of [`Self::as_str`], one `0x00` byte and the UTF-8
    /// bytes of `name`, written as 12 characters of lower-case base32 (`a-z2-7`), most significant bits first. The
    /// rule never changes; `fixtures/canonical.json` holds cases for other implementations. Any name is taken, an empty
    /// one too, and the key needs no percent-encoding.
    ///
    /// Keys of one type share one space: two children of a type collide with a chance of about n²/2⁶¹, one in two
    /// million at a million children. A collision across parents rejects the commit when both are made as children
    /// (ADR 0019); an independent create with a colliding key reaches the other actor, and two names of one parent
    /// that collide reach one child. The name must be unique across every life of this address: after a delete and a
    /// create the same name gives the same key, so it holds something unique to the work, not a counter that restarts.
    ///
    /// ```
    /// use cicada::ActorAddress;
    ///
    /// let parent = ActorAddress::parse("runs.run/monorepo-5924").unwrap();
    /// let key = parent.child_key("triage-3");
    /// assert_eq!(key.len(), 12);
    /// assert_eq!(key, parent.child_key("triage-3"));
    /// assert_ne!(key, parent.child_key("triage-4"));
    /// ```
    pub fn child_key(&self, name: &str) -> String {
        const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
        let digest = Sha256::new()
            .chain_update(self.value.as_bytes())
            .chain_update([0u8])
            .chain_update(name.as_bytes())
            .finalize();
        let bits = u64::from_be_bytes(digest[..8].try_into().expect("a SHA-256 digest has 32 bytes")) >> 4;
        (0..12).rev().map(|i| char::from(ALPHABET[((bits >> (5 * i)) & 31) as usize])).collect()
    }
}

impl fmt::Display for ActorAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.value)
    }
}

impl fmt::Debug for ActorAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ActorAddress({})", self.value)
    }
}

impl FromStr for ActorAddress {
    type Err = AddressError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl AsRef<str> for ActorAddress {
    fn as_ref(&self) -> &str {
        &self.value
    }
}

impl Serialize for ActorAddress {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.value)
    }
}

impl<'de> Deserialize<'de> for ActorAddress {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

impl schemars::JsonSchema for ActorAddress {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ActorAddress".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "string", "pattern": "^[a-z][a-z0-9._-]*/[^/]+$" })
    }

    fn inline_schema() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> TypeName {
        TypeName::parse(n).unwrap()
    }

    #[test]
    fn type_names() {
        for good in ["sync", "billing.v2.invoices", "a-b_c", "x1"] {
            assert_eq!(name(good).as_str(), good);
        }
        for bad in ["", "Sync", "1a", ".a", "a/b", "a b", &"a".repeat(101)] {
            assert!(TypeName::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parses_to_canonical_form() {
        let a = ActorAddress::parse("sync/acme").unwrap();
        assert_eq!((a.type_name().as_str(), a.key(), a.as_str()), ("sync", "acme", "sync/acme"));
        assert_eq!(ActorAddress::parse("a/%7e").unwrap(), ActorAddress::parse("a/~").unwrap());
        assert_eq!(ActorAddress::parse("b/x:7").unwrap().name(), "x:7");
        assert_eq!(ActorAddress::parse("b/x%3A7").unwrap().as_str(), "b/x:7");
        for bad in ["sync", "sync/", "/x", "sync/a/b", "Sync/a", "a/b c", "a/.", "a/..", "a/%2E"] {
            assert!(ActorAddress::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_name_with_a_slash_is_encoded_and_a_colon_kept() {
        let a = ActorAddress::of(&name("files"), "a/b c:d").unwrap();
        assert_eq!(a.as_str(), "files/a%2Fb%20c:d");
        assert_eq!(a.name(), "a/b c:d");
        assert_eq!(ActorAddress::parse(a.as_str()).unwrap(), a);
    }

    #[test]
    fn the_singleton_and_an_empty_name() {
        let a = ActorAddress::of(&name("cleanup"), ActorAddress::SINGLETON_KEY).unwrap();
        assert_eq!(a.as_str(), "cleanup/_");
        assert!(ActorAddress::of(&name("x"), "").is_err());
    }

    fn is_child_key(key: &str) -> bool {
        key.len() == 12 && key.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    }

    #[test]
    fn a_child_key_is_twelve_base32_characters_and_the_same_for_the_same_input() {
        let parent = ActorAddress::parse("runs.run/monorepo-5924").unwrap();
        let key = parent.child_key("triage-3");
        assert!(is_child_key(&key), "{key}");
        assert_eq!(key, ActorAddress::parse("runs.run/monorepo-5924").unwrap().child_key("triage-3"));
        assert_ne!(key, parent.child_key("triage-4"));
        assert_ne!(key, ActorAddress::parse("runs.run/monorepo-5925").unwrap().child_key("triage-3"));
        assert_ne!(key, ActorAddress::parse("runs.other/monorepo-5924").unwrap().child_key("triage-3"));
        for odd in ["", "\0", "a\0b", "a/b", "ü✓"] {
            let k = parent.child_key(odd);
            assert!(is_child_key(&k), "{odd:?}: {k}");
            assert_ne!(k, key, "{odd:?}");
        }
        assert_ne!(parent.child_key(""), parent.child_key("\0"));
        // The NUL ends the address: moving a character across it gives another input.
        let a = ActorAddress::parse("t/ab").unwrap();
        let b = ActorAddress::parse("t/a").unwrap();
        assert_ne!(a.child_key("c"), b.child_key("bc"));
    }

    #[test]
    fn a_ref_with_one_string_field_takes_a_child_key_unchanged() {
        #[derive(Clone, Serialize, Deserialize)]
        struct Run {
            id: String,
        }
        impl ActorRef for Run {
            const TYPE: &'static str = "runs.run";
            type Message = ();
        }
        let key = ActorAddress::parse("runs.run/monorepo-5924").unwrap().child_key("triage-3");
        let address = Run { id: key.clone() }.address().unwrap();
        assert_eq!(address.key(), key);
        assert_eq!(address.name(), key);
        assert_eq!(RefBinding::<Run>::new().unwrap().from_address(&address).unwrap().id, key);
    }
}
