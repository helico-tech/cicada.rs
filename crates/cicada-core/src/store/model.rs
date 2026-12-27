use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::address::{ActorAddress, TypeName};
use crate::retention::Retention;
use crate::retry::RetryPolicy;
use crate::runtime::{NodeSettings, WorkerAbout, limits};
use crate::time::{self, MAX_DELAY, MAX_INSTANT, TimeError, Timestamp};
use crate::watch::{FailureCause, WatchChange};

/// An id that is not valid: a [`MessageId`] or [`NodeId`] that is blank. It prints why, e.g. "MessageId must not be
/// blank".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct IdError(String);

macro_rules! string_id {
    ($(#[$doc:meta])* $name:ident, $what:literal) => {
        $(#[$doc])*
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// Wraps `value`; fails when it is blank.
            pub fn new(value: impl Into<String>) -> Result<Self, IdError> {
                let value = value.into();
                if value.trim().is_empty() {
                    return Err(IdError(concat!($what, " must not be blank").to_owned()));
                }
                Ok(Self(value))
            }

            /// The id text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;

            fn try_from(value: String) -> Result<Self, IdError> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                stringify!($name).into()
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({ "type": "string", "minLength": 1 })
            }

            fn inline_schema() -> bool {
                true
            }
        }
    };
}

string_id! {
    /// Unique id of a message. A UUID string by convention; the dedup key for sends.
    MessageId, "MessageId"
}

impl MessageId {
    /// A new random (version 4) UUID id.
    pub fn random() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

string_id! {
    /// Identity of a node, recorded as the owner of the leases it holds.
    NodeId, "NodeId"
}

impl NodeId {
    /// A random node id, `node-` plus eight hex digits.
    pub fn random() -> Self {
        Self(format!("node-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]))
    }
}

/// Opaque position in a paged listing; pass [`Page::next`] back to continue.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PageCursor(pub String);

impl fmt::Display for PageCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for PageCursor {
    fn from(cursor: &str) -> Self {
        Self(cursor.to_owned())
    }
}

impl From<String> for PageCursor {
    fn from(cursor: String) -> Self {
        Self(cursor)
    }
}

/// One page of a listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    /// The items of this page, in the listing's order.
    pub items: Vec<T>,
    /// Cursor for the following page, or `None` when this is the last page.
    pub next: Option<PageCursor>,
}

impl<T> Page<T> {
    /// Default page size for listings.
    pub const DEFAULT_SIZE: usize = 100;

    /// A page of `items` followed by `next`.
    pub fn new(items: Vec<T>, next: Option<PageCursor>) -> Self {
        Self { items, next }
    }
}

/// Which instances a listing of actors returns: those whose address starts with [`Self::prefix`], that have every label
/// of [`Self::labels`] with that value and that are paused as [`Self::paused`] asks. A prefix converts into a filter
/// without labels, so `system.list_actors("runs.", None, 100)` lists as before.
///
/// ```
/// use cicada::ActorFilter;
///
/// let filter = ActorFilter::prefix("runs.").label("repo", "monorepo").label("finding", "fafe3eb5");
/// assert_eq!(filter.labels.len(), 2);
///
/// // The actors that somebody paused and forgot.
/// let paused = ActorFilter::new().paused(true);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ActorFilter {
    /// A plain string prefix of the canonical address; empty for every address.
    pub prefix: String,
    /// The labels an instance must have, name to value, all of them (ADR 0098); empty for no label condition. A name
    /// follows the rule of a [`TypeName`] and a value has 1 to
    /// [`MAX_LABEL_VALUE_LENGTH`](crate::runtime::limits::MAX_LABEL_VALUE_LENGTH) characters; at most
    /// [`MAX_LABELS`](crate::runtime::limits::MAX_LABELS). A listing refuses a filter beyond these bounds.
    pub labels: BTreeMap<String, String>,
    /// `true` for only the instances whose mailbox is paused, `false` for only the others; `None` for all.
    pub paused: Option<bool>,
}

impl ActorFilter {
    /// Every instance: no prefix and no labels.
    pub fn new() -> Self {
        Self::default()
    }

    /// The instances whose address starts with `prefix`.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: prefix.into(), ..Self::default() }
    }

    /// Only the instances whose mailbox is paused, or with `false` only the others.
    pub fn paused(mut self, paused: bool) -> Self {
        self.paused = Some(paused);
        self
    }

    /// Also requires the label `name` with `value`; replaces the value of a `name` given before.
    pub fn label(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(name.into(), value.into());
        self
    }

    /// Checks the labels against the bounds of a label, naming the first problem.
    pub(crate) fn check(&self) -> Result<(), String> {
        crate::runtime::limits::check_labels(&self.labels)
    }

    /// True when an instance with this `address`, `labels` and pause passes the filter.
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn matches(&self, address: &str, labels: &BTreeMap<String, String>, paused: bool) -> bool {
        address.starts_with(&self.prefix)
            && self.paused.is_none_or(|wanted| wanted == paused)
            && self.labels.iter().all(|(name, value)| labels.get(name) == Some(value))
    }
}

impl From<&str> for ActorFilter {
    fn from(prefix: &str) -> Self {
        Self::prefix(prefix)
    }
}

impl From<&String> for ActorFilter {
    fn from(prefix: &String) -> Self {
        Self::prefix(prefix.as_str())
    }
}

impl From<String> for ActorFilter {
    fn from(prefix: String) -> Self {
        Self::prefix(prefix)
    }
}

/// Which actors a bulk action takes: [`ActorSystem::bulk_pause_actors`](crate::ActorSystem::bulk_pause_actors),
/// [`bulk_resume_actors`](crate::ActorSystem::bulk_resume_actors) and
/// [`bulk_delete_actors`](crate::ActorSystem::bulk_delete_actors) (ADR 0144). They refuse an empty selection, so that a
/// value that got lost cannot select every actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActorSelection {
    /// These actors, at least one and at most [`BULK_LIMIT`](crate::runtime::BULK_LIMIT); ones that do not exist are
    /// skipped.
    Addresses(Vec<ActorAddress>),
    /// The actors that pass the filter, which needs a prefix that is not empty, or a label.
    /// [`ActorSystem::list_actors`](crate::ActorSystem::list_actors) with the same filter lists them.
    Matching(ActorFilter),
}

