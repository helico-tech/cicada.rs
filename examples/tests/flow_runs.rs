//! Example 23: the list of flow runs; a build that fails for good is in `cicada.flow-runs` with its failure and end.

use std::time::Duration;

use cicada::runtime::ActorApi;
use cicada_actors::{FlowActor, FlowRunStatus, FlowRuns};
use cicada_examples::flow_runs::{BuildFlow, BuildInput, Compiler, build};
use cicada_test::TestActors;

/// Compiles every commit but `broken`.
struct FakeCompiler;

impl Compiler for FakeCompiler {
    async fn compile(&self, commit: &str, _idempotency_key: &str) -> Result<String, String> {
        if commit == "broken" { Err("does not compile".to_owned()) } else { Ok(format!("{commit}.tar")) }
    }
}

#[tokio::test(start_paused = true)]
async fn a_build_that_fails_for_good_is_in_the_list_of_failed_runs_newest_first() {
    let test = TestActors::builder()
        .with(|node| {
            node.host(FlowActor::new(BuildFlow { compiler: FakeCompiler }))
                .project(FlowRuns::new().flow::<BuildFlow<FakeCompiler>>())
        })
        .build()
        .await
        .unwrap();
    let api: &dyn ActorApi = test.system();
    for commit in ["a1", "broken", "b2"] {
        build::<FakeCompiler>(commit).start(api, BuildInput { commit: commit.into() }).await.unwrap();
        test.run_until_idle().await;
        test.advance_time_by(Duration::from_secs(60)).await;
    }

    let failed = test.system().rows::<FlowRuns>().filter("status", "failed").descending().page().await.unwrap();
    assert!(failed.complete);
    let sources: Vec<&str> = failed.items.iter().map(|item| item.source.as_str()).collect();
    assert_eq!(sources, ["ci.build/broken"]);
    let row = &failed.items[0].row;
    assert_eq!((row.flow_type.as_str(), row.status), ("ci.build", FlowRunStatus::Failed));
    assert!(row.failure.as_deref().is_some_and(|f| f.contains("broken: does not compile")), "{row:?}");
    assert!(row.ended_at.is_some_and(|end| end >= row.started_at), "{row:?}");

    let all = test.system().rows::<FlowRuns>().filter("type", "ci.build").descending().page().await.unwrap();
    let sources: Vec<&str> = all.items.iter().map(|item| item.source.as_str()).collect();
    assert_eq!(sources, ["ci.build/b2", "ci.build/broken", "ci.build/a1"], "newest first");
}
