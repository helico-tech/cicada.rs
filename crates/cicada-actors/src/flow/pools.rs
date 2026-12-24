//! The pool steps of a flow: a permit or a place taken with one call, and given back from the journal alone (ADR
//! 0091). Each helper is a fixed sequence of the steps a flow can write by hand; the ids it saves, `id` and its
//! suffixes `:wait`, `:cancel` and `:release`, and the request ID it uses, the request's own message id, are stored in
//! saved journals and never change.

use cicada::message::{self, EncodedMessage};
use cicada::prelude::*;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{Cleanup, Flow, FlowActor, JournalEntry, Latch, MAX_ID_LENGTH, MainReply, Request, Step};
use crate::ReplyTo;
use crate::permits::{PermitNotice, PermitNoticeKind, Permits, PermitsMsg};
use crate::placement::{Placement, PlacementAnswer, PlacementAnswerKind, PlacementMsg, check_needs};
use crate::supervisor::retry_policy;

/// The longest id of a pool step: 100 characters less the longest suffix, `:release`.
const MAX_POOL_ID: usize = MAX_ID_LENGTH - ":release".len();

/// The pool a saved request went to, by the type of its address.
#[derive(Debug, Clone, Copy)]
enum Pool {
    Permits,
    Placement,
}

impl Pool {
    /// The pool at `to`, or `None` for an actor of another type.
    fn of(to: &ActorAddress) -> Option<Self> {
        match to.type_name().as_str() {
            Permits::TYPE => Some(Pool::Permits),
            Placement::TYPE => Some(Pool::Placement),
            _ => None,
        }
    }

    /// The `Withdraw` of the request message `request` of `run`, whose id is its request ID too (ADR 0111).
    fn withdraw(self, run: &ActorAddress, request: &MessageId) -> Result<EncodedMessage, String> {
        let (id, run, message) = (request.to_string(), run.clone(), request.clone());
        match self {
            Pool::Permits => encode(&PermitsMsg::Withdraw { request: id, reply: ReplyTo::new(run, message) }),
            Pool::Placement => encode(&PlacementMsg::Withdraw { holder: id, reply: ReplyTo::new(run, message) }),
        }
    }

    /// The `Release` of the grant the answer `value` holds, with the answer's own ID and grant; `None` for an answer
    /// that holds none: refused, cancelled or gone.
    fn release(self, value: &Value) -> Result<Option<EncodedMessage>, String> {
        match self {
            Pool::Permits => match decode::<PermitNotice>(value)? {
                PermitNotice { kind: PermitNoticeKind::Granted, grant: Some(grant), request, .. } => {
                    encode(&PermitsMsg::Release { request, grant }).map(Some)
                }
                _ => Ok(None),
            },
            Pool::Placement => match decode::<PlacementAnswer>(value)? {
                PlacementAnswer { kind: PlacementAnswerKind::Granted, grant: Some(grant), holder, .. } => {
                    encode(&PlacementMsg::Release { holder, grant }).map(Some)
                }
                _ => Ok(None),
            },
        }
    }
}

/// Whether `value`, the kept reply of `target`, is a pool's `cancelled`: a later grant for that request goes back.
pub(super) fn is_cancelled(target: &ActorAddress, value: &Value) -> bool {
    match Pool::of(target) {
        Some(Pool::Permits) => decode::<PermitNotice>(value).is_ok_and(|n| n.kind == PermitNoticeKind::Cancelled),
        Some(Pool::Placement) => {
            decode::<PlacementAnswer>(value).is_ok_and(|a| a.kind == PlacementAnswerKind::Cancelled)
        }
        None => false,
    }
}

/// Gives back the grant in the reply `value`, which the run of this turn has no use for: a `Release` to the pool that
/// sent it. Either the run did not make the request, as the pool answered a run that was deleted and this one took its
/// address; or the request was answered `cancelled` and an operator retried it. Nothing for a reply of another actor
/// and for an answer without a grant.
pub(super) async fn return_grant<F: Flow>(turn: &mut Turn<FlowActor<F>>, value: &Value) -> HandlerResult {
    let Some(from) = turn.message().from.clone() else {
        return Ok(());
    };
    let Some(Ok(Some(release))) = Pool::of(&from).map(|pool| pool.release(value)) else {
        return Ok(());
    };
    let mut options = SendOptions::new().retry(retry_policy());
    options.correlation_id = turn.message().correlation_id.clone();
    turn.send_raw(&from, &release.message_type, release.payload, options).await?;
    Ok(())
}

