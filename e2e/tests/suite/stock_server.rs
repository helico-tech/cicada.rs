//! The stock server (`crates/cicada-server`) as its users run it: the image of `images/server/Dockerfile` with the two
//! compose files next to it, under the compose project `cicada-rs-e2e-server` and on a host port that Docker picks. The
//! class removes its containers, volumes, network and image tag at its end, and the suite's teardown does it again.

use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::containers::ContainerJobStatus;
use cicada_containers::{Containers, Run};
use cicada_e2e::cluster::{Node, eventually};
use cicada_e2e::docker::{docker, stock};
use cicada_e2e::{Class, save_logs, step};

use crate::secs;

const UP: [&str; 5] = ["up", "-d", "--no-build", "--wait", "cicada"];

pub fn class() -> Class {
    Class {
        after_all: Some(step!(remove).1),
        ..Class::new(
            "StockServerDockerTest",
            vec![
                step!(it_starts_on_sqlite_with_the_docker_socket),
                step!(it_runs_a_container_and_leaves_none),
                step!(cicada_logs_follows_a_running_container_to_its_end),
                step!(a_stop_ends_with_exit_code_0),
                step!(it_starts_on_postgresql_with_a_token_and_no_socket),
            ],
        )
    }
}

async fn remove() {
    save_logs("stock-server", &stock::logs_blocking());
    stock::remove_blocking();
}

/// The running server on its host port.
async fn node(token: Option<&str>) -> Node {
    let address = stock::compose(&stock::FILES, &[], &["port", "cicada", "8080"]).await.unwrap().text;
    let port =
        address.trim().strip_prefix("127.0.0.1:").unwrap_or_else(|| panic!("open to this machine only: {address}"));
    Node::new("stock-server", port.parse().unwrap(), true, token)
}

/// `docker inspect` of the server's container.
async fn inspect(format: &str) -> String {
    let id = stock::compose(&stock::FILES, &[], &["ps", "-aq", "cicada"]).await.unwrap().text;
    docker(&["inspect", "-f", format, id.trim()], secs(60), true).await.unwrap().text.trim().to_owned()
}

async fn it_starts_on_sqlite_with_the_docker_socket() {
    // `--wait` returns once the health check of the image, `cicada-server health`, succeeds.
    stock::compose(&stock::FILES, &[], &UP).await.unwrap();
    let types = node(None).await.client.types().await.unwrap();
    assert!(types.iter().any(|t| t.name.as_str() == "cicada.container"), "{types:?}");
}

async fn it_runs_a_container_and_leaves_none() {
    let node = node(None).await;
    let run = Run::image("busybox:1.37.0").cmd(["echo", "hello"]).timeout(Duration::from_secs(120));
    let end = Containers::new(&node.client).run(run).await.unwrap();
    assert_eq!((end.code, end.logs.as_str()), (Some(0), "hello\n"), "{end:?}");
    eventually("the container is removed", secs(30), async || {
        Ok(stock::containers(stock::JOB_PREFIX).is_empty().then_some(()))
    })
    .await;
}

/// `cicada logs -f` on the image: the lines come while the container runs, and the command ends with the job.
async fn cicada_logs_follows_a_running_container_to_its_end() {
    let node = node(None).await;
    let script = "for i in $(seq 1 12); do echo line $i; sleep 1; done";
    let run = Run::image("busybox:1.37.0").cmd(["sh", "-c", script]).timeout(Duration::from_secs(120));
    let containers = Containers::new(&node.client);
    let job = ActorAddress::parse("cicada.container/e2e-logs").unwrap();
    let follow = async {
        eventually("the container runs", secs(60), async || {
            let view = node.client.get_container(&job).await?;
            Ok(view.filter(|view| view.summary.status == ContainerJobStatus::Running))
        })
        .await;
        let args = ["exec", "-T", "cicada", "cicada-server", "logs", "-f", "cicada.container/e2e-logs"];
        let printed = stock::compose(&stock::FILES, &[], &args).await.unwrap().text;
        (printed, std::time::Instant::now())
    };
    let ((printed, printed_at), end) = tokio::join!(follow, containers.run_as("e2e-logs", run));
    let lines: Vec<String> = (1..=12).map(|i| format!("line {i}")).collect();
    assert_eq!(printed.lines().collect::<Vec<_>>(), lines);
    assert_eq!(end.unwrap().code, Some(0));
    assert!(printed_at.elapsed() < Duration::from_secs(30), "the command ended with the job");
}

async fn a_stop_ends_with_exit_code_0() {
    stock::compose(&stock::FILES, &[], &["stop", "cicada"]).await.unwrap();
    assert_eq!(inspect("{{.State.ExitCode}}").await, "0");
}

async fn it_starts_on_postgresql_with_a_token_and_no_socket() {
    let token = "e2e-stock-operator-token-0123456789abcdef";
    let env = [
        ("CICADA_STORE", "postgres://cicada:cicada@postgres/cicada"),
        ("CICADA_NO_AUTH", "false"),
        ("CICADA_OPERATOR_TOKEN", token),
    ];
    let files = &stock::FILES[..1];
    let up = ["--profile", "postgres", "up", "-d", "--no-build", "--wait"];
    stock::compose(files, &env, &up).await.unwrap();
    let node = node(Some(token)).await;
    assert_eq!(node.request_as(reqwest::Method::GET, "/actors", None, None).await.unwrap().status, 401);
    assert_eq!(node.get("/actors").await.status, 200);
    assert_eq!(inspect("{{.Config.User}}").await, "cicada");
    assert!(!inspect("{{json .Mounts}}").await.contains("docker.sock"));
}
