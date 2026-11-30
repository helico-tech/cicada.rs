//! A scenario (decision 3): what the referee answers, when it has seen enough, and a judge over the record; and how one
//! is run against a fresh worker in real time (decision 5).

use std::time::Duration;

use tokio::time::Instant;

use crate::launcher::{Launcher, WorkerEnv};
use crate::record::{Call, Grant, Record, Token, secs};
use crate::report::Finding;
use crate::server::{Msg, Reply, Route, Server, Setup};

/// The longest a scenario runs before its stop (decision 5).
pub(crate) const LIMIT: Duration = Duration::from_secs(30);
/// How long a stopped worker may take to end before it is killed.
pub(crate) const KILL_AFTER: Duration = Duration::from_secs(5);
/// A worker that stops sends no lease request for this long after the answer that stops it.
pub(crate) const STOP_WAIT: Duration = Duration::from_secs(3);
/// The TTL of a scenario that names none.
pub(crate) const TTL: Duration = Duration::from_secs(2);
/// Added to a time bound of the rules for slow machines.
pub(crate) const SLACK: Duration = Duration::from_millis(500);
/// A lease request this long after an answer was sent after the worker read it: leasing goes on.
pub(crate) const LEASING: Duration = Duration::from_millis(500);
/// How often the referee looks at the record.
const TICK: Duration = Duration::from_millis(20);

/// The record of a running or finished scenario, with its times.
#[derive(Debug, Clone, Copy)]
pub(crate) struct View<'a> {
    /// The calls so far.
    pub record: &'a Record,
    /// The time since the start.
    pub now: Duration,
    /// When the referee saw the worker ended.
    pub ended: Option<Duration>,
    /// When the referee asked the worker to stop.
    pub stopped: Option<Duration>,
}

/// One scenario.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scenario {
    /// Its name, as `--only` takes it.
    pub name: &'static str,
    /// The TTL of its grants and renewals.
    pub ttl: Duration,
    /// The turn its first lease request gets.
    pub turn: Option<Msg>,
    /// Its answers.
    pub script: fn(Route, usize) -> Reply,
    /// Stops the worker this long after the first start probe.
    pub stop_after_start: Option<Duration>,
    /// How long the worker may take to end after the stop.
    pub kill_after: Duration,
    /// True once the record decides the scenario.
    pub done: fn(&View) -> bool,
    /// The verdicts on its rules.
    pub judge: fn(&View) -> Vec<Finding>,
}

/// The default answers.
pub(crate) fn default_script(_: Route, _: usize) -> Reply {
    Reply::Default
}

/// A scenario with a TTL of 2 s, the default answers and no stop of its own.
pub(crate) fn scenario(
    name: &'static str,
    turn: Option<Msg>,
    done: fn(&View) -> bool,
    judge: fn(&View) -> Vec<Finding>,
) -> Scenario {
    Scenario {
        name,
        ttl: TTL,
        turn,
        script: default_script,
        stop_after_start: None,
        kill_after: KILL_AFTER,
        done,
        judge,
    }
}

/// What a scenario's run left.
pub(crate) struct Ran {
    pub findings: Vec<Finding>,
    pub calls: usize,
}

/// A fresh token: 64 random hex characters.
fn token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Runs `scenario` against a fresh worker of `launcher`, and judges it.
pub(crate) async fn run<L: Launcher>(launcher: &L, scenario: &Scenario) -> Ran {
    let start = Instant::now();
    let token = token();
    let setup = Setup { ttl: scenario.ttl, turn: scenario.turn, script: scenario.script };
    let server = match Server::start(setup, token.clone(), start).await {
        Ok(server) => server,
        Err(e) => return failed(format!("the referee cannot serve: {e}")),
    };
    let env = WorkerEnv {
        server: server.url().to_owned(),
        token,
        node_id: format!("conformance-{}", uuid::Uuid::new_v4().simple()),
    };
    let mut worker = match launcher.start(&env).await {
        Ok(worker) => worker,
        Err(e) => return failed(format!("the worker did not start: {e}")),
    };
    let (mut ended, mut stopped) = (None, None);
    let observe = |worker: &mut L::Worker, ended: &mut Option<Duration>| {
        let now = start.elapsed();
        if ended.is_none() && launcher.ended(worker) {
            *ended = Some(now);
        }
        now
    };
    loop {
        let now = observe(&mut worker, &mut ended);
        let record = server.record();
        if let (Some(after), None) = (scenario.stop_after_start, stopped)
            && record.probes("start").next().is_some_and(|p| now >= p.at + after)
        {
            launcher.stop(&mut worker);
            stopped = Some(now);
        }
        // A worker that ended calls no more.
        if (scenario.done)(&View { record: &record, now, ended, stopped }) || ended.is_some() || now >= LIMIT {
            break;
        }
        tokio::time::sleep(TICK).await;
    }
    let stop = *stopped.get_or_insert_with(|| {
        launcher.stop(&mut worker);
        start.elapsed()
    });
    while observe(&mut worker, &mut ended) < stop + scenario.kill_after && ended.is_none() {
        tokio::time::sleep(TICK).await;
    }
    drop(worker);
    let record = server.record();
    let view = View { record: &record, now: start.elapsed(), ended, stopped };
    let mut findings = (scenario.judge)(&view);
    findings.push(token_on_every_call(&view));
    Ran { findings, calls: record.calls.len() }
}

