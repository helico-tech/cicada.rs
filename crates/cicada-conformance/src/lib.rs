//! The referee of a worker over HTTP (ADR 0089): it serves the lease routes, type registration and the actor API on
//! the wire format of `cicada::api`, starts the worker under test once per scenario, records every call with the time
//! it arrived, and judges the record against the rules W1–W12 for the conformance app of `fixtures/worker.json`.
//!
//! **Real time, in the worker's favour.** The referee cannot see the worker's clock: the bound of a lease is the time
//! the referee sent the granting or renewing answer plus the TTL, later than the worker's own deadline by its margin.
//! Scenarios run on their own port with their own worker, all at once.
//!
//! **Partly judged.** W8 shows only where decoding changes what the worker does (a malformed lease answer stops it, an
//! unknown completion result abandons the turn), and W12 only by its calls; the rest stays with `fixtures/leases.json`
//! and `fixtures/status.json`. The report marks both.
//!
//! ```no_run
//! # async fn example() {
//! use cicada_conformance::{CommandLauncher, run};
//!
//! let report = run(CommandLauncher::new("./my-worker"), None).await.expect("a known scenario");
//! eprint!("{}", report.summary());
//! std::process::exit(report.exit_status().into());
//! # }
//! ```

use std::sync::Arc;

pub mod launcher;
pub mod record;
pub mod report;
mod scenario;
mod scenarios;
mod server;

pub use launcher::{CommandLauncher, CommandWorker, Launcher, WorkerEnv};
pub use report::{Finding, Report, RuleReport, ScenarioVerdict, Verdict};

/// The names of the scenarios, in report order.
pub fn scenario_names() -> Vec<&'static str> {
    scenarios::all().iter().map(|s| s.name).collect()
}

/// `--only` named a scenario that does not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownScenario(pub String);

impl std::fmt::Display for UnknownScenario {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no scenario named {:?}; the scenarios are {}", self.0, scenario_names().join(", "))
    }
}

impl std::error::Error for UnknownScenario {}

/// Runs every scenario, or only the one named, each against a fresh worker of `launcher`, all at once, and reports.
pub async fn run<L: Launcher>(launcher: L, only: Option<&str>) -> Result<Report, UnknownScenario> {
    let chosen: Vec<_> = scenarios::all().into_iter().filter(|s| only.is_none_or(|name| s.name == name)).collect();
    if let (Some(name), true) = (only, chosen.is_empty()) {
        return Err(UnknownScenario(name.to_owned()));
    }
    let launcher = Arc::new(launcher);
    let tasks: Vec<_> = chosen
        .into_iter()
        .map(|s| {
            let launcher = launcher.clone();
            tokio::spawn(async move { (s.name, scenario::run(launcher.as_ref(), &s).await) })
        })
        .collect();
    let mut findings = Vec::new();
    let mut calls = 0;
    for task in tasks {
        let (name, ran) = task.await.expect("a scenario does not panic");
        calls += ran.calls;
        findings.push((name.to_owned(), ran.findings));
    }
    Ok(Report::new(findings, calls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_worker_that_never_calls_exits_with_2_and_an_unknown_scenario_is_refused() {
        let report = run(CommandLauncher::new("true"), Some("register")).await.unwrap();
        assert_eq!((report.calls, report.exit_status()), (0, 2));
        assert_eq!(report.rules[8].verdict, Verdict::Fail, "W9: no lease request");
        let error = run(CommandLauncher::new("true"), Some("nope")).await.unwrap_err();
        assert!(error.to_string().contains("register, ping"), "{error}");
    }
}
