//! Agent runs in the stock server (ADR 0148), in the split of `docs/guide/server.md`: a node (`serve --types none`)
//! without the Docker socket, and a runner (`worker --server`) with it, the catalog and one folder for logs and files
//! that both have. A program with a token of `calls=cicada.agent-run` starts `command` runs on the image of
//! `images/agent/Dockerfile`. Everything is named `cicada-rs-e2e-agent-stock-*` and the volumes have the suite's label,
//! so the teardown of the suite removes what the class leaves. A TypeScript program (`e2e/typescript/agent-run.ts`, run
//! by the host's `node`) is such an app, and the node restarts while it follows a run.

use std::collections::BTreeSet;
use std::process::Stdio;
use std::time::Duration;

use cicada::ActorAddress;
use cicada::api::containers::{ContainerJobStatus, ContainerLogSource, ContainerSummaryView};
use cicada_agents::{RunEnd, RunOutcome};
use cicada_client::{ContainerLogQuery, ContainersQuery};
use cicada_e2e::cluster::{Node, eventually};
use cicada_e2e::docker::{AGENT_IMAGES, docker, docker_blocking, root, stock};
use cicada_e2e::{CONTAINER_LABEL, Class, agent_networks, save_logs, step};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::secs;

const NODE: &str = "cicada-rs-e2e-agent-stock-node";
const RUNNER: &str = "cicada-rs-e2e-agent-stock-runner";
const NETWORK: &str = "cicada-rs-e2e-agent-stock-net";
/// The store of the node, and the folder that the node and the runner share.
const VOLUMES: [&str; 2] = ["cicada-rs-e2e-agent-stock-data", "cicada-rs-e2e-agent-stock-outputs"];
const PREFIX: &str = "cicada-rs-e2e-agent-stock-";
/// The start of the names of the containers of the runs, and of their networks.
const RUNS: &str = "cicada-rs-e2e-agent-stock-agent-";

const OPERATOR_TOKEN: &str = "e2e-agents-operator-token-0123456789abcdef";
const RUNNER_TOKEN: &str = "e2e-agents-runner-token-0123456789abcdef";
const APP_TOKEN: &str = "e2e-agents-app-token-0123456789abcdef";

pub fn class() -> Class {
    Class {
        before_all: Some(step!(start).1),
        after_all: Some(step!(stop).1),
        ..Class::new(
            "StockAgentRunsDockerTest",
            vec![
                step!(the_node_shows_the_log_of_a_run_while_it_goes_on),
                step!(a_typescript_program_follows_stops_and_reads_runs),
                step!(a_kill_of_the_runner_and_the_node_gives_one_container_and_one_end),
            ],
        )
    }
}

/// `docker` with `args`, which must succeed.
async fn ok(args: &[&str]) -> String {
    docker(args, secs(60), true).await.unwrap().text.trim().to_owned()
}

