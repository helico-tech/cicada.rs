//! Checks of G1, G3, G4, G5, G6 and S8 (see `docs/architecture.md`) on the history of a run, G4 also for the
//! notifications of the watcher, and of the claim limit (ADR 0025).
//!
//! The order of the log is the order things happened in: the run is on one thread.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::retry::RetryPolicy;
use crate::store::OutcomeStatus;

use crate::tests::fuzz::faults::{Ending, Event, HandlerEnd};
use crate::tests::fuzz::simulation::CLAIM_LIMIT;

/// A guarantee that did not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The guarantee.
    pub check: &'static str,
    /// What happened.
    pub detail: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} broken: {}", self.check, self.detail)
    }
}

fn broken<T>(check: &'static str, detail: String) -> Result<T, Violation> {
    Err(Violation { check, detail })
}

/// Runs every check.
pub fn check_all(events: &[Event]) -> Result<(), Violation> {
    g1(events)?;
    g3(events)?;
    g4(events)?;
    g4_notifications(events)?;
    g5(events)?;
    g6(events)?;
    claim_limit(events)?;
    s8(events)
}

/// G1: handlers of one instance do not overlap, a commit applies only with the latest epoch, and once per epoch.
///
/// An instance is one life of an address, and a removal ends it. A handler belongs to the life its message was claimed
/// in, also when it starts after the removal: it does not count against the next life, and nothing of it commits. Two
/// handlers of one life never overlap, whichever life that is.
pub fn g1(events: &[Event]) -> Result<(), Violation> {
    // How often each address was removed: the number of its current life.
    let mut lives: BTreeMap<&str, u32> = BTreeMap::new();
    // The life of each claimed run, as (address, message, attempt).
    let mut claimed_in: BTreeMap<(&str, &str, u32), u32> = BTreeMap::new();
    // The running handler of each life, as (message, attempt).
    let mut running: BTreeMap<(&str, u32), (&str, u32)> = BTreeMap::new();
    let mut latest: BTreeMap<&str, i64> = BTreeMap::new();
    let mut committed: BTreeSet<(&str, i64)> = BTreeSet::new();
    for event in events {
        match event {
            Event::HandlerStart { address, id, attempt, .. } => {
                let current = lives.get(address.as_str()).copied().unwrap_or(0);
                let life = claimed_in.get(&(address.as_str(), id.as_str(), *attempt)).copied().unwrap_or(current);
                if let Some((other, _)) = running.insert((address, life), (id, *attempt)) {
                    return broken("G1", format!("{id} started on {address} while {other} was running"));
                }
            }
            Event::HandlerEnd { address, id, attempt, .. } => {
                running.retain(|(at, _), run| *at != address || *run != (id.as_str(), *attempt));
            }
            Event::Removed { address } => {
                *lives.entry(address).or_default() += 1;
                latest.remove(address.as_str());
            }
            Event::Claimed { address, epoch, id, attempt, .. } => {
                let life = lives.get(address.as_str()).copied().unwrap_or(0);
                claimed_in.insert((address, id, *attempt), life);
                latest.insert(address, *epoch);
            }
            Event::Committed { address, epoch, .. } => {
                if !committed.insert((address, *epoch)) {
                    return broken("G1", format!("two commits on {address} with epoch {epoch}"));
                }
                if latest.get(address.as_str()) != Some(epoch) {
                    return broken("G1", format!("a commit on {address} with stale epoch {epoch}"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn count<'a>(ids: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut counts = BTreeMap::new();
    for id in ids {
        *counts.entry(id).or_insert(0) += 1;
    }
    counts
}

/// G3: every accepted message left the mailbox once and has one outcome, and nothing else did.
pub fn g3(events: &[Event]) -> Result<(), Violation> {
    let accepted = count(events.iter().filter_map(|e| match e {
        Event::Accepted { id, .. } => Some(id.as_str()),
        _ => None,
    }));
    let ended = count(events.iter().filter_map(|e| match e {
        Event::Ended { id } => Some(id.as_str()),
        _ => None,
    }));
    let outcomes = count(events.iter().filter_map(|e| match e {
        Event::Outcome { id, .. } => Some(id.as_str()),
        _ => None,
    }));
    for (id, times) in &accepted {
        if *times != 1 {
            return broken("G3", format!("{id} was accepted {times} times"));
        }
        let left = ended.get(id).copied().unwrap_or(0);
        if left != 1 {
            return broken("G3", format!("{id} left the mailbox {left} times"));
        }
        let finished = outcomes.get(id).copied().unwrap_or(0);
        if finished != 1 {
            return broken("G3", format!("{id} has {finished} outcomes"));
        }
    }
    if let Some(id) = ended.keys().chain(outcomes.keys()).find(|id| !accepted.contains_key(*id)) {
        return broken("G3", format!("{id} ended, but was never accepted"));
    }
    Ok(())
}

/// G4: the state of an instance holds the ids of the `done` commits since it was last removed, once each and in order.
pub fn g4(events: &[Event]) -> Result<(), Violation> {
    let mut done: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for event in events {
        match event {
            Event::Committed { address, id, ending: Ending::Done, .. } => {
                done.entry(address).or_default().push(id.clone());
            }
            Event::Removed { address } => {
                done.remove(address.as_str());
            }
            Event::State { address, ids } => {
                let expected = done.get(address.as_str()).map(Vec::as_slice).unwrap_or_default();
                if ids != expected {
                    return broken("G4", format!("{address} holds {ids:?}, its done messages are {expected:?}"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// G4 for watches: every `failed` outcome of a message to a watched actor (a script actor) has exactly one `Failed`
/// for the watcher, pending or finished, whatever commits were repeated or lost, and every `Failed` tells of such an
/// outcome.
pub fn g4_notifications(events: &[Event]) -> Result<(), Violation> {
    let to: BTreeMap<&str, &str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Accepted { id, to } => Some((id.as_str(), to.as_str())),
            _ => None,
        })
        .collect();
    let failed: BTreeSet<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Outcome { id, status: OutcomeStatus::Failed }
                if to.get(id.as_str()).is_some_and(|t| t.starts_with("script/")) =>
            {
                Some(id.as_str())
            }
            _ => None,
        })
        .collect();
    let told = count(events.iter().filter_map(|e| match e {
        Event::Notified { kind, of, .. } if kind == "Failed" => Some(of.as_str()),
        _ => None,
    }));
    for id in &failed {
        let times = told.get(id).copied().unwrap_or(0);
        if times != 1 {
            return broken("G4", format!("{id} failed and its watcher has {times} Failed for it"));
        }
    }
    if let Some(of) = told.keys().find(|of| !failed.contains(*of)) {
        return broken("G4", format!("the watcher has a Failed for {of}, which has no failed outcome"));
    }
    Ok(())
}

/// G5: a claim takes a due message that is the head of its mailbox.
pub fn g5(events: &[Event]) -> Result<(), Violation> {
    for event in events {
        if let Event::Claimed { address, id, deliver_at, at, head, .. } = event {
            if at < deliver_at {
                return broken(
                    "G5",
                    format!("{id} on {address} was claimed at {at}, before it was due at {deliver_at}"),
                );
            }
            if head.as_deref() != Some(id) {
                return broken("G5", format!("{id} on {address} was claimed, the head is {head:?}"));
            }
        }
    }
    Ok(())
}

struct ClaimFacts<'a> {
    id: &'a str,
    attempt: u32,
    failures: u32,
    retry: &'a Option<RetryPolicy>,
}

/// G6: a handler runs again only when the message's own retry policy, or without one its type's, asked for it, or when
/// its turn was lost before a commit. A handler that ended on its own never has its lease released. The other way round,
/// a handler that failed is run again when that policy asks for it.
pub fn g6(events: &[Event]) -> Result<(), Violation> {
    let mut claims: BTreeMap<(&str, i64), ClaimFacts> = BTreeMap::new();
    let mut ends: BTreeMap<(&str, u32), HandlerEnd> = BTreeMap::new();
    let mut finished: BTreeSet<&str> = BTreeSet::new();
    let mut of_type: BTreeMap<&str, &RetryPolicy> = BTreeMap::new();
    for event in events {
        match event {
            Event::TypePolicy { type_name, policy } => {
                of_type.insert(type_name, policy);
            }
            Event::Claimed { address, epoch, id, attempt, failures, retry, .. } => {
                claims.insert((address, *epoch), ClaimFacts { id, attempt: *attempt, failures: *failures, retry });
            }
            Event::HandlerStart { id, .. } => {
                if finished.contains(id.as_str()) {
                    return broken("G6", format!("{id} ran again after its final commit"));
                }
            }
            Event::HandlerEnd { id, attempt, how, .. } => {
                ends.insert((id, *attempt), *how);
            }
            Event::Released { address, epoch, .. } => {
                let Some(claim) = claims.get(&(address.as_str(), *epoch)) else { continue };
                let end = ends.get(&(claim.id, claim.attempt));
                if end.is_some_and(|how| *how != HandlerEnd::Dropped) {
                    return broken("G6", format!("the lease of {} was released after its handler ended", claim.id));
                }
            }
            Event::Committed { address, epoch, id, ending, .. } => {
                let policy = |claim: &ClaimFacts<'_>| {
                    let (type_name, _) = address.split_once('/').unwrap_or((address, ""));
                    let policy = claim.retry.as_ref().or(of_type.get(type_name).copied());
                    policy.is_some_and(|policy| policy.retries_after(claim.failures + 1))
                };
                if *ending != Ending::Rescheduled {
                    finished.insert(id);
                    let claim = claims.get(&(address.as_str(), *epoch)).filter(|_| *ending == Ending::Failed);
                    let failed = claim.filter(|claim| {
                        let end = ends.get(&(claim.id, claim.attempt));
                        matches!(end, Some(HandlerEnd::Failed | HandlerEnd::Panicked))
                    });
                    if failed.is_some_and(policy) {
                        return broken("G6", format!("{id} failed for good, its retry policy asks for another run"));
                    }
                    continue;
                }
                let Some(claim) = claims.get(&(address.as_str(), *epoch)) else {
                    return broken("G6", format!("{id} was rescheduled without a claim"));
                };
                match ends.get(&(claim.id, claim.attempt)) {
                    None => return broken("G6", format!("{id} was rescheduled without a handler run")),
                    Some(HandlerEnd::Returned) => {
                        return broken("G6", format!("{id} was rescheduled after its handler returned"));
                    }
                    Some(_) => {}
                }
                if !policy(claim) {
                    return broken("G6", format!("{id} was rescheduled, its retry policy does not ask for that"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The claim limit: a message ends `failed` with the error of the limit only when at least [`CLAIM_LIMIT`] earlier
/// claims of it were lost, and no handler ran for the claim that failed it.
///
/// A claim is lost, as the store counts it, when the next claim of its instance comes while its lease was not cleared:
/// no commit and no release of its epoch, no removal of the instance and no end of its message (a cancel or a purge
/// voids the lease) came in between.
pub fn claim_limit(events: &[Event]) -> Result<(), Violation> {
    // The open claim of each instance, as (epoch, message), and the lost claims of each message.
    let mut open: BTreeMap<&str, (i64, &str)> = BTreeMap::new();
    let mut lost: BTreeMap<&str, u32> = BTreeMap::new();
    let mut attempts: BTreeMap<(&str, i64), u32> = BTreeMap::new();
    let mut started: BTreeSet<(&str, u32)> = BTreeSet::new();
    for event in events {
        match event {
            Event::Claimed { address, epoch, id, attempt, .. } => {
                if let Some((_, previous)) = open.insert(address, (*epoch, id)) {
                    *lost.entry(previous).or_default() += 1;
                }
                attempts.insert((address, *epoch), *attempt);
            }
            Event::Committed { address, epoch, .. } | Event::Released { address, epoch, .. } => {
                if open.get(address.as_str()).is_some_and(|(open, _)| open == epoch) {
                    open.remove(address.as_str());
                }
            }
            Event::Removed { address } => {
                open.remove(address.as_str());
            }
            Event::Ended { id } => open.retain(|_, (_, message)| message != id),
            Event::HandlerStart { id, attempt, .. } => {
                started.insert((id, *attempt));
            }
            _ => {}
        }
        if let Event::Committed { address, epoch, id, ending: Ending::ClaimLimit, .. } = event {
            let count = lost.get(id.as_str()).copied().unwrap_or(0);
            if count < CLAIM_LIMIT {
                return broken("claim limit", format!("{id} failed at the claim limit after {count} lost claims"));
            }
            let attempt = attempts.get(&(address.as_str(), *epoch)).copied().unwrap_or(0);
            if started.contains(&(id.as_str(), attempt)) {
                return broken("claim limit", format!("{id} failed at the claim limit after its handler ran"));
            }
        }
    }
    Ok(())
}

/// S8: after the drain, no due message is left in a mailbox.
pub fn s8(events: &[Event]) -> Result<(), Violation> {
    for event in events {
        if let Event::StillPending { id, due: true } = event {
            return broken("S8", format!("{id} is due and still pending after the drain"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::retry::Backoff;
    use crate::testing::default_start;

    use super::*;

    const A: &str = "script/a";

    fn s(text: &str) -> String {
        text.to_owned()
    }

    fn claimed(epoch: i64, id: &str, attempt: u32) -> Event {
        Event::Claimed {
            node: s("n0"),
            address: s(A),
            epoch,
            id: s(id),
            attempt,
            failures: 0,
            lost_claims: 0,
            retry: None,
            deliver_at: default_start(),
            at: default_start(),
            head: Some(s(id)),
        }
    }

    fn retried(event: Event, failures_so_far: u32, max_attempts: u32) -> Event {
        let policy = RetryPolicy::new(max_attempts, Backoff::fixed(Duration::from_secs(1)).unwrap()).unwrap();
        match event {
            Event::Claimed { node, address, epoch, id, attempt, lost_claims, deliver_at, at, head, .. } => {
                Event::Claimed {
                    node,
                    address,
                    epoch,
                    id,
                    attempt,
                    lost_claims,
                    failures: failures_so_far,
                    retry: Some(policy),
                    deliver_at,
                    at,
                    head,
                }
            }
            other => other,
        }
    }

    fn committed(epoch: i64, id: &str, ending: Ending) -> Event {
        Event::Committed { node: s("n0"), address: s(A), epoch, id: s(id), ending }
    }

    fn start(id: &str, attempt: u32) -> Event {
        Event::HandlerStart { node: s("n0"), address: s(A), id: s(id), attempt }
    }

    fn end(id: &str, attempt: u32, how: HandlerEnd) -> Event {
        Event::HandlerEnd { node: s("n0"), address: s(A), id: s(id), attempt, how }
    }

    fn accepted(id: &str) -> Event {
        Event::Accepted { id: s(id), to: s(A) }
    }

    fn ended(id: &str) -> Event {
        Event::Ended { id: s(id) }
    }

    fn outcome(id: &str) -> Event {
        Event::Outcome { id: s(id), status: OutcomeStatus::Done }
    }

    fn state(ids: &[&str]) -> Event {
        Event::State { address: s(A), ids: ids.iter().map(|i| s(i)).collect() }
    }

    fn released(epoch: i64) -> Event {
        Event::Released { node: s("n0"), address: s(A), epoch }
    }

    /// A run of one message that went well.
    fn good_run() -> Vec<Event> {
        vec![
            accepted("m"),
            claimed(1, "m", 1),
            start("m", 1),
            end("m", 1, HandlerEnd::Returned),
            committed(1, "m", Ending::Done),
            ended("m"),
            outcome("m"),
            state(&["m"]),
        ]
    }

    fn failure(result: Result<(), Violation>, check: &str, part: &str) {
        let violation = result.expect_err("the log is bad");
        assert_eq!(violation.check, check);
        assert!(violation.detail.contains(part), "{violation}");
    }

    #[test]
    fn a_good_run_passes_every_check() {
        check_all(&good_run()).unwrap();
    }

    #[test]
    fn g1_refuses_overlapping_handlers() {
        let log = [start("m", 1), start("n", 1)];
        failure(g1(&log), "G1", "while m was running");
    }

    #[test]
    fn g1_accepts_handlers_one_after_the_other() {
        g1(&[start("m", 1), end("m", 1, HandlerEnd::Dropped), start("m", 2)]).unwrap();
    }

    #[test]
    fn g1_counts_handlers_per_instance_and_a_removal_ends_the_instance() {
        g1(&[start("m", 1), Event::Removed { address: s(A) }, start("n", 1)]).unwrap();
    }

    /// The log of `m`, claimed on `A` before a removal, and `n`, claimed after it: the handler of `m` starts late.
    fn started_after_the_removal() -> Vec<Event> {
        vec![claimed(1, "m", 1), Event::Removed { address: s(A) }, claimed(2, "n", 1), start("m", 1), start("n", 1)]
    }

    #[test]
    fn g1_counts_a_handler_for_the_life_it_was_claimed_in() {
        g1(&started_after_the_removal()).unwrap();
    }

    #[test]
    fn g1_refuses_an_overlap_in_the_new_life_while_a_handler_of_the_old_one_runs() {
        let mut log = started_after_the_removal();
        log.extend([claimed(3, "o", 1), start("o", 1)]);
        failure(g1(&log), "G1", "o started on script/a while n was running");
    }

    #[test]
    fn g1_refuses_an_overlap_in_the_new_life_after_a_handler_of_the_old_one_ended() {
        let mut log = started_after_the_removal();
        log.extend([end("m", 1, HandlerEnd::Returned), claimed(3, "o", 1), start("o", 1)]);
        failure(g1(&log), "G1", "o started on script/a while n was running");
    }

    #[test]
    fn g1_refuses_an_overlap_in_the_new_life_after_a_handler_that_a_removal_cut_off() {
        let log = [
            claimed(1, "m", 1),
            start("m", 1),
            Event::Removed { address: s(A) },
            claimed(2, "n", 1),
            start("n", 1),
            end("m", 1, HandlerEnd::Dropped),
            claimed(3, "o", 1),
            start("o", 1),
        ];
        failure(g1(&log), "G1", "o started on script/a while n was running");
    }

    #[test]
    fn g1_refuses_an_overlap_of_two_handlers_of_the_old_life() {
        let log =
            [claimed(1, "m", 1), claimed(2, "n", 1), Event::Removed { address: s(A) }, start("m", 1), start("n", 1)];
        failure(g1(&log), "G1", "n started on script/a while m was running");
    }

    #[test]
    fn g1_refuses_a_commit_of_an_earlier_life() {
        let log = [claimed(1, "m", 1), Event::Removed { address: s(A) }, committed(1, "m", Ending::Done)];
        failure(g1(&log), "G1", "stale epoch");
    }

    #[test]
    fn g1_refuses_two_commits_in_one_epoch() {
        let log = [claimed(1, "m", 1), committed(1, "m", Ending::Rescheduled), committed(1, "m", Ending::Done)];
        failure(g1(&log), "G1", "two commits");
    }

    #[test]
    fn g1_refuses_a_stale_commit() {
        let log = [claimed(1, "m", 1), claimed(2, "m", 2), committed(1, "m", Ending::Done)];
        failure(g1(&log), "G1", "stale epoch");
    }

    #[test]
    fn g3_refuses_a_message_with_no_outcome() {
        failure(g3(&[accepted("m"), ended("m")]), "G3", "0 outcomes");
    }

    #[test]
    fn g3_refuses_a_message_that_never_ended() {
        failure(g3(&[accepted("m"), outcome("m")]), "G3", "left the mailbox 0 times");
    }

    #[test]
    fn g3_refuses_a_message_that_ended_twice() {
        failure(g3(&[accepted("m"), ended("m"), ended("m"), outcome("m")]), "G3", "left the mailbox 2 times");
    }

    #[test]
    fn g3_refuses_two_outcomes() {
        failure(g3(&[accepted("m"), ended("m"), outcome("m"), outcome("m")]), "G3", "2 outcomes");
    }

    #[test]
    fn g3_refuses_a_message_accepted_twice() {
        failure(g3(&[accepted("m"), accepted("m"), ended("m"), outcome("m")]), "G3", "accepted 2 times");
    }

    #[test]
    fn g3_refuses_an_outcome_of_a_message_never_accepted() {
        failure(g3(&[ended("m"), outcome("m")]), "G3", "never accepted");
    }

    #[test]
    fn g4_refuses_an_effect_applied_twice() {
        failure(g4(&[committed(1, "m", Ending::Done), state(&["m", "m"])]), "G4", "holds");
    }

    #[test]
    fn g4_refuses_an_effect_of_a_message_not_done() {
        failure(g4(&[committed(1, "m", Ending::Failed), state(&["m"])]), "G4", "holds");
    }

    #[test]
    fn g4_refuses_a_done_message_without_its_effect() {
        failure(g4(&[committed(1, "m", Ending::Done), state(&[])]), "G4", "holds");
    }

    #[test]
    fn g4_starts_over_after_a_removal() {
        g4(&[committed(1, "m", Ending::Done), Event::Removed { address: s(A) }, state(&[])]).unwrap();
    }

    #[test]
    fn g5_refuses_a_claim_before_the_delivery_time() {
        let early = match claimed(1, "m", 1) {
            Event::Claimed {
                node,
                address,
                epoch,
                id,
                attempt,
                failures,
                lost_claims,
                retry,
                deliver_at,
                head,
                ..
            } => Event::Claimed {
                node,
                address,
                epoch,
                id,
                attempt,
                failures,
                lost_claims,
                retry,
                deliver_at: deliver_at + chrono::Duration::seconds(1),
                at: deliver_at,
                head,
            },
            other => other,
        };
        failure(g5(&[early]), "G5", "before it was due");
    }

    #[test]
    fn g5_refuses_a_claim_that_is_not_the_head() {
        let log = [match claimed(1, "m", 1) {
            Event::Claimed {
                node, address, epoch, id, attempt, failures, lost_claims, retry, deliver_at, at, ..
            } => Event::Claimed {
                node,
                address,
                epoch,
                id,
                attempt,
                failures,
                lost_claims,
                retry,
                deliver_at,
                at,
                head: Some(s("older")),
            },
            other => other,
        }];
        failure(g5(&log), "G5", "the head is");
    }

    #[test]
    fn g6_refuses_a_run_after_the_final_commit() {
        let log = [claimed(1, "m", 1), committed(1, "m", Ending::Done), start("m", 2)];
        failure(g6(&log), "G6", "after its final commit");
    }

    #[test]
    fn g6_refuses_a_retry_after_the_handler_returned() {
        let log = [
            retried(claimed(1, "m", 1), 0, 3),
            start("m", 1),
            end("m", 1, HandlerEnd::Returned),
            committed(1, "m", Ending::Rescheduled),
        ];
        failure(g6(&log), "G6", "after its handler returned");
    }

    #[test]
    fn g6_refuses_a_retry_without_a_policy() {
        let log = [
            claimed(1, "m", 1),
            start("m", 1),
            end("m", 1, HandlerEnd::Failed),
            committed(1, "m", Ending::Rescheduled),
        ];
        failure(g6(&log), "G6", "does not ask for that");
    }

    #[test]
    fn g6_refuses_a_retry_past_the_policy() {
        let log = [
            retried(claimed(3, "m", 3), 2, 3),
            start("m", 3),
            end("m", 3, HandlerEnd::Failed),
            committed(3, "m", Ending::Rescheduled),
        ];
        failure(g6(&log), "G6", "does not ask for that");
    }

    #[test]
    fn g6_accepts_a_retry_the_policy_asks_for() {
        g6(&[
            retried(claimed(1, "m", 1), 0, 3),
            start("m", 1),
            end("m", 1, HandlerEnd::Panicked),
            committed(1, "m", Ending::Rescheduled),
            retried(claimed(2, "m", 2), 1, 3),
            start("m", 2),
            end("m", 2, HandlerEnd::Returned),
            committed(2, "m", Ending::Done),
        ])
        .unwrap();
    }

    /// The type's policy counts for a message without one; a message's own wins, also when it asks for less.
    #[test]
    fn g6_takes_the_policy_of_the_type_for_a_message_without_one() {
        let policy = RetryPolicy::fixed(2, Duration::from_secs(1));
        let failed_run = |claim: Event, ending| {
            let of_type = Event::TypePolicy { type_name: s("script"), policy: policy.clone() };
            [of_type, claim, start("m", 1), end("m", 1, HandlerEnd::Failed), committed(1, "m", ending)]
        };
        g6(&failed_run(claimed(1, "m", 1), Ending::Rescheduled)).unwrap();
        failure(g6(&failed_run(claimed(1, "m", 1), Ending::Failed)), "G6", "asks for another run");
        g6(&failed_run(retried(claimed(1, "m", 1), 0, 1), Ending::Failed)).unwrap();
        failure(g6(&failed_run(retried(claimed(1, "m", 1), 0, 1), Ending::Rescheduled)), "G6", "does not ask");
    }

    #[test]
    fn g6_accepts_a_run_after_a_turn_lost_before_its_commit() {
        g6(&[
            claimed(1, "m", 1),
            start("m", 1),
            end("m", 1, HandlerEnd::Returned),
            claimed(2, "m", 2),
            start("m", 2),
            end("m", 2, HandlerEnd::Returned),
            committed(2, "m", Ending::Done),
        ])
        .unwrap();
    }

    #[test]
    fn g6_refuses_releasing_the_lease_after_the_handler_ended() {
        let log = [claimed(1, "m", 1), start("m", 1), end("m", 1, HandlerEnd::Returned), released(1)];
        failure(g6(&log), "G6", "was released after its handler ended");
    }

    #[test]
    fn g6_accepts_releasing_the_lease_of_a_handler_that_was_stopped() {
        g6(&[claimed(1, "m", 1), start("m", 1), end("m", 1, HandlerEnd::Dropped), released(1)]).unwrap();
    }

    fn failed_outcome(id: &str) -> Event {
        Event::Outcome { id: s(id), status: OutcomeStatus::Failed }
    }

    fn notified(id: &str, of: &str) -> Event {
        Event::Notified { id: s(id), kind: s("Failed"), of: s(of) }
    }

    #[test]
    fn g4_accepts_one_failed_per_failed_message_of_a_watched_actor() {
        let log = [
            accepted("m"),
            Event::Accepted { id: s("e.0"), to: s("watcher/_") },
            failed_outcome("m"),
            notified("e.0", "m"),
        ];
        g4_notifications(&log).unwrap();
        let unwatched = [Event::Accepted { id: s("n"), to: s("watcher/_") }, failed_outcome("n")];
        g4_notifications(&unwatched).unwrap();
    }

    #[test]
    fn g4_refuses_a_failure_the_watcher_was_not_told_of_or_told_twice() {
        failure(g4_notifications(&[accepted("m"), failed_outcome("m")]), "G4", "has 0 Failed");
        let twice = [accepted("m"), failed_outcome("m"), notified("e.0", "m"), notified("f.0", "m")];
        failure(g4_notifications(&twice), "G4", "has 2 Failed");
    }

    #[test]
    fn g4_refuses_a_failed_for_a_message_that_did_not_fail() {
        failure(g4_notifications(&[accepted("m"), outcome("m"), notified("e.0", "m")]), "G4", "no failed outcome");
    }

    /// A log of `m` that `claims` claims lost, one after the other, and that the claim after them failed at the limit,
    /// with a handler run of that claim when `ran`.
    fn failed_at_the_limit(claims: u32, ran: bool) -> Vec<Event> {
        let mut log = vec![accepted("m")];
        for n in 1..=claims {
            log.extend([claimed(i64::from(n), "m", n), start("m", n), end("m", n, HandlerEnd::Dropped)]);
        }
        let last = claims + 1;
        log.push(claimed(i64::from(last), "m", last));
        if ran {
            log.extend([start("m", last), end("m", last, HandlerEnd::Returned)]);
        }
        log.extend([committed(i64::from(last), "m", Ending::ClaimLimit), ended("m"), failed_outcome("m")]);
        log
    }

    /// Scenario: A scenario that reaches the limit (its log).
    #[test]
    fn the_claim_limit_accepts_a_failure_after_two_lost_claims_without_a_handler_run() {
        claim_limit(&failed_at_the_limit(2, false)).unwrap();
    }

    /// Scenario: A failure by the limit that is not allowed.
    #[test]
    fn the_claim_limit_refuses_a_failure_after_one_lost_claim() {
        failure(claim_limit(&failed_at_the_limit(1, false)), "claim limit", "after 1 lost claims");
    }

    #[test]
    fn the_claim_limit_refuses_a_failure_after_a_handler_ran_for_that_claim() {
        failure(claim_limit(&failed_at_the_limit(2, true)), "claim limit", "after its handler ran");
    }

    #[test]
    fn the_claim_limit_does_not_count_claims_that_were_committed_released_or_ended() {
        let log = [
            claimed(1, "m", 1),
            committed(1, "m", Ending::Rescheduled),
            claimed(2, "m", 2),
            released(2),
            claimed(3, "m", 3),
            Event::Removed { address: s(A) },
            claimed(4, "m", 4),
            committed(4, "m", Ending::ClaimLimit),
        ];
        failure(claim_limit(&log), "claim limit", "after 0 lost claims");
    }

    #[test]
    fn s8_refuses_a_due_message_after_the_drain() {
        failure(s8(&[Event::StillPending { id: s("m"), due: true }]), "S8", "still pending");
    }

    #[test]
    fn s8_accepts_a_message_that_is_not_due() {
        s8(&[Event::StillPending { id: s("m"), due: false }]).unwrap();
    }
}
