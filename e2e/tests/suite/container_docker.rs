//! `DockerRuntime` of `cicada-containers` against the real daemon: the runtime info, the repeat rules, the status and error mappings,
//! `copy_in`, `make_dirs`, `copy_out`, the log pages, the log follow, the pull, the pull policies, the pull from a private registry, the sysctls, the ulimits, the OCI runtime, the hardening, the secret files, the network read, the network removal and the sweep. Everything it makes is named `cicada-rs-e2e-ctr-*` and carries
//! `CONTAINER_LABEL`; the hooks sweep that label, and the suite's teardown removes it after a panic or Ctrl-C.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use cicada::prelude::*;
use cicada::store::{SqliteOptions, Store};
use cicada_actors::{Flow, FlowActor, FlowRun, FlowStatus, Step};
use cicada_containers::{
    Container, ContainerActor, ContainerEnd, ContainerError, ContainerMsg, ContainerRuntime, ContainerSettings,
    ContainerSpec, ContainerState, ContainerStatus, ContainerSteps, CopyDir, CopyFile, CopyLimits, CopyOut,
    DockerRuntime, ErrorKind, FollowedLine, GenericJob, Label, LogCursor, LogFollow, LogLine, LogStream, Mount,
    MountKind, NetworkAttachment, NetworkInfo, NetworkRemoval, NetworkSpec, Networking, Outcome, PREFIX_LABEL, Phase,
    PullPolicy, Resource, Run, RuntimeInfo, SECRET_FILES_LOST, Tmpfs, Ulimit, VolumeSpec,
};
use cicada_e2e::cluster::eventually;
use cicada_e2e::docker::{cli, docker, docker_blocking, stock};
use cicada_e2e::{CONTAINER_LABEL, Class, step};
use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::secs;

/// An image the stack has pulled already, with GNU tools.
const IMAGE: &str = "postgres:18";
/// The image of the secret files tests, with busybox's `sh`, `dd`, `chmod` and `stat`.
const SECRETS_IMAGE: &str = "alpine:3";
/// The image of the pull, removed first when no container uses it, and of the stop test: it names no stop signal.
const PULLED: &str = "busybox:1.37.0";
/// A public image that no other test uses, removed first, so a create with the pull policy `Never` finds it missing.
const NEVER_PULLED: &str = "busybox:1.36.1";
/// A tag of [`SECRETS_IMAGE`] that exists only on this machine: Docker Hub has no `cicada-e2e-local-only`.
const LOCAL_ONLY: &str = "cicada-e2e-local-only:always";

pub fn class() -> Class {
    Class {
        before_all: Some(step!(sweep_label).1),
        after_all: Some(step!(sweep_label).1),
        ..Class::new(
            "ContainerDockerTest",
            vec![
                step!(info_gives_linux_and_the_arch_the_cli_prints),
                step!(a_repeated_create_keeps_the_first_spec),
                step!(a_container_of_another_prefix_conflicts_and_is_not_owned),
                step!(an_exited_container_is_not_run_again),
                step!(stop_ends_with_143_under_init_and_137_without),
                step!(stop_leaves_a_created_container_created),
                step!(what_is_missing_stops_and_removes_ok_and_conflicts_otherwise),
                step!(an_id_prefix_is_not_a_name),
                step!(copy_in_writes_before_start_and_conflicts_after),
                step!(copy_in_on_a_read_only_root_writes_only_to_a_mount),
                step!(make_dirs_gives_user_1000_a_folder_and_leaves_existing_ones_alone),
                step!(make_dirs_refuses_a_file_and_a_path_below_a_file_and_a_late_call),
                step!(make_dirs_on_a_read_only_root_makes_only_on_a_mount),
                step!(copy_out_collects_regular_files_and_skips_links),
                step!(copy_out_keeps_within_its_limits),
                step!(copy_out_after_the_end_reads_a_volume_and_not_a_tmpfs),
                step!(copy_out_reads_a_progress_file_whole_while_it_is_renamed),
                step!(copy_out_reads_copy_in_back_and_refuses_what_is_not_there),
                step!(log_pages_give_each_line_once_with_its_stream),
                step!(a_follower_collects_every_line_of_a_running_container_once),
                step!(a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends),
                step!(a_tail_gives_the_last_lines_and_a_cursor_to_go_on_from),
                step!(a_follow_of_a_removed_container_ends_after_its_lines),
                step!(a_follow_of_a_missing_container_conflicts_and_of_a_created_one_ends_at_once),
                step!(log_pages_of_what_has_no_lines_and_bad_page_sizes),
                step!(a_log_byte_that_is_not_utf8_is_replaced),
                step!(a_log_driver_none_is_unsupported_created_and_after_it_ran),
                step!(out_of_memory_is_failed),
                step!(a_missing_executable_fails_start_once),
                step!(an_unknown_tag_is_image_not_found),
                step!(a_missing_image_is_pulled_and_a_repeated_create_needs_none),
                step!(never_fails_on_a_missing_image_and_pulls_nothing),
                step!(always_pulls_so_a_local_only_image_fails_and_if_missing_uses_it),
                step!(sysctls_reach_the_container_and_a_refused_one_makes_nothing),
                step!(ulimits_reach_the_container_a_refused_one_makes_nothing_and_one_the_host_refuses_fails_start),
                step!(an_unknown_runtime_fails_create_and_a_malformed_one_makes_nothing),
                step!(a_public_image_is_pulled_past_a_helper_that_is_not_installed),
                step!(a_private_image_is_pulled_with_the_login_of_config_json),
                step!(a_stop_a_remove_and_a_cancel_in_the_pull_start_no_command),
                step!(a_node_lost_between_the_create_and_the_start_starts_the_container_once),
                step!(a_hardened_container_gets_its_limits_and_secret),
                step!(secret_files_reach_a_tmpfs_of_a_hardened_container),
                step!(start_of_a_container_with_secret_files_runs_it_without_any),
                step!(a_refused_secret_file_leaves_the_container_created),
                step!(a_tmpfs_the_user_cannot_write_exits_1_before_the_command),
                step!(a_broken_stream_exits_1_before_the_command),
                step!(a_container_without_its_secret_files_is_made_again),
                step!(a_start_that_is_cut_off_is_started_again),
                step!(a_silent_command_beside_a_lost_start_is_not_run_again),
                step!(a_start_that_comes_too_late_runs_no_command),
                step!(a_command_that_says_its_files_did_not_arrive_is_not_made_again),
                step!(long_running_containers_with_secret_files_start_within_10_seconds),
                step!(ensures_repeat_and_an_internal_flag_conflicts),
                step!(inspect_network_reads_flags_and_labels_and_creates_nothing),
                step!(remove_network_keeps_one_in_use_and_never_takes_an_id_prefix),
                step!(an_isolated_network_keeps_containers_from_reaching_the_host),
                step!(a_sweep_removes_in_order_and_skips_a_network_in_use),
            ],
        )
    }
}

/// The backend, on the daemon the rest of the suite reaches through the CLI: see [`connect`].
fn runtime() -> &'static DockerRuntime {
    static RUNTIME: OnceLock<DockerRuntime> = OnceLock::new();
    RUNTIME.get_or_init(connect)
}

/// A new backend from `DockerRuntime::connect()` alone, which finds the daemon through `DOCKER_HOST`, `DOCKER_CONTEXT`,
/// the local socket and the CLI's current context, so the class passes on a machine without `/var/run/docker.sock`.
/// On a machine with both a working local socket and another current context, the backend uses the socket while the
/// CLI uses the context: the suite then needs `DOCKER_CONTEXT` or `DOCKER_HOST`, which both read.
fn connect() -> DockerRuntime {
    DockerRuntime::connect().unwrap_or_else(|e| panic!("a Docker connection: {e}"))
}

/// The endpoint of the CLI's current context, for the CLI of the registry test, whose own config folder holds no
/// context; `None` when `DOCKER_HOST` is set, which the CLI reads.
fn context_host() -> Option<&'static str> {
    static HOST: OnceLock<Option<String>> = OnceLock::new();
    HOST.get_or_init(|| {
        if std::env::var_os("DOCKER_HOST").is_some() {
            return None;
        }
        let context = docker_blocking(&["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"]);
        assert!(context.ok(), "the endpoint of the current Docker context: {}", context.text);
        Some(context.text.trim().to_owned())
    })
    .as_deref()
}

fn suite_label() -> Label {
    Label::new(CONTAINER_LABEL.0, CONTAINER_LABEL.1)
}

/// `cicada-rs-e2e-ctr-<suffix>`.
fn name(suffix: &str) -> String {
    format!("cicada-rs-e2e-ctr-{suffix}")
}

/// A container `name(suffix)` of [`IMAGE`] with the suite's label that runs `script` in `sh -c`.
fn spec(suffix: &str, script: &str) -> ContainerSpec {
    let mut spec = ContainerSpec::new(name(suffix), IMAGE);
    spec.entrypoint = Some(vec!["sh".into(), "-c".into()]);
    spec.command = Some(vec![script.into()]);
    spec.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    spec
}

async fn sweep_label() {
    runtime().sweep(&suite_label()).await.unwrap();
}

async fn status(name: &str) -> ContainerStatus {
    runtime().inspect(name).await.unwrap()
}

/// Waits until the container `name` reports an end state, and returns it.
async fn ended(name: &str) -> ContainerStatus {
    eventually(&format!("{name} ends"), secs(60), async || {
        let status = runtime().inspect(name).await?;
        Ok(matches!(status, ContainerStatus::Exited { .. } | ContainerStatus::Failed { .. }).then_some(status))
    })
    .await
}

/// Waits until the logs of `name` hold `text`.
async fn logs_hold(name: &str, text: &str) -> String {
    eventually(&format!("the logs of {name} hold {text:?}"), secs(60), async || {
        let logs = runtime().logs(name, 100).await?;
        Ok(logs.contains(text).then_some(logs))
    })
    .await
}

fn kind<T: std::fmt::Debug>(result: Result<T, ContainerError>) -> ErrorKind {
    result.unwrap_err().kind
}

/// `docker inspect -f <format> <target>`, trimmed; `None` when docker fails (nothing of that name).
async fn docker_inspect(format: &str, target: &str) -> Option<String> {
    let output = docker(&["inspect", "-f", format, target], secs(60), false).await.unwrap();
    output.ok().then(|| output.text.trim().to_owned())
}

/// Scenarios: The local daemon, and The Docker daemon's id. The CLI reaches the same daemon as [`runtime`].
async fn info_gives_linux_and_the_arch_the_cli_prints() {
    let output = docker(&["version", "--format", "{{.Server.Arch}}"], secs(60), true).await.unwrap();
    let arch = output.text.trim();
    assert!(!arch.is_empty(), "docker version prints the server's Arch");
    let output = docker(&["info", "--format", "{{.ID}}"], secs(60), true).await.unwrap();
    let id = output.text.trim();
    assert!(!id.is_empty(), "docker info prints the daemon's ID");
    assert_eq!(runtime().info().await.unwrap(), RuntimeInfo::new(arch, "linux").with_id(id));
}

async fn a_repeated_create_keeps_the_first_spec() {
    let first = spec("repeat", "echo first");
    runtime().create(&first).await.unwrap();
    let mut second = spec("repeat", "echo second");
    second.image = PULLED.into();
    runtime().create(&second).await.unwrap();
    assert_eq!(
        docker_inspect("{{.Config.Image}} {{json .Config.Cmd}}", &first.name).await.unwrap(),
        r#"postgres:18 ["echo first"]"#
    );
    assert_eq!(status(&first.name).await, ContainerStatus::Created);
    runtime().remove(&first.name).await.unwrap();
}

async fn a_container_of_another_prefix_conflicts_and_is_not_owned() {
    let (ours, theirs) = (Label::new(PREFIX_LABEL, "ci-"), Label::new(PREFIX_LABEL, "ci-build-"));
    let labelled = |label: &Label| {
        let mut spec = spec("owner", "echo never");
        spec.labels.insert(label.key.clone(), label.value.clone());
        spec
    };
    let name = labelled(&ours).name;
    assert_eq!(runtime().has_label(&name, &ours).await.unwrap(), None, "a missing one");
    runtime().create(&labelled(&theirs)).await.unwrap();
    runtime().create(&labelled(&theirs)).await.unwrap();
    assert_eq!(kind(runtime().create(&labelled(&ours)).await), ErrorKind::Conflict);
    assert_eq!(runtime().has_label(&name, &theirs).await.unwrap(), Some(true));
    assert_eq!(runtime().has_label(&name, &ours).await.unwrap(), Some(false));
    runtime().remove(&name).await.unwrap();

    runtime().create(&spec("owner", "echo never")).await.unwrap();
    assert_eq!(kind(runtime().create(&labelled(&ours)).await), ErrorKind::Conflict, "without the label");
    runtime().remove(&name).await.unwrap();
}

