//! Turn observers: code that watches the turns of a node start and end, without a say in them (ADR 0018).
//!
//! A node calls [`TurnObserver::turn_started`] of each observer when it starts a turn: its message is claimed, and
//! nothing is decoded or run yet. The value that call returns, an [`ObservedTurn`], is told the outcome with
//! [`ObservedTurn::turn_ended`] once the commit of the turn succeeded. A value that is dropped without that call means
//! that the node saw no commit of the turn succeed: its lease was lost or ran out, its node stopped and gave the lease
//! back, its commit could not get through, or its actor was deleted while it ran.
//!
//! | Turn | `turn_started` | `turn_ended` |
//! | --- | --- | --- |
//! | Handler returns | yes | `done`, or the `failed` the node committed in place of a rejected commit |
//! | Handler fails or exceeds its maximum duration | yes | `failed`, or a reschedule when its retry policy or its type's retries it |
//! | Message or state cannot be decoded | yes | `failed` |
//! | An operator cancels the turn | yes | `cancelled` |
//! | The claim limit fails the message | after its commit | `failed`, right after the start |
//! | No commit that the node saw succeed | yes | – (the value is dropped) |
//! | The answer of the claim arrives after its lease deadline | – | – (nothing runs; the claim is given back) |
//!
//! An observer cannot refuse a turn and cannot change what it commits, except that it may add headers to the messages
//! the turn sends ([`TurnStart::add_send_header`], or [`TurnStart::add_header_for`] to pick timers or the other
//! sends), and set the `tracing` span the turn's handler runs in ([`TurnStart::set_span`]). Its methods are plain
//! functions: they run on a thread of the runtime, in the turn, and must not block. A panic in an observer is caught
//! and logged, and the turn goes on as if that observer were not there. The observers of a node are called in the
//! order they were added, at the start and at the end.
//!
//! [`CopyHeaders`] is a ready-made observer: it carries chosen headers of a turn's message, such as a business work id,
//! on to every send of the turn. [`TurnLog`] is another: it logs every turn under the target `cicada::turns`.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crate::actor::panic_message;
use crate::address::{ActorAddress, TypeName};
use crate::runtime::limits;
use crate::store::{Delivery, Message, TurnOutcome};
use crate::time::{self, Timestamp};

/// Watches the turns of a node. It has no say in them. Add one with
/// [`ActorSystemBuilder::observe`](crate::runtime::ActorSystemBuilder::observe); an `Arc` of an observer is an
/// observer too, so a test can keep a handle. Its methods run on a thread of the runtime, in the turn: one that blocks
/// holds up that thread and the turn, so it keeps books and hands slow work to a task of its own.
///
/// ```
/// use cicada::observer::{ObservedTurn, TurnEnd, TurnObserver, TurnStart};
///
/// /// Prints how each turn ends.
/// struct Audit;
///
/// struct AuditedTurn {
///     message: cicada::store::MessageId,
/// }
///
/// impl TurnObserver for Audit {
///     fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
///         turn.add_send_header("audit", "on");
///         Box::new(AuditedTurn { message: turn.message().id.clone() })
///     }
/// }
///
/// impl ObservedTurn for AuditedTurn {
///     fn turn_ended(self: Box<Self>, end: &TurnEnd<'_>) {
///         println!("{} -> {:?}, {} sent", self.message, end.outcome(), end.sent().len());
///     }
/// }
/// ```
pub trait TurnObserver: Send + Sync + 'static {
    /// A turn starts: its message is claimed, nothing is loaded or run yet. The returned value is told the outcome
    /// when the commit of the turn succeeded, or dropped without it; return `Box::new(())` to be told nothing.
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn>;
}

impl<O: TurnObserver + ?Sized> TurnObserver for Arc<O> {
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        (**self).turn_started(turn)
    }
}