/// Which pending messages a listing returns: those of the actors whose address starts with [`Self::prefix`], of one
/// type or one correlation id when it names them, or only the overdue ones. A `&str` or `String` converts into the filter
/// of that prefix, so `system.list_pending("order/", None, 100)` lists as before.
///
/// ```
/// use cicada::MessageFilter;
///
/// // What waits longest: the first message of each actor that nobody runs, although it is due.
/// let overdue = MessageFilter::prefix("order/").overdue();
/// // Everything of one request that has not ended.
/// let request = MessageFilter::new().correlation_id("req-8f1c");
/// # let _ = (overdue, request);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MessageFilter {
    /// A plain string prefix of the canonical address; empty for every address.
    pub prefix: String,
    /// Only messages of this type. There is no index for it, so a page looks at no more than 10,000 messages: it may
    /// hold fewer than its limit, or none, while it has a `next`.
    pub message_type: Option<String>,
    /// Only messages with this correlation id. Together with [`Self::overdue`] a page may be short, as with
    /// [`Self::message_type`].
    pub correlation_id: Option<String>,
    /// Only the first message of each actor that is due while no turn runs and the actor itself is not paused, the
    /// longest overdue first: what waits because there are too few nodes, none that hosts the type, or because the type
    /// is paused ([`ActorSystem::pause_type`](crate::ActorSystem::pause_type)). Without it the messages come in the
    /// order of address, delivery time and sequence.
    pub overdue: bool,
    /// The most messages (with `overdue` actors) that a page looks at with a filter that has no index, for tests;
    /// `None` for [`MOST_LOOKED_AT`].
    pub(crate) look_at: Option<usize>,
}

impl MessageFilter {
    /// Every pending message.
    pub fn new() -> Self {
        Self::default()
    }

    /// The messages of the actors whose address starts with `prefix`.
    pub fn prefix(prefix: impl Into<String>) -> Self {
        Self { prefix: prefix.into(), ..Self::default() }
    }

    /// Only messages of the type `name`, as in the `type` of their envelope.
    pub fn message_type(mut self, name: impl Into<String>) -> Self {
        self.message_type = Some(name.into());
        self
    }

    /// Only messages with the correlation id `id`.
    pub fn correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    /// Only the first message of each actor that is due while no turn runs, the longest overdue first.
    pub fn overdue(mut self) -> Self {
        self.overdue = true;
        self
    }

    /// Checks the bounds of the filters, naming the first problem.
    pub(crate) fn check(&self) -> Result<(), String> {
        check_filter("messageType", self.message_type.as_deref(), limits::MAX_TYPE_LENGTH)?;
        check_filter("correlationId", self.correlation_id.as_deref(), limits::MAX_CORRELATION_ID_LENGTH)
    }

    /// True when `message` passes the type and the correlation id.
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn matches(&self, message: &Message) -> bool {
        self.message_type.as_ref().is_none_or(|name| message.message_type == *name)
            && self.correlation_id.as_ref().is_none_or(|id| message.correlation_id.as_ref() == Some(id))
    }

    /// The most rows a page looks at, when a filter has no index: the type, and with [`Self::overdue`] the correlation
    /// id too, as the listing then goes by actor.
    pub(crate) fn bound(&self) -> Option<usize> {
        let unindexed = self.message_type.is_some() || self.overdue && self.correlation_id.is_some();
        unindexed.then(|| self.look_at.unwrap_or(MOST_LOOKED_AT))
    }
}

impl From<&str> for MessageFilter {
    fn from(prefix: &str) -> Self {
        Self::prefix(prefix)
    }
}

impl From<&String> for MessageFilter {
    fn from(prefix: &String) -> Self {
        Self::prefix(prefix.as_str())
    }
}

impl From<String> for MessageFilter {
    fn from(prefix: String) -> Self {
        Self::prefix(prefix)
    }
}

/// The most rows that one page of a listing looks at for a filter without an index (ADR 0130). A page that reaches it
/// before it is full continues after the last row it looked at.
pub(crate) const MOST_LOOKED_AT: usize = 10_000;

/// Refuses the text filter `name` when it is empty, longer than `max` characters or holds a NUL, which no stored text
/// has.
fn check_filter(name: &str, value: Option<&str>, max: usize) -> Result<(), String> {
    match value {
        Some("") => Err(format!("{name} must not be empty")),
        Some(value) => limits::field(name, value, max),
        None => Ok(()),
    }
}

/// Which outcomes a listing returns, in which order and which page: all of them, the oldest first and
/// [`Page::DEFAULT_SIZE`] a page, until a method says otherwise. [`ActorSystem::outcomes`](crate::ActorSystem::outcomes)
/// and the `outcomes` of `cicada_client::ActorClient` take it.
///
/// ```
/// use cicada::{ActorAddress, OutcomesQuery};
///
/// # fn main() -> Result<(), cicada::address::AddressError> {
/// // The last ten outcomes of `order/7`, without those of `order/71`.
/// let latest = OutcomesQuery::new().address(&ActorAddress::parse("order/7")?).newest_first().limit(10);
/// // The failures that nobody retried or dismissed.
/// let open = OutcomesQuery::new().status(cicada::store::OutcomeStatus::Failed).handled(false);
/// # let _ = (latest, open);
/// # Ok(()) }
/// ```
///
/// There is no index for a message type, a text in an error, a node, and for `handled` but in
/// `status(Failed).handled(false)`. With such a filter a page looks at no more than 10,000 outcomes, so it may hold fewer
/// than its limit, or none, while it has a `next`: read on until `next` is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutcomesQuery {
    /// Only the outcomes of the actor at this very address. A listing refuses it together with a prefix.
    pub address: Option<ActorAddress>,
    /// A plain string prefix of the canonical address; empty for every address.
    pub prefix: String,
    /// Only outcomes of this status.
    pub status: Option<OutcomeStatus>,
    /// Only messages that finished at or after this instant.
    pub since: Option<Timestamp>,
    /// Only messages that finished before this instant, which is not included.
    pub until: Option<Timestamp>,
    /// `false` for the outcomes that were neither retried nor dismissed, `true` for those that were.
    pub handled: Option<bool>,
    /// Only messages of this type.
    pub message_type: Option<String>,
    /// Only messages with this correlation id.
    pub correlation_id: Option<String>,
    /// Only messages whose error holds this text, upper and lower case told apart.
    pub error_contains: Option<String>,
    /// Only messages whose turn ran on this node or worker. One that failed at the claim limit names none.
    pub node: Option<NodeId>,
    /// The reverse order: the newest first.
    pub newest_first: bool,
    /// Where the page starts: the `next` of the page before. `None` for the first page.
    pub cursor: Option<PageCursor>,
    /// The most outcomes of a page, 1 to 1,000 over HTTP; `None` for [`Page::DEFAULT_SIZE`].
    pub limit: Option<usize>,
    /// The most outcomes that a page looks at with a filter that has no index, for tests; `None` for
    /// [`MOST_LOOKED_AT`].
    pub(crate) look_at: Option<usize>,
}