async fn an_exited_container_is_not_run_again() {
    let spec = spec("exit-3", "echo ran; exit 3");
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 3 });
    runtime().start(&spec.name).await.unwrap();
    tokio::time::sleep(secs(1)).await;
    assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code: 3 });
    assert_eq!(runtime().logs(&spec.name, 100).await.unwrap(), "ran\n", "the program ran once");
    runtime().remove(&spec.name).await.unwrap();
}

async fn stop_ends_with_143_under_init_and_137_without() {
    for (suffix, init, code) in [("stop-init", true, 143), ("stop-pid1", false, 137)] {
        let mut spec = spec(suffix, "");
        // `sleep` as PID 1 ignores SIGTERM; under init it gets it and dies of it. Docker sends the image's stop signal,
        // which is SIGINT for postgres (130), so this runs on busybox, which names none.
        spec.image = PULLED.into();
        spec.entrypoint = Some(vec!["sleep".into(), "600".into()]);
        spec.command = None;
        spec.init = init;
        runtime().create(&spec).await.unwrap();
        runtime().start(&spec.name).await.unwrap();
        assert_eq!(status(&spec.name).await, ContainerStatus::Running);
        runtime().stop(&spec.name, secs(2)).await.unwrap();
        assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code }, "init: {init}");
        runtime().stop(&spec.name, secs(2)).await.unwrap();
        assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code }, "keeps its end");
        runtime().remove(&spec.name).await.unwrap();
    }
}

async fn stop_leaves_a_created_container_created() {
    let spec = spec("stop-created", "echo never");
    runtime().create(&spec).await.unwrap();
    runtime().stop(&spec.name, Duration::ZERO).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    runtime().remove(&spec.name).await.unwrap();
}

async fn what_is_missing_stops_and_removes_ok_and_conflicts_otherwise() {
    let gone = name("gone");
    assert_eq!(status(&gone).await, ContainerStatus::Missing);
    runtime().stop(&gone, secs(1)).await.unwrap();
    runtime().remove(&gone).await.unwrap();
    assert_eq!(kind(runtime().start(&gone).await), ErrorKind::Conflict);
    assert_eq!(kind(runtime().logs(&gone, 10).await), ErrorKind::Conflict);
    assert_eq!(kind(runtime().copy_in(&gone, &[CopyFile::new("/tmp/a", "x")]).await), ErrorKind::Conflict);

    let spec = spec("remove-twice", "sleep 600");
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    runtime().remove(&spec.name).await.unwrap();
    runtime().remove(&spec.name).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing);
}

async fn an_id_prefix_is_not_a_name() {
    let spec = spec("prefix", "echo never");
    runtime().create(&spec).await.unwrap();
    let id = docker_inspect("{{.Id}}", &spec.name).await.unwrap();
    let prefix = &id[..12];
    assert_eq!(status(prefix).await, ContainerStatus::Missing);
    runtime().remove(prefix).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created, "still there");
    runtime().remove(&spec.name).await.unwrap();
}

/// The volume `name(suffix)` with the suite's label.
async fn labelled_volume(suffix: &str) -> String {
    let volume = name(suffix);
    let mut volume_spec = VolumeSpec::new(&volume);
    volume_spec.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    runtime().ensure_volume(&volume_spec).await.unwrap();
    volume
}

/// Whether `path` exists in the running container `name`.
async fn exists(name: &str, path: &str) -> bool {
    docker(&["exec", name, "test", "-e", path], secs(60), false).await.unwrap().ok()
}

async fn copy_in_writes_before_start_and_conflicts_after() {
    let volume = labelled_volume("rw-work").await;
    let mut spec = spec("copy", "stat -c '%a %u' /job/run.sh; /job/run.sh; cat /etc/job.json; sleep 600");
    spec.mounts.push(Mount::new(MountKind::Volume, &volume, "/work"));
    spec.tmpfs.push(Tmpfs::new("/scratch"));
    runtime().create(&spec).await.unwrap();
    // On a writable root too: a file cannot replace a mount point, and the tmpfs mounted at start would hide one.
    let target = [CopyFile::new("/work/x", "x"), CopyFile::new("/work", "x")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &target).await), ErrorKind::InvalidSpec, "the volume target");
    let tmpfs = [CopyFile::new("/etc/x", "x"), CopyFile::new("/scratch/c", "x")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &tmpfs).await), ErrorKind::InvalidSpec, "a path on a tmpfs");
    let mut script = CopyFile::new("/job/run.sh", "#!/bin/sh\necho script ran\n");
    script.mode = 0o755;
    let files = [script, CopyFile::new("/etc/job.json", "{\"job\":1}\n")];
    runtime().copy_in(&spec.name, &files).await.unwrap();
    runtime().copy_in(&spec.name, &files).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    let logs = logs_hold(&spec.name, "{\"job\":1}").await;
    assert_eq!(logs, "755 0\nscript ran\n{\"job\":1}\n");

    for refused in ["/work/x", "/etc/x"] {
        assert!(!exists(&spec.name, refused).await, "{refused} not written");
    }

    let late = [CopyFile::new("/job/late", "x")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &late).await), ErrorKind::Conflict);
    assert!(!exists(&spec.name, "/job/late").await, "no file written");
    runtime().remove(&spec.name).await.unwrap();
}

async fn copy_in_on_a_read_only_root_writes_only_to_a_mount() {
    let volume = labelled_volume("ro-work").await;
    let mut spec = spec("ro-copy", "cat /work/a; test -e /work/x && echo x written; ls /etc/b 2>&1 || true");
    spec.read_only_root = true;
    spec.mounts.push(Mount::new(MountKind::Volume, &volume, "/work"));
    spec.tmpfs.push(Tmpfs::new("/scratch"));
    runtime().create(&spec).await.unwrap();

    let both = [CopyFile::new("/work/a", "on the volume\n"), CopyFile::new("/etc/b", "on the root\n")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &both).await), ErrorKind::InvalidSpec);
    let tmpfs = [CopyFile::new("/scratch/c", "x")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &tmpfs).await), ErrorKind::InvalidSpec, "a tmpfs is no mount yet");
    let target = [CopyFile::new("/work/x", "x"), CopyFile::new("/work/", "x")];
    assert_eq!(kind(runtime().copy_in(&spec.name, &target).await), ErrorKind::InvalidSpec, "the volume target");
    runtime().copy_in(&spec.name, &both[..1]).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.starts_with("on the volume\n"), "{logs}");
    assert!(logs.contains("No such file"), "nothing written to the root: {logs}");
    assert!(!logs.contains("x written"), "nothing written with the mount target: {logs}");
    runtime().remove(&spec.name).await.unwrap();
}

fn dir(path: &str, mode: u32) -> CopyDir {
    let mut dir = CopyDir::new(path);
    dir.mode = mode;
    dir
}

/// The mode, owner and group of each folder the make_dirs tests look at.
const STAT_FOLDERS: &str = "stat -c '%n %a %u:%g' /tmp /run/postgresql";

async fn make_dirs_gives_user_1000_a_folder_and_leaves_existing_ones_alone() {
    // What the image holds before any call: /tmp at 1777, /run/postgresql at 3777 of postgres, /var/run a link.
    let before = spec("dirs-before", STAT_FOLDERS);
    let before_name = ran(&before).await;
    let before = runtime().logs(before_name, 100).await.unwrap();
    runtime().remove(before_name).await.unwrap();
    assert_eq!(before, "/tmp 1777 0:0\n/run/postgresql 3777 999:999\n", "the image changed");

    let script = format!(
        "touch /out/a && test -f /out/a && {STAT_FOLDERS} /out /tmp/out /run/app && test -L /var/run && echo link"
    );
    let mut spec = spec("dirs", &script);
    spec.user = Some("1000".into());
    runtime().create(&spec).await.unwrap();
    let dirs =
        [dir("/out", 0o777), CopyDir::new("/tmp/out"), dir("/run/postgresql", 0o700), CopyDir::new("/var/run/app")];
    runtime().make_dirs(&spec.name, &dirs).await.unwrap();
    runtime().make_dirs(&spec.name, &dirs).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 }, "user 1000 writes /out/a");
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    let expected = format!("{before}/out 777 0:0\n/tmp/out 755 0:0\n/run/app 755 0:0\nlink\n");
    assert_eq!(logs, expected, "existing folders keep their owner and mode; /var/run/app is made through the link");
    runtime().remove(&spec.name).await.unwrap();
}

async fn make_dirs_refuses_a_file_and_a_path_below_a_file_and_a_late_call() {
    let spec = spec("dirs-file", "sleep 600");
    runtime().create(&spec).await.unwrap();
    // A file at the path, and below a file: this pins Docker's answer for a path below a file.
    for path in ["/etc/passwd", "/etc/passwd/x"] {
        let dirs = [CopyDir::new("/not-made"), CopyDir::new(path)];
        let error = runtime().make_dirs(&spec.name, &dirs).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Conflict, "{path}: {error}");
        assert!(error.message.contains("/etc/passwd is a file, not a folder"), "{error}");
    }
    let twice = [dir("/twice", 0o777), dir("/twice", 0o755)];
    assert_eq!(kind(runtime().make_dirs(&spec.name, &twice).await), ErrorKind::InvalidSpec);
    let bad_mode = [dir("/bad-mode", 0o10000)];
    assert_eq!(kind(runtime().make_dirs(&spec.name, &bad_mode).await), ErrorKind::InvalidSpec);
    runtime().start(&spec.name).await.unwrap();
    for path in ["/not-made", "/twice", "/bad-mode"] {
        assert!(!exists(&spec.name, path).await, "{path} not made");
    }
    let late = [CopyDir::new("/late")];
    assert_eq!(kind(runtime().make_dirs(&spec.name, &late).await), ErrorKind::Conflict, "after start");
    assert!(!exists(&spec.name, "/late").await, "nothing made");
    runtime().remove(&spec.name).await.unwrap();
    assert_eq!(kind(runtime().make_dirs(&spec.name, &late).await), ErrorKind::Conflict, "a missing container");
}

async fn make_dirs_on_a_read_only_root_makes_only_on_a_mount() {
    let volume = labelled_volume("ro-dirs").await;
    let mut spec = spec("ro-dirs", "stat -c '%n %a %u:%g' /work/cache; test -e /etc/x || echo no /etc/x");
    spec.read_only_root = true;
    spec.mounts.push(Mount::new(MountKind::Volume, &volume, "/work"));
    runtime().create(&spec).await.unwrap();
    let both = [dir("/work/cache", 0o777), CopyDir::new("/etc/x")];
    assert_eq!(kind(runtime().make_dirs(&spec.name, &both).await), ErrorKind::InvalidSpec);
    let root = [CopyDir::new("/work")];
    assert_eq!(kind(runtime().make_dirs(&spec.name, &root).await), ErrorKind::InvalidSpec, "the volume's root");
    runtime().make_dirs(&spec.name, &both[..1]).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert_eq!(logs, "/work/cache 777 0:0\nno /etc/x\n");
    runtime().remove(&spec.name).await.unwrap();
}

/// Room for every file of a test.
fn roomy() -> CopyLimits {
    CopyLimits::new(100, 1 << 20)
}

/// A kept file as path, contents and mode; a skipped entry as path and reason.
type Kept<'a> = (&'a str, &'a [u8], u32);
type Left<'a> = (&'a str, &'a str);

/// The kept files and the skipped entries, each sorted: the order of Docker's archive may differ between engine
/// versions.
fn sorted(out: &CopyOut) -> (Vec<Kept<'_>>, Vec<Left<'_>>) {
    let mut files: Vec<_> = out.files.iter().map(|f| (f.path.as_str(), f.contents.as_slice(), f.mode)).collect();
    let mut skipped: Vec<_> = out.skipped.iter().map(|s| (s.path.as_str(), s.reason.as_str())).collect();
    files.sort();
    skipped.sort();
    (files, skipped)
}

