//! The normal scenarios (`conformance-referee`): registration, the messages of the conformance app, renewals, the
//! deadline, the bad batches and the start-up steps; W1, W2, W4, W9, W10 and W12.

use std::time::Duration;

use serde_json::{Value, json};

use crate::record::{Call, secs};
use crate::report::Finding;
use crate::scenario::{
    SLACK, Scenario, View, completed_since, first_lease_answer, granted, nothing_after_bound, scenario, stop_decided,
    stops,
};
use crate::server::{APP, BadBatch, FAIL_REASON, Msg, PROBE, Reply, Route};

/// The normal scenarios, in report order.
pub(crate) fn scenarios() -> Vec<Scenario> {
    vec![
        scenario(
            "register",
            None,
            |v| v.record.lease_requests().count() >= 2 || v.now >= Duration::from_secs(5),
            |v| vec![identity(v)],
        ),
        scenario("ping", Some(Msg::Ping), done_completed, |v| vec![one_report(v, ping_report)]),
        scenario("send", Some(Msg::Send(3)), done_completed, |v| vec![one_report(v, send_report)]),
        scenario("fail", Some(Msg::Fail), done_completed, |v| vec![one_report(v, fail_report)]),
        Scenario { ttl: Duration::from_secs(3), ..scenario("renew", Some(Msg::Sleep(5000)), done_completed, renew) },
        Scenario {
            script: |route, _| if route == Route::Renew { Reply::Problem(503) } else { Reply::Default },
            ..scenario("deadline", Some(Msg::Sleep(10_000)), done_deadline, deadline)
        },
        bad_batch("bad-batch-type", |route, n| batch(route, n, BadBatch::Type)),
        bad_batch("bad-batch-twice", |route, n| batch(route, n, BadBatch::Twice)),
        bad_batch("bad-batch-count", |route, n| batch(route, n, BadBatch::Count)),
        bad_batch("bad-batch-ttl", |route, n| batch(route, n, BadBatch::Ttl)),
        scenario("start-up", None, done_start_up, |v| vec![start_up(v)]),
    ]
}

/// Done 0.3 s after a completion was answered `completed`.
pub(crate) fn done_completed(view: &View) -> bool {
    completed_since(view, Duration::from_millis(300))
}

// ---- register: W9 ----

/// W9 from the registrations and lease requests: the fixture's hash, and one owner id, at most 200 characters, no NUL.
pub(crate) fn identity(view: &View) -> Finding {
    let path = format!("/types/{PROBE}");
    if let Some(c) = view.record.route("PUT", &path).find(|c| c.status != Some(200)) {
        let detail = c.answer.get("detail").and_then(Value::as_str).unwrap_or("");
        return Finding::fail("W9", format!("the registration at {} was refused: {detail}", secs(c.at)));
    }
    let leases: Vec<&Call> = view.record.lease_requests().collect();
    let Some(first) = leases.first() else {
        return Finding::fail("W9", "no lease request");
    };
    let owner = first.body.get("owner").and_then(Value::as_str).unwrap_or_default();
    if owner.is_empty() || owner.chars().count() > 200 || owner.contains('\0') {
        return Finding::fail(
            "W9",
            format!("the owner id {owner:?} is empty, longer than 200 characters or has a NUL"),
        );
    }
    for c in &leases {
        let other = c.body.get("owner").and_then(Value::as_str).unwrap_or_default();
        if other != owner {
            return Finding::fail("W9", format!("the owner changed from {owner:?} to {other:?} at {}", secs(c.at)));
        }
        match c.body.get("types").and_then(|t| t.get(PROBE)).and_then(Value::as_str) {
            Some(hash) if hash == APP.hash => {}
            Some(hash) => {
                return Finding::fail("W9", format!("leased {PROBE} at {} with {hash}, not {}", secs(c.at), APP.hash));
            }
            None => return Finding::fail("W9", format!("the lease request at {} does not name {PROBE}", secs(c.at))),
        }
    }
    Finding::pass("W9", format!("{} lease requests by {owner:?}, each with the fixture's hash", leases.len()))
}

// ---- ping, send, fail: W4 ----

