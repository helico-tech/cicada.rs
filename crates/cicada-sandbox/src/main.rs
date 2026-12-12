//! `cicada-sandbox`: the agent sandbox's binary (ADR 0097). `run` runs one agent program inside its container.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// The agent sandbox's binary.
#[derive(Parser)]
#[command(name = "cicada-sandbox", version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Runs the agent program of <in>/run.json in <work>, and leaves its transcript, session, result and end.json in
    /// <out>. Exits 0 completed, 2 badInput, 3 programFailed, 4 invalidOutput, 5 stopped, 6 runnerFailed.
    Run {
        /// The run's inputs: run.json, instructions/*.md and skills/.
        #[arg(long = "in", value_name = "DIR", default_value = "/in")]
        input: PathBuf,
        /// Where the run's results go.
        #[arg(long, value_name = "DIR", default_value = "/out")]
        out: PathBuf,
        /// Where the program runs.
        #[arg(long, value_name = "DIR", default_value = "/work")]
        work: PathBuf,
    },
}

fn main() -> ExitCode {
    let Commands::Run { input, out, work } = Cli::parse().command;
    #[cfg(unix)]
    return run(cicada_sandbox::runner::Folders { input, output: out, work });
    #[cfg(not(unix))]
    {
        let _ = (input, out, work);
        eprintln!("cicada-sandbox: run works on Unix only");
        ExitCode::from(6)
    }
}

#[cfg(unix)]
fn run(folders: cicada_sandbox::runner::Folders) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("cicada-sandbox: cannot start the runtime: {error}");
            return ExitCode::from(6);
        }
    };
    let end = runtime.block_on(cicada_sandbox::runner::run(folders));
    ExitCode::from(u8::try_from(end.outcome.exit_code()).unwrap_or(6))
}
