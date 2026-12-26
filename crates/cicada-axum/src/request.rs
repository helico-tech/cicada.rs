//! Request parsing: the raw actor path, query parameters and bodies.

use axum::extract::{OriginalUri, Query, Request};
use axum::http::{Uri, header};
use cicada::runtime::limits::MAX_LABELS;
use cicada::store::{MessageId, NodeId, OutcomeStatus, Page, PageCursor};
use cicada::time::{MAX_INSTANT, Timestamp, format_instant, parse_instant};
use cicada::{ActorAddress, ActorFilter, MessageFilter, OutcomesQuery, WatchTarget};
use futures::StreamExt;
use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::MAX_PAGE_SIZE;
use crate::problem::ApiProblem;

/// The request as the client sent it (path and query), also when the API is nested under a prefix: the problem
/// `instance`.
pub fn instance(req: &Request) -> String {
    let uri = req.extensions().get::<OriginalUri>().map(|o| &o.0).unwrap_or(req.uri());
    uri.path_and_query().map(|pq| pq.as_str().to_owned()).unwrap_or_else(|| uri.path().to_owned())
}

/// The actor that a request addresses whose path is `root`, such as `/actors/`, and then `{type}/{key}`. The two
/// segments are read raw (still percent-encoded), so that an encoded `/` in a name is not mistaken for the end of the
/// key.
pub fn address(uri: &Uri, root: &str) -> Result<ActorAddress, ApiProblem> {
    let path = uri.path();
    let below = path.strip_prefix(root).unwrap_or(path);
    let mut segments = below.split('/');
    match (segments.next(), segments.next()) {
        (Some(type_name), Some(key)) => {
            ActorAddress::parse(&format!("{type_name}/{key}")).map_err(|e| ApiProblem::bad_request(e.to_string()))
        }
        _ => Err(ApiProblem::bad_request(format!("The path is {root}{{type}}/{{key}}"))),
    }
}

/// A message id path parameter.
pub(crate) fn message_id(raw: &str) -> Result<MessageId, ApiProblem> {
    MessageId::new(raw).map_err(|_| ApiProblem::bad_request("Missing message id"))
}

/// The decoded query parameters.
pub struct Params(Vec<(String, String)>);

impl Params {
    /// The parameters of `uri`; a query that does not parse is `400`.
    pub fn of(uri: &Uri) -> Result<Self, ApiProblem> {
        Query::<Vec<(String, String)>>::try_from_uri(uri)
            .map(|q| Params(q.0))
            .map_err(|e| ApiProblem::bad_request(format!("Malformed query: {e}")))
    }

    /// The first value of `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Every value of `name`, which may be repeated.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// The `node` filter of a listing; an absent or blank value lists every node.
    pub fn node(&self) -> Option<NodeId> {
        self.get("node").and_then(|n| NodeId::new(n).ok())
    }

    /// The `watcher` of a watch, `None` when absent; a value that is no address is `400`.
    pub fn watcher(&self) -> Result<Option<ActorAddress>, ApiProblem> {
        self.address("watcher")
    }

    /// The address in the parameter `name`, `None` when absent; a value that is no address is `400`.
    pub fn address(&self, name: &str) -> Result<Option<ActorAddress>, ApiProblem> {
        self.get(name)
            .map(|raw| ActorAddress::parse(raw).map_err(|e| ApiProblem::bad_request(format!("{name}: {e}"))))
            .transpose()
    }

    /// The `target` of a watch, `None` when absent; a value that is no target is `400`.
    pub fn target(&self) -> Result<Option<WatchTarget>, ApiProblem> {
        self.get("target")
            .map(|raw| WatchTarget::parse(raw).map_err(|e| ApiProblem::bad_request(e.to_string())))
            .transpose()
    }

    /// The `prefix` of the addresses to list; empty for all.
    pub fn prefix(&self) -> String {
        self.get("prefix").unwrap_or_default().to_owned()
    }

    /// The `prefix` and every `label` of an actor listing, and whether the request had a `label`. Each `label` is
    /// `name=value`, split at the first `=`; one without `=`, a name given twice or more than
    /// [`MAX_LABELS`](cicada::runtime::limits::MAX_LABELS) of them is `400`. The system checks the bounds of each.
    pub fn actor_filter(&self) -> Result<(ActorFilter, bool), ApiProblem> {
        let mut filter = ActorFilter::prefix(self.prefix());
        let raw: Vec<&str> = self.all("label").collect();
        if raw.len() > MAX_LABELS {
            return Err(ApiProblem::bad_request(format!("At most {MAX_LABELS} labels are allowed, got {}", raw.len())));
        }
        for label in &raw {
            let Some((name, value)) = label.split_once('=') else {
                return Err(ApiProblem::bad_request(format!("A label is name=value: '{label}'")));
            };
            if filter.labels.contains_key(name) {
                return Err(ApiProblem::bad_request(format!("The label '{name}' is given twice")));
            }
            filter = filter.label(name, value);
        }
        Ok((filter, !raw.is_empty()))
    }

