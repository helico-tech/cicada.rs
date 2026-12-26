//! The quickstart: an actor, a flow of three steps, a sleep and a container, in one file.
//!
//! ```sh
//! cargo run -p cicada-examples --example quickstart -- dev
//! # In another terminal:
//! cargo run -p cicada-examples --example quickstart -- send greeter/all --type Greet --payload '{"name":"Ann"}' --wait
//! cargo run -p cicada-examples --example quickstart -- run welcome/ann --input '{"name":"Ann"}' --wait   # needs Docker
//! ```
//!
//! [The tutorial](../../docs/tutorial.md) builds this file step by step.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cicada::actors::{Flow, FlowActor, FlowRuns, Step};
use cicada::app::App;
use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
use cicada::prelude::*;

#[cicada::actor_ref(type = "greeter", message = GreeterMsg)]
struct Greeter {
    id: String,
}

#[cicada::message]
enum GreeterMsg {
    Greet { name: String },
}

#[cicada::state]
#[derive(Default)]
struct GreeterState {
    #[serde(default)]
    greeted: u64,
    #[serde(default)]
    last: Option<String>,
}

struct GreeterActor;

impl Actor for GreeterActor {
    type Ref = Greeter;
    type State = GreeterState;

    fn create_on_send() -> Option<GreeterState> {
        Some(GreeterState::default())
    }

    async fn handle(&self, turn: &mut Turn<Self>, message: GreeterMsg) -> HandlerResult {
        match message {
            GreeterMsg::Greet { name } => {
                turn.state_mut().greeted += 1;
                turn.state_mut().last = Some(name);
            }
        }
        Ok(())
    }
}

/// Who to welcome.
#[cicada::state]
#[derive(Clone)]
struct Guest {
    name: String,
}

/// A welcome: a greeting, a message to the greeter, a sleep and a container that shouts the greeting.
#[derive(Default)]
struct Welcome {
    /// The first call of the greeting fails, as a service that is down for a moment.
    failed_once: AtomicBool,
}

impl Flow for Welcome {
    const TYPE: &'static str = "welcome";
    type Input = Guest;
    type Output = String;

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, Duration::from_secs(1))
    }

    async fn run(&self, step: &mut Step, guest: Guest) -> Result<String, HandlerError> {
        let greeting: String = step
            .run("greeting", |_key| async {
                if !self.failed_once.swap(true, Ordering::SeqCst) {
                    return Err("the greeting service is down".to_owned());
                }
                Ok(format!("Welcome, {}!", guest.name))
            })
            .await?;
        step.send("greet", &Greeter { id: "all".into() }, GreeterMsg::Greet { name: guest.name }).await?;
        step.sleep("pause", Duration::from_secs(2)).await?;
        let script = r#"echo "$GREETING" | tr a-z A-Z"#;
        let shout = Run::image("busybox:1.37.0").env("GREETING", &greeting).cmd(["sh", "-c", script]);
        let end = step.container("shout", shout).await?;
        Ok(end.into_success()?.logs.trim().to_owned())
    }
}

fn main() -> std::process::ExitCode {
    let settings = ContainerSettings::new("quickstart-").expect("a valid prefix");
    App::new()
        .host(GreeterActor)
        .host(FlowActor::new(Welcome::default()))
        .host(ContainerActor::generic(DockerRuntime::new(), settings))
        .project(FlowRuns)
        .routes(cicada::actors::flow_routes)
        .run()
}

#[cfg(test)]
mod tests {
    use cicada::actors::{FlowOutcome, FlowRun};
    use cicada::containers::{ContainerRuntime, ContainerStatus, FakeRuntime, Label, PREFIX_LABEL};
    use cicada::test::TestActors;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_greeter_counts_its_greetings() {
        let test = TestActors::builder().with(|node| node.host(GreeterActor)).build().await.unwrap();
        let all = Greeter { id: "all".into() };
        test.send(&all, GreeterMsg::Greet { name: "Ann".into() }).await;
        test.run_until_idle().await;
        let state = test.state::<_, GreeterState>(&all).await;
        assert_eq!((state.greeted, state.last.as_deref()), (1, Some("Ann")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_welcome_retries_greets_sleeps_and_shouts() {
        let docker = FakeRuntime::new();
        let job = ContainerActor::generic(docker.clone(), ContainerSettings::new("job-").unwrap());
        let test = TestActors::builder()
            .with(|node| node.host(GreeterActor).host(FlowActor::new(Welcome::default())).host(job))
            .build()
            .await
            .unwrap();
        let run = FlowRun::<Welcome>::named("ann").start(test.system(), Guest { name: "Ann".into() }).await.unwrap();

        // The first greeting fails; a second later it is tried again, and then the run sleeps for two seconds.
        test.advance_time_by(Duration::from_secs(4)).await;
        let started = docker.list(&Label::new(PREFIX_LABEL, "job-")).await.unwrap();
        docker.set_logs(&started[0].name, "WELCOME, ANN!");
        docker.exit_with(&started[0].name, ContainerStatus::Exited { code: 0 });
        test.advance_time_by(Duration::from_secs(3)).await;

        let end = run.result(Duration::from_secs(1)).await.unwrap();
        assert!(matches!(end, FlowOutcome::FlowDone { ref output, .. } if output == "WELCOME, ANN!"), "{end:?}");
        let all = Greeter { id: "all".into() };
        assert_eq!(test.state::<_, GreeterState>(&all).await.last.as_deref(), Some("Ann"));
    }
}
