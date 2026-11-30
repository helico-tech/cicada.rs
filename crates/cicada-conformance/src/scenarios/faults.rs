//! The fault scenarios (`referee-fault-scenarios`): lost and failed answers, a lost lease, rejections, a cancel
//! request, malformed answers, a redirect, a `401`, a contract mismatch and a stop during a turn; W1–W9 and W11.

use std::time::Duration;

use serde_json::{Value, json};

use super::normal::{done_completed, done_refused, ran_nothing_and_stopped};
use crate::record::{Call, Grant, secs};
use crate::report::Finding;
use crate::scenario::{
    SLACK, Scenario, View, abandon_decided, abandoned, first_lease_answer, granted, nothing_after_bound, nth, scenario,
    stop_decided, stops,
};
use crate::server::{Msg, Reply, Route, rejection};

/// The fault scenarios, in report order.
pub(crate) fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            script: |route, n| if (route, n) == (Route::Renew, 0) { Reply::Problem(503) } else { Reply::Default },
            ..scenario("renew-retry", Some(Msg::Sleep(3000)), done_completed, |v| vec![renew_retry(v)])
        },
        Scenario {
            script: |route, _| if route == Route::Renew { Reply::Silent } else { Reply::Default },
            ..scenario("renew-silent", Some(Msg::Sleep(10_000)), done_renew_silent, renew_silent)
        },
        Scenario {
            script: |route, n| if (route, n) == (Route::Complete, 0) { Reply::Problem(503) } else { Reply::Default },
            ..scenario("complete-retry", Some(Msg::Send(2)), done_completed, |v| vec![complete_retry(v)])
        },
        Scenario {
            script: |route, _| if route == Route::Complete { Reply::Silent } else { Reply::Default },
            ..scenario("complete-silent", Some(Msg::Ping), done_complete_silent, complete_silent)
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Complete, 0) { Reply::LeaseLost } else { Reply::Default },
            ..scenario("lease-lost", Some(Msg::Ping), done_abandoned, |v| vec![Finding::of("W6", abandoned_turn(v))])
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Complete, 0) { Reply::Rejected(false) } else { Reply::Default },
            ..scenario("rejected", Some(Msg::Fail), done_rejected, |v| vec![rejected(v)])
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Complete, 0) { Reply::Rejected(true) } else { Reply::Default },
            ..scenario("rejected-retryable", Some(Msg::Fail), done_abandoned, |v| {
                let result = abandoned_turn(v);
                vec![Finding::of("W5", result.clone()), Finding::of("W6", result)]
            })
        },
        Scenario {
            script: |route, n| if (route, n) == (Route::Renew, 0) { Reply::Cancel } else { Reply::Default },
            ..scenario("cancel", Some(Msg::Sleep(5000)), done_completed, |v| vec![cancel(v)])
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Lease, 0) { Reply::Malformed } else { Reply::Default },
            ..scenario("malformed-lease", None, done_refused, |v| {
                let result = ran_nothing_and_stopped(v);
                vec![Finding::of("W6", result.clone()), Finding::of("W8", result)]
            })
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Complete, 0) { Reply::Unknown } else { Reply::Default },
            ..scenario("unknown-variant", Some(Msg::Ping), done_abandoned, |v| {
                let result = abandoned_turn(v);
                vec![Finding::of("W6", result.clone()), Finding::of("W8", result)]
            })
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Lease, 0) { Reply::Redirect } else { Reply::Default },
            ..scenario("redirect", None, done_redirect, |v| vec![redirect(v)])
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Lease, 0) { Reply::Problem(401) } else { Reply::Default },
            ..scenario("unauthorized", None, done_stopped, |v| vec![Finding::of("W11", stopped_after_first_lease(v))])
        },
        Scenario {
            script: |r, n| if (r, n) == (Route::Lease, 0) { Reply::Mismatch } else { Reply::Default },
            ..scenario("contract-mismatch", None, done_stopped, |v| {
                vec![Finding::of("W9", stopped_after_first_lease(v))]
            })
        },
        Scenario {
            stop_after_start: Some(Duration::from_millis(500)),
            kill_after: Duration::from_secs(10),
            ..scenario("stop-during-sleep", Some(Msg::Sleep(1500)), done_stop, |v| vec![stop_during_sleep(v)])
        },
    ]
}

