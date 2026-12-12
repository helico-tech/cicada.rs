use std::io;

/// Why a harness could not run its program to the end. A program that ran and exited with an error is not one: its
/// exit code is in the end.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HarnessError {
    /// The program could not start; the harness emitted nothing.
    #[error("cannot start `{program}`: {source}")]
    Start {
        /// The program the harness tried to start.
        program: String,
        /// Why it could not.
        #[source]
        source: io::Error,
    },
    /// Writing the prompt to the program or reading its output failed; the program was killed.
    #[error("the program's input or output failed: {0}")]
    Io(#[from] io::Error),
    /// The event sink refused an event; the program was killed.
    #[error("the event sink failed: {0}")]
    Sink(#[source] Box<dyn std::error::Error + Send + Sync>),
}