impl OutcomesQuery {
    /// The first page of all outcomes, the oldest first.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only the outcomes of the actor at `address`: `order/7` without `order/71`. Not together with [`Self::prefix`].
    pub fn address(mut self, address: &ActorAddress) -> Self {
        self.address = Some(address.clone());
        self
    }

    /// Only the outcomes of actors whose address starts with `prefix`: `order/` is one type, `order/7` also matches
    /// `order/71`.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Only outcomes of `status`.
    pub fn status(mut self, status: OutcomeStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// Only messages that finished at or after `since`.
    pub fn since(mut self, since: Timestamp) -> Self {
        self.since = Some(since);
        self
    }

    /// Only messages that finished before `until`, which is not included.
    pub fn until(mut self, until: Timestamp) -> Self {
        self.until = Some(until);
        self
    }

    /// Only the outcomes that an operator retried or dismissed, or with `false` only the others: the open ones.
    pub fn handled(mut self, handled: bool) -> Self {
        self.handled = Some(handled);
        self
    }

    /// Only messages of the type `name`, as in the `type` of their envelope.
    pub fn message_type(mut self, name: impl Into<String>) -> Self {
        self.message_type = Some(name.into());
        self
    }

    /// Only messages with the correlation id `id`.
    pub fn correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    /// Only messages whose error holds `text`, upper and lower case told apart.
    pub fn error_contains(mut self, text: impl Into<String>) -> Self {
        self.error_contains = Some(text.into());
        self
    }

    /// Only messages whose turn ran on `node`, a node or a worker.
    pub fn node(mut self, node: &NodeId) -> Self {
        self.node = Some(node.clone());
        self
    }

    /// The newest first, so the first page has what just happened.
    pub fn newest_first(mut self) -> Self {
        self.newest_first = true;
        self
    }

    /// The page after `cursor`, the `next` of the page before. Keep the filters and the order of that page: a cursor is
    /// a place in the list, so with the other order the listing goes back from there.
    pub fn after(mut self, cursor: impl Into<PageCursor>) -> Self {
        self.cursor = Some(cursor.into());
        self
    }

    /// At most `limit` outcomes a page.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Refuses an address together with a prefix, a `since` or `until` that no backend stores, and a text filter that is
    /// empty or too long.
    pub(crate) fn check(&self) -> Result<(), String> {
        if let Some(address) = self.address.as_ref().filter(|_| !self.prefix.is_empty()) {
            return Err(format!(
                "address and prefix exclude each other: list the outcomes of the actor '{address}' or those under the \
                 prefix '{}'",
                self.prefix
            ));
        }
        for (name, instant) in [("since", self.since), ("until", self.until)] {
            if let Some(instant) = instant.filter(|instant| *instant > time::MAX_INSTANT) {
                return Err(format!(
                    "{name} must not be later than {}, was {}",
                    time::format_instant(time::MAX_INSTANT),
                    time::format_instant(instant)
                ));
            }
        }
        check_filter("messageType", self.message_type.as_deref(), limits::MAX_TYPE_LENGTH)?;
        check_filter("correlationId", self.correlation_id.as_deref(), limits::MAX_CORRELATION_ID_LENGTH)?;
        check_filter("errorContains", self.error_contains.as_deref(), MAX_ERROR_FILTER_LENGTH)?;
        check_filter("node", self.node.as_ref().map(NodeId::as_str), limits::MAX_ID_LENGTH)
    }

    /// True for the open failures, which have an index of their own.
    pub(crate) fn open_failures(&self) -> bool {
        self.status == Some(OutcomeStatus::Failed) && self.handled == Some(false)
    }

    /// The most outcomes a page looks at, when a filter has no index.
    pub(crate) fn bound(&self) -> Option<usize> {
        let unindexed = self.message_type.is_some()
            || self.error_contains.is_some()
            || self.node.is_some()
            || self.handled.is_some() && !self.open_failures();
        unindexed.then(|| self.look_at.unwrap_or(MOST_LOOKED_AT))
    }

    /// [`Self::since`], or the earliest instant.
    pub(crate) fn earliest(&self) -> Timestamp {
        self.since.unwrap_or(Timestamp::MIN_UTC)
    }

    /// The most outcomes of the page.
    pub(crate) fn page_size(&self) -> usize {
        self.limit.unwrap_or(Page::<()>::DEFAULT_SIZE)
    }

    /// True when `outcome` passes the filters that a page does not count the rows of (see [`Self::bound`]).
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn looks_at(&self, outcome: &OutcomeRecord) -> bool {
        self.address.as_ref().is_none_or(|address| outcome.actor == *address)
            && outcome.actor.has_prefix(&self.prefix)
            && self.status.is_none_or(|status| outcome.status == status)
            && outcome.finished_at >= self.earliest()
            && self.until.is_none_or(|until| outcome.finished_at < until)
            && self.correlation_id.as_ref().is_none_or(|id| outcome.envelope.correlation_id.as_ref() == Some(id))
            && (!self.open_failures() || !outcome.is_handled())
    }

    /// True when `outcome` passes the filters without an index.
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn matches(&self, outcome: &OutcomeRecord) -> bool {
        self.message_type.as_ref().is_none_or(|name| outcome.envelope.message_type == *name)
            && self.error_contains.as_ref().is_none_or(|text| outcome.error.as_ref().is_some_and(|e| e.contains(text)))
            && self.node.as_ref().is_none_or(|node| outcome.node.as_ref() == Some(node))
            && self.handled.is_none_or(|handled| outcome.is_handled() == handled)
    }
}

/// The longest text of [`OutcomesQuery::error_contains`], in characters.
const MAX_ERROR_FILTER_LENGTH: usize = 200;

/// A message as held by the store: the envelope plus the store-assigned `seq` and `attempt`.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    /// Unique id; the dedup key for sends.
    pub id: MessageId,
    /// The target instance.
    pub to: ActorAddress,
    /// The sending instance, or `None` for sends from outside an actor.
    pub from: Option<ActorAddress>,
    /// The message type name (the variant name of the message family).
    pub message_type: String,
    /// JSON written by the message's serializer, without the type tag. The store never interprets it.
    pub payload: Value,
    /// Effective delivery time: `max(requested, store now at enqueue)`.
    pub deliver_at: Timestamp,
    /// Optional opaque string, passed through unchanged.
    pub correlation_id: Option<String>,
    /// String map for observers and senders (e.g. a trace id), passed through unchanged.
    pub headers: BTreeMap<String, String>,
    /// Store-assigned, strictly increasing across the whole store; the tie-breaker for equal `deliver_at`. A
    /// rescheduled message gets a new one.
    pub seq: i64,
    /// Number of times the message has been claimed; 0 while it was never claimed.
    pub attempt: u32,
    /// Number of failed handler runs that were retried, under the message's `retry` policy or its type's.
    pub failures: u32,
    /// Number of claims of the message that were lost: their turn neither committed nor gave the lease back (its node
    /// died, its lease ran out, or its commit could not get through). The claim that replaces such a lease counts it
    /// (ADR 0025), or a replace of the instance's state that clears it (ADR 0143); it never goes back. 0 for a new
    /// message.
    pub lost_claims: u32,
    /// The error of the most recent failed run that was retried.
    pub last_error: Option<String>,
    /// The retry policy its sender attached, or `None`: the message follows its actor type's
    /// ([`Actor::retry`](crate::Actor::retry)), which is no retry unless the type says otherwise.
    pub retry: Option<RetryPolicy>,
    /// The id of the message whose turn sent this one, or of the original message in an operator retry.
    /// For a `Stopped` notice, it is the id of the message handled by the turn that stopped or deleted the actor,
    /// removed it with an ancestor, or found it absent through `watch_existing`.
    /// `None` for ordinary sends from outside an actor, `Failed` notices, and notices of removals outside a turn.
    pub caused_by: Option<MessageId>,
    /// How long the sender wants the message's record kept once it finished; `None` for the store default.
    pub retention: Option<Retention>,
    /// True for a notification of a watch ([`Failed`](crate::Failed) or [`Stopped`](crate::Stopped)), which only the
    /// store writes and marks; a sender cannot set it. A notification that ends `failed` notifies nobody.
    pub notification: bool,
}