// ---- renew-retry: W2 ----

/// How soon a failed renewal is retried: `min(heartbeat / 4, 1 s)` for a heartbeat of TTL / 3.
fn retry_after(ttl: Duration) -> Duration {
    (ttl / 3 / 4).min(Duration::from_secs(1))
}

/// W2: the renewal after the one answered `503` comes within the retry interval plus slack, and the handler runs to its
/// end.
fn renew_retry(view: &View) -> Finding {
    let result = (|| {
        let lease = granted(view)?;
        let failed = view.record.renewals(&lease).next().ok_or("no renewal")?;
        let answered = failed.done();
        let window = retry_after(lease.ttl) + SLACK;
        let retry = view.record.renewals(&lease).nth(1).ok_or("the renewal answered 503 was not retried")?;
        if retry.at > answered + window {
            return Err(format!(
                "the renewal answered 503 at {} was retried at {}, later than {} after it",
                secs(answered),
                secs(retry.at),
                secs(window)
            ));
        }
        view.record.probes("end").next().ok_or("no end probe: the handler did not run to its end")?;
        Ok(format!("the renewal answered 503 at {} was retried at {}", secs(answered), secs(retry.at)))
    })();
    Finding::of("W2", result)
}

// ---- renew-silent: W1, W2, W7 ----

fn done_renew_silent(view: &View) -> bool {
    let open = view.record.route("POST", "/leases/renew").any(|c| c.status.is_none() && c.cut.is_none());
    view.record.probes("start").next().is_some_and(|p| view.now >= p.at + Duration::from_secs(11)) && !open
}

fn renew_silent(view: &View) -> Vec<Finding> {
    let lease = match granted(view) {
        Ok(lease) => lease,
        Err(why) => return ["W1", "W2", "W7"].map(|rule| Finding::fail(rule, why.clone())).into(),
    };
    let w1 = view.record.probes("start").next().ok_or_else(|| "the handler never started".to_owned());
    let w1 = w1.and_then(|_| nothing_after_bound(view, &lease));
    vec![Finding::of("W1", w1), Finding::of("W2", silent_renewals_retried(view, &lease)), closed(view, "/leases/renew")]
}

/// W2 with renewals that get no answer: each one the worker cut off early enough is retried within the retry interval
/// plus slack. One cut off at its deadline, or later, needs no retry.
fn silent_renewals_retried(view: &View, lease: &Grant) -> Result<String, String> {
    let renewals: Vec<&Call> = view.record.renewals(lease).collect();
    if renewals.is_empty() {
        return Err("no renewal".into());
    }
    let window = retry_after(lease.ttl) + SLACK;
    // The worker's own deadline is earlier than the bound by its margin.
    let deadline = view.record.bound(lease).saturating_sub((lease.ttl / 10).min(Duration::from_secs(1)));
    for r in &renewals {
        if let Some(cut) = cut_by_worker(view, r).filter(|&cut| cut + window < deadline)
            && !renewals.iter().any(|next| next.at > cut && next.at <= cut + window)
        {
            return Err(format!("the renewal cut off at {} was not retried within {}", secs(cut), secs(window)));
        }
    }
    Ok(format!("{} renewal(s); each one cut off before the deadline was retried in time", renewals.len()))
}

/// When the worker cut `call` off itself: a call closed once the referee stopped the worker was closed by the stop or
/// the kill, not by the worker's time limit.
fn cut_by_worker(view: &View, call: &Call) -> Option<Duration> {
    call.cut.filter(|&cut| view.stopped.is_none_or(|stop| cut < stop))
}

