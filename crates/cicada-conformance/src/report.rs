//! The report (decision 7): format 1, one entry per rule W1–W12 with the scenarios that judged it, and the exit status.

use serde::Serialize;

/// The rules of ADR 0089, in order, and whether the referee judges each only in part (W8 and W12: what it cannot see
/// from outside stays with `fixtures/leases.json` and `fixtures/status.json`).
pub const RULES: [(&str, bool); 12] = [
    ("W1", false),
    ("W2", false),
    ("W3", false),
    ("W4", false),
    ("W5", false),
    ("W6", false),
    ("W7", false),
    ("W8", true),
    ("W9", false),
    ("W10", false),
    ("W11", false),
    ("W12", true),
];

/// A verdict, of a rule or of one scenario on a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// The record keeps the rule.
    Pass,
    /// The record breaks the rule.
    Fail,
    /// Nothing in the record shows the rule (W12 for a worker without start-up code), or no scenario judged it.
    NotApplicable,
}

impl Verdict {
    /// The verdict as the report writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::NotApplicable => "not-applicable",
        }
    }
}

/// What a scenario's judge found for one rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The rule, `W1` to `W12`.
    pub rule: &'static str,
    /// The verdict.
    pub verdict: Verdict,
    /// What the record shows, with times from the start of the scenario.
    pub detail: String,
}

impl Finding {
    /// The rule passes.
    pub fn pass(rule: &'static str, detail: impl Into<String>) -> Self {
        Self { rule, verdict: Verdict::Pass, detail: detail.into() }
    }

    /// The rule fails.
    pub fn fail(rule: &'static str, detail: impl Into<String>) -> Self {
        Self { rule, verdict: Verdict::Fail, detail: detail.into() }
    }

    /// Nothing shows the rule.
    pub fn not_applicable(rule: &'static str, detail: impl Into<String>) -> Self {
        Self { rule, verdict: Verdict::NotApplicable, detail: detail.into() }
    }

    /// `Ok` passes and `Err` fails.
    pub fn of(rule: &'static str, result: Result<String, String>) -> Self {
        match result {
            Ok(detail) => Self::pass(rule, detail),
            Err(detail) => Self::fail(rule, detail),
        }
    }
}

/// One scenario's verdict on a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScenarioVerdict {
    /// The scenario.
    pub name: String,
    /// Its verdict.
    pub verdict: Verdict,
    /// What the record shows.
    pub detail: String,
}

/// The verdict on one rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleReport {
    /// `W1` to `W12`.
    pub id: String,
    /// `fail` when a scenario fails it, else `pass` when one passes it, else `not-applicable`.
    pub verdict: Verdict,
    /// True for a rule the referee judges only in part (W8, W12).
    pub partly: bool,
    /// The scenarios that judged it, in the order they are listed.
    pub scenarios: Vec<ScenarioVerdict>,
}

/// The report of a run, format 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Always 1.
    pub format: u32,
    /// The referee's version.
    pub referee: String,
    /// W1 to W12, in order.
    pub rules: Vec<RuleReport>,
    /// The calls the referee received in all scenarios; 0 means the worker never called.
    #[serde(skip)]
    pub calls: usize,
}

impl Report {
    /// The report of `findings` per scenario, in the order given, with the number of calls received. A scenario's
    /// findings on one rule are merged: it fails the rule when one of them fails.
    pub fn new(findings: Vec<(String, Vec<Finding>)>, calls: usize) -> Self {
        let rules = RULES
            .iter()
            .map(|&(id, partly)| {
                let mut scenarios: Vec<ScenarioVerdict> = Vec::new();
                for (name, found) in &findings {
                    let mine: Vec<&Finding> = found.iter().filter(|f| f.rule == id).collect();
                    if mine.is_empty() {
                        continue;
                    }
                    let verdict = combine(mine.iter().map(|f| f.verdict));
                    let detail = mine.iter().map(|f| f.detail.as_str()).collect::<Vec<_>>().join("; ");
                    scenarios.push(ScenarioVerdict { name: name.clone(), verdict, detail });
                }
                let verdict = combine(scenarios.iter().map(|s| s.verdict));
                RuleReport { id: id.to_owned(), verdict, partly, scenarios }
            })
            .collect();
        Self { format: 1, referee: env!("CARGO_PKG_VERSION").to_owned(), rules, calls }
    }

