//! `cicada-server`, the stock server (ADR 0108): a node for teams that write no Rust. It hosts the ready-made actors
//! that need no type of a host's, the container job `cicada.container` and, with a catalog, the agent runs. It keeps the
//! lists of flow runs and of container jobs, and serves the actor API with the routes of both and those of the agent
//! runs, also of the runs that a runner hosts. Everything else runs in workers over HTTP, which register their own
//! types. `docs/guide/server.md` is its guide, `docs/reference/server.md` its generated help.

mod agents;
mod guard;
mod outputs;
#[cfg(test)]
mod reference;
mod settings;

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::Arc;

use cicada::{ActorApi, ActorRef};
use cicada_actors::{
    BatcherActor, DeadLettersActor, DebouncerActor, EventActor, FlowRuns, HeartbeatWatchActor, JobGraphActor,
    PermitsActor, PlacementActor, RateLimiterActor, SchedulerActor, SupervisorActor, TopicActor, flow_routes,
};
use cicada_app::{App, Env, node_command, node_store, node_types};
use cicada_containers::{
    ArchiveSettings, Container, ContainerActor, ContainerJobs, ContainerRoutes, ContainerRuntime, DockerRuntime,
    GenericJob, LogArchiver,
};

use crate::agents::Agents;
use crate::outputs::{Kept, Outputs, archive, probe};
use crate::settings::{AUTH_HELP, NODE_HELP, Settings, tokens};

fn main() -> ExitCode {
    guard::hide_caught_panics();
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
    let (settings, agents, outputs) = if node_command(args) {
        let agents = Agents::from_env(env)?;
        if let (None, Some(types)) = (&agents, node_types(args, env)) {
            agents::need_catalog(&types)?;
        }
        let outputs = Outputs::from_env(env, node_store(args, env), agents.is_some())?;
        (Settings::from_env(env), agents, outputs)
    } else {
        Default::default()
    };
    let (every_image, prefix) = (settings.images.is_none(), settings.prefix());
    let docker: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::new());
    let mut containers = ContainerActor::generic(Arc::clone(&docker), settings.containers()?);
    if let Some(images) = settings.images {
        containers = containers.images(images).map_err(|e| format!("CICADA_CONTAINER_IMAGES: {e}"))?;
    }
    // Last, as it can remove files.
    let outputs = outputs.prepare(&agents::prefix(&prefix), probe)?;
    let agents = agents.map(|agents| agents.runs(Arc::clone(&docker), &prefix, outputs.kept.as_ref())).transpose()?;
    if let Some(kept) = &outputs.kept {
        containers = containers.with_store(kept.store());
    }
    let mut container_routes = ContainerRoutes::new(Arc::clone(&docker)).actor(&containers);
    if let Some(kept) = &outputs.kept {
        // Also for the types that only a worker over HTTP hosts, such as the agent runs of a runner.
        container_routes = container_routes.outputs(kept.store());
    }
    if let Some(agents) = &agents {
        container_routes = agents.add_containers(container_routes);
    }
    let run_routes = agents::routes(agents.as_ref(), &prefix, outputs.kept.as_ref())?;
    let (kept, expiring) = (outputs.kept.clone(), outputs.expiring.clone());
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
        .routes(move |system| run_routes.build(system))
        .on_start(move |api| async move {
            if let Some(warning) = &outputs.warning {
                tracing::warn!("{warning}");
            }
            if let Some(expiring) = &outputs.expiring {
                expiring.log_removed(outputs.removed);
            }
            outputs.check().await?;
            if hosts(&*api, Container::<GenericJob>::TYPE) {
                if every_image {
                    tracing::info!(
                        "Containers of every image may run here; CICADA_CONTAINER_IMAGES names the ones that may"
                    );
                }
                match &outputs.kept {
                    Some(kept) => tracing::info!("The logs and files of containers are kept: {kept}"),
                    None => tracing::info!("No logs and files of containers are kept; CICADA_OUTPUTS says where to"),
                }
            }
            Ok(())
        });
    if let Some(expiring) = expiring {
        let prefix = prefix.clone();
        app = app.task("expire-container-outputs", |api, stopping| async move {
            // A worker over HTTP removes nothing: `Outputs::from_env`.
            let Some(node) = api.store_node() else { return Ok(()) };
            tokio::select! {
                () = stopping.wait() => {}
                () = expiring.expire(node, prefix) => {}
            }
            Ok(())
        });
    }
    if let Some(kept) = kept {
        app = archive_logs(app, &kept, Arc::clone(&docker), prefix)?;
    }
    if let Some(agents) = agents {
        app = agents.host(app, docker);
    }
    // Only when a token is set: without one the operator may run `serve --no-auth`, which `App` refuses with tokens.
    if settings::has_tokens(env) {
        let env = env.clone();
        app = app.tokens_with(move || tokens(&env));
    }
    Ok(app)
}

/// Whether this node or worker runs the actors of the type `name`.
fn hosts(api: &dyn ActorApi, name: &str) -> bool {
    api.hosted_types().iter().any(|t| t.as_str() == name)
}

/// Adds the task that copies the logs of the running containers with the name `prefix` into `kept`.
fn archive_logs(app: App, kept: &Kept, docker: Arc<dyn ContainerRuntime>, prefix: String) -> Result<App, String> {
    let archiver = LogArchiver::new(Arc::clone(&docker), kept.store(), &*prefix, ArchiveSettings::new())
        .map_err(|e| format!("CICADA_CONTAINER_PREFIX: {e}"))?;
    Ok(app.task("archive-container-logs", move |api, stopping| async move {
        // The containers of a node that does not run the job are on the Docker of another one, which copies them.
        if !hosts(&*api, Container::<GenericJob>::TYPE) {
            stopping.wait().await;
            return Ok(());
        }
        archive(docker, archiver, &prefix, stopping.wait()).await
    }))
}