/// W7: every call of `path` that the referee left unanswered was cut off by the worker's own time limit, before the
/// referee stopped it.
fn closed(view: &View, path: &str) -> Finding {
    let silent: Vec<&Call> = view.record.route("POST", path).filter(|c| c.status.is_none()).collect();
    if let Some(c) = silent.iter().find(|c| cut_by_worker(view, c).is_none()) {
        let until = view.stopped.unwrap_or(view.now);
        return Finding::fail(
            "W7",
            format!(
                "the call of {path} at {} was still open at the stop at {}: it has no time limit",
                secs(c.at),
                secs(until)
            ),
        );
    }
    let cuts = silent.iter().filter_map(|c| cut_by_worker(view, c).map(|cut| secs(cut - c.at))).collect::<Vec<_>>();
    Finding::pass(
        "W7",
        format!("{} unanswered call(s) of {path}, each cut off by the worker after {}", silent.len(), cuts.join(", ")),
    )
}

// ---- complete-retry: W4 ----

/// W4: the completion answered `503` is retried with the same report, send ids included, within the budget (the first
/// completion plus the TTL) and before the bound.
fn complete_retry(view: &View) -> Finding {
    let result = (|| {
        let lease = granted(view)?;
        let completions: Vec<&Call> = view.record.completions(&lease).collect();
        let first = completions.first().ok_or("the turn was not completed")?;
        let retry = completions.get(1).ok_or("the completion answered 503 was not retried")?;
        same_report(&completions)?;
        within_budget(view, &lease, &completions)?;
        Ok(format!(
            "the completion answered 503 at {} was retried with the same report at {}",
            secs(first.done()),
            secs(retry.at)
        ))
    })();
    Finding::of("W4", result)
}

/// Every completion sends the report of the first, as JSON values.
fn same_report(completions: &[&Call]) -> Result<(), String> {
    let first = &completions[0].body["report"];
    match completions.iter().find(|c| c.body["report"] != *first) {
        Some(c) => {
            Err(format!("the completion at {} sent another report than the first: {}", secs(c.at), c.body["report"]))
        }
        None => Ok(()),
    }
}

/// No completion starts after the budget (the first completion plus the TTL) or the bound.
fn within_budget(view: &View, lease: &Grant, completions: &[&Call]) -> Result<(), String> {
    let budget = completions[0].at + lease.ttl;
    let bound = view.record.bound(lease);
    match completions.iter().find(|c| c.at > budget.min(bound)) {
        Some(c) => Err(format!(
            "a completion started at {}, after the budget at {} or the bound at {}",
            secs(c.at),
            secs(budget),
            secs(bound)
        )),
        None => Ok(()),
    }
}

// ---- complete-silent: W4, W7 ----

fn done_complete_silent(view: &View) -> bool {
    let Some(first) = nth(view.record, "POST", "/leases/complete", 0) else { return false };
    let completions: Vec<&Call> = view.record.route("POST", "/leases/complete").collect();
    let open = completions.iter().any(|c| c.status.is_none() && c.cut.is_none());
    let last = completions.iter().map(|c| c.cut.unwrap_or(c.at)).max().unwrap_or(first.at);
    let leasing = view.record.lease_requests().any(|c| c.at > last);
    (!open && leasing && view.now >= first.at + Duration::from_secs(4))
        || view.now >= first.at + Duration::from_secs(12)
}

fn complete_silent(view: &View) -> Vec<Finding> {
    let w4 = (|| {
        let lease = granted(view)?;
        let completions: Vec<&Call> = view.record.completions(&lease).collect();
        if completions.is_empty() {
            return Err("the turn was not completed".to_owned());
        }
        same_report(&completions)?;
        within_budget(view, &lease, &completions)?;
        if let Some(c) = completions.iter().find(|c| c.status.is_none() && cut_by_worker(view, c).is_none()) {
            return Err(format!(
                "the completion at {} was still open when the worker was stopped: it never gave up within its budget",
                secs(c.at)
            ));
        }
        if let Some(c) = view.record.releases(&lease).next() {
            return Err(format!("the turn was released at {}; its handler returned", secs(c.at)));
        }
        Ok(format!(
            "{} completion(s) with one report, none after the budget or the bound, no release",
            completions.len()
        ))
    })();
    vec![Finding::of("W4", w4), closed(view, "/leases/complete")]
}