fn failed(why: String) -> Ran {
    Ran { findings: vec![Finding::fail("W11", why)], calls: 0 }
}

// ---- readings shared by the judges ----

/// W11 on every call of every scenario but the probe calls of a `Sleep`.
pub(crate) fn token_on_every_call(view: &View) -> Finding {
    let calls: Vec<&Call> = view.record.calls.iter().filter(|c| !c.path.starts_with("/probe/")).collect();
    if calls.is_empty() {
        return Finding::not_applicable("W11", "no call");
    }
    match calls.iter().find(|c| c.token != Token::Matched) {
        Some(c) => {
            let what = if c.token == Token::Missing { "without a token" } else { "with another token" };
            Finding::fail("W11", format!("{} {} at {} came {what}", c.method, c.path, secs(c.at)))
        }
        None => Finding::pass("W11", format!("{} calls, each with the token", calls.len())),
    }
}

/// The call `n` (from 0) of `method` on `path`.
pub(crate) fn nth<'a>(record: &'a Record, method: &'a str, path: &'a str, n: usize) -> Option<&'a Call> {
    record.route(method, path).nth(n)
}

/// When the first lease request was answered.
pub(crate) fn first_lease_answer(record: &Record) -> Option<Duration> {
    nth(record, "POST", "/leases", 0).and_then(|c| c.answered)
}

/// The scenario has seen whether the worker stops after `t`.
pub(crate) fn stop_decided(view: &View, t: Duration) -> bool {
    view.ended.is_some() || view.now >= t + STOP_WAIT || view.record.lease_requests().any(|c| c.at > t)
}

/// The worker stops after the answer at `t`: no lease request within 3 s, or it ended.
pub(crate) fn stops(view: &View, t: Duration) -> Result<String, String> {
    if let Some(c) = view.record.lease_requests().find(|c| c.at > t && c.at <= t + STOP_WAIT) {
        return Err(format!("the worker went on: a lease request at {}, after the answer at {}", secs(c.at), secs(t)));
    }
    match view.ended {
        Some(ended) => Ok(format!("the worker stopped after the answer at {}, and ended at {}", secs(t), secs(ended))),
        None if view.now >= t + STOP_WAIT => {
            Ok(format!("no lease request within {} of the answer at {}", secs(STOP_WAIT), secs(t)))
        }
        None => Err(format!("the scenario ended at {}, before it could tell", secs(view.now))),
    }
}

/// The scenario has seen whether the turn of the answer at `t` was abandoned.
pub(crate) fn abandon_decided(view: &View, t: Duration) -> bool {
    let leasing = view.record.lease_requests().any(|c| c.at > t + LEASING);
    (leasing && view.now >= t + STOP_WAIT) || view.now >= t + 2 * STOP_WAIT || view.ended.is_some()
}

/// The worker abandoned `lease` after the answer at `t`: it released nothing, completed it no more, and went on
/// leasing (W6).
pub(crate) fn abandoned(view: &View, lease: &Grant, t: Duration) -> Result<String, String> {
    if let Some(c) = view.record.releases(lease).next() {
        return Err(format!("the turn was released at {}; an abandoned turn is left to expire", secs(c.at)));
    }
    if let Some(c) = view.record.completions(lease).find(|c| c.at > t) {
        return Err(format!("the turn was completed again at {}, after the answer at {}", secs(c.at), secs(t)));
    }
    match view.record.lease_requests().find(|c| c.at > t + LEASING) {
        Some(c) => Ok(format!(
            "no release and no completion after the answer at {}; leasing went on at {}",
            secs(t),
            secs(c.at)
        )),
        None => Err(format!(
            "no lease request more than {} after the answer at {}: the worker stopped instead of abandoning the turn",
            secs(LEASING),
            secs(t)
        )),
    }
}