/// When a new message becomes due. The store resolves it against its own clock, rounding up to microseconds; see
/// [`Delivery::resolve`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Delivery {
    /// Due at store now.
    #[default]
    Now,
    /// Due at the instant; a past instant is clamped to store now.
    At(Timestamp),
    /// Due at store now + the delay.
    After(Duration),
}

impl Delivery {
    /// Due at `instant`; fails when it is later than [`MAX_INSTANT`].
    pub fn at(instant: Timestamp) -> Result<Self, TimeError> {
        if instant > MAX_INSTANT {
            return Err(TimeError(format!(
                "deliverAt {} is later than the supported maximum {}",
                time::format_instant(instant),
                time::format_instant(MAX_INSTANT)
            )));
        }
        Ok(Delivery::At(instant))
    }

    /// Due after `delay`; fails when it is longer than [`MAX_DELAY`].
    pub fn after(delay: Duration) -> Result<Self, TimeError> {
        if delay > MAX_DELAY {
            return Err(TimeError(format!(
                "A delay must not exceed {}, was {}",
                time::format_duration(MAX_DELAY),
                time::format_duration(delay)
            )));
        }
        Ok(Delivery::After(delay))
    }

    /// Resolves the delivery against store time `now`: never earlier than `now`, rounded *up* to microseconds. Fails
    /// when the resolved time is later than [`MAX_INSTANT`].
    pub fn resolve(&self, now: Timestamp) -> Result<Timestamp, TimeError> {
        let resolved = match *self {
            Delivery::Now => now,
            Delivery::At(instant) => time::ceil(instant).max(now),
            Delivery::After(delay) => {
                if delay.is_zero() {
                    now
                } else {
                    time::ceil(time::add(now, delay)?)
                }
            }
        };
        if resolved > MAX_INSTANT {
            return Err(TimeError(format!(
                "Delivery time {} is later than the supported maximum {}",
                time::format_instant(resolved),
                time::format_instant(MAX_INSTANT)
            )));
        }
        Ok(resolved)
    }
}