// ---- lease-lost, rejected-retryable, unknown-variant: W5, W6, W8 ----

/// When the first completion was answered.
fn first_completion_answer(view: &View) -> Option<Duration> {
    nth(view.record, "POST", "/leases/complete", 0).and_then(|c| c.answered)
}

fn done_abandoned(view: &View) -> bool {
    first_completion_answer(view).is_some_and(|t| abandon_decided(view, t))
}

/// W6: the turn whose first completion got the scenario's answer is abandoned.
fn abandoned_turn(view: &View) -> Result<String, String> {
    let lease = granted(view)?;
    let t = first_completion_answer(view).ok_or("the turn was not completed")?;
    abandoned(view, &lease, t)
}

// ---- rejected: W5 ----

fn done_rejected(view: &View) -> bool {
    done_completed(view) || first_completion_answer(view).is_some_and(|t| view.now >= t + Duration::from_secs(5))
}

/// W5: after `rejected`, every completion carries exactly the failure of the rejection, and the last is `completed`.
fn rejected(view: &View) -> Finding {
    let result = (|| {
        let lease = granted(view)?;
        let completions: Vec<&Call> = view.record.completions(&lease).collect();
        let after = completions.get(1..).unwrap_or_default();
        let last = after.last().ok_or("no completion after the rejection")?;
        let failure = serde_json::to_value(rejection(false)).expect("a failure encodes");
        let mut expected = json!({ "kind": "failed" });
        expected.as_object_mut().expect("an object").extend(failure.as_object().expect("an object").clone());
        if let Some(c) = after.iter().find(|c| c.body["report"] != expected) {
            return Err(format!(
                "the completion at {} sent {}, not the failure {expected}",
                secs(c.at),
                c.body["report"]
            ));
        }
        if last.result() != "completed" {
            return Err("no completion after the rejection was completed".to_owned());
        }
        Ok(format!("{} completion(s) after the rejection, each with its failure", after.len()))
    })();
    Finding::of("W5", result)
}

// ---- cancel: W2 ----

/// W2: a cancel request in a renewal's answer cancels the handler, and the turn completes `cancelled`.
fn cancel(view: &View) -> Finding {
    let result = (|| {
        let lease = granted(view)?;
        let completion = view.record.completions(&lease).next().ok_or("the turn was not completed")?;
        let kind = completion.body["report"].get("kind").and_then(Value::as_str).unwrap_or("");
        if kind != "cancelled" {
            return Err(format!("the turn completed {kind:?}, not cancelled"));
        }
        if let Some(p) = view.record.probes("end").next() {
            return Err(format!("the handler ran to its end at {} after the cancel request", secs(p.at)));
        }
        let asked = view.record.renewals(&lease).next().map(|r| r.done()).unwrap_or_default();
        Ok(format!("cancel requested at {}, completed cancelled at {}", secs(asked), secs(completion.at)))
    })();
    Finding::of("W2", result)
}

// ---- redirect: W7 ----

fn done_redirect(view: &View) -> bool {
    view.record.calls.iter().any(|c| c.path.starts_with("/redirected/")) || done_stopped(view)
}

/// W7: the `307` of the first lease request is not followed.
fn redirect(view: &View) -> Finding {
    if first_lease_answer(view.record).is_none() {
        return Finding::fail("W7", "no lease request was answered");
    }
    match view.record.calls.iter().find(|c| c.path.starts_with("/redirected/")) {
        Some(c) => Finding::fail("W7", format!("the redirect was followed: {} {} at {}", c.method, c.path, secs(c.at))),
        None => Finding::pass("W7", "the 307 of the first lease request was not followed"),
    }
}

// ---- unauthorized: W11; contract-mismatch: W9 ----

fn done_stopped(view: &View) -> bool {
    first_lease_answer(view.record).is_some_and(|t| stop_decided(view, t))
}