async fn start() {
    remove();
    ok(&["network", "create", NETWORK]).await;
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    for volume in VOLUMES {
        ok(&["volume", "create", "--label", &label, volume]).await;
    }
    let [data, outputs] = [format!("{}:/data", VOLUMES[0]), format!("{}:/srv/outputs", VOLUMES[1])];
    let tokens = format!("CICADA_WORKER_TOKEN=runner:{RUNNER_TOKEN}, app:{APP_TOKEN} calls=cicada.agent-run");
    let operator = format!("CICADA_OPERATOR_TOKEN={OPERATOR_TOKEN}");
    // Root in both containers, as the socket's group differs per machine and both write to the shared folder.
    let prefix = format!("CICADA_CONTAINER_PREFIX={PREFIX}");
    let common =
        ["--user", "root", "--network", NETWORK, "-v", &outputs, "-e", "CICADA_OUTPUTS=/srv/outputs", "-e", &prefix];
    // A port of its own, as the program of a step keeps its URL while the node restarts.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = format!("127.0.0.1:{}:8080", listener.local_addr().unwrap().port());
    drop(listener);
    let node = ["create", "--name", NODE, "-p", &port, "-v", &data, "-e", &tokens, "-e", &operator];
    ok(&[&node[..], &common, &[stock::IMAGE, "serve", "--types", "none"]].concat()).await;

    let token = format!("CICADA_TOKEN={RUNNER_TOKEN}");
    let runner = ["create", "--name", RUNNER, "--no-healthcheck", "-v", "/var/run/docker.sock:/var/run/docker.sock"];
    let env = ["-e", &token, "-e", "CICADA_AGENTS=/agents.toml"];
    let server = format!("http://{NODE}:8080");
    ok(&[&runner[..], &env, &common, &[stock::IMAGE, "worker", "--server", &server]].concat()).await;
    let catalog = format!(
        r#"
        [images.command]
        reference = "{}"
        pull = "never"
        [limits]
        default = {{ time = "PT2M", cpuMillis = 1000, memoryBytes = 268435456, outputBytes = 1048576 }}
        max = {{ time = "PT2M", cpuMillis = 1000, memoryBytes = 268435456, outputBytes = 1048576 }}
        "#,
        AGENT_IMAGES[0].1
    );
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("agents.toml");
    std::fs::write(&file, catalog).unwrap();
    ok(&["cp", file.to_str().unwrap(), &format!("{RUNNER}:/agents.toml")]).await;

    ok(&["start", NODE]).await;
    healthy().await;
    ok(&["start", RUNNER]).await;
    let operator = node_with(OPERATOR_TOKEN).await;
    eventually("the runner registered the agent runs", secs(60), async || {
        let types = operator.client.types().await?;
        Ok(types.iter().any(|t| t.name.as_str() == "cicada.agent-run").then_some(()))
    })
    .await;
}

fn remove() {
    docker_blocking(&["rm", "-f", "-v", NODE, RUNNER]);
    for container in stock::containers(RUNS) {
        docker_blocking(&["rm", "-f", "-v", &container]);
    }
    for network in agent_networks().iter().filter(|name| name.starts_with(PREFIX)) {
        docker_blocking(&["network", "rm", "-f", network]);
    }
    docker_blocking(&[&["volume", "rm", "-f"][..], &VOLUMES].concat());
}

async fn stop() {
    for container in [NODE, RUNNER] {
        save_logs(container, &docker_blocking(&["logs", "--timestamps", container]).text);
    }
    remove();
}

/// The node with `token`, on the port that Docker gave it at its last start.
async fn node_with(token: &str) -> Node {
    let address = ok(&["port", NODE, "8080"]).await;
    let port = address.strip_prefix("127.0.0.1:").unwrap_or_else(|| panic!("open to this machine only: {address}"));
    Node::new(NODE, port.parse().unwrap(), false, Some(token))
}

async fn healthy() {
    eventually("the node answers", secs(60), async || {
        Ok(node_with(OPERATOR_TOKEN).await.healthy().await.then_some(()))
    })
    .await;
}

/// Starts the run `key` as the app does: a program that prints `tick 1` and so on, one each second for `seconds`.
async fn start_run(key: &str, seconds: u32) -> ActorAddress {
    let run = ActorAddress::parse(&format!("cicada.agent-run/{key}")).unwrap();
    let script = format!("for i in $(seq 1 {seconds}); do echo tick $i; sleep 1; done; echo ended > /out/report.txt");
    let spec = json!({"harness": {"kind": "command", "argv": ["sh", "-c", script]}, "image": "command", "prompt": ""});
    let app = node_with(APP_TOKEN).await;
    app.client.start_run(&run, json!({"author": {"id": "app"}, "spec": spec})).await.unwrap();
    run
}

/// The container job of `run`, once the runner has made its container.
async fn job_of(operator: &Node, run: &ActorAddress) -> ContainerSummaryView {
    eventually("the container of the run is in the list", secs(60), async || {
        let mut jobs = jobs_of(operator, run).await?;
        Ok(jobs.pop().filter(|job| job.status == ContainerJobStatus::Running))
    })
    .await
}

