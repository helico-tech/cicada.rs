//! A counter, a flow and a container job in one program, whose only dependency is `cicada`.
//!
//! ```sh
//! cargo run -p cicada-one-line -- dev
//! # In another terminal:
//! cargo run -p cicada-one-line -- send counter/a --type Add --payload '{"amount":5}' --create --wait
//! cargo run -p cicada-one-line -- run builds/a --input '{"name":"a","image":"alpine:3"}' --wait   # needs Docker
//! ```

use cicada::actors::{Flow, FlowActor, Step};
use cicada::app::App;
use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
use cicada::prelude::*;

#[cicada::actor_ref(type = "counter", message = CounterMsg)]
struct Counter {
    id: String,
}

#[cicada::message]
enum CounterMsg {
    Add { amount: i64 },
}

#[cicada::state]
struct CounterState {
    #[serde(default)]
    total: i64,
}

struct CounterActor;

impl Actor for CounterActor {
    type Ref = Counter;
    type State = CounterState;

    async fn handle(&self, turn: &mut Turn<Self>, message: CounterMsg) -> HandlerResult {
        match message {
            CounterMsg::Add { amount } => turn.state_mut().total += amount,
        }
        Ok(())
    }
}

/// What to build: in a container of `image`, or without one.
#[cicada::state]
#[derive(Clone)]
struct Order {
    name: String,
    image: Option<String>,
}

struct Builds;

impl Flow for Builds {
    const TYPE: &'static str = "builds";
    type Input = Order;
    type Output = String;

    async fn run(&self, step: &mut Step, order: Order) -> Result<String, HandlerError> {
        let Some(image) = order.image else {
            return Ok(format!("{} needs no build", order.name));
        };
        let end = step.container("build", Run::image(image).cmd(["echo", &order.name])).await?;
        Ok(format!("{} is built: {}", order.name, end.into_success()?.logs))
    }
}

fn main() -> std::process::ExitCode {
    let settings = ContainerSettings::new("one-line-").expect("a valid prefix");
    App::new()
        .host(CounterActor)
        .host(FlowActor::new(Builds))
        .host(ContainerActor::generic(DockerRuntime::new(), settings))
        .project(cicada::actors::FlowRuns)
        .routes(cicada::actors::flow_routes)
        .run()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cicada::actors::{FlowOutcome, FlowRun};
    use cicada::containers::{ContainerRuntime, ContainerStatus, FakeRuntime, Label, PREFIX_LABEL};
    use cicada::test::TestActors;

    use super::*;

    /// The flow and the container job on virtual time, with the features `test` and nothing but `tokio` beside them.
    #[tokio::test(start_paused = true)]
    async fn a_flow_runs_a_container() {
        let docker = FakeRuntime::new();
        let job = ContainerActor::generic(docker.clone(), ContainerSettings::new("job-").unwrap());
        let builder = TestActors::builder().with(|node| node.host(job).host(FlowActor::new(Builds)));
        let test = builder.build().await.unwrap();

        let order = Order { name: "app".into(), image: Some("alpine:3".into()) };
        let run = FlowRun::<Builds>::named("a").start(test.system(), order).await.unwrap();
        test.run_until_idle().await;
        let running = docker.list(&Label::new(PREFIX_LABEL, "job-")).await.unwrap();
        docker.exit_with(&running[0].name, ContainerStatus::Exited { code: 0 });
        test.advance_time_by(Duration::from_secs(3)).await;

        let end = run.result(Duration::from_secs(1)).await.unwrap();
        let FlowOutcome::FlowDone { output, .. } = end else { panic!("{end:?}") };
        assert!(output.starts_with("app is built: "), "{output}");
    }
}