/// One turn, as its observer holds it. Dropped without [`Self::turn_ended`]: the node saw no commit of the turn succeed.
/// An observer that cares keeps a flag and implements `Drop`.
pub trait ObservedTurn: Send {
    /// The commit of the turn succeeded, with what [`TurnEnd`] says was committed.
    fn turn_ended(self: Box<Self>, end: &TurnEnd<'_>);
}

/// Nothing to be told: for an observer that only adds headers.
impl ObservedTurn for () {
    fn turn_ended(self: Box<Self>, _end: &TurnEnd<'_>) {}
}

/// The sends of a turn that a header of an observer goes on ([`TurnStart::add_header_for`]).
///
/// A timer is a send to the turn's own actor with a delivery of [`Delivery::At`] or [`Delivery::After`], whatever the
/// time asked for: a zero delay or a past instant counts, though the store makes such a message due at once. The send
/// method does not matter, and neither does the actor's type. Every other send of the turn is one of the others, a
/// delayed send to another actor too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sends {
    /// Every send of the turn: timers and the others.
    All,
    /// The sends to the turn's own actor with a later delivery: `At` or `After`.
    Timers,
    /// Every send that is not a timer.
    Others,
}

/// The headers observers added for the sends of a turn: one map for timers, one for the other sends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SendHeaders {
    timers: BTreeMap<String, String>,
    others: BTreeMap<String, String>,
}

impl SendHeaders {
    /// The headers for a timer when `timer`, else those for another send.
    pub(crate) fn of(&self, timer: bool) -> &BTreeMap<String, String> {
        if timer { &self.timers } else { &self.others }
    }

    fn insert(&mut self, sends: Sends, name: String, value: String) {
        match sends {
            Sends::All => {
                self.timers.insert(name.clone(), value.clone());
                self.others.insert(name, value);
            }
            Sends::Timers => {
                self.timers.insert(name, value);
            }
            Sends::Others => {
                self.others.insert(name, value);
            }
        }
    }

    fn extend(&mut self, later: SendHeaders) {
        self.timers.extend(later.timers);
        self.others.extend(later.others);
    }
}

/// A turn that starts, as [`TurnObserver::turn_started`] sees it.
#[derive(Debug)]
pub struct TurnStart<'a> {
    actor: &'a ActorAddress,
    message: &'a Message,
    claimed_at: Timestamp,
    headers: SendHeaders,
    span: Option<tracing::Span>,
}

impl<'a> TurnStart<'a> {
    pub(crate) fn new(actor: &'a ActorAddress, message: &'a Message, claimed_at: Timestamp) -> Self {
        Self { actor, message, claimed_at, headers: SendHeaders::default(), span: None }
    }

    /// The actor whose turn this is.
    pub fn actor(&self) -> &ActorAddress {
        self.actor
    }

    /// The actor's type.
    pub fn type_name(&self) -> &TypeName {
        self.actor.type_name()
    }

    /// The message, as claimed: its `attempt` counts this claim.
    pub fn message(&self) -> &Message {
        self.message
    }

    /// Store time of the claim.
    pub fn claimed_at(&self) -> Timestamp {
        self.claimed_at
    }

    /// Adds a header that every message the handler of this turn sends will carry, such as the turn's trace context.
    /// A header that a send sets itself keeps the send's value, and of two observers that add one name the one added
    /// later wins.
    ///
    /// A header never fails a send. One that the limits of a message refuse (a name of more than 200 or a value of more
    /// than 4,000 characters, or a NUL character) is left out here, with a warning. A send takes its own headers first
    /// and then those of the observers, in the order of their names, as long as the message stays within 64 headers;
    /// the ones that do not fit are left out of that message, with a warning.
    ///
    /// The same as [`Self::add_header_for`] with [`Sends::All`].
    pub fn add_send_header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.add_header_for(Sends::All, name, value);
    }

    /// Adds a header for the sends of this turn that `sends` picks: all of them, the timers, or the others. The rules
    /// of [`Self::add_send_header`] hold for each kind on its own: of two calls for one name the later wins in the
    /// kinds it picks, and of two observers the one added later. A refused header is left out, with a warning, and
    /// keeps the value an earlier call gave that name.
    ///
    /// ```
    /// use cicada::observer::{Sends, TurnObserver, ObservedTurn, TurnStart};
    ///
    /// /// Marks the timers of each turn, and keeps a chain id on the other sends.
    /// struct Marks;
    ///
    /// impl TurnObserver for Marks {
    ///     fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
    ///         turn.add_header_for(Sends::Timers, "timer", "yes");
    ///         turn.add_header_for(Sends::Others, "chain", turn.message().id.to_string());
    ///         Box::new(())
    ///     }
    /// }
    /// ```
    pub fn add_header_for(&mut self, sends: Sends, name: impl Into<String>, value: impl Into<String>) {
        let (name, value) = (name.into(), value.into());
        match limits::check_header(&name, &value) {
            Ok(()) => self.headers.insert(sends, name, value),
            Err(e) => tracing::warn!(
                actor = %self.actor,
                message = %self.message.id,
                "A header of an observer is left out of the sends of the turn: {e}"
            ),
        }
    }

    /// Sets the `tracing` span the handler of this turn runs in, on a node and on a worker over HTTP: every event of
    /// the handler, and of the code it awaits, is inside it. Build it from the message, such as a business work id from
    /// its headers, so that every log line of the turn carries it.
    ///
    /// A turn has one span. A later call replaces an earlier one, also one set by another observer: the last observer
    /// that sets a span wins, so build one span with all the fields you want. A `turn_started` that panics sets none:
    /// its span is dropped, and an earlier observer's span stays. Only the handler runs in the span: loading the state,
    /// the checks of its effects and the commit do not, and the span is dropped when the handler returns or times out.
    /// A turn without a span runs in none.
    ///
    /// ```
    /// use cicada::observer::{ObservedTurn, TurnObserver, TurnStart};
    ///
    /// /// Puts the `work-id` header of each turn's message on the handler's log lines: `work_id=jira:ABC-123`.
    /// struct WorkSpan;
    ///
    /// impl TurnObserver for WorkSpan {
    ///     fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
    ///         let work = turn.message().headers.get("work-id").map(String::as_str).unwrap_or("");
    ///         turn.set_span(tracing::info_span!("turn", work_id = %work));
    ///         Box::new(())
    ///     }
    /// }
    /// ```
    pub fn set_span(&mut self, span: tracing::Span) {
        self.span = Some(span);
    }
}