/// Creates and starts `spec`, waits until it exits with code 0, and returns its name.
async fn ran(spec: &ContainerSpec) -> &str {
    runtime().create(spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    &spec.name
}

async fn copy_out_collects_regular_files_and_skips_links() {
    let script = "mkdir -p /out/sub && printf ay > /out/a && printf bee > /out/sub/b && chmod 755 /out/sub/b \
        && ln -s /etc/passwd /out/out && ln -s a /out/in";
    let spec = spec("copy-out", script);
    let name = ran(&spec).await;
    let out = runtime().copy_out(name, "/out", roomy()).await.unwrap();
    assert_eq!(
        sorted(&out),
        (
            vec![("/out/a", &b"ay"[..], 0o644), ("/out/sub/b", &b"bee"[..], 0o755)],
            vec![
                ("/out/in", "a symbolic link to a, not followed"),
                ("/out/out", "a symbolic link to /etc/passwd, not followed"),
            ]
        )
    );
    let one = runtime().copy_out(name, "/out/./sub/b", roomy()).await.unwrap();
    assert_eq!(sorted(&one), (vec![("/out/sub/b", &b"bee"[..], 0o755)], vec![]), "one file by its path");
    assert_eq!(runtime().copy_out(name, "/missing", roomy()).await.unwrap(), CopyOut::default());
    runtime().remove(name).await.unwrap();
}

async fn copy_out_keeps_within_its_limits() {
    let script = "mkdir -p /sizes /five /two && head -c 10 /dev/zero > /sizes/a && head -c 5000 /dev/zero > /sizes/b \
        && head -c 20 /dev/zero > /sizes/c && for i in 1 2 3 4 5; do echo $i > /five/$i; done \
        && echo 1 > /two/1 && echo 2 > /two/2 && for i in $(seq 21); do mkdir -p /tree/$i; done";
    let spec = spec("copy-limits", script);
    let name = ran(&spec).await;
    // A read limit above every file, so only the byte limit decides: the big file is skipped, the small ones kept.
    let out = runtime().copy_out(name, "/sizes", CopyLimits::new(10, 100).with_max_read(10_000)).await.unwrap();
    let mut sizes: Vec<usize> = out.files.iter().map(|f| f.contents.len()).collect();
    sizes.sort();
    assert_eq!(sizes, [10, 20], "the small ones, whole");
    assert_eq!(out.skipped.len(), 1, "{out:?}");
    assert_eq!(out.skipped[0].path, "/sizes/b");
    assert!(out.skipped[0].reason.starts_with("5000 bytes, more than the "), "{out:?}");
    // The default read limit (4 × 100 bytes) stops the copy at the big file, with one entry for the rest.
    let out = runtime().copy_out(name, "/sizes", CopyLimits::new(10, 100)).await.unwrap();
    assert!(
        out.skipped.iter().any(|s| s.path == "/sizes" && s.reason.contains("over the read limit of 400 bytes")),
        "{out:?}"
    );

    let out = runtime().copy_out(name, "/five", CopyLimits::new(2, 100)).await.unwrap();
    assert_eq!(out.files.len(), 2, "{out:?}");
    assert_eq!(sorted(&out).1, [("/five", "more than 2 files; the rest was not read")]);
    let out = runtime().copy_out(name, "/two", CopyLimits::new(2, 100)).await.unwrap();
    assert_eq!((out.files.len(), out.skipped.len()), (2, 0), "exactly at the limit: {out:?}");
    let out = runtime().copy_out(name, "/tree", CopyLimits::new(10, 100).with_max_read(20 * 512)).await.unwrap();
    assert!(out.files.is_empty(), "{out:?}");
    assert_eq!(sorted(&out).1, [("/tree", "the rest was not read: over the read limit of 10240 bytes")]);
    for zero in [CopyLimits::new(0, 100), CopyLimits::new(2, 0)] {
        assert_eq!(kind(runtime().copy_out(name, "/two", zero).await), ErrorKind::InvalidSpec, "{zero:?}");
    }
    runtime().remove(name).await.unwrap();
}

async fn copy_out_after_the_end_reads_a_volume_and_not_a_tmpfs() {
    let volume = labelled_volume("copy-out-vol").await;
    let mut spec = spec("copy-out-end", "printf vee > /vol/v && printf ess > /scratch/s && printf root > /r");
    spec.mounts.push(Mount::new(MountKind::Volume, &volume, "/vol"));
    spec.tmpfs.push(Tmpfs::new("/scratch"));
    let name = ran(&spec).await;
    let on_volume = runtime().copy_out(name, "/vol", roomy()).await.unwrap();
    assert_eq!(sorted(&on_volume).0, [("/vol/v", &b"vee"[..], 0o644)]);
    let on_root = runtime().copy_out(name, "/r", roomy()).await.unwrap();
    assert_eq!(sorted(&on_root).0, [("/r", &b"root"[..], 0o644)]);
    let on_tmpfs = runtime().copy_out(name, "/scratch", roomy()).await.unwrap();
    assert!(on_tmpfs.files.iter().all(|f| f.path != "/scratch/s"), "gone with the tmpfs: {on_tmpfs:?}");
    assert_eq!(runtime().copy_out(name, "/scratch/s", roomy()).await.unwrap(), CopyOut::default());
    runtime().remove(name).await.unwrap();
}

async fn copy_out_reads_a_progress_file_whole_while_it_is_renamed() {
    let script = r#"mkdir -p /work; pad=$(printf '%2000s' | tr ' ' x); i=0
        while true; do i=$((i+1)); printf '{"step":%d,"pad":"%s"}' $i "$pad" > /work/.progress.tmp
        mv /work/.progress.tmp /work/progress.json; done"#;
    let spec = spec("copy-out-progress", script);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    let limits = CopyLimits::new(1, 64 << 10);
    let mut steps = Vec::new();
    for _ in 0..10 {
        let out = eventually("a progress file", secs(60), async || {
            let out = runtime().copy_out(&spec.name, "/work/progress.json", limits).await?;
            Ok((!out.files.is_empty()).then_some(out))
        })
        .await;
        assert_eq!((out.files.len(), out.skipped.len()), (1, 0), "{out:?}");
        let progress: serde_json::Value = serde_json::from_slice(&out.files[0].contents).expect("one whole file");
        assert_eq!(progress["pad"].as_str().map(str::len), Some(2000));
        steps.push(progress["step"].as_u64().unwrap());
    }
    assert!(steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    runtime().remove(&spec.name).await.unwrap();
}

async fn copy_out_reads_copy_in_back_and_refuses_what_is_not_there() {
    let spec = spec("copy-out-created", "echo never");
    runtime().create(&spec).await.unwrap();
    let mut file = CopyFile::new("/in/config.json", "{}");
    file.mode = 0o600;
    runtime().copy_in(&spec.name, std::slice::from_ref(&file)).await.unwrap();
    let out = runtime().copy_out(&spec.name, "/in/config.json", roomy()).await.unwrap();
    assert_eq!(out, CopyOut::new(vec![file], Vec::new()), "from a created container");
    assert_eq!(kind(runtime().copy_out(&name("copy-out-missing"), "/in", roomy()).await), ErrorKind::Conflict);
    for bad in ["in", "/", "/in/../etc"] {
        assert_eq!(kind(runtime().copy_out(&spec.name, bad, roomy()).await), ErrorKind::InvalidSpec, "{bad}");
    }
    runtime().remove(&spec.name).await.unwrap();
}

/// Every line of `name` from the start, in pages of `max_lines`, until a page has fewer.
async fn read_to_end(name: &str, max_lines: u32) -> Vec<LogLine> {
    let mut lines = Vec::new();
    let mut next = None;
    loop {
        let page = runtime().logs_since(name, next, max_lines).await.unwrap();
        let short = page.lines.len() < max_lines as usize;
        lines.extend(page.lines);
        next = Some(page.next);
        if short {
            return lines;
        }
    }
}

fn texts(lines: &[LogLine], stream: LogStream) -> Vec<&str> {
    lines.iter().filter(|line| line.stream == stream).map(|line| line.text.as_str()).collect()
}

async fn log_pages_give_each_line_once_with_its_stream() {
    let script =
        r#"for i in $(seq 1 50); do if [ $((i % 2)) = 0 ]; then echo "out $i"; else echo "err $i" >&2; fi; done"#;
    let spec = spec("log-pages", script);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });

    let paged = read_to_end(&spec.name, 7).await;
    assert_eq!(paged.len(), 50, "{paged:?}");
    let outs: Vec<String> = (1..=50).filter(|i| i % 2 == 0).map(|i| format!("out {i}")).collect();
    let errs: Vec<String> = (1..=50).filter(|i| i % 2 == 1).map(|i| format!("err {i}")).collect();
    assert_eq!(texts(&paged, LogStream::Out), outs);
    assert_eq!(texts(&paged, LogStream::Err), errs);
    // Pages of 7 give the lines of one whole read, in its log order.
    let whole = runtime().logs_since(&spec.name, None, 1000).await.unwrap();
    assert_eq!(paged, whole.lines);

    // The same cursor twice gives the same page, also after a trip through JSON.
    let first = runtime().logs_since(&spec.name, None, 7).await.unwrap();
    let again = runtime().logs_since(&spec.name, Some(first.next), 7).await.unwrap();
    let stored: LogCursor = serde_json::from_str(&serde_json::to_string(&first.next).unwrap()).unwrap();
    assert_eq!(runtime().logs_since(&spec.name, Some(stored), 7).await.unwrap(), again);
    assert_eq!(again.lines, whole.lines[7..14]);
    runtime().remove(&spec.name).await.unwrap();
}