    /// Every `filter` of a projection read, `field=value` split at the first `=`, so that no field name is reserved and
    /// a value may hold `=`; one without `=` is `400`. The read checks the fields against the declared ones.
    pub fn projection_filters(&self) -> Result<Vec<(&str, &str)>, ApiProblem> {
        self.all("filter")
            .map(|raw| {
                raw.split_once('=').ok_or_else(|| ApiProblem::bad_request(format!("A filter is field=value: '{raw}'")))
            })
            .collect()
    }

    /// The `cursor` of a listing.
    pub fn cursor(&self) -> Option<PageCursor> {
        self.get("cursor").filter(|c| !c.is_empty()).map(|c| PageCursor(c.to_owned()))
    }

    /// The `limit` of a listing.
    pub fn limit(&self) -> Result<usize, ApiProblem> {
        let Some(raw) = self.get("limit") else {
            return Ok(Page::<()>::DEFAULT_SIZE);
        };
        raw.parse::<usize>()
            .ok()
            .filter(|l| (1..=MAX_PAGE_SIZE).contains(l))
            .ok_or_else(|| ApiProblem::bad_request(format!("limit must be a number in 1..{MAX_PAGE_SIZE}: '{raw}'")))
    }

    /// The pending messages to list. The read checks the bounds of the filters.
    pub fn message_filter(&self) -> Result<MessageFilter, ApiProblem> {
        let mut filter = MessageFilter::prefix(self.prefix());
        filter.message_type = self.text("messageType");
        filter.correlation_id = self.text("correlationId");
        filter.overdue = self.flag("overdue")?.unwrap_or(false);
        Ok(filter)
    }

    /// The outcomes to list, in which order and which page. That `address` and `prefix` exclude each other, and the
    /// bounds of the filters, are checked by the read.
    pub fn outcomes_query(&self) -> Result<OutcomesQuery, ApiProblem> {
        let mut query = OutcomesQuery::new().prefix(self.prefix()).limit(self.limit()?);
        query.address = self.address("address")?;
        query.status = self.status()?;
        query.since = self.instant("since")?;
        query.until = self.instant("until")?;
        query.handled = self.flag("handled")?;
        query.message_type = self.text("messageType");
        query.correlation_id = self.text("correlationId");
        query.error_contains = self.text("errorContains");
        query.node = self
            .get("node")
            .map(|node| NodeId::new(node).map_err(|e| ApiProblem::bad_request(format!("node: {e}"))))
            .transpose()?;
        query.newest_first = self.descending()?;
        query.cursor = self.cursor();
        Ok(query)
    }

    /// The text of the filter `name`, `None` when absent.
    fn text(&self, name: &str) -> Option<String> {
        self.get(name).map(str::to_owned)
    }

    /// The `true` or `false` of the parameter `name`; `None` when absent.
    pub fn flag(&self, name: &str) -> Result<Option<bool>, ApiProblem> {
        match self.get(name) {
            None => Ok(None),
            Some("true") => Ok(Some(true)),
            Some("false") => Ok(Some(false)),
            Some(other) => Err(ApiProblem::bad_request(format!("{name} must be true or false: '{other}'"))),
        }
    }

    /// The `status` of the outcomes to list; `None` for all.
    fn status(&self) -> Result<Option<OutcomeStatus>, ApiProblem> {
        let Some(raw) = self.get("status") else {
            return Ok(None);
        };
        OutcomeStatus::from_wire_name(raw).map(Some).ok_or_else(|| {
            ApiProblem::bad_request(format!("status must be done, failed, cancelled or purged: '{raw}'"))
        })
    }

    /// Whether `order` asks for the reverse order: `desc`, against `asc` or none.
    pub fn descending(&self) -> Result<bool, ApiProblem> {
        match self.get("order") {
            None | Some("asc") => Ok(false),
            Some("desc") => Ok(true),
            Some(other) => Err(ApiProblem::bad_request(format!("order must be asc or desc: '{other}'"))),
        }
    }

    /// The instant in the parameter `name`, within the range every backend stores; `None` when absent.
    pub fn instant(&self, name: &str) -> Result<Option<Timestamp>, ApiProblem> {
        let Some(raw) = self.get(name) else {
            return Ok(None);
        };
        let instant = parse_instant(raw)
            .map_err(|_| ApiProblem::bad_request(format!("{name} must be an ISO-8601 instant: '{raw}'")))?;
        if instant > MAX_INSTANT {
            return Err(ApiProblem::bad_request(format!(
                "{name} must lie between -100000-01-01T00:00:00Z and {}: '{raw}'",
                format_instant(MAX_INSTANT)
            )));
        }
        Ok(Some(instant))
    }
}