/// A header name that the limits of a message refuse, given to [`CopyHeaders::new`]; it prints which and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HeaderNameError(String);

/// An observer that copies the named headers of a turn's message to every send of the turn, timers included
/// ([`Sends::All`]). A business work id, such as `work-id: jira:ABC-123`, then follows a piece of work through the
/// actors, their replies and their timers. It runs wherever observers run: on a node and on a worker over HTTP.
///
/// The rules of [`TurnStart::add_send_header`] hold: a send that sets the header itself keeps its own value, and a
/// message without the header adds nothing. A watch notification, which the store writes, carries no headers. An
/// actor that sends for another piece of work than the one whose message it handles passes on that message's headers,
/// unless it sets its own. The permit pool, the placement pool and the job graph of `cicada-actors` keep the headers of
/// the request they answer in a later turn and put them on their own step message, so the answer carries the
/// requester's work id; a request without the header still gets the value of the turn that answers it. The batcher
/// (one batch, many adders), the dead letters, the supervisor's restarts and a debouncer's manual `Flush` cannot: there
/// the work id belongs in the payload or the actor key.
///
/// ```
/// use cicada::observer::CopyHeaders;
///
/// // Add it with `ActorSystem::builder(store).observe(copy)`, or with the observer hook of an `App`.
/// let copy = CopyHeaders::new(["work-id"]).unwrap();
/// assert!(CopyHeaders::new(["bad\0name"]).is_err());
/// ```
#[derive(Clone, Debug)]
pub struct CopyHeaders {
    names: Vec<String>,
}

impl CopyHeaders {
    /// An observer that copies the headers `names`. A name that the limits of a message refuse (more than 200
    /// characters, or a NUL character) is an error that names it, so that a typo fails at the start.
    pub fn new<I, S>(names: I) -> Result<Self, HeaderNameError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let names = names.into_iter().map(Into::into).collect::<Vec<String>>();
        for name in &names {
            limits::check_header(name, "")
                .map_err(|e| HeaderNameError(format!("Header {name:?} cannot be copied: {e}")))?;
        }
        Ok(Self { names })
    }
}

impl TurnObserver for CopyHeaders {
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        let headers = &turn.message().headers;
        let copied: Vec<(String, String)> =
            self.names.iter().filter_map(|n| headers.get(n).map(|v| (n.clone(), v.clone()))).collect();
        for (name, value) in copied {
            turn.add_header_for(Sends::All, name, value);
        }
        Box::new(())
    }
}

/// The target of the lines of [`TurnLog`].
const TURNS: &str = "cicada::turns";