async fn a_follower_collects_every_line_of_a_running_container_once() {
    let spec = spec("log-follow", r#"for i in $(seq 1 10); do echo "line $i"; sleep 0.3; done"#);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    let mut collected = Vec::new();
    let mut next = None;
    let mut exited = false;
    loop {
        let page = runtime().logs_since(&spec.name, next, 2).await.unwrap();
        let short = page.lines.len() < 2;
        if page.lines.is_empty() {
            assert_eq!(Some(page.next), next.or(Some("0:0".parse().unwrap())), "an empty page keeps the cursor");
        }
        collected.extend(page.lines.into_iter().map(|line| line.text));
        next = Some(page.next);
        if short && exited {
            break;
        }
        // Once ended, read on until a short page; until then, poll gently.
        exited = matches!(status(&spec.name).await, ContainerStatus::Exited { .. });
        if !exited {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    let expected: Vec<String> = (1..=10).map(|i| format!("line {i}")).collect();
    assert_eq!(collected, expected);
    runtime().remove(&spec.name).await.unwrap();
}

/// The last lines of a running container, of one second with many lines and across two; each has the cursor that paging
/// from the start gives, so a page and a follow go on after it.
async fn a_tail_gives_the_last_lines_and_a_cursor_to_go_on_from() {
    let script = "seq 300 | sed 's/^/line /'; sleep 1.5; seq 301 305 | sed 's/^/line /'; sleep 6; echo last";
    let spec = spec("log-tail", script);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    eventually("305 lines", secs(30), async || {
        Ok((runtime().logs_since(&spec.name, None, 1000).await?.lines.len() == 305).then_some(()))
    })
    .await;
    let whole = runtime().logs_since(&spec.name, None, 1000).await.unwrap().lines;
    for last in [1, 5, 8, 305, 1000] {
        let tail = runtime().logs_tail(&spec.name, last).await.unwrap();
        let from = whole.len().saturating_sub(last as usize);
        assert_eq!(tail.iter().map(|f| f.line.clone()).collect::<Vec<_>>(), whole[from..], "the last {last}");
        for (at, followed) in tail.iter().enumerate().take(3).chain(tail.iter().enumerate().next_back()) {
            let page = runtime().logs_since(&spec.name, Some(followed.next), 1000).await.unwrap();
            // The last line of all may be written meanwhile.
            assert!(page.lines.starts_with(&whole[from + at + 1..]), "after line {at} of the last {last}");
            assert!(page.lines.len() <= whole.len() - from - at, "after line {at} of the last {last}: {page:?}");
        }
    }
    let end = runtime().logs_tail(&spec.name, 1).await.unwrap()[0].next;
    let mut follow = runtime().follow_logs(&spec.name, Some(end)).await.unwrap();
    assert_eq!(next_within(&mut follow, secs(30)).await.expect("a line").unwrap().line.text, "last");
    assert!(next_within(&mut follow, secs(30)).await.is_none(), "the stream ends after the last line");
    assert_eq!(kind(runtime().logs_tail(&name("log-tail-missing"), 1).await), ErrorKind::Conflict);
    runtime().remove(&spec.name).await.unwrap();
}

/// The next item of `follow`, which must come within `limit`.
async fn next_within(follow: &mut LogFollow, limit: Duration) -> Option<Result<FollowedLine, ContainerError>> {
    tokio::time::timeout(limit, follow.next()).await.unwrap_or_else(|_| panic!("no item within {limit:?}"))
}

/// Scenario: A long follow; Reading an ended follow again. Each line comes as it is written, across a pause longer
/// than a poll, and the stream ends after the last, also when read again; the `next` of a followed line gives the
/// same lines to `logs_since` and to a new follow.
async fn a_follow_gives_each_line_as_it_is_written_across_a_pause_and_ends() {
    // Docker's two pipes can store `err 4` before the stdout lines just before it: the `sleep 1` keeps their order.
    let script =
        r#"for i in 1 2 3; do echo "line $i"; done; sleep 1; echo "err 4" >&2; sleep 4; echo "line 5"; echo "line 6""#;
    let spec = spec("log-follow-stream", script);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    let mut follow = runtime().follow_logs(&spec.name, None).await.unwrap();
    let mut lines = Vec::new();
    for _ in 0..4 {
        lines.push(next_within(&mut follow, secs(30)).await.expect("a line").unwrap());
    }
    let before_pause = Instant::now();
    lines.push(next_within(&mut follow, secs(30)).await.expect("a line").unwrap());
    assert!(before_pause.elapsed() >= Duration::from_secs(2), "line 5 came after the pause");
    lines.push(next_within(&mut follow, secs(30)).await.expect("a line").unwrap());
    assert!(next_within(&mut follow, secs(30)).await.is_none(), "the stream ends after the last line");
    assert!(next_within(&mut follow, secs(30)).await.is_none(), "a read after the end gives the end again");
    let texts: Vec<(LogStream, &str)> = lines.iter().map(|f| (f.line.stream, f.line.text.as_str())).collect();
    assert_eq!(
        texts,
        [
            (LogStream::Out, "line 1"),
            (LogStream::Out, "line 2"),
            (LogStream::Out, "line 3"),
            (LogStream::Err, "err 4"),
            (LogStream::Out, "line 5"),
            (LogStream::Out, "line 6"),
        ]
    );
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });

    let whole = runtime().logs_since(&spec.name, None, 1000).await.unwrap();
    assert_eq!(whole.lines, lines.iter().map(|f| f.line.clone()).collect::<Vec<_>>());
    for kept in 0..lines.len() {
        let cursor = lines[kept].next;
        let page = runtime().logs_since(&spec.name, Some(cursor), 1000).await.unwrap();
        assert_eq!(page.lines, whole.lines[kept + 1..], "logs_since from the next of line {kept}");
        let mut again = runtime().follow_logs(&spec.name, Some(cursor)).await.unwrap();
        let mut followed = Vec::new();
        while let Some(item) = next_within(&mut again, secs(30)).await {
            followed.push(item.unwrap());
        }
        assert_eq!(followed, lines[kept + 1..], "a follow from the next of line {kept}");
    }
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: A container removed during the follow.
async fn a_follow_of_a_removed_container_ends_after_its_lines() {
    let spec = spec("log-follow-removed", "echo before; exec sleep 300");
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    let mut follow = runtime().follow_logs(&spec.name, None).await.unwrap();
    let first = next_within(&mut follow, secs(30)).await.expect("a line").unwrap();
    assert_eq!(first.line.text, "before");
    runtime().remove(&spec.name).await.unwrap();
    assert!(next_within(&mut follow, secs(30)).await.is_none(), "the stream ends");
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing);
}

/// Scenario: A missing and a created container.
async fn a_follow_of_a_missing_container_conflicts_and_of_a_created_one_ends_at_once() {
    let missing = runtime().follow_logs(&name("log-follow-missing"), None).await.err().expect("no follow");
    assert_eq!(missing.kind, ErrorKind::Conflict, "{missing}");
    let spec = spec("log-follow-created", "echo never");
    runtime().create(&spec).await.unwrap();
    let mut follow = runtime().follow_logs(&spec.name, None).await.unwrap();
    assert!(next_within(&mut follow, secs(30)).await.is_none(), "a created container's stream ends without lines");
    runtime().remove(&spec.name).await.unwrap();
}

async fn log_pages_of_what_has_no_lines_and_bad_page_sizes() {
    let missing = name("log-missing");
    assert_eq!(kind(runtime().logs_since(&missing, None, 5).await), ErrorKind::Conflict);
    let spec = spec("log-created", "echo never");
    runtime().create(&spec).await.unwrap();
    let page = runtime().logs_since(&spec.name, None, 5).await.unwrap();
    assert!(page.lines.is_empty(), "{page:?}");
    assert_eq!(page.next, "0:0".parse().unwrap());
    for bad in [0, 1001] {
        assert_eq!(kind(runtime().logs_since(&spec.name, None, bad).await), ErrorKind::InvalidSpec, "{bad}");
        assert_eq!(kind(runtime().logs_since(&missing, None, bad).await), ErrorKind::InvalidSpec, "{bad}");
    }
    runtime().remove(&spec.name).await.unwrap();
}

async fn a_log_byte_that_is_not_utf8_is_replaced() {
    let spec = spec("log-utf8", r"printf '\377\n'");
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let page = runtime().logs_since(&spec.name, None, 10).await.unwrap();
    let lines: Vec<(LogStream, &str)> = page.lines.iter().map(|line| (line.stream, line.text.as_str())).collect();
    assert_eq!(lines, [(LogStream::Out, "\u{fffd}")]);
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: Log driver none; A log driver without reads. `ContainerSpec` has no log driver, so the CLI creates the
/// container; Docker answers its log reads with 501, which both log calls give as `Unsupported`, and a follow as its
/// first item, before the start and after the run.
async fn a_log_driver_none_is_unsupported_created_and_after_it_ran() {
    let name = name("log-none");
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    let args = [
        "create",
        "--name",
        &name,
        "--label",
        &label,
        "--log-driver",
        "none",
        "--entrypoint",
        "sh",
        IMAGE,
        "-c",
        "echo hidden",
    ];
    docker(&args, secs(60), true).await.unwrap();
    let unreadable = async || {
        let error = runtime().logs(&name, 10).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unsupported, "{error}");
        assert_eq!(kind(runtime().logs_since(&name, None, 10).await), ErrorKind::Unsupported);
        let mut follow = runtime().follow_logs(&name, None).await.unwrap();
        let first = next_within(&mut follow, secs(30)).await.expect("an item").expect_err("an error");
        assert_eq!(first.kind, ErrorKind::Unsupported, "{first}");
        assert!(next_within(&mut follow, secs(30)).await.is_none(), "the error is the last item");
        assert!(next_within(&mut follow, secs(30)).await.is_none(), "a read after the end gives the end again");
    };
    unreadable().await;
    runtime().start(&name).await.unwrap();
    assert_eq!(ended(&name).await, ContainerStatus::Exited { code: 0 });
    unreadable().await;
    runtime().remove(&name).await.unwrap();
}

async fn out_of_memory_is_failed() {
    let mut spec = spec("oom", "tail /dev/zero");
    spec.memory_bytes = Some(32 << 20);
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    match ended(&spec.name).await {
        ContainerStatus::Failed { reason, .. } => assert_eq!(reason, "out of memory"),
        other => panic!("not failed: {other:?}"),
    }
    runtime().remove(&spec.name).await.unwrap();
}

async fn a_missing_executable_fails_start_once() {
    let mut spec = spec("no-exec", "");
    spec.entrypoint = Some(vec!["/no/such/executable".into()]);
    spec.command = None;
    runtime().create(&spec).await.unwrap();
    let error = runtime().start(&spec.name).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidSpec, "{error}");
    assert!(matches!(status(&spec.name).await, ContainerStatus::Failed { .. }), "{:?}", status(&spec.name).await);
    runtime().start(&spec.name).await.unwrap();
    runtime().remove(&spec.name).await.unwrap();
}

async fn an_unknown_tag_is_image_not_found() {
    let mut spec = spec("unknown-tag", "true");
    spec.image = "busybox:cicada-rs-no-such-tag".into();
    let error = runtime().create(&spec).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::ImageNotFound, "{error}");
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing);
}

async fn a_missing_image_is_pulled_and_a_repeated_create_needs_none() {
    let users = docker(&["ps", "-aq", "--filter", &format!("ancestor={PULLED}")], secs(60), true).await.unwrap();
    if users.text.trim().is_empty() {
        docker(&["image", "rm", PULLED], secs(60), false).await.unwrap();
    }
    let mut spec = spec("pulled", "echo pulled");
    spec.image = PULLED.into();
    runtime().create(&spec).await.unwrap();
    assert!(docker_inspect("{{.Id}}", PULLED).await.is_some(), "pulled");

    // The image goes; the container stays, and a repeated create keeps it without pulling.
    docker(&["image", "rm", "-f", PULLED], secs(60), true).await.unwrap();
    runtime().create(&spec).await.unwrap();
    assert!(docker_inspect("{{.Id}}", PULLED).await.is_none(), "no pull");
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: Never with a missing image.
async fn never_fails_on_a_missing_image_and_pulls_nothing() {
    docker(&["image", "rm", "-f", NEVER_PULLED], secs(60), false).await.unwrap();
    assert!(docker_inspect("{{.Id}}", NEVER_PULLED).await.is_none(), "{NEVER_PULLED} is not local");
    let mut spec = spec("pull-never", "true");
    spec.image = NEVER_PULLED.into();
    spec.pull = PullPolicy::Never;
    let error = runtime().create(&spec).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::ImageNotFound, "{error}");
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing);
    assert!(docker_inspect("{{.Id}}", NEVER_PULLED).await.is_none(), "nothing pulled");
}

/// The tag [`LOCAL_ONLY`] of [`SECRETS_IMAGE`], removed when dropped.
struct LocalTag;

impl LocalTag {
    async fn new() -> Self {
        if docker_inspect("{{.Id}}", SECRETS_IMAGE).await.is_none() {
            docker(&["pull", SECRETS_IMAGE], secs(120), true).await.unwrap();
        }
        docker(&["tag", SECRETS_IMAGE, LOCAL_ONLY], secs(60), true).await.unwrap();
        Self
    }
}

impl Drop for LocalTag {
    fn drop(&mut self) {
        docker_blocking(&["image", "rm", "-f", LOCAL_ONLY]);
    }
}

/// Scenarios: Always with a local-only image, and An existing container (no pull, whatever the policy).
async fn always_pulls_so_a_local_only_image_fails_and_if_missing_uses_it() {
    let _tag = LocalTag::new().await;
    let mut spec = spec("pull-always", "true");
    spec.image = LOCAL_ONLY.into();
    spec.pull = PullPolicy::Always;
    let error = runtime().create(&spec).await.unwrap_err();
    assert!(matches!(error.kind, ErrorKind::ImageNotFound | ErrorKind::Other), "the pull's error: {error}");
    assert!(error.message.starts_with(&format!("pull {LOCAL_ONLY}:")), "{error}");
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing, "no fallback to the local image");

    spec.pull = PullPolicy::IfMissing;
    runtime().create(&spec).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    // The container exists: a create with `Always` keeps it and pulls nothing, so it cannot fail on the pull.
    spec.pull = PullPolicy::Always;
    runtime().create(&spec).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenarios: ip_forward off, A value with a space, A bad name and A sysctl outside the namespaced set.
async fn sysctls_reach_the_container_and_a_refused_one_makes_nothing() {
    let mut spec = spec("sysctls", "cat /proc/sys/net/ipv4/ip_forward /proc/sys/net/ipv4/ip_local_port_range");
    spec.sysctls.insert("net.ipv4.ip_forward".into(), "0".into());
    spec.sysctls.insert("net.ipv4.ip_local_port_range".into(), "40000 50000".into());
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert_eq!(logs, "0\n40000\t50000\n");
    runtime().remove(&spec.name).await.unwrap();

    for name in ["vm.swappiness", "net.ipv4 .ip_forward"] {
        let mut refused = self::spec("sysctl-refused", "true");
        refused.sysctls.insert(name.into(), "10".into());
        let error = runtime().create(&refused).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}: {error}");
        assert_eq!(status(&refused.name).await, ContainerStatus::Missing, "{name}");
    }
}

