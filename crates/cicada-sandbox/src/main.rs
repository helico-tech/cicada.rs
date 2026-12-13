//! `cicada-sandbox`: the agent sandbox's binary (ADR 0097). `run` runs one agent program inside its container; `mcp`
//! is the MCP server of its built-in tools, which Claude Code starts; `door` is the run's route to the LLM, in the door
//! container, or, for a door without the LLM part, the `CONNECT` proxy for its egress hosts and `/mcp` from
//! `door.json`'s `mcp`.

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
    /// Serves the run's agent behind the run token: proxies CONNECT to the hosts of <in>/door.json's egress, serves MCP
    /// at /mcp for the run's tools of the servers of its mcp, and, when door.json has the LLM part, serves the LLM with
    /// the real key of its keyFile, within its budget; a door without it reads no key file. Keeps what it spent in
    /// <out>/usage.json. Exits 2 before it is ready on bad input, a --listen it cannot resolve or bind, or an <out> it
    /// cannot write, 0 after SIGTERM, 1 when the last usage.json cannot be written, 6 when it cannot start otherwise.
    #[cfg(feature = "door")]
    Door {
        /// The door's inputs: door.json, the key file of its LLM part, if it has one, and its servers' credential
        /// files.
        #[arg(long = "in", value_name = "DIR", default_value = "/in")]
        input: PathBuf,
        /// Where the door's results go.
        #[arg(long, value_name = "DIR", default_value = "/out")]
        out: PathBuf,
        /// The address it listens on, or a host name with its port: resolved once at start, every address it gives is
        /// bound.
        #[arg(long, value_name = "ADDRESS", default_value = "0.0.0.0:8080")]
        listen: String,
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
        #[cfg(feature = "door")]
        Commands::Door { input, out, listen } => return door(&input, &out, &listen),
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

/// Reads the door's config and its key when it has the LLM part, binds every address of its `--listen` and writes its
/// empty usage, each failure exit 2 before it is ready; then serves until SIGTERM, and exits 0, or 1 when its last
/// usage cannot be written.
#[cfg(feature = "door")]
fn door(input: &std::path::Path, out: &std::path::Path, listen: &str) -> ExitCode {
    let door = match cicada_sandbox::door::Door::open(input) {
        Ok(door) => door,
        Err(why) => {
            eprintln!("cicada-sandbox: {why}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("cicada-sandbox: cannot start the runtime: {error}");
            return ExitCode::from(6);
        }
    };
    runtime.block_on(async {
        let listeners = match bind(listen).await {
            Ok(listeners) => listeners,
            Err(why) => {
                eprintln!("cicada-sandbox: cannot listen on {listen}: {why}");
                return ExitCode::from(2);
            }
        };
        let stop = match stop_signal() {
            Ok(stop) => stop,
            Err(error) => {
                eprintln!("cicada-sandbox: cannot handle SIGTERM: {error}");
                return ExitCode::from(6);
            }
        };
        match cicada_sandbox::door::serve_all(door, listeners, out.to_path_buf(), stop).await {
            Ok(_) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("cicada-sandbox: {error}");
                ExitCode::from(match error {
                    cicada_sandbox::door::ServeError::Output { .. } => 2,
                    cicada_sandbox::door::ServeError::FinalWrite { .. } => 1,
                    _ => 6,
                })
            }
        }
    })
}

/// Resolves `listen`, an address or a host name with its port, once, and binds every address it gives: on a network
/// with IPv6 a name can give two. A name that gives none, or an address that cannot be bound, is the error.
#[cfg(feature = "door")]
async fn bind(listen: &str) -> Result<Vec<tokio::net::TcpListener>, String> {
    let mut addresses: Vec<std::net::SocketAddr> = Vec::new();
    for address in tokio::net::lookup_host(listen).await.map_err(|error| error.to_string())? {
        // A name may give the same address twice, as a hosts file with two lines for it.
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    if addresses.is_empty() {
        return Err("the name gives no address".to_owned());
    }
    let mut listeners = Vec::with_capacity(addresses.len());
    for address in addresses {
        let listener = tokio::net::TcpListener::bind(address).await.map_err(|error| format!("{address}: {error}"))?;
        listeners.push(listener);
    }
    Ok(listeners)
}

/// A future that resolves on SIGTERM (Ctrl-C off Unix).
#[cfg(feature = "door")]
fn stop_signal() -> std::io::Result<impl std::future::Future<Output = ()> + Send + 'static> {
    #[cfg(unix)]
    {
        let mut terms = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        Ok(async move {
            terms.recv().await;
        })
    }
    #[cfg(not(unix))]
    Ok(async {
        let _ = tokio::signal::ctrl_c().await;
    })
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
