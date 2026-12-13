//! The runner library of the agent sandbox (ADR 0097): what an agent program does as typed events, and the programs
//! that make them. It holds no Cicada runtime, as the `cicada-sandbox` binary built from it runs inside the agent's
//! container.
//!
//! - [`AgentEvent`]: one event of a run, with a `seq` from 1 without gaps, a time, the ids of its item and parent, and
//!   a kind, [`EventBody`]. A kind this version does not know is kept as it came ([`EventBody::Unknown`]). Only a
//!   `delta` is live only and never stored ([`EventBody::is_stored`]).
//! - [`EventSink`]: where a harness sends [`Draft`]s, events without number and time; a [`Sequence`] stamps them, and
//!   the [`Recorder`] keeps them in memory for tests.
//! - [`Harness`]: runs its agent program to the end in a prepared folder ([`RunContext`]), with the prompt on stdin,
//!   and emits `started` once the program runs and `ended` last. [`ClaudeCode`] maps Claude Code's `stream-json`
//!   ([`ClaudeCodeParser`]); [`Command`] runs a program and reports its output lines as `progress`.
//! - The binary `cicada-sandbox run` ([`runner`], on Unix): one run in the agent's container, from the run's file
//!   ([`RunFile`], `/in/run.json`) to how it ended ([`RunnerEnd`], `/out/end.json`, and the exit code of its
//!   [`Outcome`]).
//! - The binary `cicada-sandbox mcp` ([`mcp`]): Claude Code's local MCP server with the built-in tools
//!   `submit_result`, `report_progress` and `add_artifact`, which the runner registers as `cicada`.
//! - The binary `cicada-sandbox door` ([`door`]): the agent's route to the LLM, behind the run token, with the real
//!   key swapped in, only what the run may use let through, and the run kept to its budget; and its proxy to the hosts
//!   besides the LLM its config lists, by name, through `CONNECT`; and its MCP endpoint `/mcp` for the run's tools of
//!   the remote MCP servers its config lists, called with their credentials. Its server is behind the
//!   default feature `door`, its config ([`door::DoorFile`], `/in/door.json`) and its usage ([`door::DoorUsage`],
//!   `/out/usage.json`) are always built.
//!
//! ```
//! use cicada_sandbox::{Draft, EventBody, EventSink, Recorder, Role};
//!
//! let mut recorder = Recorder::new();
//! recorder.emit(Draft::new(EventBody::Started { program: "command".into() })).unwrap();
//! recorder.emit(Draft::new(EventBody::Message { role: Role::Assistant, text: "Done.".into() }).item("msg_1")).unwrap();
//! let seqs: Vec<u64> = recorder.events().iter().map(|event| event.seq).collect();
//! assert_eq!(seqs, [1, 2]);
//! let line = serde_json::to_string(&recorder.events()[1]).unwrap();
//! assert!(line.contains(r#""kind":"message","role":"assistant","text":"Done.","item":"msg_1""#));
//! ```

#[cfg(unix)]
mod changes;
mod claude_code;
mod command;
pub mod door;
mod error;
mod event;
mod harness;
pub mod mcp;
#[cfg(unix)]
mod ready;
mod run_file;
#[cfg(unix)]
pub mod runner;
mod schema;

pub use claude_code::{ClaudeCode, ClaudeCodeParser};
pub use command::Command;
pub use error::HarnessError;
pub use event::{AgentEvent, DeltaOf, Draft, EventBody, EventSink, Recorder, Role, Sequence, Stream, Usage};
pub use harness::{Harness, HarnessEnd, RunContext};
pub use run_file::{
    Changes, ChangesEnd, Checkout, DoorAccess, Effort, HarnessSpec, Outcome, PatchState, RunFile, RunnerEnd,
};