/// Scenarios: No core dumps, An unknown ulimit, Soft above hard and A limit the host does not allow.
async fn ulimits_reach_the_container_a_refused_one_makes_nothing_and_one_the_host_refuses_fails_start() {
    let mut spec = spec("ulimits", "ulimit -c; ulimit -Hc");
    spec.ulimits.insert("core".into(), Ulimit::new(0, 0));
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    assert_eq!(runtime().logs(&spec.name, 100).await.unwrap(), "0\n0\n");
    runtime().remove(&spec.name).await.unwrap();

    for (name, soft, hard) in [("cores", 0, 0), ("nofile", 4096, 1024)] {
        let mut refused = self::spec("ulimit-refused", "true");
        refused.ulimits.insert(name.into(), Ulimit::new(soft, hard));
        let error = runtime().create(&refused).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}: {error}");
        assert!(error.message.contains(&format!("ulimit {name:?}")), "{error}");
        assert_eq!(status(&refused.name).await, ContainerStatus::Missing, "{name}");
    }

    // Unlimited is always above the kernel's `fs.nr_open`: valid for the check, refused by the host at start.
    let mut unlimited = self::spec("ulimit-unlimited", "true");
    unlimited.ulimits.insert("nofile".into(), Ulimit::new(-1, -1));
    runtime().create(&unlimited).await.unwrap();
    assert_eq!(status(&unlimited.name).await, ContainerStatus::Created);
    let error = runtime().start(&unlimited.name).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Other, "the runtime's error: {error}");
    runtime().remove(&unlimited.name).await.unwrap();
}

/// Scenarios: An unknown runtime and A malformed name. gVisor is not installed here, so no container runs under it.
async fn an_unknown_runtime_fails_create_and_a_malformed_one_makes_nothing() {
    let mut unknown = spec("runtime-unknown", "true");
    unknown.runtime = Some("cicada-no-such-runtime".into());
    let error = runtime().create(&unknown).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidSpec, "Docker's own refusal: {error}");
    assert!(error.message.contains("cicada-no-such-runtime"), "{error}");
    assert_eq!(status(&unknown.name).await, ContainerStatus::Missing);

    for name in ["run sc", "runsc.v1"] {
        let mut refused = self::spec("runtime-refused", "true");
        refused.runtime = Some(name.into());
        let error = runtime().create(&refused).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec, "{name}: {error}");
        assert!(error.message.contains(&format!("runtime {name:?}")), "the form check, before the daemon: {error}");
        assert_eq!(status(&refused.name).await, ContainerStatus::Missing, "{name}");
    }
}

/// The user, password and `htpasswd -Bbn` line of the private registry.
const REGISTRY_USER: &str = "cicada-e2e";
const REGISTRY_PASSWORD: &str = "e2e-registry-pass";
const REGISTRY_HTPASSWD: &str = "cicada-e2e:$2y$05$OdcV5C9vc02VmEMF77aetOPuSPfGHHe8B.YdDSkTSx5c/kZS8lLsa";

/// A `registry:2` with basic auth on a free port of the host, a tag of [`PULLED`] in it, and two config folders of
/// its own: `login`, where the CLI logs in, and `empty`. Dropping it removes the registry, the tag and the folders;
/// the registry also carries the suite's label for the sweep.
struct PrivateRegistry {
    container: String,
    /// `localhost:<port>`.
    host: String,
    /// `<host>/cicada-rs-e2e/private:1`.
    image: String,
    folders: PathBuf,
}