/// Decodes the request body strictly (see [`cicada::api`]); `None` for an empty body. A body larger than `limit`
/// bytes is refused with `413`: by its `Content-Length` when given, otherwise while reading, which stops one byte past
/// the limit.
pub async fn body<T: DeserializeOwned>(req: Request, limit: usize) -> Result<Option<T>, ApiProblem> {
    let bytes = bounded_bytes(req, limit).await?;
    let text = String::from_utf8(bytes)
        .map_err(|e| ApiProblem::bad_request(format!("Unreadable request body: not UTF-8: {e}")))?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    let malformed = |e: serde_json::Error| ApiProblem::bad_request(format!("Malformed JSON body: {e}"));
    // Every request body is an object; serde's derived structs would also take an array of the fields.
    let value: serde_json::Value = serde_json::from_str(&text).map_err(malformed)?;
    if !value.is_object() {
        return Err(ApiProblem::bad_request(format!("Malformed JSON body: expected a JSON object, was {text}")));
    }
    T::deserialize(value).map(Some).map_err(malformed)
}

/// The request body, refused with `413` when it is larger than `limit` bytes: by its `Content-Length` when given,
/// otherwise while reading, which stops one byte past the limit.
async fn bounded_bytes(req: Request, limit: usize) -> Result<Vec<u8>, ApiProblem> {
    let declared = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|len| len > limit as u64) {
        return Err(ApiProblem::too_large(limit));
    }
    let mut stream = req.into_body().into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ApiProblem::bad_request(format!("Unreadable request body: {e}")))?;
        bytes.extend_from_slice(&chunk);
        if bytes.len() > limit {
            return Err(ApiProblem::too_large(limit));
        }
    }
    Ok(bytes)
}

/// Decodes the body of a remote turn operation (`/leases`, ADR 0040) strictly, before any operation: the size limit
/// of [`body`], then one JSON object with nothing after it, no key twice in any object at any depth (compared after
/// decoding escapes), within serde_json's nesting limit, and the fields of `T` (see [`cicada::api::leases`]). Every
/// refusal but the size is `400`.
pub(crate) async fn unique_body<T: DeserializeOwned>(req: Request, limit: usize) -> Result<T, ApiProblem> {
    let bytes = bounded_bytes(req, limit).await?;
    let malformed = |e: serde_json::Error| ApiProblem::bad_request(format!("Malformed JSON body: {e}"));
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(ApiProblem::bad_request("Malformed JSON body: the body is empty; expected a JSON object"));
    }
    let mut deserializer = serde_json::Deserializer::from_slice(&bytes);
    let UniqueKeys(value) = UniqueKeys::deserialize(&mut deserializer).map_err(malformed)?;
    deserializer.end().map_err(malformed)?;
    if !value.is_object() {
        return Err(ApiProblem::bad_request("Malformed JSON body: expected a JSON object"));
    }
    T::deserialize(value).map_err(malformed)
}

/// A JSON value read with the keys of every object unique: a repeated key, also one spelled with other escapes, is an
/// error instead of the last value winning.
struct UniqueKeys(serde_json::Value);

impl<'de> Deserialize<'de> for UniqueKeys {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueKeysVisitor).map(UniqueKeys)
    }
}

struct UniqueKeysVisitor;

impl<'de> Visitor<'de> for UniqueKeysVisitor {
    type Value = serde_json::Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(v.into())
    }

    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(v.into())
    }

    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(serde_json::Value::Null, serde_json::Value::Number))
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(v.into())
    }

    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(v.into())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(serde_json::Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(UniqueKeys(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(serde_json::Value::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(serde::de::Error::custom(format!("duplicate key {key:?}")));
            }
            let UniqueKeys(value) = map.next_value()?;
            object.insert(key, value);
        }
        Ok(serde_json::Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address_of(path: &str) -> Result<ActorAddress, ApiProblem> {
        address(&path.parse::<Uri>().unwrap(), "/actors/")
    }

    #[test]
    fn the_first_two_segments_are_the_address() {
        assert_eq!(address_of("/actors/a/b").unwrap().as_str(), "a/b");
        assert_eq!(address_of("/actors/a/b/messages").unwrap().as_str(), "a/b");
        assert_eq!(address_of("/actors/a/messages").unwrap().key(), "messages");
    }

    #[test]
    fn keys_stay_canonical_and_a_colon_is_part_of_the_name() {
        assert_eq!(address_of("/actors/c/a%20b%2fc%c3%a9").unwrap().as_str(), "c/a%20b%2Fc%C3%A9");
        assert_eq!(address_of("/actors/c/x%3Ay").unwrap().as_str(), "c/x:y");
        assert_eq!(address_of("/actors/c/x:y").unwrap().name(), "x:y");
        for bad in ["/actors/c/%zz", "/actors/c/%C3", "/actors/c/%2E%2E", "/actors/C/x"] {
            assert!(address_of(bad).is_err(), "{bad}");
        }
    }
}