fn encode<M: serde::Serialize>(message: &M) -> Result<EncodedMessage, String> {
    message::encode(message).map_err(|e| e.to_string())
}

fn decode<T: DeserializeOwned>(value: &Value) -> Result<T, String> {
    T::deserialize(value).map_err(|e| format!("the kept answer of the pool does not decode: {e}"))
}

impl Step {
    /// Takes a permit of `pool` for this run in one call (ADR 0091): the request `id`, an `AcquireWithReply` whose
    /// request ID is the id of the request's own message, then the wait `{id}:wait` for its answer, without a
    /// deadline. It returns the pool's one answer as is, data to branch on: `granted` with its grant number, `refused`
    /// when the queue is full, or `cancelled` when a `Withdraw` or a `Cancel` ended the request before its grant. It
    /// never returns `queued` nor `check`: the run parks until the answer comes.
    ///
    /// The request, and the messages of [`Step::release`] and [`Cleanup::give_back`], have a retry policy: a turn of
    /// the pool that fails, such as on a read of the store, runs again, up to 7 attempts over 63 seconds.
    ///
    /// The request ID is unique per run instance and attempt, a new life at the same address included, and replay
    /// keeps it: the pool's books show it as the holder's `request` and `replyRequest`. Give the permit back with
    /// [`Step::release`] in the code that took it, and with [`Cleanup::give_back`] in the cleanup when the main code
    /// took it. `id` is at most 92 characters, so that `{id}:release` fits; a longer or invalid one fails the turn for
    /// good before anything is sent. The ids it saves and the request ID choice are stored in saved journals and never
    /// change. [`FlowState::selected_reply`](crate::FlowState::selected_reply) with `id` reads the answer, and
    /// [`FlowState::at`](crate::FlowState::at) with `{id}:wait` its time. [`PermitsMsg::acquire_with`] stays for code
    /// that needs its own request ID.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Cleanup, Flow, PermitNoticeKind, Permits, Step};
    ///
    /// struct Agent;
    ///
    /// impl Flow for Agent {
    ///     const TYPE: &'static str = "agent";
    ///     type Input = String;
    ///     type Output = ();
    ///
    ///     async fn run(&self, step: &mut Step, task: String) -> HandlerResult {
    ///         let notice = step.take_permit("permit", &Permits::named("agent-runs")).await?;
    ///         if notice.kind != PermitNoticeKind::Granted {
    ///             return Err(HandlerError::permanent(format!("no permit: {:?}", notice.kind)));
    ///         }
    ///         step.run("work", |_key| async move { Ok::<_, HandlerError>(task) }).await?;
    ///         step.release("permit").await
    ///     }
    ///
    ///     async fn on_cancel(&self, cleanup: &mut Cleanup, _task: String) -> HandlerResult {
    ///         cleanup.give_back("permit").await
    ///     }
    /// }
    /// ```
    pub async fn take_permit(&mut self, id: &str, pool: &Permits) -> Result<PermitNotice, HandlerError> {
        self.check_helper_id("take_permit", id, MAX_POOL_ID).await?;
        let acquire =
            |reply: ReplyTo<PermitNotice>| PermitsMsg::AcquireWithReply { request: reply.request.to_string(), reply };
        let request = self.request_with(id, pool, Some(retry_policy()), acquire).await?;
        self.wait(&format!("{id}:wait"), &request).await
    }