impl PrivateRegistry {
    async fn start() -> Self {
        let container = name("registry");
        let folders = std::env::temp_dir().join(format!("cicada-rs-e2e-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folders);
        for folder in ["login", "empty"] {
            std::fs::create_dir_all(folders.join(folder)).unwrap();
        }
        docker(&["rm", "-f", &container], secs(60), false).await.unwrap();
        // The guard exists before the registry, so a failed start still cleans up.
        let mut registry = Self { container, host: String::new(), image: String::new(), folders };
        let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
        let htpasswd = format!("HTPASSWD={REGISTRY_HTPASSWD}");
        let script = "mkdir -p /auth && printf '%s\\n' \"$HTPASSWD\" > /auth/htpasswd \
                      && exec /entrypoint.sh /etc/docker/registry/config.yml";
        let run = [
            "run",
            "-d",
            "--name",
            &registry.container,
            "--label",
            &label,
            "-p",
            "127.0.0.1::5000",
            "-e",
            "REGISTRY_AUTH=htpasswd",
            "-e",
            "REGISTRY_AUTH_HTPASSWD_REALM=cicada-e2e",
            "-e",
            "REGISTRY_AUTH_HTPASSWD_PATH=/auth/htpasswd",
            "-e",
            &htpasswd,
            "--entrypoint",
            "sh",
            "registry:2",
            "-c",
            script,
        ];
        docker(&run, secs(120), true).await.unwrap();
        let port = docker(&["port", &registry.container, "5000/tcp"], secs(60), true).await.unwrap();
        let port = port.text.lines().next().and_then(|line| line.rsplit(':').next()).unwrap().trim().to_owned();
        registry.host = format!("localhost:{port}");
        registry.image = format!("{}/cicada-rs-e2e/private:1", registry.host);
        registry
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.folders.join(name)
    }

    /// `docker --config <login> [-H <context host>] <args>`: the CLI with the registry's own config folder, never the
    /// developer's `~/.docker`. That folder holds no context, so the daemon's endpoint is given.
    async fn cli(&self, args: &[&str]) -> cicada_e2e::docker::Output {
        let login = self.folder("login");
        let mut all = vec!["--config", login.to_str().unwrap()];
        if let Some(host) = context_host() {
            all.extend(["-H", host]);
        }
        all.extend(args);
        docker(&all, secs(120), false).await.unwrap()
    }

    /// Logs in with [`Self::cli`] once the registry answers, and pushes [`Self::image`]. The login lands in
    /// `login/config.json`: it starts with an entry for the registry, so the CLI keeps the login in the file instead of
    /// the platform's default helper (the keychain on macOS).
    async fn login_and_push(&self) {
        let config = self.folder("login").join("config.json");
        std::fs::write(&config, serde_json::json!({ "auths": { &self.host: {} } }).to_string()).unwrap();
        eventually(&format!("a login to {}", self.host), secs(60), async || {
            let output = self.cli(&["login", &self.host, "-u", REGISTRY_USER, "-p", REGISTRY_PASSWORD]).await;
            if output.ok() { Ok(Some(())) } else { Err(anyhow::anyhow!("{}", output.text)) }
        })
        .await;
        let written: serde_json::Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
        assert!(written["auths"][&self.host]["auth"].is_string(), "the login is in the file: {written}");
        assert!(written.get("credsStore").is_none(), "no helper: {written}");

        docker(&["pull", PULLED], secs(120), true).await.unwrap();
        docker(&["tag", PULLED, &self.image], secs(60), true).await.unwrap();
        let push = self.cli(&["push", &self.image]).await;
        assert!(push.ok(), "push {}: {}", self.image, push.text);
        docker(&["image", "rm", &self.image], secs(60), true).await.unwrap();
    }
}

impl Drop for PrivateRegistry {
    fn drop(&mut self) {
        if !self.image.is_empty() {
            docker_blocking(&["image", "rm", "-f", &self.image]);
        }
        docker_blocking(&["rm", "-f", "-v", &self.container]);
        let _ = std::fs::remove_dir_all(&self.folders);
    }
}

/// A config folder of its own under the temp folder, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cicada-rs-e2e-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A backend that reads its login from `folder` instead of the developer's `~/.docker`.
fn reading(folder: &Path) -> DockerRuntime {
    connect().docker_config(folder)
}

/// A container `name(suffix)` of `image` that runs `true`, created by `runtime`.
async fn create_from(
    runtime: &DockerRuntime,
    suffix: &str,
    image: &str,
) -> (ContainerSpec, Result<(), ContainerError>) {
    let mut spec = spec(suffix, "true");
    spec.image = image.into();
    let result = runtime.create(&spec).await;
    (spec, result)
}

/// Scenario: A public image with a broken helper. The runtime reads its own folder, whose `credsStore` names a helper
/// that is not installed, and still pulls the public image.
async fn a_public_image_is_pulled_past_a_helper_that_is_not_installed() {
    let folder = TempFolder::new("broken-helper");
    std::fs::write(folder.0.join("config.json"), r#"{"credsStore": "cicada-no-such-helper"}"#).unwrap();
    docker(&["image", "rm", "-f", PULLED], secs(60), false).await.unwrap();
    assert!(docker_inspect("{{.Id}}", PULLED).await.is_none(), "{PULLED} is not local");

    let (spec, created) = create_from(&reading(&folder.0), "broken-helper", PULLED).await;
    created.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    assert!(docker_inspect("{{.Id}}", PULLED).await.is_some(), "pulled");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenarios: A login made after connect; A private image after docker login; A private image without a login.
async fn a_private_image_is_pulled_with_the_login_of_config_json() {
    let registry = PrivateRegistry::start().await;
    // Made, and talking to the daemon, before the login folder has a `config.json`.
    let after_login = reading(&registry.folder("login"));
    after_login.info().await.unwrap();
    assert!(!registry.folder("login").join("config.json").exists());
    registry.login_and_push().await;

    let (spec, created) = create_from(&after_login, "private", &registry.image).await;
    created.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);
    assert!(docker_inspect("{{.Id}}", &registry.image).await.is_some(), "pulled");
    runtime().remove(&spec.name).await.unwrap();
    docker(&["image", "rm", &registry.image], secs(60), true).await.unwrap();

    let (spec, created) = create_from(&reading(&registry.folder("empty")), "private-no-login", &registry.image).await;
    let error = created.unwrap_err();
    println!("a pull from {} without a login: {:?}, {}", registry.host, error.kind, error.message);
    assert!(matches!(error.kind, ErrorKind::ImageNotFound | ErrorKind::Other), "{error}");
    assert!(error.message.ends_with(&format!("(no credentials for {})", registry.host)), "{error}");
    assert!(!error.message.contains(REGISTRY_PASSWORD), "{error}");
    assert_eq!(status(&spec.name).await, ContainerStatus::Missing);
}

/// The start of the names of the containers of [`Jobs`].
const JOBS_PREFIX: &str = "cicada-rs-e2e-ctr-job-";

/// A flow whose one step is a container.
struct InAFlow;

impl Flow for InAFlow {
    const TYPE: &'static str = "e2e.container-flow";
    type Input = Run;
    type Output = ContainerEnd;

    async fn run(&self, step: &mut Step, run: Run) -> Result<ContainerEnd, HandlerError> {
        step.container("job", run).await
    }
}

/// The ready-made container job on `runtime`, and a flow that uses it, for the nodes of one SQLite file. The job cannot
/// carry the suite's label, so its containers are removed by their names, before the test and when this is dropped.
struct Jobs {
    dir: tempfile::TempDir,
    runtime: Arc<DockerRuntime>,
}

impl Jobs {
    fn new(runtime: DockerRuntime) -> Self {
        let jobs = Self { dir: tempfile::tempdir().unwrap(), runtime: Arc::new(runtime) };
        jobs.remove();
        jobs
    }

    fn remove(&self) {
        for container in stock::containers(JOBS_PREFIX) {
            docker_blocking(&["rm", "-f", "-v", &container]);
        }
    }

    /// A node of these jobs, not started.
    async fn node(&self) -> ActorSystem {
        let mut settings = ContainerSettings::new(JOBS_PREFIX).unwrap();
        settings.poll_interval = Duration::from_millis(500);
        let store = Store::sqlite(self.dir.path().join("actors.db"), SqliteOptions::default()).await.unwrap();
        ActorSystem::builder(store)
            .host(ContainerActor::generic(self.runtime.clone() as Arc<dyn ContainerRuntime>, settings))
            .host(FlowActor::new(InAFlow))
            .build()
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.remove();
    }
}

/// The job `key` that runs `run`, created and asked to start.
async fn started_job(node: &ActorSystem, key: &str, run: Run) -> Container<GenericJob> {
    let job = Container::<GenericJob>::named(key);
    assert!(node.create(&job, &ContainerState::new(run)).await.unwrap());
    // No one reads the end but the test, from the state: the target is a type that this node does not have.
    let start = ContainerMsg::start(&Container::<GenericJob>::named("no-one"), "Ended").unwrap();
    node.send(&job, start).await.unwrap();
    job
}

async fn job_state(node: &ActorSystem, job: &Container<GenericJob>) -> ContainerState<Run> {
    let job = node.get_actor(&job.address().unwrap()).await.unwrap().expect("the job");
    serde_json::from_value(job.state).unwrap()
}

/// The state of `job` once its container is removed.
async fn removed_job(node: &ActorSystem, job: &Container<GenericJob>) -> ContainerState<Run> {
    eventually("the job is over", secs(60), async || {
        let state = job_state(node, job).await;
        Ok((state.phase == Phase::Removed).then_some(state))
    })
    .await
}

/// The time of the Docker daemon, whose clock can differ from the one here.
async fn docker_time() -> String {
    let time = docker(&["info", "--format", "{{.SystemTime}}"], secs(60), true).await.unwrap();
    time.text.trim().to_owned()
}

/// What Docker did with the containers of [`Jobs`] since `since`: `create`, `start`, `die`, `destroy` and so on.
async fn job_events(since: &str) -> Vec<String> {
    tokio::time::sleep(secs(1)).await; // Docker sends an event a moment after it
    let until = docker_time().await;
    let format = "{{.Action}} {{.Actor.Attributes.name}}";
    let args = ["events", "--since", since, "--until", &until, "--filter", "type=container", "--format", format];
    let events = docker(&args, secs(60), true).await.unwrap().text;
    let of_jobs = events.lines().filter_map(|line| line.trim().split_once(' '));
    of_jobs.filter(|(_, name)| name.starts_with(JOBS_PREFIX)).map(|(action, _)| action.to_owned()).collect()
}

/// Scenario: A stop, a remove and a cancel while the image is pulled, from a registry that stops answering in the
/// middle. The command never starts and no container is left.
async fn a_stop_a_remove_and_a_cancel_in_the_pull_start_no_command() {
    let registry = PrivateRegistry::start().await;
    registry.login_and_push().await;
    let jobs = Jobs::new(reading(&registry.folder("login")));
    let node = jobs.node().await;
    node.start().await.unwrap();
    let run = Run::image(&registry.image).cmd(["true"]);

    for how in ["stop", "remove", "cancel"] {
        docker(&["image", "rm", "-f", &registry.image], secs(60), false).await.unwrap();
        assert!(docker_inspect("{{.Id}}", &registry.image).await.is_none(), "{how}: to be pulled");
        let since = docker_time().await;
        docker(&["pause", &registry.container], secs(60), true).await.unwrap();
        if how == "cancel" {
            let flow = FlowRun::<InAFlow>::named("cancel").start(&node, run.clone()).await.unwrap();
            tokio::time::sleep(secs(2)).await;
            flow.cancel().await.unwrap();
            tokio::time::sleep(secs(1)).await;
            docker(&["unpause", &registry.container], secs(60), true).await.unwrap();
            eventually("the flow is cancelled", secs(60), async || {
                Ok((flow.status().await? == FlowStatus::Cancelled).then_some(()))
            })
            .await;
        } else {
            let job = started_job(&node, how, run.clone()).await;
            tokio::time::sleep(secs(2)).await;
            node.send(&job, if how == "stop" { ContainerMsg::Stop } else { ContainerMsg::Remove }).await.unwrap();
            tokio::time::sleep(secs(1)).await;
            assert_eq!(job_state(&node, &job).await.goal, Some(cicada_containers::Goal::Run), "{how}: still pulls");
            docker(&["unpause", &registry.container], secs(60), true).await.unwrap();
            let state = removed_job(&node, &job).await;
            let end = state.end.unwrap();
            assert_eq!((end.outcome, end.reason.as_str()), (Outcome::Stopped, "stopped before its start"), "{how}");
            assert_eq!(state.started_at, None, "{how}");
        }
        eventually("the container is gone", secs(30), async || {
            Ok(stock::containers(JOBS_PREFIX).is_empty().then_some(()))
        })
        .await;
        assert!(docker_inspect("{{.Id}}", &registry.image).await.is_some(), "{how}: pulled");
        assert_eq!(job_events(&since).await, ["create", "destroy"], "{how}: made and never started");
    }
    node.stop().await;
    docker(&["image", "rm", "-f", &registry.image], secs(60), false).await.unwrap();
}

/// Scenario: A node that is gone after a pull, between the create and the start. The next node starts the container
/// that is there, once. When the job was stopped before that node came, it removes the container instead.
async fn a_node_lost_between_the_create_and_the_start_starts_the_container_once() {
    let registry = PrivateRegistry::start().await;
    registry.login_and_push().await;
    for stopped in [false, true] {
        docker(&["image", "rm", "-f", &registry.image], secs(60), false).await.unwrap();
        let jobs = Jobs::new(reading(&registry.folder("login")));
        let since = docker_time().await;
        let first = jobs.node().await;
        let job = started_job(&first, "lost", Run::image(&registry.image).cmd(["echo", "ran"])).await;
        assert_eq!(first.run_due_turns(1).await.unwrap(), 1, "the start message");
        docker(&["pause", &registry.container], secs(60), true).await.unwrap();
        let answers = async {
            tokio::time::sleep(secs(2)).await;
            docker(&["unpause", &registry.container], secs(60), true).await.unwrap();
        };
        let (turns, ()) = tokio::join!(first.run_due_turns(1), answers);
        assert_eq!(turns.unwrap(), 1, "the create step");
        assert_eq!(status(&format!("{JOBS_PREFIX}lost")).await, ContainerStatus::Created);
        if stopped {
            first.send(&job, ContainerMsg::Stop).await.unwrap();
        }
        drop(first);
        tokio::time::sleep(secs(2)).await;

        let second = jobs.node().await;
        second.start().await.unwrap();
        let end = removed_job(&second, &job).await.end.unwrap();
        let events = job_events(&since).await;
        if stopped {
            assert_eq!((end.outcome, end.logs.as_str()), (Outcome::Stopped, ""));
            assert_eq!(events, ["create", "destroy"]);
        } else {
            assert_eq!((end.outcome, end.code, end.logs.as_str()), (Outcome::Exited, Some(0), "ran\n"));
            assert_eq!(events, ["create", "start", "die", "destroy"]);
        }
        second.stop().await;
    }
    docker(&["image", "rm", "-f", &registry.image], secs(60), false).await.unwrap();
}

async fn a_hardened_container_gets_its_limits_and_secret() {
    let script = "touch /rootfile 2>/dev/null && echo root writable || echo root read-only; \
                  touch /scratch/f && echo tmpfs writable; \
                  grep -E '^(CapEff|NoNewPrivs)' /proc/self/status; echo \"token=$TOKEN plain=$PLAIN\"";
    let mut spec = spec("hardened", script);
    spec.read_only_root = true;
    spec.drop_all_capabilities = true;
    spec.no_new_privileges = true;
    spec.init = true;
    spec.pids_limit = Some(64);
    spec.cpu_millis = Some(500);
    spec.memory_bytes = Some(64 << 20);
    spec.tmpfs.push(Tmpfs::new("/scratch"));
    spec.env.insert("PLAIN".into(), "visible".into());
    spec.secret_env.insert("TOKEN".into(), "s3cret-e2e".into());
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.contains("root read-only\n"), "{logs}");
    assert!(logs.contains("tmpfs writable\n"), "{logs}");
    assert!(logs.contains("CapEff:\t0000000000000000\n"), "{logs}");
    assert!(logs.contains("NoNewPrivs:\t1\n"), "{logs}");
    assert!(logs.contains("token=s3cret-e2e plain=visible\n"), "{logs}");
    let limits = "{{.HostConfig.PidsLimit}} {{.HostConfig.NanoCpus}} {{.HostConfig.Memory}} {{.HostConfig.MemorySwap}}";
    let expected = format!("64 500000000 {} {}", 64 << 20, 64 << 20);
    assert_eq!(docker_inspect(limits, &spec.name).await.unwrap(), expected);
    runtime().remove(&spec.name).await.unwrap();
}

/// A container `name(suffix)` of [`SECRETS_IMAGE`] with `secret_files`, a read-only root, user `1000:1000` and a tmpfs
/// at `/run/secrets` owned by `owner` with mode 0700, that runs `script` in `sh -c`.
fn secret_spec(suffix: &str, owner: u32, script: &str) -> ContainerSpec {
    let mut spec = spec(suffix, script);
    spec.image = SECRETS_IMAGE.into();
    spec.secret_files = true;
    spec.read_only_root = true;
    spec.init = true;
    spec.user = Some("1000:1000".into());
    let mut tmpfs = Tmpfs::new("/run/secrets");
    tmpfs.uid = Some(owner);
    tmpfs.gid = Some(owner);
    tmpfs.mode = Some(0o700);
    spec.tmpfs.push(tmpfs);
    spec
}

fn secret_file(path: &str, contents: &str, mode: u32) -> CopyFile {
    let mut file = CopyFile::new(path, contents);
    file.mode = mode;
    file
}

/// Scenarios: Files on a tmpfs, and A hardened container gets its files on a tmpfs.
async fn secret_files_reach_a_tmpfs_of_a_hardened_container() {
    let script = "grep -q ' /run/secrets tmpfs ' /proc/mounts && echo on a tmpfs; echo umask $(umask); \
                  for f in /run/secrets/key /run/secrets/token; do stat -c '%n %u:%g %a' $f; cat $f; echo; done";
    let spec = secret_spec("secret-files", 1000, script);
    runtime().create(&spec).await.unwrap();
    let files =
        [secret_file("/run/secrets/key", "s3cret-key", 0o400), secret_file("/run/secrets/./token", "t0ken", 0o440)];
    runtime().start_with_files(&spec.name, &files).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.contains("on a tmpfs\n"), "{logs}");
    assert!(logs.contains("umask 0022\n"), "the command keeps the image's umask: {logs}");
    assert!(logs.contains("/run/secrets/key 1000:1000 400\ns3cret-key\n"), "{logs}");
    assert!(logs.contains("/run/secrets/token 1000:1000 440\nt0ken\n"), "{logs}");
    let diff = docker(&["diff", &spec.name], secs(60), true).await.unwrap().text;
    assert!(!diff.contains("/run/secrets/"), "no file below the tmpfs in the container's layer: {diff}");
    let config = docker(&["inspect", &spec.name], secs(60), true).await.unwrap().text;
    assert!(!config.contains("s3cret-key") && !config.contains("t0ken"), "{config}");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: Started without files.
async fn start_of_a_container_with_secret_files_runs_it_without_any() {
    let spec = secret_spec("secret-none", 1000, "echo files: $(ls -A /run/secrets | wc -l)");
    runtime().create(&spec).await.unwrap();
    runtime().start(&spec.name).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.contains("files: 0\n"), "{logs}");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenarios: A file outside a tmpfs, and Files without the flag.
async fn a_refused_secret_file_leaves_the_container_created() {
    let spec = secret_spec("secret-outside", 1000, "echo never");
    runtime().create(&spec).await.unwrap();
    let outside = [secret_file("/etc/key", "s3cret", 0o400)];
    let error = runtime().start_with_files(&spec.name, &outside).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidSpec, "{error}");
    assert!(!error.message.contains("s3cret"), "{error}");
    assert_eq!(status(&spec.name).await, ContainerStatus::Created);

    let mut plain = spec.clone();
    plain.name = name("secret-unflagged");
    plain.secret_files = false;
    runtime().create(&plain).await.unwrap();
    let inside = [secret_file("/run/secrets/key", "s3cret", 0o400)];
    assert_eq!(kind(runtime().start_with_files(&plain.name, &inside).await), ErrorKind::InvalidSpec);
    assert_eq!(status(&plain.name).await, ContainerStatus::Created);
    runtime().remove(&spec.name).await.unwrap();
    runtime().remove(&plain.name).await.unwrap();
}

/// Scenario: A tmpfs the user cannot write.
async fn a_tmpfs_the_user_cannot_write_exits_1_before_the_command() {
    let spec = secret_spec("secret-unwritable", 0, "echo the command ran");
    runtime().create(&spec).await.unwrap();
    runtime().start_with_files(&spec.name, &[secret_file("/run/secrets/key", "s3cret", 0o400)]).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 1 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.contains("cicada: cannot write the secret file /run/secrets/key\n"), "{logs}");
    assert!(!logs.contains("the command ran"), "{logs}");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: The stream breaks. The CLI attaches stdin from `/dev/null`, which ends before the end line.
async fn a_broken_stream_exits_1_before_the_command() {
    let spec = secret_spec("secret-broken", 1000, "echo the command ran");
    runtime().create(&spec).await.unwrap();
    docker(&["start", "-a", "-i", &spec.name], secs(60), false).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 1 });
    let logs = runtime().logs(&spec.name, 100).await.unwrap();
    assert!(logs.contains("cicada: the secret files did not arrive\n"), "{logs}");
    assert!(!logs.contains("the command ran"), "{logs}");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: The stream breaks, without an init process: Docker's record proves that the command never ran, so the
