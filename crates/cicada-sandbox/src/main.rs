//! `cicada-sandbox`: the agent sandbox's binary (ADR 0097). `run` runs one agent program inside its container; `mcp`
//! is the MCP server of its built-in tools, which Claude Code starts.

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
    /// Serves the built-in tools submit_result, report_progress and add_artifact over MCP on stdin and stdout, for the
    /// run of <in>/run.json; the runner registers it with Claude Code. Exits 0 when stdin ends, 6 when it cannot start.
    Mcp {
        /// The run's inputs: run.json.
        #[arg(long = "in", value_name = "DIR", default_value = "/in")]
        input: PathBuf,
        /// Where result.json and artifacts/ go.
        #[arg(long, value_name = "DIR", default_value = "/out")]
        out: PathBuf,
        /// Where an artifact comes from.
        #[arg(long, value_name = "DIR", default_value = "/work")]
        work: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // Help and the version go to stdout and exit 0; a usage error is the runner's own failure (6), not the run's
        // bad input (2): it writes no end.json.
        Err(error) => {
            let _ = error.print();
            return if error.use_stderr() { ExitCode::from(6) } else { ExitCode::SUCCESS };
        }
    };
    let (input, out, work) = match cli.command {
        Commands::Run { input, out, work } => (input, out, work),
        Commands::Mcp { input, out, work } => return mcp(&input, out, work),
    };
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

fn mcp(input: &std::path::Path, out: PathBuf, work: PathBuf) -> ExitCode {
    let server = match cicada_sandbox::mcp::Server::open(input, out, work) {
        Ok(server) => server,
        Err(why) => {
            eprintln!("cicada-sandbox: {why}");
            return ExitCode::from(6);
        }
    };
    match server.serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cicada-sandbox: the MCP server's input or output failed: {error}");
            ExitCode::from(6)
        }
    }
}
