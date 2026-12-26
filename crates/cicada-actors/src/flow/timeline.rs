//! The steps of a run as `GET /flows/{type}/{key}?include=steps` has them: its two journals in a form without the
//! engine's own fields.

use std::collections::HashMap;

use cicada::api::flows::{FlowStepKind, FlowStepPhase, FlowStepStatus, FlowStepView};
use cicada::store::MessageId;
use cicada::time::Timestamp;
use serde_json::Value;

use super::{FlowState, JournalEntry, WaitOutcome};

/// The steps of the run with this `state`, those of its cleanup last, at the store time `now`; with what each gave when
/// `results`.
pub(super) fn steps(state: &FlowState<Value, Value>, results: bool, now: Timestamp) -> Vec<FlowStepView> {
    // Nothing of a run goes on after its end, so a sleep that a cancel ended early stays open.
    let now = state.ended_at.unwrap_or(now);
    let entries = || {
        let main = state.journal.iter().map(|entry| (FlowStepPhase::Main, entry));
        main.chain(state.cleanup.iter().map(|entry| (FlowStepPhase::Cleanup, entry)))
    };
    // A cleanup can wait for a request of the main code.
    let requests: HashMap<&MessageId, &str> = entries()
        .filter_map(|(_, entry)| match entry {
            JournalEntry::Send { id, message, .. } => Some((message, id.as_str())),
            _ => None,
        })
        .collect();
    let replies: HashMap<&MessageId, _> = state.replies.iter().map(|reply| (&reply.request, reply)).collect();
    let view = |(phase, entry): (FlowStepPhase, &JournalEntry)| {
        let step = |kind, status| FlowStepView::new(entry.id().to_owned(), phase, kind, status);
        let mut result = None;
        let mut view = match entry {
            JournalEntry::Step { result: returned, .. } => {
                result = Some(returned);
                step(FlowStepKind::Step, FlowStepStatus::Done)
            }
            JournalEntry::StepFailed { error, .. } => {
                let mut view = step(FlowStepKind::Step, FlowStepStatus::Failed);
                view.error = Some(error.clone());
                view
            }
            JournalEntry::Sleep { until, .. } => {
                let status = if *until > now { FlowStepStatus::Open } else { FlowStepStatus::Done };
                let mut view = step(FlowStepKind::Sleep, status);
                view.until = Some(*until);
                view
            }
            JournalEntry::Send { to, message, reply, .. } => {
                let mut view = match (reply, replies.get(message)) {
                    (false, _) => step(FlowStepKind::Send, FlowStepStatus::Done),
                    (true, None) => step(FlowStepKind::Request, FlowStepStatus::Open),
                    (true, Some(reply)) => {
                        result = Some(&reply.value);
                        if state.is_failed_run(reply) {
                            let mut view = step(FlowStepKind::Request, FlowStepStatus::Failed);
                            view.error = reply.value["reason"].as_str().map(str::to_owned);
                            view
                        } else {
                            step(FlowStepKind::Request, FlowStepStatus::Done)
                        }
                    }
                };
                view.to = Some(to.clone());
                view.message = Some(message.clone());
                view
            }
            JournalEntry::Wait { requests: waits_for, until, outcome, .. } => {
                let mut view = step(FlowStepKind::Wait, ended(*outcome));
                view.until = *until;
                view.waits_for =
                    waits_for.iter().filter_map(|id| requests.get(id)).map(|id| (*id).to_owned()).collect();
                view
            }
            JournalEntry::Signal { until, outcome, value, dropped, .. } => {
                result = (*outcome == Some(WaitOutcome::Received)).then_some(value);
                let mut view = step(FlowStepKind::Signal, ended(*outcome));
                view.until = *until;
                view.error = dropped.clone();
                view
            }
        };
        view.at = entry.at();
        view.result = result.filter(|_| results).cloned();
        view
    };
    entries().map(view).collect()
}

fn ended(outcome: Option<WaitOutcome>) -> FlowStepStatus {
    match outcome {
        None => FlowStepStatus::Open,
        Some(WaitOutcome::Received) => FlowStepStatus::Done,
        Some(WaitOutcome::TimedOut) => FlowStepStatus::TimedOut,
    }
}