/// container has the reason of it, and a create makes it again, which gets its files and runs.
async fn a_container_without_its_secret_files_is_made_again() {
    let mut spec = secret_spec("secret-lost", 1000, "cat /run/secrets/key");
    spec.init = false;
    runtime().create(&spec).await.unwrap();
    docker(&["start", "-a", "-i", &spec.name], secs(60), false).await.unwrap();
    let lost = ContainerStatus::Failed { code: Some(1), reason: SECRET_FILES_LOST.into() };
    assert_eq!(ended(&spec.name).await, lost);

    runtime().create(&spec).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Created, "made again");
    let files = [secret_file("/run/secrets/key", "s3cret-key", 0o400)];
    runtime().start_with_files(&spec.name, &files).await.unwrap();
    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
    assert_eq!(runtime().logs(&spec.name, 100).await.unwrap().trim(), "s3cret-key");
    runtime().create(&spec).await.unwrap();
    assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code: 0 }, "one that ran is kept");
    runtime().remove(&spec.name).await.unwrap();

    // A spec without secret files replaces a lost container too.
    let mut plain = secret_spec("secret-lost-plain", 1000, "echo plain");
    plain.init = false;
    runtime().create(&plain).await.unwrap();
    docker(&["start", "-a", "-i", &plain.name], secs(60), false).await.unwrap();
    assert_eq!(ended(&plain.name).await, lost);
    plain.secret_files = false;
    runtime().create(&plain).await.unwrap();
    runtime().start(&plain.name).await.unwrap();
    assert_eq!(ended(&plain.name).await, ContainerStatus::Exited { code: 0 });
    assert_eq!(runtime().logs(&plain.name, 100).await.unwrap().trim(), "plain");
    runtime().remove(&plain.name).await.unwrap();
}

/// Scenario: The caller goes away while Docker starts the container, as a node that is killed. Docker gives the start
/// up and keeps its error, and the next start runs the command, once, with its secret files.
async fn a_start_that_is_cut_off_is_started_again() {
    for secret in [false, true] {
        let mut hit = false;
        // Docker sees the caller go for a few milliseconds of a start only, and when differs by machine.
        for attempt in 0..200 {
            let mut spec = secret_spec("cut-off", 1000, "echo ran; cat /run/secrets/key 2>/dev/null || true");
            spec.init = false;
            spec.secret_files = secret;
            let files = [secret_file("/run/secrets/key", "s3cret-key", 0o400)];
            let files = if secret { &files[..] } else { &[] };
            runtime().create(&spec).await.unwrap();
            let start = runtime().start_with_files(&spec.name, files);
            let cut_off = tokio::time::timeout(Duration::from_millis(attempt % 50), start).await.is_err();
            tokio::time::sleep(Duration::from_millis(300)).await;
            let error = docker(&["inspect", "-f", "{{.State.Error}}", &spec.name], secs(60), true).await.unwrap().text;
            hit = cut_off && error.contains("context canceled");
            if hit {
                assert_eq!(status(&spec.name).await, ContainerStatus::Created, "{error}");
                runtime().start_with_files(&spec.name, files).await.unwrap();
                assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 0 });
                let logs = runtime().logs(&spec.name, 100).await.unwrap();
                assert_eq!(logs.matches("ran").count(), 1, "{logs}");
                assert_eq!(logs.contains("s3cret-key"), secret, "{logs}");
            }
            runtime().remove(&spec.name).await.unwrap();
            if hit {
                break;
            }
        }
        assert!(hit, "no start was cut off while Docker made it");
    }
}

/// Runs a container with secret files by hand, as a node of the store would that reads its state too late or dies:
/// starts it with `stdin`, whatever its state is, and waits for its end.
async fn start_by_hand(name: &str, stdin: &[u8]) {
    let mut start = tokio::process::Command::new(cli())
        .args(["start", "-a", "-i", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    start.stdin.take().unwrap().write_all(stdin).await.unwrap();
    tokio::time::timeout(secs(60), start.wait()).await.unwrap().unwrap();
}

/// What a node writes to the stdin of a container with the one secret file `/run/secrets/key`, `s3cret`.
const KEY_ON_STDIN: &[u8] = b"400 6 /run/secrets/key\ns3cretend\n";

/// Scenario: Two nodes start one container, and one of the starts loses the files. Docker keeps one log for both, and
/// the command is silent and exits as a container without its files does. Whichever start ran it, it is not run again.
async fn a_silent_command_beside_a_lost_start_is_not_run_again() {
    for (case, starts) in [("lost-first", [&b""[..], KEY_ON_STDIN]), ("lost-last", [KEY_ON_STDIN, &b""[..]])] {
        let mut spec = secret_spec(&format!("secret-{case}"), 1000, "exit 1");
        spec.init = false;
        runtime().create(&spec).await.unwrap();
        for stdin in starts {
            start_by_hand(&spec.name, stdin).await;
        }
        let logs = runtime().logs(&spec.name, 100).await.unwrap();
        assert_eq!(logs.lines().count(), 2, "{case}: the log of the lost start alone: {logs}");
        assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 1 }, "{case}");
        runtime().create(&spec).await.unwrap();
        assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code: 1 }, "{case}: kept");
        runtime().remove(&spec.name).await.unwrap();
    }
}

/// Scenario: A start that comes too late. Between the look at the container and its start, another node starts it and
/// its command runs to its end: the late start runs no command, and leaves no container that waits for its files. The
/// runtime reaches Docker through a socket of the test, which holds its start back for the other node's.
async fn a_start_that_comes_too_late_runs_no_command() {
    let mut spec = secret_spec("secret-late", 1000, "echo the command ran");
    spec.init = false;
    runtime().create(&spec).await.unwrap();

    let host = context_host().map(str::to_owned).unwrap_or_else(|| std::env::var("DOCKER_HOST").unwrap());
    let docker_socket = host.strip_prefix("unix://").expect("a Docker on a Unix socket").to_owned();
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("late.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let name = spec.name.clone();
    let proxy = tokio::spawn(async move {
        loop {
            let (client, _) = listener.accept().await.unwrap();
            let daemon = tokio::net::UnixStream::connect(&docker_socket).await.unwrap();
            let name = name.clone();
            tokio::spawn(async move {
                let ((mut asks, mut gets), (mut answers, mut takes)) = (client.into_split(), daemon.into_split());
                let answers = tokio::spawn(async move { tokio::io::copy(&mut answers, &mut gets).await });
                let mut bytes = vec![0; 64 * 1024];
                while let Ok(n @ 1..) = asks.read(&mut bytes).await {
                    let head = String::from_utf8_lossy(&bytes[..n]);
                    if head.lines().next().is_some_and(|line| line.contains("/start HTTP/")) {
                        start_by_hand(&name, KEY_ON_STDIN).await;
                    }
                    takes.write_all(&bytes[..n]).await.unwrap();
                }
                let _ = takes.shutdown().await;
                let _ = answers.await;
            });
        }
    });
    let late = DockerRuntime::connect_to(&format!("unix://{}", socket.display())).unwrap();
    late.start_with_files(&spec.name, &[secret_file("/run/secrets/key", "s3cret", 0o400)]).await.unwrap();
    proxy.abort();

    assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 137 }, "killed before it got its files");
    assert_eq!(runtime().logs(&spec.name, 100).await.unwrap(), "the command ran\n", "once");
    runtime().remove(&spec.name).await.unwrap();
}

/// Scenario: A command that reads the command line of its process and prints what a container without its files prints,
/// and exits with the same code: its end stays its own, and a create keeps the container. The second time it is a
/// script without `#!` in an image whose `/bin/sh` is bash, which runs such a script in its own process.
async fn a_command_that_says_its_files_did_not_arrive_is_not_made_again() {
    let script = "name=$(tr '\\0' '\\n' < /proc/1/cmdline \
                  | grep -o 'cicada-secret-files-[0-9a-f]\\{32\\}' | tail -n 1); \
                  echo \"cicada: the command never ran: ${name:-unknown}\" >&2; \
                  echo 'cicada: the secret files did not arrive' >&2; exit 1";
    let image = name("bash-sh");
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("liar"), script).unwrap();
    let dockerfile = format!("FROM {IMAGE}\nCOPY liar /liar\nRUN ln -sf bash /bin/sh && chmod 755 /liar\n");
    std::fs::write(folder.path().join("Dockerfile"), dockerfile).unwrap();
    let built = docker_blocking(&["build", "-t", &image, folder.path().to_str().unwrap()]);
    assert!(built.ok(), "{}", built.text);

    let sh = secret_spec("secret-liar", 1000, script);
    let mut bash = secret_spec("secret-liar-bash", 1000, script);
    bash.image = image.clone();
    bash.pull = PullPolicy::Never;
    (bash.entrypoint, bash.command) = (Some(vec!["/liar".into()]), None);
    for mut spec in [sh, bash] {
        spec.init = false;
        runtime().create(&spec).await.unwrap();
        let files = [secret_file("/run/secrets/key", "s3cret-key", 0o400)];
        runtime().start_with_files(&spec.name, &files).await.unwrap();
        assert_eq!(ended(&spec.name).await, ContainerStatus::Exited { code: 1 }, "{}", spec.name);
        let logs = runtime().logs(&spec.name, 100).await.unwrap();
        let said = "cicada: the command never ran: unknown\ncicada: the secret files did not arrive\n";
        assert_eq!(logs, said, "{}: nothing to find", spec.name);
        runtime().create(&spec).await.unwrap();
        assert_eq!(status(&spec.name).await, ContainerStatus::Exited { code: 1 }, "{}: kept", spec.name);
        runtime().remove(&spec.name).await.unwrap();
    }
    let removed = docker_blocking(&["image", "rm", &image]);
    assert!(removed.ok(), "{}", removed.text);
}

/// Scenario: A long-running container. Docker may hold a `StdinOnce` attach open until the container stops, so a
/// start that read it to its end lasted as long as the command; the race lost 13 to 30% of starts on OrbStack, so
/// twenty starts catch it with 94% certainty or more, while a native Linux daemon may lose it less often.
async fn long_running_containers_with_secret_files_start_within_10_seconds() {
    let script = "cat > /dev/null; echo \"stdin ended, files: $(ls -A /run/secrets | wc -l)\"; \
                  cat /run/secrets/key 2>/dev/null; echo; exec sleep 300";
    let specs: Vec<ContainerSpec> = (0..20).map(|i| secret_spec(&format!("secret-long-{i}"), 1000, script)).collect();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
    let mut late = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        runtime().create(spec).await.unwrap();
        let start = async {
            if i < 19 {
                let file = secret_file("/run/secrets/key", &format!("s3cret-{i}"), 0o400);
                runtime().start_with_files(&spec.name, &[file]).await
            } else {
                runtime().start(&spec.name).await
            }
        };
        match tokio::time::timeout(secs(10), start).await {
            Ok(result) => result.unwrap(),
            Err(_) => late.push(names[i]),
        }
    }
    if late.is_empty() {
        for (i, container) in names.iter().copied().enumerate() {
            let expected =
                if i < 19 { format!("stdin ended, files: 1\ns3cret-{i}\n") } else { "stdin ended, files: 0\n".into() };
            logs_hold(container, &expected).await;
            assert_eq!(status(container).await, ContainerStatus::Running, "{container}");
        }
    }
    for container in &names {
        runtime().remove(container).await.unwrap();
    }
    assert!(late.is_empty(), "{} of 20 starts did not return within 10 s: {late:?}", late.len());
}