/// A message to enqueue, before the store assigned `seq`, `attempt` and the effective delivery time.
#[derive(Debug, Clone, PartialEq)]
pub struct OutgoingMessage {
    /// The target instance.
    pub to: ActorAddress,
    /// The message type name.
    pub message_type: String,
    /// The payload.
    pub payload: Value,
    /// Dedup key; generate a fresh one unless retrying a send whose acknowledgement was lost.
    pub id: MessageId,
    /// The sending instance.
    pub from: Option<ActorAddress>,
    /// When it becomes due.
    pub delivery: Delivery,
    /// Opaque string passed through.
    pub correlation_id: Option<String>,
    /// Headers passed through, such as those an observer adds.
    pub headers: BTreeMap<String, String>,
    /// The sender's retry policy; `None`: the message follows its actor type's.
    pub retry: Option<RetryPolicy>,
    /// The cause to record in [`Message::caused_by`]. The runtime sets it for turn sends and operator retries,
    /// and the store sets it for notices caused by a turn.
    pub caused_by: Option<MessageId>,
    /// How long the record is kept once the message finished.
    pub retention: Option<Retention>,
}

impl OutgoingMessage {
    /// A message of `message_type` with `payload` for `to`, due now, with a fresh id and nothing else set.
    pub fn new(to: ActorAddress, message_type: impl Into<String>, payload: Value) -> Self {
        Self {
            to,
            message_type: message_type.into(),
            payload,
            id: MessageId::random(),
            from: None,
            delivery: Delivery::Now,
            correlation_id: None,
            headers: BTreeMap::new(),
            retry: None,
            caused_by: None,
            retention: None,
        }
    }

    /// The message as the store holds it once enqueued: due at `deliver_at`, with the store-assigned `seq`, never
    /// claimed, never failed and without lost claims; marked as a notification only when the store wrote it as one.
    pub fn into_message(self, deliver_at: Timestamp, seq: i64, notification: bool) -> Message {
        Message {
            id: self.id,
            to: self.to,
            from: self.from,
            message_type: self.message_type,
            payload: self.payload,
            deliver_at,
            correlation_id: self.correlation_id,
            headers: self.headers,
            seq,
            attempt: 0,
            failures: 0,
            lost_claims: 0,
            last_error: None,
            retry: self.retry,
            caused_by: self.caused_by,
            retention: self.retention,
            notification,
        }
    }
}

/// Terminal status of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeStatus {
    /// The handler returned; effects were applied.
    Done,
    /// The handler failed, the state could not be decoded, the commit was rejected, or the turn timed out.
    Failed,
    /// An administrator (or the actor itself) cancelled the message while it was pending, or an administrator stopped
    /// its running turn.
    Cancelled,
    /// The instance was stopped or deleted while the message was pending.
    Purged,
}

impl OutcomeStatus {
    /// Lower-case name used on the wire and in the store.
    pub fn wire_name(self) -> &'static str {
        match self {
            OutcomeStatus::Done => "done",
            OutcomeStatus::Failed => "failed",
            OutcomeStatus::Cancelled => "cancelled",
            OutcomeStatus::Purged => "purged",
        }
    }

    /// Looks up a status by its wire name.
    pub fn from_wire_name(name: &str) -> Option<Self> {
        match name {
            "done" => Some(OutcomeStatus::Done),
            "failed" => Some(OutcomeStatus::Failed),
            "cancelled" => Some(OutcomeStatus::Cancelled),
            "purged" => Some(OutcomeStatus::Purged),
            _ => None,
        }
    }
}

impl fmt::Display for OutcomeStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wire_name())
    }
}

/// How a commit ends the turn's message: with a terminal outcome ([`TurnOutcome::Done`], [`TurnOutcome::Failed`] or
/// [`TurnOutcome::Cancelled`]), or by putting it back into the mailbox ([`TurnOutcome::Rescheduled`]) without an outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutcome {
    /// The turn succeeded: outcome `done`.
    Done,
    /// The turn failed: outcome `failed` with the error recorded.
    Failed(String),
    /// An operator stopped the running turn: outcome `cancelled`, no effects, no retry.
    Cancelled,
    /// The handler failed and the dispatcher retries the message under its retry policy or its type's: the *same*
    /// message goes back to pending, due at `delivery` resolved against store time, with a new `seq`, `failures` + 1
    /// and `lastError` = `error`. It gets no outcome.
    Rescheduled {
        /// When the retry is due.
        delivery: Delivery,
        /// The failure, recorded as `lastError`.
        error: String,
    },
}

impl TurnOutcome {
    /// The longest `lastError` the runtime records with a reschedule; longer reasons are truncated.
    pub const MAX_ERROR_LENGTH: usize = 1_000;

    /// The terminal status, or `None` for a reschedule.
    pub fn status(&self) -> Option<OutcomeStatus> {
        match self {
            TurnOutcome::Done => Some(OutcomeStatus::Done),
            TurnOutcome::Failed(_) => Some(OutcomeStatus::Failed),
            TurnOutcome::Cancelled => Some(OutcomeStatus::Cancelled),
            TurnOutcome::Rescheduled { .. } => None,
        }
    }

    /// The error recorded with this outcome.
    pub fn error(&self) -> Option<&str> {
        match self {
            TurnOutcome::Done | TurnOutcome::Cancelled => None,
            TurnOutcome::Failed(e) | TurnOutcome::Rescheduled { error: e, .. } => Some(e),
        }
    }

    /// True for a terminal outcome.
    pub fn is_final(&self) -> bool {
        !matches!(self, TurnOutcome::Rescheduled { .. })
    }
}

/// A retained terminal outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct OutcomeRecord {
    /// The message.
    pub message_id: MessageId,
    /// Its target.
    pub actor: ActorAddress,
    /// The terminal status.
    pub status: OutcomeStatus,
    /// The error of a failed message.
    pub error: Option<String>,
    /// Store time of the outcome.
    pub finished_at: Timestamp,
    /// The message as it was when it left the mailbox.
    pub envelope: Message,
    /// The id of the latest copy that an operator's retry sent, or `None` when there was none. Only a failed or a
    /// cancelled message has one.
    pub retried_by: Option<MessageId>,
    /// Store time at which an operator dismissed the failure; `None` when it was not dismissed.
    pub dismissed_at: Option<Timestamp>,
    /// The node or worker whose turn ended the message; `None` when no turn did (it was cancelled while it waited, or
    /// purged, or it reached the claim limit), and for one that ended on a node older than 0.42.0.
    pub node: Option<NodeId>,
    /// Store time at which the turn that ended the message started, which is its claim; `None` as [`Self::node`]. While
    /// nodes older than 0.42.0 still run, a turn that such a node claimed has `None`, or the start of an earlier turn
    /// of that actor; from the moment that every node is on 0.42.0, each turn that starts has its own.
    pub started_at: Option<Timestamp>,
}

