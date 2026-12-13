//! Example 23 — the list of flow runs.
//!
//! A run that fails for good tells no watcher and leaves no dead letter: only its own state says it. The ready-made
//! projection [`FlowRuns`](cicada_actors::FlowRuns), `cicada.flow-runs`, lists the runs of the flows a host names, one
//! row per run with its type, status, failure, start, end, open wait, parent and labels, so failed builds are one read
//! away and the host writes no code for it. Here a build flow, `ci.build`, compiles a commit; a commit that does not
//! compile fails the run for good. The host reads the failed runs, newest first, with
//! [`ActorSystem::rows`](cicada::ActorSystem::rows) (see `tests/flow_runs.rs`); an operator reads them with
//! `cicada get rows cicada.flow-runs --filter status=failed`.
//!
//! A binary of the app layer hosts the flow and declares the list of its runs:
//!
//! ```no_run
//! # use cicada_actors::{FlowActor, FlowRuns};
//! # use cicada_examples::flow_runs::{BuildFlow, Compiler};
//! # fn app<C: Compiler>(compiler: C) -> cicada_app::App {
//! cicada_app::App::new()
//!     .host(FlowActor::new(BuildFlow { compiler }))
//!     .project(FlowRuns::new().flow::<BuildFlow<C>>())
//! # }
//! ```

use std::future::Future;

use cicada::prelude::*;
use cicada_actors::{Flow, FlowRun, Step};
use serde::{Deserialize, Serialize};

/// The compiler the build calls.
pub trait Compiler: Send + Sync + 'static {
    /// Compiles `commit` and returns the artifact's name, or why the commit does not compile.
    fn compile(&self, commit: &str, idempotency_key: &str) -> impl Future<Output = Result<String, String>> + Send;
}

/// The input of a build run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildInput {
    /// The commit to build.
    pub commit: String,
}

/// The build flow, `ci.build`, calling `compiler`.
pub struct BuildFlow<C> {
    /// The compiler.
    pub compiler: C,
}

/// The build run of `commit`, `ci.build/<commit>`.
pub fn build<C: Compiler>(commit: &str) -> FlowRun<BuildFlow<C>> {
    FlowRun::named(commit)
}

impl<C: Compiler> Flow for BuildFlow<C> {
    const TYPE: &'static str = "ci.build";
    type Input = BuildInput;
    /// The artifact's name.
    type Output = String;

    async fn run(&self, step: &mut Step, input: BuildInput) -> Result<String, HandlerError> {
        let (compiler, commit) = (&self.compiler, input.commit.as_str());
        step.run("compile", |key| async move {
            // A commit that does not compile fails the same way on every attempt: the run fails for good.
            compiler.compile(commit, &key).await.map_err(|why| HandlerError::permanent(format!("{commit}: {why}")))
        })
        .await
    }
}