/// An observer that logs every turn under the `tracing` target `cicada::turns`, and runs each handler in the span
/// `turn{actor msg}`. An `App` of `cicada-app` has it by default (`App::quiet_turns` and `--turn-log off` turn it off); a
/// node or a worker you build yourself adds it with `.observe(TurnLog)`.
///
/// At `info` it logs only turns that fail or are cancelled, one line each. `RUST_LOG=info,cicada::turns=debug` shows
/// every turn, and `cicada::turns=off` drops the log.
///
/// Every line has `actor`, `msg` (the message type) and `id` (the message id):
///
/// | Level | Line | More fields |
/// | --- | --- | --- |
/// | `debug` | `turn started` | `from` (an actor, `store` for a watch notification, `outside`), `attempt` |
/// | `debug` | `turn done` | `from`, `took` (milliseconds), `sent` (how many messages the turn sent) |
/// | `info` | `turn failed, retried: <error>` | `retry`: when the retry is due, as `in PT5S` after the commit or an instant |
/// | `info` | `turn cancelled` | |
/// | `warn` | `turn failed, not retried: <error>` | `from`, `took` |
/// | `debug` | `turn ended without a commit (…)` | |
/// | `debug` | `sent`, one per send of the turn | `to`, `sent_msg`, `sent_id` |
///
/// The `sent` lines come after the line of the turn's end, as an observer sees the sends only once the commit
/// succeeded; a turn without a commit logs none. A turn that ends without a commit is a `debug` line: every normal
/// stop drops the turns still running, and the node logs a lost turn with its reason. No payload or state is logged;
/// an error is logged as the turn committed it, with its line breaks folded into spaces. `took` is measured on tokio's
/// clock, so a test on paused time sees virtual time.
///
/// The span is an `error_span`, so that a filter at `warn` keeps its fields on warnings. A turn has one span, the last
/// one an observer set ([`TurnStart::set_span`]): a host with a span observer of its own adds it after `TurnLog` to
/// have its own span win.
///
/// ```
/// use cicada::ActorSystem;
/// use cicada::observer::TurnLog;
/// # fn node(store: cicada::store::Store) -> ActorSystem {
/// let node = ActorSystem::builder(store).observe(TurnLog).build();
/// # node }
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct TurnLog;

impl TurnObserver for TurnLog {
    fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
        let message = turn.message();
        let attempt = message.attempt;
        let logged = LoggedTurn {
            actor: turn.actor().to_string(),
            msg: message.message_type.clone(),
            id: message.id.to_string(),
            from: if message.notification {
                "store".to_owned()
            } else {
                message.from.as_ref().map_or_else(|| "outside".to_owned(), ToString::to_string)
            },
            started: tokio::time::Instant::now(),
            ended: false,
        };
        let LoggedTurn { actor, msg, id, from, .. } = &logged;
        tracing::debug!(target: TURNS, actor, msg, id, from, attempt, "turn started");
        turn.set_span(tracing::error_span!(target: TURNS, "turn", actor, msg));
        Box::new(logged)
    }
}

/// `text` with each line break, and the blanks around it, as one space, so that a line of [`TurnLog`] is one line.
fn one_line(text: &str) -> String {
    text.split(['\n', '\r']).map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" ")
}

/// One turn as [`TurnLog`] holds it: what its lines name, and when it started.
struct LoggedTurn {
    actor: String,
    msg: String,
    id: String,
    from: String,
    started: tokio::time::Instant,
    ended: bool,
}

impl ObservedTurn for LoggedTurn {
    fn turn_ended(mut self: Box<Self>, end: &TurnEnd<'_>) {
        self.ended = true;
        let took = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let LoggedTurn { actor, msg, id, from, .. } = &*self;
        match end.outcome() {
            TurnOutcome::Done => {
                tracing::debug!(target: TURNS, actor, msg, id, from, took, sent = end.sent().len(), "turn done")
            }
            TurnOutcome::Failed(error) => {
                tracing::warn!(target: TURNS, actor, msg, id, from, took, "turn failed, not retried: {}", one_line(error))
            }
            TurnOutcome::Rescheduled { delivery, error } => {
                let retry = match delivery {
                    Delivery::Now => "now".to_owned(),
                    Delivery::At(instant) => time::format_instant(*instant),
                    Delivery::After(delay) => format!("in {}", time::format_duration(*delay)),
                };
                tracing::info!(target: TURNS, actor, msg, id, retry, "turn failed, retried: {}", one_line(error))
            }
            TurnOutcome::Cancelled => tracing::info!(target: TURNS, actor, msg, id, "turn cancelled"),
        }
        for sent in end.sent() {
            let (to, sent_msg, sent_id) = (sent.to.to_string(), &sent.message_type, sent.id.to_string());
            tracing::debug!(target: TURNS, actor, msg, id, to, sent_msg, sent_id, "sent");
        }
    }
}

