//! The program of `examples/one-line` with one dependency line per crate, and types without the macros. New projects take
//! the one line; this shows that the lines of an older one still build and fit together.

use cicada::prelude::*;
use cicada_actors::{Flow, FlowActor, Step};
use cicada_app::App;
use cicada_containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Counter {
    id: String,
}

impl ActorRef for Counter {
    const TYPE: &'static str = "counter";
    type Message = CounterMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CounterMsg {
    Add { amount: i64 },
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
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

struct Builds;

impl Flow for Builds {
    const TYPE: &'static str = "builds";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, image: String) -> Result<String, HandlerError> {
        let end = step.container("build", Run::image(image).cmd(["echo", "done"])).await?;
        Ok(end.into_success()?.logs)
    }
}

fn app() -> App {
    let settings = ContainerSettings::new("crate-per-line-").expect("a valid prefix");
    App::new()
        .host(CounterActor)
        .host(FlowActor::new(Builds))
        .host(ContainerActor::generic(DockerRuntime::new(), settings))
}

fn main() -> std::process::ExitCode {
    app().run()
}

#[cfg(test)]
mod tests {
    use cicada_test::TestActors;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_crates_of_the_old_lines_fit_together() {
        let test = TestActors::builder().with(|node| node.host(CounterActor)).build().await.unwrap();
        let counter = Counter { id: "a".into() };
        test.system().create(&counter, &CounterState { total: 0 }).await.unwrap();
        test.system().send(&counter, CounterMsg::Add { amount: 5 }).await.unwrap();
        test.run_until_idle().await;
        assert_eq!(test.state::<_, CounterState>(&counter).await.total, 5);
        let _program = app();
    }
}