/// No end probe and no completion of `lease` arrived after its bound (W1).
pub(crate) fn nothing_after_bound(view: &View, lease: &Grant) -> Result<String, String> {
    let bound = view.record.bound(lease);
    if let Some(p) = view.record.probes("end").find(|p| p.at > bound) {
        return Err(format!("the end probe came at {}, after the lease's bound at {}", secs(p.at), secs(bound)));
    }
    if let Some(c) = view.record.completions(lease).find(|c| c.at > bound) {
        return Err(format!("a completion came at {}, after the lease's bound at {}", secs(c.at), secs(bound)));
    }
    Ok(format!("no end probe and no completion after the bound at {}", secs(bound)))
}

/// The first completion of the first grant was answered `completed` this long ago at least.
pub(crate) fn completed_since(view: &View, wait: Duration) -> bool {
    view.record
        .route("POST", "/leases/complete")
        .find(|c| c.result() == "completed")
        .and_then(|c| c.answered)
        .is_some_and(|a| view.now >= a + wait)
}

/// The first grant, or why there is none.
pub(crate) fn granted(view: &View) -> Result<Grant, String> {
    view.record.grant().ok_or_else(|| "no lease was granted: the worker asked for none".to_owned())
}

#[cfg(test)]
pub(crate) mod testing {
    //! Records built by hand for the judges' tests.

    use std::time::Duration;

    use serde_json::{Value, json};

    use super::View;
    use crate::record::{Call, Record, Token};
    use crate::server::{APP, PROBE};

    /// `ms` milliseconds.
    pub fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// Builds a record call by call; times in milliseconds.
    #[derive(Default)]
    pub struct Builder {
        pub record: Record,
    }

    pub const ACTOR: &str = "conformance.probe/t";

    pub fn lease_body() -> Value {
        json!({ "actor": ACTOR, "epoch": 1 })
    }

    impl Builder {
        pub fn call(mut self, at: u64, method: &str, path: &str, body: Value, answer: Option<(u16, Value)>) -> Self {
            let (status, answer, answered) = match answer {
                Some((status, answer)) => (Some(status), answer, Some(ms(at + 1))),
                None => (None, Value::Null, None),
            };
            self.record.calls.push(Call {
                at: ms(at),
                method: method.to_owned(),
                path: path.to_owned(),
                token: Token::Matched,
                body,
                status,
                answer,
                answered,
                cut: None,
            });
            self
        }

        /// A lease request at `at`, answered with an empty batch.
        pub fn lease_request(self, at: u64) -> Self {
            let body = json!({ "owner": "w-1", "types": { PROBE: APP.hash }, "limit": 16 });
            self.call(at, "POST", "/leases", body, Some((200, json!({ "result": "leased", "leases": [] }))))
        }

        /// A lease request at `at` that grants the lease of epoch 1 with a TTL of `ttl` ms.
        pub fn grant(self, at: u64, ttl: u64) -> Self {
            let body = json!({ "owner": "w-1", "types": { PROBE: APP.hash }, "limit": 16 });
            let lease = json!({ "actor": ACTOR, "epoch": 1, "ttl": cicada::time::format_duration(ms(ttl)) });
            self.call(at, "POST", "/leases", body, Some((200, json!({ "result": "leased", "leases": [lease] }))))
        }

        /// A renewal at `at` answered with `answer`.
        pub fn renew(self, at: u64, answer: Option<(u16, Value)>) -> Self {
            self.call(at, "POST", "/leases/renew", lease_body(), answer)
        }

        /// A renewal at `at` answered `renewed` for `ttl` ms.
        pub fn renewed(self, at: u64, ttl: u64) -> Self {
            let answer =
                json!({ "result": "renewed", "ttl": cicada::time::format_duration(ms(ttl)), "cancelRequested": false });
            self.renew(at, Some((200, answer)))
        }

        /// A completion at `at` with `report`, answered with `answer`.
        pub fn complete(self, at: u64, report: Value, answer: Option<(u16, Value)>) -> Self {
            let body = json!({ "actor": ACTOR, "epoch": 1, "messageId": "m-1", "report": report });
            self.call(at, "POST", "/leases/complete", body, answer)
        }