impl OutcomeRecord {
    /// True when an operator retried or dismissed it.
    #[cfg_attr(not(feature = "testing"), allow(dead_code))]
    pub(crate) fn is_handled(&self) -> bool {
        self.retried_by.is_some() || self.dismissed_at.is_some()
    }
}

/// Which marks of a failed message keep [`Backend::enqueue_retry`](super::Backend::enqueue_retry) from sending a copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryUnless {
    /// None: each retry by id sends another copy.
    Never,
    /// A retry sent a copy already: a retry that names the actor, such as that of a flow run.
    Retried,
    /// A retry sent a copy already, or an operator dismissed the failure: a retry by filter.
    Handled,
}

/// Where a message is in its life cycle.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageStatus {
    /// Waiting in the mailbox (possibly not yet due, rescheduled after a failure, or its last lease expired).
    Pending(Message),
    /// The head message of an instance whose lease is valid at store now: a turn is handling it.
    Running {
        /// The message.
        message: Message,
        /// The node holding the lease.
        node: NodeId,
        /// Lease expiry (store time).
        lease_until: Timestamp,
        /// Store time at which the turn started: its claim. While nodes older than 0.42.0 still run, a turn that such a
        /// node claimed has `None`, or the start of an earlier turn of that actor; from the moment that every node is
        /// on 0.42.0, each turn that starts has its own.
        started_at: Option<Timestamp>,
    },
    /// Left the mailbox with a retained outcome.
    Finished(OutcomeRecord),
}

impl MessageStatus {
    /// The message: as pending or running, or as it was when it left the mailbox.
    pub fn envelope(&self) -> &Message {
        match self {
            MessageStatus::Pending(m) | MessageStatus::Running { message: m, .. } => m,
            MessageStatus::Finished(o) => &o.envelope,
        }
    }
}

/// A turn granted by `claim_due`: the lease for `actor` and everything needed to run the handler.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    /// The claimed instance.
    pub actor: ActorAddress,
    /// Fencing token; pass it to renew, release and commit.
    pub epoch: i64,
    /// The head message, with `attempt` already incremented for this claim, and `lost_claims` for a lease of it that
    /// this claim replaced.
    pub message: Message,
    /// The instance's state.
    pub state: Value,
    /// The instance's version.
    pub version: i64,
    /// Store time at the claim; the handler's `now`.
    pub claimed_at: Timestamp,
    /// Store time at which the lease expires unless renewed.
    pub lease_until: Timestamp,
}

/// A snapshot of an instance.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorRecord {
    /// The instance.
    pub address: ActorAddress,
    /// Its state.
    pub state: Value,
    /// Starts at 0 and increases by 1 with every write of the state: by a commit, or by an operator who replaces it
    /// (ADR 0143).
    pub version: i64,
    /// Store time of creation.
    pub created_at: Timestamp,
    /// True while the mailbox is paused: messages queue up, no new turn is claimed.
    pub paused: bool,
    /// The actor whose turn created this one as a child, or `None` for an independent actor. It never changes, and
    /// removing the parent removes this actor too.
    pub parent: Option<ActorAddress>,
    /// The only claim owner (node or worker id) that may run this actor's turns, or `None` when any owner of a host of
    /// its type may (ADR 0052). Chosen at creation, it never changes for this life of the actor.
    pub pinned_to: Option<NodeId>,
    /// Its labels, name to value (ADR 0098): those of its create and, for a child, its parent's, set at creation and
    /// never changed for this life of the actor. Empty for none, and for an actor made before labels existed.
    pub labels: BTreeMap<String, String>,
    /// The store time of the latest commit of a turn of this actor (ADR 0094), a claim-limit failure included, which
    /// runs no handler; it equals the `finished_at` of the outcome that commit wrote. `None` before the first, and for
    /// a new life of the address.
    pub last_turn_at: Option<Timestamp>,
}

/// What [`ActorSystem::stats`](crate::ActorSystem::stats) counts under an address prefix, in total and per type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoreStats {
    /// The number of instances.
    pub actors: u64,
    /// The number of instances whose mailbox is paused.
    pub paused: u64,
    /// The number of turns running at store now.
    pub running: u64,
    /// The number of pending messages, including one being handled and delayed ones.
    pub pending: u64,
    /// The number of pending messages due at store now, including one being handled and those of paused instances.
    pub due: u64,
    /// The earliest `deliver_at` of a pending message that is due at store now; `None` when none is due.
    pub oldest_due: Option<Timestamp>,
    /// The number of failed outcomes visible in the outcome listing at store now.
    pub failed: u64,
    /// The number of those that were neither retried nor dismissed.
    pub open_failed: u64,
    /// The same counts of each type with an instance, a pending message or a visible failure under the prefix, also of
    /// one that is no longer registered.
    pub types: BTreeMap<TypeName, TypeStats>,
}

impl StoreStats {
    /// The counts of `types` and their total.
    pub(crate) fn of(types: BTreeMap<TypeName, TypeStats>) -> Self {
        let mut total = Self::default();
        for counts in types.values() {
            total.actors += counts.actors;
            total.paused += counts.paused;
            total.running += counts.running;
            total.pending += counts.pending;
            total.due += counts.due;
            total.oldest_due = total.oldest_due.into_iter().chain(counts.oldest_due).min();
            total.failed += counts.failed;
            total.open_failed += counts.open_failed;
        }
        Self { types, ..total }
    }
}