async fn ensures_repeat_and_an_internal_flag_conflicts() {
    let mut network = NetworkSpec::new(name("net-internal"));
    network.internal = true;
    network.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    runtime().ensure_network(&network).await.unwrap();
    runtime().ensure_network(&network).await.unwrap();
    let mut open = network.clone();
    open.internal = false;
    assert_eq!(kind(runtime().ensure_network(&open).await), ErrorKind::Conflict);
    assert_eq!(docker_inspect("{{.Internal}}", &network.name).await.unwrap(), "true");

    let mut volume = VolumeSpec::new(name("vol-repeat"));
    volume.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    runtime().ensure_volume(&volume).await.unwrap();
    runtime().ensure_volume(&volume).await.unwrap();
    let listed = docker(&["volume", "ls", "-q", "--filter", &format!("name={}", volume.name)], secs(60), true).await;
    assert_eq!(listed.unwrap().text.trim(), volume.name);
}

/// `docker network inspect -f <format> <name>`, trimmed; `None` when there is no network of that name.
async fn network_inspect(format: &str, name: &str) -> Option<String> {
    let output = docker(&["network", "inspect", "-f", format, name], secs(60), false).await.unwrap();
    output.ok().then(|| output.text.trim().to_owned())
}

/// Scenarios: A missing network, An isolated network with a label, and A name that is an id prefix.
async fn inspect_network_reads_flags_and_labels_and_creates_nothing() {
    let missing = name("inspect-missing");
    assert_eq!(runtime().inspect_network(&missing).await.unwrap(), None);
    assert_eq!(network_inspect("{{.Name}}", &missing).await, None, "inspect_network created nothing");

    let mut isolated = NetworkSpec::new(name("inspect-isolated"));
    isolated.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    isolated.labels.insert("work".into(), "w1".into());
    isolated.internal = true;
    isolated.isolated = true;
    runtime().ensure_network(&isolated).await.unwrap();
    let info = runtime().inspect_network(&isolated.name).await.unwrap().unwrap();
    assert_eq!((info.name.as_str(), info.internal, info.isolated), (isolated.name.as_str(), true, true));
    assert_eq!(info.labels, isolated.labels);

    let mut plain = NetworkSpec::new(name("inspect-plain"));
    plain.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    runtime().ensure_network(&plain).await.unwrap();
    let mut expected = NetworkInfo::new(&plain.name);
    expected.labels = plain.labels.clone();
    assert_eq!(runtime().inspect_network(&plain.name).await.unwrap(), Some(expected));

    let id = network_inspect("{{.Id}}", &isolated.name).await.unwrap();
    assert_eq!(runtime().inspect_network(&id[..12]).await.unwrap(), None, "an id prefix is not a name");
}

/// Scenarios: A network in use, A free network, and A name that is a prefix of an id. A network whose only container
/// exited is free.
async fn remove_network_keeps_one_in_use_and_never_takes_an_id_prefix() {
    let mut network = NetworkSpec::new(name("remove-net"));
    network.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    network.internal = true;
    runtime().ensure_network(&network).await.unwrap();
    let mut user = spec("remove-net-user", "sleep 600");
    user.network = Networking::Attach(vec![NetworkAttachment::new(&network.name)]);
    runtime().create(&user).await.unwrap();
    runtime().start(&user.name).await.unwrap();
    assert_eq!(runtime().remove_network(&network.name).await.unwrap(), NetworkRemoval::InUse);
    assert_eq!(network_inspect("{{.Name}}", &network.name).await.as_deref(), Some(network.name.as_str()));

    runtime().stop(&user.name, secs(1)).await.unwrap();
    assert!(matches!(ended(&user.name).await, ContainerStatus::Exited { .. }));
    let id = network_inspect("{{.Id}}", &network.name).await.unwrap();
    assert_eq!(runtime().remove_network(&id[..12]).await.unwrap(), NetworkRemoval::Absent, "an id prefix");
    assert_eq!(runtime().remove_network(&id).await.unwrap(), NetworkRemoval::Absent, "a whole id is no name either");
    assert_eq!(network_inspect("{{.Name}}", &network.name).await.as_deref(), Some(network.name.as_str()));
    assert_eq!(runtime().remove_network(&network.name).await.unwrap(), NetworkRemoval::Removed);
    assert_eq!(network_inspect("{{.Name}}", &network.name).await, None);
    assert_eq!(runtime().remove_network(&network.name).await.unwrap(), NetworkRemoval::Absent);
    runtime().remove(&user.name).await.unwrap();
}

async fn an_isolated_network_keeps_containers_from_reaching_the_host() {
    let mut open = NetworkSpec::new(name("isolation-open"));
    open.labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
    let mut internal = open.clone();
    internal.name = name("isolation-internal");
    internal.internal = true;
    let mut isolated = internal.clone();
    isolated.name = name("isolation-isolated");
    isolated.isolated = true;
    for spec in [&open, &internal, &isolated, &isolated] {
        runtime().ensure_network(spec).await.unwrap();
    }

    for (existing, requested, flag) in [
        (&open, &internal, "internal"),
        (&internal, &open, "internal"),
        (&internal, &isolated, "isolated"),
        (&isolated, &internal, "isolated"),
    ] {
        let mut requested = requested.clone();
        requested.name.clone_from(&existing.name);
        let error = runtime().ensure_network(&requested).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Conflict, "{error}");
        assert!(error.message.contains(&format!("with {flag} =")), "{error}");
    }

    let inspect = async |network: &NetworkSpec, format: &str| {
        let result = docker(&["network", "inspect", "-f", format, &network.name], secs(60), true).await.unwrap();
        result.text.trim().to_owned()
    };
    let options = r#"{{index .Options "com.docker.network.bridge.gateway_mode_ipv4"}} {{index .Options "com.docker.network.bridge.gateway_mode_ipv6"}}"#;
    assert_eq!(inspect(&isolated, options).await, "isolated isolated");

    let gateway = inspect(&internal, "{{range .IPAM.Config}}{{println .Gateway}}{{end}}")
        .await
        .lines()
        .find_map(|address| address.parse::<Ipv4Addr>().ok())
        .expect("the internal network has an IPv4 gateway");
    // What isolation means: the bridge has no host address, so the network has no gateway, and a container on it
    // has a route to its subnet only. (A probe that dials an address of the subnet proves nothing: Docker hands the
    // first one to the first container on the network, so the refusal would come from a container, not the host.)
    // The JSON, as the template prints a missing gateway as `invalid IP`.
    let config = inspect(&isolated, "{{json .IPAM.Config}}").await;
    let config: Vec<serde_json::Value> = serde_json::from_str(&config).unwrap();
    assert!(!config.is_empty() && config.iter().all(|c| c.get("Gateway").is_none()), "no gateway: {config:?}");
    let subnet = inspect(&isolated, "{{range .IPAM.Config}}{{println .Subnet}}{{end}}")
        .await
        .lines()
        .filter_map(|subnet| subnet.split_once('/'))
        .find_map(|(address, _)| address.parse::<Ipv4Addr>().ok())
        .expect("the isolated network has an IPv4 subnet");
    let mut routes = spec("isolation-routes", "cat /proc/net/route");
    routes.image = PULLED.into();
    routes.network = Networking::Attach(vec![NetworkAttachment::new(&isolated.name)]);
    runtime().create(&routes).await.unwrap();
    runtime().start(&routes.name).await.unwrap();
    assert_eq!(ended(&routes.name).await, ContainerStatus::Exited { code: 0 });
    let table = runtime().logs(&routes.name, 100).await.unwrap();
    // `/proc/net/route` writes each destination as the hex of its bytes in memory order: 192.168.171.0 is 00ABA8C0.
    let destinations: Vec<&str> = table.lines().skip(1).filter_map(|line| line.split_whitespace().nth(1)).collect();
    assert_eq!(destinations, [format!("{:08X}", u32::from_le_bytes(subnet.octets()))], "{table}");
    runtime().remove(&routes.name).await.unwrap();

    const PORT: &str = "39483";
    let listener = name("isolation-listener");
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    let script = format!(
        "mkdir -p /tmp/www && echo isolation-test > /tmp/www/index.html && exec httpd -f -p {PORT} -h /tmp/www"
    );
    let run = ["run", "-d", "--network", "host", "--name", &listener, "--label", &label, PULLED, "sh", "-c", &script];
    docker(&run, secs(60), true).await.expect("start the listener on the Docker host network");
    let local_url = format!("http://127.0.0.1:{PORT}/");
    eventually("the listener on the host network", secs(15), async || {
        let probe = ["exec", &listener, "wget", "-Y", "off", "-T", "2", "-O", "-", &local_url];
        let result = docker(&probe, secs(5), true).await?;
        Ok(result.text.lines().any(|line| line == "isolation-test").then_some(()))
    })
    .await;

    // The control: on a plain internal network the host listener answers through the gateway.
    let mut probe = spec("isolation-control", &format!("exec nc -n -z -w 3 {gateway} {PORT}"));
    probe.image = PULLED.into();
    probe.network = Networking::Attach(vec![NetworkAttachment::new(&internal.name)]);
    runtime().create(&probe).await.unwrap();
    runtime().start(&probe.name).await.unwrap();
    assert_eq!(ended(&probe.name).await, ContainerStatus::Exited { code: 0 }, "probe to {gateway}");
    runtime().remove(&probe.name).await.unwrap();
    runtime().remove(&listener).await.unwrap();
}

async fn a_sweep_removes_in_order_and_skips_a_network_in_use() {
    const RUN: &str = "cicada-rs-e2e-run";
    for run in ["a", "b"] {
        let mut network = NetworkSpec::new(name(&format!("sweep-net-{run}")));
        let mut volume = VolumeSpec::new(name(&format!("sweep-vol-{run}")));
        for labels in [&mut network.labels, &mut volume.labels] {
            labels.insert(CONTAINER_LABEL.0.into(), CONTAINER_LABEL.1.into());
            labels.insert(RUN.into(), run.into());
        }
        runtime().ensure_network(&network).await.unwrap();
        runtime().ensure_volume(&volume).await.unwrap();
        for n in 1..=2 {
            let mut spec = spec(&format!("sweep-{run}{n}"), "sleep 600");
            spec.labels.insert(RUN.into(), run.into());
            spec.network = Networking::Attach(vec![NetworkAttachment::new(&network.name)]);
            spec.mounts.push(Mount::new(MountKind::Volume, &volume.name, "/work"));
            runtime().create(&spec).await.unwrap();
            runtime().start(&spec.name).await.unwrap();
        }
    }
    // A running container without the run label on the network of `a`.
    let mut user = spec("sweep-user", "sleep 600");
    user.network = Networking::Attach(vec![NetworkAttachment::new(name("sweep-net-a"))]);
    runtime().create(&user).await.unwrap();
    runtime().start(&user.name).await.unwrap();

    let swept = runtime().sweep(&Label::new(RUN, "a")).await.unwrap();
    assert_eq!(swept.containers, [name("sweep-a1"), name("sweep-a2")]);
    assert!(swept.networks.is_empty(), "{swept:?}");
    assert_eq!(swept.volumes, [name("sweep-vol-a")]);
    assert_eq!(swept.skipped.len(), 1, "{swept:?}");
    assert_eq!(
        (swept.skipped[0].resource, swept.skipped[0].name.as_str()),
        (Resource::Network, name("sweep-net-a").as_str())
    );
    assert!(!swept.skipped[0].reason.is_empty());

    let b = runtime().list(&Label::new(RUN, "b")).await.unwrap();
    let names: Vec<&str> = b.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, [name("sweep-b1"), name("sweep-b2")]);
    assert!(b.iter().all(|s| s.status == ContainerStatus::Running));
    assert!(docker_inspect("{{.Name}}", &name("sweep-net-b")).await.is_some());
    assert!(docker_inspect("{{.Name}}", &name("sweep-vol-b")).await.is_some());
    assert!(docker_inspect("{{.Name}}", &name("sweep-net-a")).await.is_some(), "skipped, still there");
    assert_eq!(status(&name("sweep-a1")).await, ContainerStatus::Missing);

    runtime().remove(&user.name).await.unwrap();
    let rest = runtime().sweep(&suite_label()).await.unwrap();
    assert!(rest.skipped.is_empty(), "{rest:?}");
    assert!(rest.networks.contains(&name("sweep-net-a")), "{rest:?}");
}