impl Drop for LoggedTurn {
    fn drop(&mut self) {
        if !self.ended {
            let LoggedTurn { actor, msg, id, .. } = &*self;
            tracing::debug!(
                target: TURNS,
                actor,
                msg,
                id,
                "turn ended without a commit (lease lost, node stopping, actor deleted or the commit did not get through)"
            );
        }
    }
}

/// How a turn ended, as [`ObservedTurn::turn_ended`] sees it: what its commit wrote.
#[derive(Debug)]
pub struct TurnEnd<'a> {
    outcome: &'a TurnOutcome,
    sent: &'a [Message],
}

impl<'a> TurnEnd<'a> {
    pub(crate) fn new(outcome: &'a TurnOutcome, sent: &'a [Message]) -> Self {
        Self { outcome, sent }
    }

    /// The committed outcome: `done`, `failed` with its error, a reschedule with its error and delivery, or
    /// `cancelled`. When the store rejected or refused the turn's commit, the `failed` the node committed in its place.
    pub fn outcome(&self) -> &TurnOutcome {
        self.outcome
    }

    /// The messages the commit sent, with their store-assigned `seq` and `deliver_at`. Notifications of watches are
    /// not among them: the store writes those.
    pub fn sent(&self) -> &[Message] {
        self.sent
    }
}

/// The observers of a node, in the order they were added.
#[derive(Clone, Default)]
pub(crate) struct Observers(Vec<Arc<dyn TurnObserver>>);

impl Observers {
    pub(crate) fn push(&mut self, observer: Arc<dyn TurnObserver>) {
        self.0.push(observer);
    }

    /// Calls `turn_started` of every observer, in order. A call that panics is logged and counts as not made: its
    /// headers and its span are not used and it has no value. Of the spans, the last one set is kept.
    pub(crate) fn start(&self, actor: &ActorAddress, message: &Message, claimed_at: Timestamp) -> Observed {
        let mut observed = Observed::default();
        for observer in &self.0 {
            let mut start = TurnStart::new(actor, message, claimed_at);
            match catch_unwind(AssertUnwindSafe(|| observer.turn_started(&mut start))) {
                Ok(turn) => {
                    observed.headers.extend(start.headers);
                    if let Some(span) = start.span {
                        observed.span = Some(span);
                    }
                    observed.turns.push(turn);
                }
                Err(panic) => tracing::warn!(
                    actor = %actor,
                    message = %message.id,
                    "An observer panicked when the turn started; it is left out of this turn: {}",
                    panic_message(&*panic)
                ),
            }
        }
        observed
    }
}

/// What the observers of one turn returned: their values, in order, the headers for the turn's sends and the span of
/// its handler. Dropped without [`Self::ended`], it drops each value, catching a panic of each.
#[derive(Default)]
pub(crate) struct Observed {
    turns: Vec<Box<dyn ObservedTurn>>,
    headers: SendHeaders,
    span: Option<tracing::Span>,
}

impl Observed {
    /// Takes the span the handler runs in, when an observer set one: the last that did and did not panic.
    pub(crate) fn take_span(&mut self) -> Option<tracing::Span> {
        self.span.take()
    }

    /// The headers the observers added for the sends of the turn, per kind; of two with one name, the later observer's.
    pub(crate) fn headers(&self) -> &SendHeaders {
        &self.headers
    }

    /// Tells every value, in order, that the commit succeeded with `outcome` and `sent`, catching a panic of each.
    pub(crate) fn ended(mut self, outcome: &TurnOutcome, sent: &[Message]) {
        let end = TurnEnd::new(outcome, sent);
        for turn in std::mem::take(&mut self.turns) {
            if let Err(panic) = catch_unwind(AssertUnwindSafe(|| turn.turn_ended(&end))) {
                tracing::warn!("An observer panicked when the turn ended: {}", panic_message(&*panic));
            }
        }
    }
}