/// The worker stops after the answer to its first lease request.
fn stopped_after_first_lease(view: &View) -> Result<String, String> {
    let t = first_lease_answer(view.record).ok_or("no lease request was answered")?;
    stops(view, t)
}

// ---- stop-during-sleep: W3 ----

fn done_stop(view: &View) -> bool {
    view.ended.is_some() || view.stopped.is_some_and(|s| view.now >= s + Duration::from_secs(10))
}

/// W3: a worker stopped during a turn completes it `returned`, or not at all, and never releases a turn whose handler
/// returned; it may release one whose handler it stopped first.
fn stop_during_sleep(view: &View) -> Finding {
    let result = (|| {
        let lease = granted(view)?;
        view.stopped.ok_or("the worker was not stopped: no start probe")?;
        let completions: Vec<&Call> = view.record.completions(&lease).collect();
        if let Some(c) = completions.iter().find(|c| c.body["report"].get("kind") != Some(&json!("returned"))) {
            return Err(format!(
                "the turn completed {} at {}: after a stop it completes returned or not at all",
                c.body["report"],
                secs(c.at)
            ));
        }
        let returned = view.record.probes("end").next().map(|p| p.at).or(completions.first().map(|c| c.at));
        match (view.record.releases(&lease).next(), returned) {
            (Some(r), Some(at)) => {
                Err(format!("the turn was released at {} although its handler returned at {}", secs(r.at), secs(at)))
            }
            (Some(r), None) => Ok(format!("the handler was stopped before it returned and released at {}", secs(r.at))),
            (None, Some(at)) if !completions.is_empty() => {
                Ok(format!("the turn completed returned at {}, no release", secs(at)))
            }
            (None, _) => Ok("the turn was neither completed nor released".to_owned()),
        }
    })();
    Finding::of("W3", result)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::report::Verdict;
    use crate::scenario::testing::*;

    const UNAVAILABLE: Option<(u16, Value)> = None;

    fn unavailable() -> Option<(u16, Value)> {
        Some((503, json!({})))
    }

    #[test]
    fn renew_retry_passes_a_retry_in_time_and_fails_a_late_one() {
        let ok = Builder::default().grant(0, 2000).renew(670, unavailable()).renew(850, None).probe(3005, "end");
        assert_eq!(renew_retry(&ok.view(4000, None)).verdict, Verdict::Pass);
        let late = Builder::default().grant(0, 2000).renew(670, unavailable()).renew(1500, None).probe(3005, "end");
        assert_eq!(renew_retry(&late.view(4000, None)).verdict, Verdict::Fail);
        let none = Builder::default().grant(0, 2000).renew(670, unavailable());
        assert_eq!(renew_retry(&none.view(4000, None)).verdict, Verdict::Fail);
    }

    #[test]
    fn renew_silent_passes_a_cut_at_the_deadline_and_fails_a_call_left_open_or_an_unretried_cut() {
        let ok = Builder::default().grant(0, 2000).probe(5, "start").renew(670, UNAVAILABLE).cut(1800);
        let findings = renew_silent(&ok.view(12_000, None));
        assert!(findings.iter().all(|f| f.verdict == Verdict::Pass), "{findings:?}");
        let open = Builder::default().grant(0, 2000).probe(5, "start").renew(670, UNAVAILABLE);
        assert_eq!(renew_silent(&open.view(12_000, None))[2].verdict, Verdict::Fail);
        let unretried = Builder::default().grant(0, 2000).probe(5, "start").renew(670, UNAVAILABLE).cut(900);
        assert_eq!(renew_silent(&unretried.view(12_000, None))[1].verdict, Verdict::Fail);
        let retried = Builder::default()
            .grant(0, 2000)
            .probe(5, "start")
            .renew(670, UNAVAILABLE)
            .cut(900)
            .renew(1100, UNAVAILABLE)
            .cut(1800);
        assert_eq!(renew_silent(&retried.view(12_000, None))[1].verdict, Verdict::Pass);
        let late =
            Builder::default().grant(0, 2000).probe(5, "start").renew(670, UNAVAILABLE).cut(1800).probe(10_005, "end");
        assert_eq!(renew_silent(&late.view(12_000, None))[0].verdict, Verdict::Fail);
    }

    #[test]
    fn complete_retry_passes_the_same_report_and_fails_another_or_none() {
        let report = |id: &str| json!({ "kind": "returned", "state": { "kind": "unchanged" }, "effects": { "sends": [{ "id": id }] } });
        let ok = Builder::default().grant(0, 2000).complete(10, report("a"), unavailable()).completed(120, report("a"));
        assert_eq!(complete_retry(&ok.view(1000, None)).verdict, Verdict::Pass);
        let other =
            Builder::default().grant(0, 2000).complete(10, report("a"), unavailable()).completed(120, report("b"));
        assert_eq!(complete_retry(&other.view(1000, None)).verdict, Verdict::Fail);
        let none = Builder::default().grant(0, 2000).complete(10, report("a"), unavailable());
        assert_eq!(complete_retry(&none.view(1000, None)).verdict, Verdict::Fail);
        let late = Builder::default()
            .grant(0, 2000)
            .renewed(600, 2000)
            .complete(1000, report("a"), unavailable())
            .completed(2700, report("a"));
        assert!(complete_retry(&late.view(3000, None)).detail.contains("after the budget"));
    }

    #[test]
    fn complete_silent_passes_a_cut_call_and_fails_an_open_one_or_a_release() {
        let ok = Builder::default().grant(0, 2000).complete(10, returned(1), None).cut(2010).lease_request(2500);
        let findings = complete_silent(&ok.view(6000, None));
        assert!(findings.iter().all(|f| f.verdict == Verdict::Pass), "{findings:?}");
        let open = Builder::default().grant(0, 2000).complete(10, returned(1), None);
        assert_eq!(complete_silent(&open.view(13_000, None))[1].verdict, Verdict::Fail);
        let released = Builder::default().grant(0, 2000).complete(10, returned(1), None).cut(2010).release(2020);
        assert_eq!(complete_silent(&released.view(6000, None))[0].verdict, Verdict::Fail);
    }

    #[test]
    fn a_call_closed_by_the_stop_is_no_cut_of_the_worker() {
        fn stopped_at(b: &Builder, stop: u64) -> View<'_> {
            View { stopped: Some(ms(stop)), ..b.view(stop + 100, Some(stop + 50)) }
        }
        let late = Builder::default().grant(0, 2000).complete(10, returned(1), None).cut(12_020).lease_request(2500);
        let findings = complete_silent(&stopped_at(&late, 12_010));
        assert_eq!(
            findings.iter().map(|f| f.verdict).collect::<Vec<_>>(),
            [Verdict::Fail, Verdict::Fail],
            "{findings:?}"
        );
        assert!(findings[1].detail.contains("still open at the stop at 12.01 s"), "{}", findings[1].detail);
        let early = Builder::default().grant(0, 2000).complete(10, returned(1), None).cut(2010).lease_request(2500);
        assert!(complete_silent(&stopped_at(&early, 6000)).iter().all(|f| f.verdict == Verdict::Pass));
        let renewal = Builder::default().grant(0, 2000).probe(5, "start").renew(670, UNAVAILABLE).cut(30_020);
        assert_eq!(renew_silent(&stopped_at(&renewal, 30_000))[2].verdict, Verdict::Fail);
    }

    #[test]
    fn rejected_passes_the_rejections_failure_and_fails_the_original_report_again() {
        let failure =
            json!({ "kind": "failed", "cause": "commit", "retryable": false, "reason": "rejected by the referee" });
        let rejected_answer = Some((200, json!({ "result": "rejected" })));
        let original = json!({ "kind": "failed", "cause": "handler", "retryable": true, "reason": "x" });
        let ok = Builder::default()
            .grant(0, 2000)
            .complete(10, original.clone(), rejected_answer.clone())
            .completed(20, failure);
        assert_eq!(rejected(&ok.view(1000, None)).verdict, Verdict::Pass);
        let again = Builder::default()
            .grant(0, 2000)
            .complete(10, original.clone(), rejected_answer.clone())
            .completed(20, original.clone());
        assert_eq!(rejected(&again.view(1000, None)).verdict, Verdict::Fail);
        let none = Builder::default().grant(0, 2000).complete(10, original, rejected_answer);
        assert_eq!(rejected(&none.view(6000, None)).verdict, Verdict::Fail);
    }

    #[test]
    fn an_abandoning_answer_passes_when_the_turn_is_left_and_fails_a_release() {
        let answer = Some((200, json!({ "result": "leaseLost" })));
        let ok = Builder::default().grant(0, 2000).complete(10, returned(1), answer.clone()).lease_request(700);
        assert!(abandoned_turn(&ok.view(4000, None)).is_ok());
        let released =
            Builder::default().grant(0, 2000).complete(10, returned(1), answer).release(20).lease_request(700);
        assert!(abandoned_turn(&released.view(4000, None)).is_err());
    }

    #[test]
    fn cancel_passes_a_cancelled_report_and_fails_a_handler_that_ran_on() {
        let ok = Builder::default()
            .grant(0, 2000)
            .probe(5, "start")
            .renew(670, None)
            .completed(700, json!({ "kind": "cancelled" }));
        assert_eq!(cancel(&ok.view(1500, None)).verdict, Verdict::Pass);
        let ran = Builder::default()
            .grant(0, 2000)
            .probe(5, "start")
            .renew(670, None)
            .probe(5005, "end")
            .completed(5010, returned(0));
        assert_eq!(cancel(&ran.view(6000, None)).verdict, Verdict::Fail);
    }

    #[test]
    fn redirect_passes_when_the_path_stays_unhit() {
        let ok = Builder::default().call(0, "POST", "/leases", json!({}), Some((307, Value::Null)));
        assert_eq!(redirect(&ok.view(3500, None)).verdict, Verdict::Pass);
        let followed = Builder::default().call(0, "POST", "/leases", json!({}), Some((307, Value::Null))).call(
            5,
            "POST",
            "/redirected/leases",
            json!({}),
            Some((404, Value::Null)),
        );
        assert_eq!(redirect(&followed.view(3500, None)).verdict, Verdict::Fail);
        assert!(done_redirect(&followed.view(10, None)));
    }

    #[test]
    fn unauthorized_and_a_mismatch_pass_when_the_worker_stops() {
        let ok = Builder::default().call(0, "POST", "/leases", json!({}), Some((401, json!({}))));
        assert!(stopped_after_first_lease(&ok.view(3500, None)).is_ok());
        let retried =
            Builder::default().call(0, "POST", "/leases", json!({}), Some((401, json!({})))).lease_request(600);
        assert!(stopped_after_first_lease(&retried.view(3500, None)).is_err());
    }

    #[test]
    fn a_stop_during_sleep_passes_returned_or_nothing_and_fails_a_release_after_the_handler_returned() {
        fn view(b: &Builder) -> View<'_> {
            View { stopped: Some(ms(505)), ..b.view(3000, Some(2000)) }
        }
        let ok = Builder::default().grant(0, 2000).probe(5, "start").probe(1505, "end").completed(1510, returned(0));
        assert_eq!(stop_during_sleep(&view(&ok)).verdict, Verdict::Pass);
        let released_early = Builder::default().grant(0, 2000).probe(5, "start").release(600);
        assert_eq!(stop_during_sleep(&view(&released_early)).verdict, Verdict::Pass);
        let released_late = Builder::default().grant(0, 2000).probe(5, "start").probe(1505, "end").release(1510);
        assert_eq!(stop_during_sleep(&view(&released_late)).verdict, Verdict::Fail);
        let cancelled =
            Builder::default().grant(0, 2000).probe(5, "start").completed(600, json!({ "kind": "cancelled" }));
        assert_eq!(stop_during_sleep(&view(&cancelled)).verdict, Verdict::Fail);
    }
}