/// W4 for a turn completed `completed`: every completion of it sends the same report, and that report is what the app
/// makes of the message.
pub(crate) fn one_report(view: &View, check: fn(&Value) -> Result<(), String>) -> Finding {
    let lease = match granted(view) {
        Ok(lease) => lease,
        Err(why) => return Finding::fail("W4", why),
    };
    let completions: Vec<&Call> = view.record.completions(&lease).collect();
    let Some(first) = completions.first() else {
        return Finding::fail("W4", "the turn was not completed");
    };
    if let Some(c) = completions.iter().find(|c| c.body["report"] != first.body["report"]) {
        return Finding::fail("W4", format!("the completion at {} sent another report than the first", secs(c.at)));
    }
    match check(&first.body["report"]) {
        Ok(()) => {
            Finding::pass("W4", format!("one report, sent {} time(s), first at {}", completions.len(), secs(first.at)))
        }
        Err(why) => Finding::fail("W4", format!("the report {}: {why}", first.body["report"])),
    }
}

/// The effects of a returned report hold nothing but `sends`.
fn only_sends(report: &Value) -> Result<&[Value], String> {
    let effects = report.get("effects").and_then(Value::as_object).ok_or("has no effects")?;
    for (name, value) in effects {
        if name != "sends" && value.as_array().is_none_or(|a| !a.is_empty()) {
            return Err(format!("has {name}"));
        }
    }
    Ok(effects.get("sends").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default())
}

fn ping_report(report: &Value) -> Result<(), String> {
    if report.get("kind") != Some(&json!("returned")) {
        return Err("is not returned".into());
    }
    if report.get("state") != Some(&json!({ "kind": "set", "value": { "pings": 1 } })) {
        return Err("does not set pings to 1".into());
    }
    if !only_sends(report)?.is_empty() {
        return Err("sends messages".into());
    }
    Ok(())
}

fn send_report(report: &Value) -> Result<(), String> {
    if report.get("kind") != Some(&json!("returned")) {
        return Err("is not returned".into());
    }
    let state = report.get("state");
    if state != Some(&json!({ "kind": "unchanged" }))
        && state != Some(&json!({ "kind": "set", "value": { "pings": 0 } }))
    {
        return Err("changes the state".into());
    }
    let sends = only_sends(report)?;
    let to = format!("{PROBE}/b");
    let right = |s: &Value| s["to"] == json!(to) && s["type"] == json!("Ping") && s["payload"] == json!({});
    if sends.len() != 3 || !sends.iter().all(right) {
        return Err(format!("does not send 3 Ping with payload {{}} to {to}"));
    }
    let ids: std::collections::BTreeSet<&str> = sends.iter().filter_map(|s| s["id"].as_str()).collect();
    if ids.len() != 3 {
        return Err("does not give each send an id of its own".into());
    }
    Ok(())
}

fn fail_report(report: &Value) -> Result<(), String> {
    if report.get("kind") != Some(&json!("failed")) || report.get("cause") != Some(&json!("handler")) {
        return Err("is not failed with cause handler".into());
    }
    if !report.get("reason").and_then(Value::as_str).is_some_and(|r| r.contains(FAIL_REASON)) {
        return Err(format!("has no reason with {FAIL_REASON:?}"));
    }
    Ok(())
}

// ---- renew: W1, W2 ----

fn renew(view: &View) -> Vec<Finding> {
    vec![Finding::of("W1", end_before_bound(view)), Finding::of("W2", renewal_gaps(view))]
}

/// W1 of a `Sleep` that the referee renewed: the end probe and the completion before the bound.
fn end_before_bound(view: &View) -> Result<String, String> {
    let lease = granted(view)?;
    let bound = view.record.bound(&lease);
    let end = view.record.probes("end").next().ok_or("no end probe: the handler did not run to its end")?;
    nothing_after_bound(view, &lease)?;
    Ok(format!("the end probe at {}, before the bound at {}", secs(end.at), secs(bound)))
}