impl Drop for Observed {
    fn drop(&mut self) {
        for turn in std::mem::take(&mut self.turns) {
            if let Err(panic) = catch_unwind(AssertUnwindSafe(|| drop(turn))) {
                tracing::warn!("An observer panicked when its turn was dropped: {}", panic_message(&*panic));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MessageId;

    fn message() -> Message {
        Message {
            notification: false,
            id: MessageId::new("m1").unwrap(),
            to: ActorAddress::parse("a/b").unwrap(),
            from: None,
            message_type: "Run".into(),
            payload: serde_json::json!({}),
            deliver_at: crate::time::parse_instant("2026-01-01T00:00:00Z").unwrap(),
            correlation_id: None,
            headers: BTreeMap::new(),
            seq: 1,
            attempt: 1,
            failures: 0,
            lost_claims: 0,
            last_error: None,
            retry: None,
            caused_by: None,
            retention: None,
        }
    }

    /// Sets the span `name`, or none when `None`, and then panics when `panics`.
    struct Spans {
        name: Option<&'static str>,
        panics: bool,
    }

    impl TurnObserver for Spans {
        fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
            match self.name {
                Some("first") => turn.set_span(tracing::info_span!("first")),
                Some("second") => turn.set_span(tracing::info_span!("second")),
                Some("third") => turn.set_span(tracing::info_span!("third")),
                _ => {}
            }
            assert!(!self.panics, "the observer broke after it set its span");
            Box::new(())
        }
    }

    /// The name of the span `observers` leave for the handler, when they set one.
    fn span_of(observers: &[Spans]) -> Option<&'static str> {
        let mut all = Observers::default();
        for o in observers {
            all.push(Arc::new(Spans { name: o.name, panics: o.panics }));
        }
        let message = message();
        let mut observed = all.start(&message.to, &message, message.deliver_at);
        observed.take_span().map(|span| span.metadata().expect("a span of a macro has its metadata").name())
    }

    fn sets(name: &'static str) -> Spans {
        Spans { name: Some(name), panics: false }
    }

    #[test]
    fn a_turn_without_a_span_set_has_none() {
        assert_eq!(span_of(&[]), None);
        assert_eq!(span_of(&[Spans { name: None, panics: false }]), None);
    }

    #[test]
    fn the_last_observer_that_sets_a_span_wins() {
        assert_eq!(span_of(&[sets("first"), sets("second")]), Some("second"));
        assert_eq!(span_of(&[sets("first"), Spans { name: None, panics: false }]), Some("first"));
    }

    #[test]
    fn a_later_call_of_one_observer_replaces_its_earlier_span() {
        struct Twice;
        impl TurnObserver for Twice {
            fn turn_started(&self, turn: &mut TurnStart<'_>) -> Box<dyn ObservedTurn> {
                turn.set_span(tracing::info_span!("early"));
                turn.set_span(tracing::info_span!("late"));
                Box::new(())
            }
        }
        let mut all = Observers::default();
        all.push(Arc::new(Twice));
        let message = message();
        let span = all.start(&message.to, &message, message.deliver_at).take_span().unwrap();
        assert_eq!(span.metadata().unwrap().name(), "late");
    }

    #[test]
    fn an_observer_that_panics_after_setting_a_span_leaves_the_earlier_span() {
        assert_eq!(span_of(&[sets("first"), Spans { name: Some("second"), panics: true }]), Some("first"));
        assert_eq!(span_of(&[Spans { name: Some("second"), panics: true }]), None);
        assert_eq!(
            span_of(&[sets("first"), Spans { name: Some("second"), panics: true }, sets("third")]),
            Some("third")
        );
    }

    #[test]
    fn the_span_of_the_turn_log_is_an_error_span_under_its_target_with_the_actor_and_the_message_type() {
        let subscriber = tracing_subscriber::registry();
        tracing::subscriber::with_default(subscriber, || {
            let mut all = Observers::default();
            all.push(Arc::new(TurnLog));
            let message = message();
            let span = all.start(&message.to, &message, message.deliver_at).take_span().expect("TurnLog sets a span");
            let metadata = span.metadata().expect("a span of a macro has its metadata");
            assert_eq!(*metadata.level(), tracing::Level::ERROR, "a filter at warn keeps its fields");
            assert_eq!(metadata.target(), "cicada::turns", "turning the target off drops it");
            assert_eq!(metadata.name(), "turn");
            let fields: Vec<&str> = metadata.fields().iter().map(|f| f.name()).collect();
            assert_eq!(fields, ["actor", "msg"]);
        });
    }

    #[test]
    fn the_span_is_taken_once() {
        let mut all = Observers::default();
        all.push(Arc::new(sets("first")));
        let message = message();
        let mut observed = all.start(&message.to, &message, message.deliver_at);
        assert!(observed.take_span().is_some());
        assert!(observed.take_span().is_none(), "the executor takes it; the rest of the turn does not hold it");
    }
}