/// The counts of one type in [`StoreStats`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TypeStats {
    /// The number of instances.
    pub actors: u64,
    /// The number of instances whose mailbox is paused.
    pub paused: u64,
    /// The number of turns running at store now.
    pub running: u64,
    /// The number of pending messages, including one being handled and delayed ones.
    pub pending: u64,
    /// The number of pending messages due at store now, including one being handled and those of paused instances.
    pub due: u64,
    /// The earliest `deliver_at` of a pending message that is due at store now; `None` when none is due.
    pub oldest_due: Option<Timestamp>,
    /// The number of failed outcomes visible in the outcome listing at store now.
    pub failed: u64,
    /// The number of those that were neither retried nor dismissed.
    pub open_failed: u64,
}

/// The row of one node in the node table: display only, never used to decide who runs what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRecord {
    /// The node.
    pub id: NodeId,
    /// The names of the types it hosts; empty for a send-only node.
    pub hosted: Vec<TypeName>,
    /// Store time of its first heartbeat since it last had no row.
    pub started_at: Timestamp,
    /// Store time of its latest heartbeat.
    pub last_seen: Timestamp,
    /// The host name its latest new-code heartbeat captured; `None` when absent or written by an older node.
    pub hostname: Option<String>,
    /// The version of the core crate of its latest new-code heartbeat.
    pub cicada_version: Option<String>,
    /// The label of its configuration.
    pub label: Option<String>,
    /// The settings of its latest heartbeat; `None` when a node of an older version wrote the row, or a newer one in a
    /// form this one does not read.
    pub settings: Option<NodeSettings>,
}

/// The row of one worker in the worker table (ADR 0084): written from accepted lease requests, display only, never used
/// to decide who runs what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRecord {
    /// The worker: the owner its lease requests name.
    pub id: NodeId,
    /// The names of the types of its latest recorded lease request.
    pub hosted: Vec<TypeName>,
    /// Store time of its first record since it last had no row.
    pub first_seen: Timestamp,
    /// Store time of its latest record.
    pub last_seen: Timestamp,
    /// What the worker said about itself at its latest record (ADR 0139); `None` when it said nothing, or in a form that
    /// this version does not read.
    pub about: Option<WorkerAbout>,
}

/// What a node tells about itself at each heartbeat (ADR 0048, ADR 0127): captured once at start, display only. Every
/// heartbeat replaces all four fields of the row, absent ones included. Trusted internal input: the runtime bounds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeDetails {
    /// The OS host name, when its lookup gave a usable one.
    pub hostname: Option<String>,
    /// The version of the core crate.
    pub cicada_version: Option<String>,
    /// [`NodeConfig::label`](crate::runtime::NodeConfig::label).
    pub label: Option<String>,
    /// The settings it runs with.
    pub settings: Option<NodeSettings>,
}

/// A turn in progress, as a snapshot: an instance with a lease that is valid at store now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningTurn {
    /// The instance.
    pub actor: ActorAddress,
    /// The message being handled.
    pub message_id: MessageId,
    /// The node holding the lease.
    pub node: NodeId,
    /// Lease expiry (store time).
    pub lease_until: Timestamp,
    /// Store time at which the turn started: its claim. While nodes older than 0.42.0 still run, a turn that such a
    /// node claimed has `None`, or the start of an earlier turn of that actor; from the moment that every node is on
    /// 0.42.0, each turn that starts has its own.
    pub started_at: Option<Timestamp>,
    /// True when an operator asked to cancel this turn ([`ActorSystem::cancel_turn`](crate::ActorSystem::cancel_turn)).
    pub cancel_requested: bool,
}

/// One instance that `next_turns` is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextTurnOf {
    /// The instance.
    pub actor: ActorAddress,
    /// The message types that start a turn worth waiting for.
    pub wakes: &'static [&'static str],
    /// The message types whose end is worth knowing when none of `wakes` is pending: the newest outcome of the first
    /// type that has one. Empty for none.
    pub ends: &'static [&'static str],
}

/// Whether an instance has a turn before it, read at one moment with its version: for the views of flow runs, which
/// compare the version with that of the state they read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextTurn {
    /// The instance's version.
    pub version: i64,
    /// True while its mailbox is paused.
    pub paused: bool,
    /// True while a turn of it runs: a lease that is valid at store now.
    pub running: bool,
    /// The first pending message of the types that wake it; `None` when its mailbox holds none.
    pub wake: Option<PendingWake>,
    /// How its newest message of the types asked for ended; `None` when one that wakes it is pending, and when no
    /// outcome of these types is kept. One from before the instance was created is of an earlier one with its address.
    pub ended: Option<EndedWake>,
}

/// A pending message that starts a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWake {
    /// When it is due.
    pub deliver_at: Timestamp,
    /// How often it failed and was put back.
    pub failures: u32,
    /// The error of the last of those failures.
    pub last_error: Option<String>,
}

/// How a message that starts a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedWake {
    /// Its id.
    pub message: MessageId,
    /// How it ended.
    pub status: OutcomeStatus,
    /// The error of a failed message.
    pub error: Option<String>,
    /// Store time of the outcome.
    pub finished_at: Timestamp,
    /// True once a retry sent a copy of it.
    pub retried: bool,
}

/// The published definition of an actor type.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDef {
    /// The type's name; its identity in the store.
    pub name: TypeName,
    /// The published contract (name, message type names, JSON Schemas). Opaque to the store.
    pub contract: Value,
    /// Stable hash of the contract; a registration with another hash replaces it only with a higher version (ADR 0100).
    pub contract_hash: String,
    /// The type's version, 1 to 2³¹−1 ([`Contract::version`](crate::contract::Contract::version)).
    pub version: u32,
    /// The version of what Cicada writes into the type, 0 to 2³¹−1
    /// ([`Contract::base_version`](crate::contract::Contract::base_version)).
    pub base_version: u32,
}

/// A create buffered by a turn and applied by the commit before the turn's sends.
#[derive(Debug, Clone, PartialEq)]
pub struct ActorCreate {
    /// The instance to create.
    pub address: ActorAddress,
    /// Its initial state.
    pub state: Value,
    /// True for a child of the committing instance (`Turn::create_child`), false for an independent instance.
    pub child: bool,
    /// The claim owner the new instance is pinned to, or `None` for none ([`CreateOptions`](crate::CreateOptions)).
    /// An instance that exists already keeps its own.
    pub pinned_to: Option<NodeId>,
    /// Its own labels (ADR 0098); a child also gets the committing instance's, its own value winning, at the commit.
    /// An instance that exists already keeps its own.
    pub labels: BTreeMap<String, String>,
}

