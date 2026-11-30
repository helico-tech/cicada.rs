//! `cicada-conformance`: runs a worker over HTTP through the referee's scenarios and reports, per rule of ADR 0089,
//! pass, fail or not applicable.

use std::path::PathBuf;
use std::process::ExitCode;

use cicada_conformance::{CommandLauncher, run};
use clap::Parser;

/// Runs a worker over HTTP through the referee's scenarios and judges it against the rules W1-W12 of ADR 0089.
///
/// The command starts once per scenario, under `sh -c` in a process group of its own, with CICADA_SERVER,
/// CICADA_TOKEN and CICADA_NODE_ID set; it gets SIGTERM when the scenario ends and SIGKILL 5 s later. The worker hosts
/// the conformance app of fixtures/worker.json. The report is JSON (format 1), and one line per rule goes to stderr.
/// Exit status: 0 when no rule fails, 1 when one fails, 2 for a usage error or a worker that never called.
#[derive(Debug, Parser)]
#[command(name = "cicada-conformance", version)]
struct Args {
    /// The shell command that starts the worker under test.
    #[arg(long, value_name = "COMMAND")]
    command: String,
    /// Writes the JSON report to this file instead of stdout.
    #[arg(long, value_name = "FILE")]
    report: Option<PathBuf>,
    /// Runs only this scenario.
    #[arg(long, value_name = "SCENARIO")]
    only: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    let report = match run(CommandLauncher::new(args.command), args.only.as_deref()).await {
        Ok(report) => report,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let json = serde_json::to_string_pretty(&report).expect("a report encodes");
    match &args.report {
        Some(path) => {
            if let Err(e) = std::fs::write(path, format!("{json}\n")) {
                eprintln!("error: cannot write {}: {e}", path.display());
                return ExitCode::from(2);
            }
        }
        None => println!("{json}"),
    }
    eprint!("{}", report.summary());
    ExitCode::from(report.exit_status())
}