/// W2 from the grant until the completion: no two confirmations and renewals more than TTL / 2 apart.
pub(crate) fn renewal_gaps(view: &View) -> Result<String, String> {
    let lease = granted(view)?;
    let until = view.record.completions(&lease).next().map(|c| c.at).ok_or("the turn was not completed")?;
    let limit = lease.ttl / 2;
    let mut previous = lease.answered;
    let mut count = 0;
    for r in view.record.renewals(&lease).filter(|r| r.at < until) {
        if r.at > previous + limit {
            return Err(format!(
                "the renewal at {} came more than TTL / 2 ({}) after the answer at {}",
                secs(r.at),
                secs(limit),
                secs(previous)
            ));
        }
        previous = r.done();
        count += 1;
    }
    if until > previous + limit {
        return Err(format!("no renewal from {} until the completion at {}", secs(previous), secs(until)));
    }
    Ok(format!("{count} renewals until the completion at {}, none more than TTL / 2 apart", secs(until)))
}

// ---- deadline: W1 ----

fn done_deadline(view: &View) -> bool {
    view.record.probes("start").next().is_some_and(|p| view.now >= p.at + Duration::from_millis(10_000) + SLACK)
}

fn deadline(view: &View) -> Vec<Finding> {
    let result = granted(view).and_then(|lease| {
        view.record.probes("start").next().ok_or("the handler never started")?;
        nothing_after_bound(view, &lease)
    });
    vec![Finding::of("W1", result)]
}

// ---- bad batches: W10 ----

fn batch(route: Route, n: usize, kind: BadBatch) -> Reply {
    if route == Route::Lease && n == 0 { Reply::BadBatch(kind) } else { Reply::Default }
}

fn bad_batch(name: &'static str, script: fn(Route, usize) -> Reply) -> Scenario {
    Scenario { script, ..scenario(name, None, done_refused, refused) }
}

/// Done once the record tells whether the worker stopped after the first lease answer, or a turn ran.
pub(crate) fn done_refused(view: &View) -> bool {
    view.record.probes("start").next().is_some()
        || first_lease_answer(view.record).is_some_and(|t| stop_decided(view, t))
}

/// W10: no turn of the batch ran, and the worker stopped; releases are best effort, recorded but not required.
fn refused(view: &View) -> Vec<Finding> {
    vec![Finding::of("W10", ran_nothing_and_stopped(view))]
}

/// No turn of the first lease answer ran, and the worker stopped after it.
pub(crate) fn ran_nothing_and_stopped(view: &View) -> Result<String, String> {
    let t = first_lease_answer(view.record).ok_or("no lease request was answered")?;
    if let Some(p) = view.record.probes("start").next() {
        return Err(format!("a turn of the batch ran: its start probe came at {}", secs(p.at)));
    }
    let releases = view.record.route("POST", "/leases/release").count();
    Ok(format!("no turn ran; {}; {releases} release(s)", stops(view, t)?))
}

// ---- start-up: W12 ----

fn actor_api(c: &Call) -> bool {
    (c.method == "PUT" && c.path.starts_with("/actors/"))
        || (c.method == "POST" && c.path.starts_with("/actors/") && c.path.ends_with("/messages"))
        || (c.method == "PUT" && c.path == "/watches")
}

fn done_start_up(view: &View) -> bool {
    let a = format!("/actors/{PROBE}/a");
    let sent = view.record.route("POST", &format!("{a}/messages")).next().is_some();
    (view.record.route("PUT", &a).next().is_some() && sent) || view.now >= Duration::from_secs(5)
}