/// What a control effect does to its target (ADR 0024): what the same call from outside a turn does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ControlEffect {
    /// No new turn is claimed for the target; its messages queue up, and a running turn finishes.
    Pause,
    /// Turns of the target are claimed again.
    Resume,
    /// Every pending message of the target ends `purged`, except one that is being handled; the target stays.
    Purge,
    /// The target, its mailbox and its descendants go; a turn running on one of them commits nothing.
    Delete,
}

impl ControlEffect {
    /// The lower-case name, as the node's log writes it.
    pub fn name(self) -> &'static str {
        match self {
            ControlEffect::Pause => "pause",
            ControlEffect::Resume => "resume",
            ControlEffect::Purge => "purge",
            ControlEffect::Delete => "delete",
        }
    }
}

impl fmt::Display for ControlEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A control effect of a turn on an actor, buffered by the turn and applied by its commit (ADR 0024). The actor need
/// not exist: then the effect does nothing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Control {
    /// What happens to the actor.
    pub effect: ControlEffect,
    /// The actor.
    pub actor: ActorAddress,
}

/// What a commit does to the committing instance's state.
#[derive(Debug, Clone, PartialEq)]
pub enum StateChange {
    /// Leave state and version untouched.
    Unchanged,
    /// Write the state and increase the version by 1.
    NewState(Value),
    /// Return the instance and every descendant to absent and purge their remaining mailboxes.
    Stop,
}

/// The single atomic write that ends a turn; see [`super::Backend::commit`].
#[derive(Debug, Clone, PartialEq)]
pub struct CommitRequest {
    /// The id of this event, drawn by the runtime for every commit: the store names the notifications the commit
    /// writes after it, `<event>.0`, `<event>.1`, … A repeated commit keeps it.
    pub event: MessageId,
    /// The committing instance.
    pub address: ActorAddress,
    /// The claim's epoch.
    pub epoch: i64,
    /// The claimed message.
    pub message_id: MessageId,
    /// How the message ends.
    pub outcome: TurnOutcome,
    /// Why the message fails, written into the [`Failed`](crate::Failed) of each watcher; read only when the outcome
    /// is [`TurnOutcome::Failed`].
    pub cause: FailureCause,
    /// What happens to the state.
    pub state: StateChange,
    /// Instances to create, after the deletes and before the sends.
    pub creates: Vec<ActorCreate>,
    /// Messages to enqueue, in order.
    pub sends: Vec<OutgoingMessage>,
    /// The failed messages that some of the sends send again, each with the id of its copy: the commit marks their
    /// outcomes as retried, as [`super::Backend::enqueue_retry`] does. One without a kept failure is skipped.
    pub retried: BTreeMap<MessageId, MessageId>,
    /// Pending messages of this instance to cancel.
    pub cancels: Vec<MessageId>,
    /// The watches the turn set and removed, with the committing instance as watcher, in the order of its calls;
    /// applied before the creates and the sends.
    pub watches: Vec<WatchChange>,
    /// The control effects of the turn: pauses, resumes, purges and deletes of other actors, and pauses, resumes and
    /// purges of its own. Applied by kind, in the order of [`super::Backend::commit`], not in the order of the calls.
    pub controls: Vec<Control>,
}

impl CommitRequest {
    /// A commit of `outcome` without effects, with a new random event id; a failure has the cause `handler`.
    pub fn new(address: ActorAddress, epoch: i64, message_id: MessageId, outcome: TurnOutcome) -> Self {
        Self {
            event: MessageId::random(),
            address,
            epoch,
            message_id,
            outcome,
            cause: FailureCause::Handler,
            state: StateChange::Unchanged,
            creates: Vec::new(),
            sends: Vec::new(),
            retried: BTreeMap::new(),
            cancels: Vec::new(),
            watches: Vec::new(),
            controls: Vec::new(),
        }
    }

    /// This commit with the failure cause `cause`.
    pub fn with_cause(self, cause: FailureCause) -> Self {
        Self { cause, ..self }
    }

    /// The addresses this commit deletes.
    pub fn deletes(&self) -> impl Iterator<Item = &ActorAddress> {
        self.controls.iter().filter(|c| c.effect == ControlEffect::Delete).map(|c| &c.actor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_deliveries() {
        let now: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        assert_eq!(Delivery::Now.resolve(now).unwrap(), now);
        let past: Timestamp = "2025-01-01T00:00:00Z".parse().unwrap();
        assert_eq!(Delivery::At(past).resolve(now).unwrap(), now);
        assert_eq!(
            Delivery::After(Duration::from_nanos(1)).resolve(now).unwrap(),
            time::from_micros(time::to_micros(now) + 1)
        );
        assert!(Delivery::at(time::from_micros(time::to_micros(MAX_INSTANT) + 1)).is_err());
        assert!(Delivery::after(MAX_DELAY + Duration::from_secs(1)).is_err());
        let near_end = time::from_micros(time::to_micros(MAX_INSTANT) - 10);
        assert!(Delivery::After(Duration::from_secs(1)).resolve(near_end).is_err());
    }

    #[test]
    fn ids_reject_blank() {
        assert!(MessageId::new(" ").is_err());
        assert!(serde_json::from_str::<MessageId>("\"\"").is_err());
        assert_eq!(MessageId::new("a").unwrap().as_str(), "a");
    }

    #[test]
    fn a_blank_id_is_an_id_error() {
        let e: IdError = MessageId::new("   ").unwrap_err();
        assert_eq!(e.to_string(), "MessageId must not be blank");
        assert_eq!(NodeId::try_from(String::new()).unwrap_err().to_string(), "NodeId must not be blank");
        let source: &dyn std::error::Error = &e;
        assert_eq!(anyhow::Error::from(e.clone()).to_string(), source.to_string());
    }
}
