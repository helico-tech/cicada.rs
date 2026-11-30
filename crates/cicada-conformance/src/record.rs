//! The record of a scenario: every call the referee received, with the time it arrived and what it was answered, and
//! the readings the judges take from it.

use std::time::Duration;

use serde_json::Value;

/// Whether a call carried the scenario's bearer token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// `Authorization: Bearer <token>` with the scenario's token.
    Matched,
    /// No `Authorization` header.
    Missing,
    /// Another value.
    Wrong,
}

/// One call the referee received. Times count from the start of the scenario.
#[derive(Debug, Clone)]
pub struct Call {
    /// When the request arrived.
    pub at: Duration,
    /// The HTTP method.
    pub method: String,
    /// The path, without the query.
    pub path: String,
    /// Whether it carried the token.
    pub token: Token,
    /// The body as JSON; a body that is no JSON is a string with its text, an empty one `null`.
    pub body: Value,
    /// The status of the answer; `None` while unanswered.
    pub status: Option<u16>,
    /// The body of the answer as JSON, `null` when it had none.
    pub answer: Value,
    /// When the answer was sent.
    pub answered: Option<Duration>,
    /// When the worker closed an unanswered call itself.
    pub cut: Option<Duration>,
}

impl Call {
    /// The `result` of a JSON answer, or `""`.
    pub fn result(&self) -> &str {
        self.answer.get("result").and_then(Value::as_str).unwrap_or("")
    }

    /// The `actor` and `epoch` of a renew, release or complete body.
    pub fn lease(&self) -> Option<(String, i64)> {
        Some((self.body.get("actor")?.as_str()?.to_owned(), self.body.get("epoch")?.as_i64()?))
    }

    /// True for a call of this lease.
    pub fn of(&self, lease: &Grant) -> bool {
        self.lease().is_some_and(|(actor, epoch)| actor == lease.actor && epoch == lease.epoch)
    }

    /// The time the referee sent its answer, or the arrival when it sent none.
    pub fn done(&self) -> Duration {
        self.answered.unwrap_or(self.at)
    }
}

/// A lease the referee granted in a `200` answer of `POST /leases`.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    /// The leased actor.
    pub actor: String,
    /// Its epoch.
    pub epoch: i64,
    /// The granted TTL.
    pub ttl: Duration,
    /// When the granting answer was sent.
    pub answered: Duration,
}

/// Every call of one scenario, in the order they arrived.
#[derive(Debug, Clone, Default)]
pub struct Record {
    /// The calls.
    pub calls: Vec<Call>,
}

impl Record {
    /// The calls of `method` on `path`.
    pub fn route<'a>(&'a self, method: &'a str, path: &'a str) -> impl Iterator<Item = &'a Call> + 'a {
        self.calls.iter().filter(move |c| c.method == method && c.path == path)
    }

    /// The lease requests (`POST /leases`).
    pub fn lease_requests(&self) -> impl Iterator<Item = &Call> {
        self.route("POST", "/leases")
    }

    /// The renewals of `lease`.
    pub fn renewals<'a>(&'a self, lease: &'a Grant) -> impl Iterator<Item = &'a Call> + 'a {
        self.route("POST", "/leases/renew").filter(move |c| c.of(lease))
    }

    /// The completions of `lease`.
    pub fn completions<'a>(&'a self, lease: &'a Grant) -> impl Iterator<Item = &'a Call> + 'a {
        self.route("POST", "/leases/complete").filter(move |c| c.of(lease))
    }

    /// The releases of `lease`.
    pub fn releases<'a>(&'a self, lease: &'a Grant) -> impl Iterator<Item = &'a Call> + 'a {
        self.route("POST", "/leases/release").filter(move |c| c.of(lease))
    }

    /// The probe calls of a `Sleep` that end in `/{end}` (`start` or `end`).
    pub fn probes<'a>(&'a self, end: &'a str) -> impl Iterator<Item = &'a Call> + 'a {
        self.calls.iter().filter(move |c| {
            c.method == "POST" && c.path.starts_with("/probe/") && c.path.rsplit('/').next() == Some(end)
        })
    }

    /// Every lease granted, in the order of the answers.
    pub fn grants(&self) -> Vec<Grant> {
        let mut grants = Vec::new();
        for call in self.lease_requests().filter(|c| c.status == Some(200) && c.result() == "leased") {
            let Some(answered) = call.answered else { continue };
            for lease in call.answer.get("leases").and_then(Value::as_array).into_iter().flatten() {
                let actor = lease.get("actor").and_then(Value::as_str);
                let epoch = lease.get("epoch").and_then(Value::as_i64);
                let ttl = lease.get("ttl").and_then(Value::as_str).and_then(|t| cicada::time::parse_duration(t).ok());
                if let (Some(actor), Some(epoch), Some(ttl)) = (actor, epoch, ttl) {
                    grants.push(Grant { actor: actor.to_owned(), epoch, ttl, answered });
                }
            }
        }
        grants
    }

    /// The first lease granted.
    pub fn grant(&self) -> Option<Grant> {
        self.grants().into_iter().next()
    }

    /// The referee's bound of `lease`: the latest time a granting or renewing answer was sent plus its TTL. The worker's
    /// own deadline is earlier by its margin, so the bound is in the worker's favour.
    pub fn bound(&self, lease: &Grant) -> Duration {
        let renewed =
            self.renewals(lease).filter(|c| c.status == Some(200) && c.result() == "renewed").filter_map(|c| {
                let ttl =
                    c.answer.get("ttl").and_then(Value::as_str).and_then(|t| cicada::time::parse_duration(t).ok())?;
                Some(c.answered? + ttl)
            });
        renewed.fold(lease.answered + lease.ttl, Duration::max)
    }
}

/// `d` in seconds with two decimals, for details.
pub(crate) fn secs(d: Duration) -> String {
    format!("{:.2} s", d.as_secs_f64())
}