    /// Takes a place of `pool` on a node with every one of `needs` for this run in one call (ADR 0091), as
    /// [`Step::take_permit`] takes a permit: the request `id`, an `AskWithReply` whose holder id is the id of the
    /// request's own message, with `needs` sorted and each once, then the wait `{id}:wait` without a deadline. It
    /// returns the pool's one answer as is: `granted` with its grant number and the node to pin the work to, `refused`
    /// with its reason, `cancelled`, or `gone` when the node was declared gone before the run was told of its grant.
    /// It never returns `queued`.
    ///
    /// More than 32 needs, or a need that is empty, longer than 100 characters or holds a NUL, return a permanent
    /// error before anything is sent, so the main code fails and its cleanup runs. `id`, the ids it saves, the request
    /// ID and the way back are as for [`Step::take_permit`].
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada::store::NodeId;
    /// use cicada_actors::{Cleanup, Flow, Placement, PlacementAnswerKind, Step};
    ///
    /// struct Build;
    ///
    /// impl Flow for Build {
    ///     const TYPE: &'static str = "build";
    ///     type Input = String;
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, _repo: String) -> Result<String, HandlerError> {
    ///         let answer = step.take_place("place", &Placement::named("runners"), ["docker"]).await?;
    ///         let (PlacementAnswerKind::Granted, Some(node)) = (answer.kind, answer.node) else {
    ///             return Err(HandlerError::permanent(format!("no place: {:?}", answer.kind)));
    ///         };
    ///         let _pin = NodeId::new(node.clone()).map_err(HandlerError::permanent)?;
    ///         step.run("work", |_key| async { Ok::<_, HandlerError>(()) }).await?;
    ///         step.release("place").await?;
    ///         Ok(node)
    ///     }
    ///
    ///     async fn on_cancel(&self, cleanup: &mut Cleanup, _repo: String) -> HandlerResult {
    ///         cleanup.give_back("place").await
    ///     }
    /// }
    /// ```
    pub async fn take_place<L: Into<String>>(
        &mut self,
        id: &str,
        pool: &Placement,
        needs: impl IntoIterator<Item = L>,
    ) -> Result<PlacementAnswer, HandlerError> {
        self.check_helper_id("take_place", id, MAX_POOL_ID).await?;
        let needs = check_needs(needs.into_iter().map(Into::into).collect()).map_err(HandlerError::permanent)?;
        let ask = move |reply: ReplyTo<PlacementAnswer>| PlacementMsg::AskWithReply {
            holder: reply.request.to_string(),
            needs,
            reply,
        };
        let request = self.request_with(id, pool, Some(retry_policy()), ask).await?;
        self.wait(&format!("{id}:wait"), &request).await
    }

    /// Gives back what the [`Step::take_permit`] or [`Step::take_place`] step `id` of this journal got: when its
    /// answer was `granted`, the send `{id}:release` of a `Release` with the answer's ID and grant number to the pool;
    /// otherwise it saves nothing, so a flow may call it on every path.
    ///
    /// It decides from the journal alone: the request `id` names the pool, and the answer is the kept reply its closed
    /// wait `{id}:wait` selected. It pairs only with a `take_*` step of the same `id`. An `id` without a request to a
    /// permit or placement pool and its closed wait `{id}:wait` earlier in this journal fails the turn for good: a code
    /// bug, such as a `release` in the cleanup of a take of the main code, which [`Cleanup::give_back`] gives back. A
    /// second `release` of a granted `id` repeats the id `{id}:release` and fails for good too. The id it saves is
    /// stored in saved journals and never changes.
    pub async fn release(&mut self, id: &str) -> HandlerResult {
        self.check_helper_id("release", id, MAX_POOL_ID).await?;
        let (pool, to, answer) = match self.taken(id) {
            Ok(taken) => taken,
            Err(reason) => return self.decided(Latch::Permanent(reason)).await,
        };
        let Some(answer) = answer else {
            return Ok(());
        };
        match pool.release(&answer) {
            Err(reason) => self.decided(Latch::Permanent(format!("release `{id}`: {reason}"))).await,
            Ok(None) => Ok(()),
            Ok(Some(message)) => {
                self.send_to(&format!("{id}:release"), &to, Some(retry_policy()), || Ok(message)).await
            }
        }
    }

    /// The pool, its address and the selected answer of the take `id` replayed in this journal; `None` for the answer
    /// of a closed wait that selected none.
    fn taken(&self, id: &str) -> Result<(Pool, ActorAddress, Option<Value>), String> {
        let replayed = &self.journal[..self.cursor];
        let entry = replayed.iter().find(|entry| entry.id() == id);
        let misuse =
            |holds: String| format!("release `{id}` pairs with a take of a pool, but the journal holds {holds}");
        let (pool, to, message) = match entry {
            Some(JournalEntry::Send { to, message, reply: true, .. }) => match Pool::of(to) {
                Some(pool) => (pool, to.clone(), message.clone()),
                None => return Err(misuse(format!("a request `{id}` to {to}"))),
            },
            Some(other) => return Err(misuse(format!("{} `{id}`", other.kind()))),
            None => return Err(misuse(format!("no `{id}` before this call"))),
        };
        let wait = format!("{id}:wait");
        let closed = replayed.iter().find_map(|entry| match entry {
            JournalEntry::Wait { id, requests, outcome: Some(_), received, .. }
                if *id == wait && requests.as_slice() == [message.clone()] =>
            {
                Some(received.contains(&message))
            }
            _ => None,
        });
        match closed {
            None => Err(misuse(format!("no closed `{wait}` for the request `{id}` before this call"))),
            Some(false) => Ok((pool, to, None)),
            Some(true) => Ok((pool, to, self.reply(&message).cloned())),
        }
    }
}