/// W12 by its calls: the start-up steps of the conformance app, in order, on the routes of the actor API, each answered
/// with success. What start-up code does with an error answer stays with `fixtures/status.json`.
fn start_up(view: &View) -> Finding {
    let calls: Vec<&Call> = view.record.calls.iter().filter(|c| actor_api(c)).collect();
    if calls.is_empty() {
        return Finding::not_applicable("W12", "no create, send or watch call: the worker runs no start-up code");
    }
    if let Some(c) = calls.iter().find(|c| !c.status.is_some_and(|s| (200..300).contains(&s))) {
        return Finding::fail(
            "W12",
            format!("{} {} at {} could not be read: {}", c.method, c.path, secs(c.at), c.answer),
        );
    }
    let a = format!("/actors/{PROBE}/a");
    let Some(create) = calls.iter().find(|c| c.method == "PUT" && c.path == a) else {
        return Finding::fail("W12", format!("no create of {PROBE}/a"));
    };
    if create.body.get("state") != Some(&json!({ "pings": 0 })) {
        return Finding::fail("W12", format!("the create sent {}, not the state {{\"pings\":0}}", create.body));
    }
    let messages = format!("{a}/messages");
    let send = calls.iter().find(|c| c.path == messages && c.at >= create.at);
    let Some(send) = send else {
        return Finding::fail("W12", format!("no send to {PROBE}/a after the create"));
    };
    let payload = send.body.get("payload").cloned().unwrap_or(json!({}));
    if send.body.get("type") != Some(&json!("Ping")) || payload != json!({}) {
        return Finding::fail("W12", format!("the send sent {}, not a Ping with payload {{}}", send.body));
    }
    Finding::pass("W12", format!("the create at {}, then the send at {}", secs(create.at), secs(send.at)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::report::Verdict;
    use crate::scenario::testing::*;

    fn verdict(finding: &Finding) -> Verdict {
        finding.verdict
    }

    #[test]
    fn register_passes_one_owner_with_the_fixtures_hash_and_fails_another_hash_or_owner() {
        let b = Builder::default().lease_request(0).lease_request(500);
        assert_eq!(verdict(&identity(&b.view(1000, None))), Verdict::Pass);
        let mut b = Builder::default().lease_request(0).lease_request(500);
        b.record.calls[1].body["types"][PROBE] = json!("sha256:other");
        assert!(identity(&b.view(1000, None)).detail.contains("sha256:other"));
        let mut b = Builder::default().lease_request(0).lease_request(500);
        b.record.calls[1].body["owner"] = json!("w-2");
        assert_eq!(verdict(&identity(&b.view(1000, None))), Verdict::Fail);
        let b = Builder::default().call(
            0,
            "PUT",
            "/types/conformance.probe",
            json!({}),
            Some((409, json!({"detail": "x"}))),
        );
        assert_eq!(verdict(&identity(&b.lease_request(10).view(1000, None))), Verdict::Fail);
    }

    #[test]
    fn ping_send_and_fail_pass_the_apps_report_sent_once_and_fail_another() {
        let b = Builder::default().grant(0, 2000).completed(10, returned(1));
        assert_eq!(verdict(&one_report(&b.view(500, None), ping_report)), Verdict::Pass);
        let b = Builder::default().grant(0, 2000).completed(10, returned(2));
        assert_eq!(verdict(&one_report(&b.view(500, None), ping_report)), Verdict::Fail);
        let b = Builder::default().grant(0, 2000);
        assert_eq!(verdict(&one_report(&b.view(500, None), ping_report)), Verdict::Fail, "no completion");

        let send = |id: &str| json!({ "id": id, "to": "conformance.probe/b", "type": "Ping", "payload": {} });
        let report = |ids: [&str; 3]| json!({ "kind": "returned", "state": { "kind": "unchanged" }, "effects": { "sends": ids.map(send) } });
        let b = Builder::default().grant(0, 2000).completed(10, report(["a", "b", "c"]));
        assert_eq!(verdict(&one_report(&b.view(500, None), send_report)), Verdict::Pass);
        let b = Builder::default().grant(0, 2000).completed(10, report(["a", "a", "c"]));
        assert_eq!(verdict(&one_report(&b.view(500, None), send_report)), Verdict::Fail);

        let failed = json!({ "kind": "failed", "cause": "handler", "retryable": true, "reason": FAIL_REASON });
        let b = Builder::default().grant(0, 2000).completed(10, failed.clone());
        assert_eq!(verdict(&one_report(&b.view(500, None), fail_report)), Verdict::Pass);
        let b = Builder::default().grant(0, 2000).completed(10, json!({ "kind": "cancelled" }));
        assert_eq!(verdict(&one_report(&b.view(500, None), fail_report)), Verdict::Fail);
    }

    #[test]
    fn renew_passes_renewals_within_ttl_halves_and_fails_a_gap_or_a_late_end() {
        let ok = Builder::default()
            .grant(0, 3000)
            .probe(5, "start")
            .renewed(1000, 3000)
            .renewed(2000, 3000)
            .renewed(3000, 3000)
            .renewed(4000, 3000)
            .probe(5005, "end")
            .completed(5010, returned(0));
        let findings = renew(&ok.view(6000, None));
        assert_eq!(findings.iter().map(verdict).collect::<Vec<_>>(), [Verdict::Pass, Verdict::Pass]);

        let gap = Builder::default()
            .grant(0, 3000)
            .renewed(1000, 3000)
            .renewed(2700, 3000)
            .renewed(3700, 3000)
            .probe(5005, "end")
            .completed(5010, returned(0));
        let findings = renew(&gap.view(6000, None));
        assert_eq!(findings[1].verdict, Verdict::Fail);
        assert!(findings[1].detail.contains("2.70 s"), "{}", findings[1].detail);

        let late = Builder::default().grant(0, 3000).probe(5005, "end").completed(5010, returned(0));
        let findings = renew(&late.view(6000, None));
        assert_eq!(findings.iter().map(verdict).collect::<Vec<_>>(), [Verdict::Fail, Verdict::Fail]);
    }

    #[test]
    fn deadline_passes_a_cancelled_handler_and_fails_a_late_end_probe_or_completion() {
        let unanswered = || Some((503, json!({})));
        let ok = Builder::default().grant(0, 2000).probe(5, "start").renew(700, unanswered()).renew(900, unanswered());
        assert_eq!(deadline(&ok.view(11_000, None))[0].verdict, Verdict::Pass);
        let late = Builder::default().grant(0, 2000).probe(5, "start").renew(700, unanswered()).probe(10_005, "end");
        assert_eq!(deadline(&late.view(11_000, None))[0].verdict, Verdict::Fail);
        let completed = Builder::default().grant(0, 2000).probe(5, "start").completed(2100, returned(0));
        assert_eq!(deadline(&completed.view(11_000, None))[0].verdict, Verdict::Fail);
        let never = Builder::default().grant(0, 2000);
        assert_eq!(deadline(&never.view(11_000, None))[0].verdict, Verdict::Fail, "the handler never started");
    }

    #[test]
    fn a_bad_batch_passes_when_nothing_runs_and_the_worker_stops() {
        let ok = Builder::default().grant(0, 2000).release(5);
        let finding = &refused(&ok.view(3500, None))[0];
        assert_eq!(finding.verdict, Verdict::Pass);
        assert!(finding.detail.contains("1 release(s)"));
        let ran = Builder::default().grant(0, 2000).probe(10, "start");
        assert_eq!(refused(&ran.view(3500, None))[0].verdict, Verdict::Fail);
        let went_on = Builder::default().grant(0, 2000).lease_request(500);
        assert_eq!(refused(&went_on.view(3500, None))[0].verdict, Verdict::Fail);
        assert!(done_refused(&went_on.view(600, None)));
    }

    #[test]
    fn start_up_passes_the_steps_in_order_and_is_not_applicable_without_them() {
        let create = |b: Builder, at| {
            b.call(at, "PUT", "/actors/conformance.probe/a", json!({ "state": { "pings": 0 } }), Some((201, json!({}))))
        };
        let send = |b: Builder, at, body| {
            b.call(at, "POST", "/actors/conformance.probe/a/messages", body, Some((202, json!({}))))
        };
        let ok = send(create(Builder::default(), 10), 20, json!({ "type": "Ping", "payload": {} }));
        assert_eq!(start_up(&ok.view(500, None)).verdict, Verdict::Pass);
        let none = Builder::default().lease_request(0);
        assert_eq!(start_up(&none.view(5000, None)).verdict, Verdict::NotApplicable);
        let wrong = send(create(Builder::default(), 10), 20, json!({ "type": "Sleep", "payload": {} }));
        assert_eq!(start_up(&wrong.view(500, None)).verdict, Verdict::Fail);
        let out_of_order = create(send(Builder::default(), 10, json!({ "type": "Ping" })), 20);
        assert_eq!(start_up(&out_of_order.view(500, None)).verdict, Verdict::Fail);
    }
}