    /// 0 without a failing rule, 1 with one, 2 when the worker never called.
    pub fn exit_status(&self) -> u8 {
        if self.calls == 0 {
            2
        } else if self.rules.iter().any(|r| r.verdict == Verdict::Fail) {
            1
        } else {
            0
        }
    }

    /// One line per rule, for stderr: its verdict and the scenarios behind it, with the details of failing ones.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        if self.calls == 0 {
            out.push_str("The worker never called the referee: check the command and the variables it reads.\n");
        }
        for rule in &self.rules {
            let partly = if rule.partly { " (partly judged)" } else { "" };
            let names = rule.scenarios.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ");
            let names = if names.is_empty() { String::new() } else { format!(": {names}") };
            out.push_str(&format!("{} {}{partly}{names}\n", rule.id, rule.verdict.as_str()));
            for failed in rule.scenarios.iter().filter(|s| s.verdict == Verdict::Fail) {
                out.push_str(&format!("    {}: {}\n", failed.name, failed.detail));
            }
        }
        out
    }
}

/// `fail` over `pass` over `not-applicable`.
fn combine(verdicts: impl Iterator<Item = Verdict>) -> Verdict {
    verdicts.fold(Verdict::NotApplicable, |acc, v| match (acc, v) {
        (Verdict::Fail, _) | (_, Verdict::Fail) => Verdict::Fail,
        (Verdict::Pass, _) | (_, Verdict::Pass) => Verdict::Pass,
        _ => Verdict::NotApplicable,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_report_has_every_rule_in_format_1() {
        let report = Report::new(
            vec![
                ("renew".into(), vec![Finding::pass("W1", "end probe before the bound"), Finding::pass("W11", "ok")]),
                ("start-up".into(), vec![Finding::not_applicable("W12", "no start-up code")]),
            ],
            7,
        );
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["format"], 1);
        assert_eq!(value["referee"], env!("CARGO_PKG_VERSION"));
        assert!(value.get("calls").is_none());
        let rules = value["rules"].as_array().unwrap();
        let ids: Vec<&str> = rules.iter().map(|r| r["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["W1", "W2", "W3", "W4", "W5", "W6", "W7", "W8", "W9", "W10", "W11", "W12"]);
        assert_eq!(
            rules[0],
            json!({"id": "W1", "verdict": "pass", "partly": false,
                   "scenarios": [{"name": "renew", "verdict": "pass", "detail": "end probe before the bound"}]})
        );
        assert_eq!(rules[1]["verdict"], "not-applicable", "no scenario judged W2");
        assert_eq!(
            (rules[11]["verdict"].as_str(), rules[11]["partly"].as_bool()),
            (Some("not-applicable"), Some(true))
        );
        assert_eq!(rules[7]["partly"], true);
        assert_eq!(report.exit_status(), 0);
    }

    #[test]
    fn a_failing_scenario_fails_its_rule_and_the_run() {
        let report = Report::new(
            vec![
                ("ping".into(), vec![Finding::pass("W4", "one report")]),
                ("complete-retry".into(), vec![Finding::fail("W4", "the retry sent another report")]),
                (
                    "unauthorized".into(),
                    vec![Finding::pass("W11", "every call had the token"), Finding::fail("W11", "it retried")],
                ),
            ],
            3,
        );
        let w4 = &report.rules[3];
        assert_eq!(w4.verdict, Verdict::Fail);
        assert_eq!(w4.scenarios.len(), 2);
        let w11 = &report.rules[10];
        assert_eq!(w11.scenarios.len(), 1, "one entry per scenario");
        assert_eq!(w11.scenarios[0].verdict, Verdict::Fail);
        assert_eq!(w11.scenarios[0].detail, "every call had the token; it retried");
        assert_eq!(report.exit_status(), 1);
        let summary = report.summary();
        assert_eq!(summary.lines().count(), 12 + 2, "a line per rule and per failing scenario");
        assert!(summary.contains("W4 fail: ping, complete-retry\n    complete-retry: the retry sent another report\n"));
    }

    #[test]
    fn a_worker_that_never_called_exits_with_2() {
        let report = Report::new(vec![("ping".into(), vec![Finding::fail("W4", "no completion")])], 0);
        assert_eq!(report.exit_status(), 2);
        assert!(report.summary().starts_with("The worker never called"));
    }
}