impl Cleanup {
    /// Gives back what the main code's [`Step::take_permit`] or [`Step::take_place`] step `id` took or asked for,
    /// deciding by the main journal alone, which stays as it was when the run was cancelled. It returns
    /// `Ok(())` in every case below:
    ///
    /// - no main entry `id` (the run was cancelled before the take): nothing;
    /// - a main request `id` to a pool and a main `{id}:release` (the main code released with [`Step::release`]):
    ///   nothing;
    /// - an answer of the main code's wait: `granted` sends a `Release` with the answer's ID and grant under
    ///   `{id}:release`; `refused`, `cancelled` and `gone` send nothing;
    /// - no answer yet (the wait not saved, open, or its answer kept before it): a `Withdraw` of the request under
    ///   `{id}:cancel`, then a wait on the main request without a deadline under `{id}:wait`. The pool always answers
    ///   it, also when it never handled the request (ADR 0111): the wait ends with `cancelled`, or with `granted` when
    ///   the grant crossed the cancel, or with an answer kept already; a `granted` one is then released under
    ///   `{id}:release`;
    /// - a closed main wait without an answer, which a take never saves: nothing.
    ///
    /// It pairs only with a `take_*` step of the same `id`. A main entry `id` that is no request to a permit or
    /// placement pool, with or without a main `{id}:release`, and an invalid `id` or one over 92 characters, fail the
    /// turn for good. The cleanup ids it saves are stored in saved journals and never change.
    pub async fn give_back(&mut self, id: &str) -> HandlerResult {
        self.step.check_helper_id("give_back", id, MAX_POOL_ID).await?;
        let entry = self.main_entry(id, "give_back");
        let Some(entry) = self.step.looked_up(entry).await else {
            return Ok(());
        };
        let pool = match &entry {
            JournalEntry::Send { to, reply: true, .. } => Pool::of(to),
            _ => None,
        };
        let (Some(pool), JournalEntry::Send { to, message, .. }) = (pool, &entry) else {
            let reason = format!(
                "give_back `{id}` pairs with a take of a pool, but the main journal holds {} `{id}`, no request to a \
                 pool",
                entry.kind()
            );
            return self.step.decided(Latch::Permanent(reason)).await;
        };
        let released = format!("{id}:release");
        if self.main_journal().iter().any(|entry| entry.id() == released) {
            return Ok(());
        }
        let (to, message) = (to.clone(), message.clone());
        let request = Request::<Value>::new(message.clone());
        let reply = self.main_reply(&request);
        let answer = match self.step.looked_up(reply).await {
            MainReply::Replied(answer) => answer,
            MainReply::Closed => return Ok(()),
            MainReply::Open => {
                let run = self.step.address.clone();
                let withdraw = || pool.withdraw(&run, &message);
                self.step.send_to(&format!("{id}:cancel"), &to, Some(retry_policy()), withdraw).await?;
                self.step.wait(&format!("{id}:wait"), &request).await?
            }
        };
        match pool.release(&answer) {
            Err(reason) => self.step.decided(Latch::Permanent(format!("give_back `{id}`: {reason}"))).await,
            Ok(None) => Ok(()),
            Ok(Some(message)) => self.step.send_to(&released, &to, Some(retry_policy()), || Ok(message)).await,
        }
    }
}