async fn jobs_of(operator: &Node, run: &ActorAddress) -> anyhow::Result<Vec<ContainerSummaryView>> {
    let page = operator.client.list_containers(&ContainersQuery::new()).await?;
    Ok(page.items.into_iter().filter(|job| job.parent.as_ref() == Some(run)).collect())
}

/// The ticks in the log of `job` that the node has, in order. It has no Docker, so they are from the shared folder.
async fn ticks(operator: &Node, job: &ActorAddress) -> anyhow::Result<Vec<u32>> {
    let Some(page) = operator.client.read_container_log(job, &ContainerLogQuery::new().limit(1_000)).await? else {
        return Ok(Vec::new());
    };
    if !page.items.is_empty() {
        assert_eq!(page.source, ContainerLogSource::Store);
    }
    // The runner writes each line of the program as an event, a line of JSON.
    let text = page.items.iter().map(|line| line.text.as_str()).collect::<String>();
    let after = text.split("tick ").skip(1);
    Ok(after.filter_map(|text| text.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect())
}

/// The end of `run`, as the app reads it.
async fn end_of(run: &ActorAddress) -> RunEnd {
    let app = node_with(APP_TOKEN).await;
    let output = eventually("the run is done", secs(120), async || {
        let view = app.client.get_run(run).await?.expect("the run");
        assert_eq!(view.failure, None);
        Ok(view.output)
    })
    .await;
    serde_json::from_value(output).unwrap()
}

/// The runner, a process of its own over HTTP, stores the log of a run while it goes on, and the node reads it there.
async fn the_node_shows_the_log_of_a_run_while_it_goes_on() {
    let operator = node_with(OPERATOR_TOKEN).await;
    let run = start_run("grows", 15).await;
    let job = job_of(&operator, &run).await.address;
    let mut seen = BTreeSet::new();
    eventually("the stored log grows", secs(30), async || {
        let ticks = ticks(&operator, &job).await?;
        let running = jobs_of(&operator, &run).await?[0].status == ContainerJobStatus::Running;
        if running && !ticks.is_empty() {
            seen.insert(ticks.len());
        }
        Ok((seen.len() >= 3).then_some(()))
    })
    .await;
    let app = node_with(APP_TOKEN).await;
    assert_eq!(app.client.get_run(&run).await.unwrap().unwrap().output, None, "the run goes on");

    let end = end_of(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    assert_eq!(ticks(&operator, &job).await.unwrap(), (1..=15).collect::<Vec<_>>());
    let report = operator.client.download_container_file(&job, "/out/report.txt").await.unwrap().expect("the file");
    assert_eq!(report.bytes().await.unwrap(), b"ended\n");
    let refused = app.client.read_container_log(&job, &ContainerLogQuery::new()).await.unwrap_err();
    assert_eq!(refused.status(), Some(403), "{refused:?}");
}

/// Both processes are killed while the program runs. After the start of both the run goes on with its container.
async fn a_kill_of_the_runner_and_the_node_gives_one_container_and_one_end() {
    let operator = node_with(OPERATOR_TOKEN).await;
    let run = start_run("killed", 25).await;
    let job = job_of(&operator, &run).await.address;
    eventually("the program runs", secs(30), async || Ok((ticks(&operator, &job).await?.len() >= 2).then_some(())))
        .await;
    let of_the_run = stock::containers(RUNS);
    assert_eq!(of_the_run.len(), 1, "{of_the_run:?}");
    let id = ok(&["inspect", "-f", "{{.Id}}", &of_the_run[0]]).await;

    ok(&["kill", "-s", "KILL", RUNNER, NODE]).await;
    ok(&["start", NODE]).await;
    healthy().await;
    ok(&["start", RUNNER]).await;
    assert_eq!(ok(&["inspect", "-f", "{{.Id}} {{.State.Running}}", &of_the_run[0]]).await, format!("{id} true"));

    let end = end_of(&run).await;
    assert_eq!(end.outcome, RunOutcome::Completed, "{end:?}");
    let operator = node_with(OPERATOR_TOKEN).await;
    let jobs = jobs_of(&operator, &run).await.unwrap();
    assert_eq!(jobs.len(), 1, "one container: {jobs:?}");
    assert_eq!((&jobs[0].address, jobs[0].code), (&job, Some(0)));
    // Each tick once: the program ran once, and no line was lost or stored twice.
    assert_eq!(ticks(&operator, &job).await.unwrap(), (1..=25).collect::<Vec<_>>());
    let view = operator.client.get_run(&run).await.unwrap().unwrap();
    assert_eq!((view.retries, view.ended_at.is_some()), (0, true), "{view:?}");
    eventually("no container and no network of a run is left", secs(30), async || {
        let networks = agent_networks().iter().any(|name| name.starts_with(RUNS));
        Ok((stock::containers(RUNS).is_empty() && !networks).then_some(()))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(end_of(&run).await, end, "the end stays as it is");
}

/// An app in TypeScript, with the token of `calls=cicada.agent-run` alone, starts a run and follows its transcript
/// while it goes on, through a restart of the node. It stops a second run, and reads both ends and a file.
async fn a_typescript_program_follows_stops_and_reads_runs() {
    let operator = node_with(OPERATOR_TOKEN).await;
    let app = node_with(APP_TOKEN).await;
    let server = format!("http://127.0.0.1:{}", app.port);
    let mut child = tokio::process::Command::new("node")
        .args(["e2e/typescript/agent-run.ts", "ts"])
        .current_dir(root())
        .env("CICADA_SERVER", &server)
        .env("CICADA_TOKEN", APP_TOKEN)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .expect("`node` (version 26 or later) runs e2e/typescript/agent-run.ts");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut printed = Vec::new();
    let (mut restarted, mut seen_while_running) = (false, false);
    while let Some(line) =
        tokio::time::timeout(secs(180), lines.next_line()).await.expect("the program goes on").unwrap()
    {
        println!("typescript: {line}");
        let events = printed.iter().filter(|line: &&String| line.starts_with("event ")).count();
        if line.starts_with("event ") && !seen_while_running {
            let run = ActorAddress::parse("cicada.agent-run/ts-follow").unwrap();
            assert_eq!(app.client.get_run(&run).await.unwrap().unwrap().output, None, "the first event comes early");
            seen_while_running = true;
        }
        if events >= 3 && !restarted {
            restarted = true;
            ok(&["restart", NODE]).await;
            healthy().await;
        }
        printed.push(line);
    }
    let status = child.wait().await.unwrap();
    assert!(status.success(), "{status}: {printed:?}");
    assert!(restarted, "the run was over before the node restarted: {printed:?}");

    // Each event once and in order, the ticks of the program among them, and the end of the run last.
    let events: Vec<(u64, &str)> = printed
        .iter()
        .filter_map(|line| line.strip_prefix("event ")?.split_once(' '))
        .map(|(seq, kind)| (seq.parse().unwrap(), kind))
        .collect();
    assert!(events.windows(2).all(|pair| pair[0].0 < pair[1].0), "{events:?}");
    assert_eq!(events.first().map(|event| event.1), Some("started"), "{events:?}");
    assert_eq!(events.last().map(|event| event.1), Some("ended"), "{events:?}");
    assert_eq!(events.iter().filter(|event| event.1 == "progress").count(), 15, "a line for each tick: {events:?}");
    assert!(printed.contains(&"end {\"cut\":false}".to_owned()), "{printed:?}");
    assert!(printed.contains(&"outcomes completed stopped".to_owned()), "{printed:?}");
    let files = printed.iter().find_map(|line| line.strip_prefix("files ")).expect("the files");
    assert!(files.starts_with("true ") && files.contains("report.txt"), "{printed:?}");
    assert!(printed.contains(&"report \"ended\\n\"".to_owned()), "{printed:?}");
    assert!(printed.contains(&"missing null".to_owned()), "{printed:?}");
    let jobs = jobs_of(&operator, &ActorAddress::parse("cicada.agent-run/ts-halt").unwrap()).await.unwrap();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
}
