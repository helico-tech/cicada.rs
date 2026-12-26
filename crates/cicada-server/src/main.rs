//! `cicada-server`, the stock server (ADR 0108): a node for teams that write no Rust. It hosts the ready-made actors
//! that need no type of a host's and the container job `cicada.container`, keeps the lists of flow runs and of
//! container jobs, and serves the actor API with the routes of both. Everything else runs in workers over HTTP, which
//! register their own types. `docs/guide/server.md` is its guide, `docs/reference/server.md` its generated help.

#[cfg(test)]
mod reference;
mod settings;

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::Arc;

use cicada::ActorRef;
use cicada_actors::{
    BatcherActor, DeadLettersActor, DebouncerActor, EventActor, FlowRuns, HeartbeatWatchActor, JobGraphActor,
    PermitsActor, PlacementActor, RateLimiterActor, SchedulerActor, SupervisorActor, TopicActor, flow_routes,
};
use cicada_app::{App, Env, node_command};
use cicada_containers::{
    Container, ContainerActor, ContainerJobs, ContainerRoutes, ContainerRuntime, DockerRuntime, GenericJob,
};

use crate::settings::{AUTH_HELP, NODE_HELP, Settings, tokens};

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    let env: Env =
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
    match app(&args, &env) {
        Ok(app) => app.run(),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

/// The server for the arguments `args` of the process and its variables `env`, which only a node command reads. An
/// error names a variable that cannot be used.
fn app(args: &[OsString], env: &Env) -> Result<App, String> {
    let settings = if node_command(args) { Settings::from_env(env) } else { Settings::default() };
    let every_image = settings.images.is_none();
    let docker: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::new());
    let mut containers = ContainerActor::generic(Arc::clone(&docker), settings.containers()?);
    if let Some(images) = settings.images {
        containers = containers.images(images).map_err(|e| format!("CICADA_CONTAINER_IMAGES: {e}"))?;
    }
    let container_routes = ContainerRoutes::new(docker).actor(&containers);
    let mut app = App::new()
        .version(concat!("cicada-server ", env!("CARGO_PKG_VERSION")))
        .node_help(NODE_HELP)
        .auth_help(AUTH_HELP)
        .host(SupervisorActor)
        .host(DeadLettersActor::default())
        .host(TopicActor)
        .host(SchedulerActor)
        .host(RateLimiterActor)
        .host(DebouncerActor)
        .host(BatcherActor)
        .host(PermitsActor)
        .host(PlacementActor)
        .host(JobGraphActor)
        .host(HeartbeatWatchActor)
        .host(EventActor)
        .host(containers)
        .project(FlowRuns)
        .routes(flow_routes)
        .project(ContainerJobs)
        .routes(move |system| container_routes.build(system))
        .on_start(move |api| async move {
            let hosted = api.hosted_types().iter().any(|t| t.as_str() == Container::<GenericJob>::TYPE);
            if hosted && every_image {
                tracing::info!(
                    "Containers of every image may run here; CICADA_CONTAINER_IMAGES names the ones that may"
                );
            }
            Ok(())
        });
    // Only when a token is set: without one the operator may run `serve --no-auth`, which `App` refuses with tokens.
    if settings::has_tokens(env) {
        let env = env.clone();
        app = app.tokens_with(move || tokens(&env));
    }
    Ok(app)
}