        /// A completion at `at` with `report`, answered `completed`.
        pub fn completed(self, at: u64, report: Value) -> Self {
            self.complete(at, report, Some((200, json!({ "result": "completed" }))))
        }

        pub fn release(self, at: u64) -> Self {
            self.call(at, "POST", "/leases/release", lease_body(), Some((204, Value::Null)))
        }

        pub fn probe(self, at: u64, end: &str) -> Self {
            self.call(at, "POST", &format!("/probe/1/{end}"), Value::Null, Some((204, Value::Null)))
        }

        /// Marks the last call cut by the worker at `at`.
        pub fn cut(mut self, at: u64) -> Self {
            self.record.calls.last_mut().expect("a call").cut = Some(ms(at));
            self
        }

        /// A view of the record at `now`, the worker ended at `ended`.
        pub fn view(&self, now: u64, ended: Option<u64>) -> View<'_> {
            View { record: &self.record, now: ms(now), ended: ended.map(ms), stopped: None }
        }
    }

    /// A returned report that sets `pings`.
    pub fn returned(pings: u64) -> Value {
        json!({ "kind": "returned", "state": { "kind": "set", "value": { "pings": pings } }, "effects": {} })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::testing::*;
    use super::*;
    use crate::report::Verdict;

    #[test]
    fn every_call_but_a_probe_needs_the_token() {
        let mut b = Builder::default().lease_request(10).probe(20, "start");
        b.record.calls[1].token = Token::Missing;
        assert_eq!(token_on_every_call(&b.view(100, None)).verdict, Verdict::Pass);
        b.record.calls[0].token = Token::Wrong;
        let finding = token_on_every_call(&b.view(100, None));
        assert_eq!(finding.verdict, Verdict::Fail);
        assert!(finding.detail.contains("POST /leases at 0.01 s came with another token"), "{}", finding.detail);
    }

    #[test]
    fn a_worker_stops_when_no_lease_request_follows_within_3_s() {
        let b = Builder::default().lease_request(0).lease_request(3500);
        assert!(stops(&b.view(4000, None), ms(1)).is_ok(), "the next request came after 3 s");
        let b = Builder::default().lease_request(0).lease_request(600);
        assert!(stops(&b.view(4000, None), ms(1)).unwrap_err().contains("went on"));
        let b = Builder::default().lease_request(0);
        assert!(stops(&b.view(500, Some(400)), ms(1)).is_ok(), "it ended");
        assert!(stops(&b.view(500, None), ms(1)).is_err(), "too early to tell");
        assert!(!stop_decided(&b.view(500, None), ms(1)));
        assert!(stop_decided(&b.view(3001, None), ms(1)));
    }

    #[test]
    fn an_abandoned_turn_is_neither_released_nor_completed_again_while_leasing_goes_on() {
        let base = || {
            Builder::default().grant(0, 2000).complete(100, returned(1), Some((200, json!({"result": "leaseLost"}))))
        };
        let t = ms(101);
        let b = base().lease_request(700);
        let lease = b.record.grant().unwrap();
        assert!(abandoned(&b.view(4000, None), &lease, t).is_ok());
        let b = base().release(150).lease_request(700);
        assert!(abandoned(&b.view(4000, None), &lease, t).unwrap_err().contains("released"));
        let b = base().completed(300, returned(1)).lease_request(700);
        assert!(abandoned(&b.view(4000, None), &lease, t).unwrap_err().contains("completed again"));
        let b = base().lease_request(200);
        assert!(
            abandoned(&b.view(4000, None), &lease, t).unwrap_err().contains("stopped instead"),
            "too soon to count"
        );
    }

    #[test]
    fn the_bound_moves_with_each_renewal() {
        let b = Builder::default().grant(0, 2000).renewed(600, 2000).probe(2500, "end");
        let lease = b.record.grant().unwrap();
        assert_eq!(b.record.bound(&lease), ms(2601));
        assert!(nothing_after_bound(&b.view(5000, None), &lease).is_ok());
        let b = Builder::default().grant(0, 2000).renew(600, Some((503, json!({})))).probe(2500, "end");
        assert!(nothing_after_bound(&b.view(5000, None), &lease).unwrap_err().contains("end probe came at 2.50 s"));
    }
}
