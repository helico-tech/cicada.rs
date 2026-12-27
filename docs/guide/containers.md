# Run containers

Run a container from a flow or from host code with one call, and get its exit code and the end of its log:

```rust,no_run
use cicada::prelude::*;
use cicada::actors::{Flow, FlowActor, Step};
use cicada::app::App;
use cicada::containers::{ContainerActor, ContainerSettings, ContainerSteps, DockerRuntime, Run};

struct Hello;

impl Flow for Hello {
    const TYPE: &'static str = "hello";
    type Input = String;
    type Output = String;

    async fn run(&self, step: &mut Step, name: String) -> Result<String, HandlerError> {
        let end = step.container("echo", Run::image("alpine:3").cmd(["echo", &name])).await?;
        Ok(end.into_success()?.logs)
    }
}

fn main() -> std::process::ExitCode {
    let settings = ContainerSettings::new("job-").expect("a valid prefix");
    App::new()
        .host(ContainerActor::generic(DockerRuntime::new(), settings))
        .host(FlowActor::new(Hello))
        .run()
}
```

This needs the features `app`, `docker` and a store of `cicada` ([install](../how-to/install.md#choose-the-features)).

## Run a container in one call

Host `ContainerActor::generic(runtime, settings)` once. It is the ready-made container actor, of the type
`cicada.container`. The settings give the start of every container's name, here `job-`; the other
[settings](#host-and-start) have defaults.

**Describe the container** with `Run`:

| Call | What it sets |
| --- | --- |
| `Run::image("rust:1")` | The image; a missing one is pulled |
| `.cmd(["cargo", "test"])`, `.entrypoint([..])` | The program and its arguments; for a shell, `["sh", "-c", "…"]` |
| `.env("NAME", "value")`, `.workdir("/work")`, `.user("1000:1000")` | As `docker run` has them |
| `.cpus(1.5)`, `.memory_mib(512)` | Limits; none by default |
| `.timeout(Duration::from_secs(600))` | Stops the container after that time. It wins over the settings' `timeout` |
| `.outputs("/out")` | [Keeps the files](#keep-the-files-of-a-run) of that folder, or that one file, at the end |

A `Run` is saved in the store and shown by the API, so **put no secret in it**. For secrets, mounts, networks, input
files or progress, [define a job](#define-a-job) of your own.

### Keep the files of a run

With `.outputs("/out")` the files of that folder are stored when the container ends, also when it failed: at most 1,000
files and 64 MiB. Give the actor a store for them. The whole log of each container then goes there too:

```rust
use std::sync::Arc;

use cicada::containers::{ContainerActor, ContainerSettings, FolderOutputStore, Run};
# use cicada::containers::FakeRuntime;
# let docker = FakeRuntime::new();

let store = Arc::new(FolderOutputStore::new("/var/lib/myapp/outputs"));
let actor = ContainerActor::generic(docker, ContainerSettings::new("job-")?).with_store(store);
let run = Run::image("rust:1").cmd(["cargo", "doc", "--target-dir", "/out"]).outputs("/out");
# let _ = (actor, run);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`outputs` in the end of the run says how many files were stored and what was left out, and [the routes of container
jobs](#download-the-files-of-a-job) give the files. Without a store no file is kept, and the end has no `outputs`. The
path must be absolute, without `..`; another one ends the run `notStarted`. Nothing removes the files when the run is
deleted, so [let the store expire them](#retention).

### In a flow

Import the trait `ContainerSteps`, and `step.container(id, run)` runs the container as a step of the
[flow](actors.md#flows). The run waits without holding a turn. When the node stops meanwhile, the next one goes
on: the container is started once, and the flow gets its end. The container is [removed at its
end](#removal-at-the-end).

**A run that is cancelled, or fails, stops its containers.** It ends once each container that still ran is stopped, and
the container is then removed. Your flow's `on_cancel` has nothing to do for it. Two things can make the run stay
`cancelling` for a while:

- **Docker does not answer.** The container's actor gives up after 10 errors by default: about 6 minutes when the
  connection is refused, and longer when Docker hangs, as each try then first waits up to 2 minutes for its answer. The
  run then ends, but **its container may still run**. The actor keeps trying to remove it, and does so once Docker is
  back.
- **The image is still being pulled.** The cancel waits until that turn is done, which may take up to an hour. The
  command does not start then.

A run that you **delete** cleans up nothing: its container runs on, and the [orphan
watch](#find-containers-without-their-actor) finds it. So cancel a run before you delete it.

The step returns a [`ContainerEnd`](#the-end) for **every** end: also when the program fails, the image does not exist
or the time runs out. Do one of two things with it, and the compiler warns when you do neither:

- `end.into_success()?` ends the flow at once unless the program exited with 0. The error has the reason and the last
  lines of the log.
- `end.success()` says whether it did, so that you can go on:

<!-- doctest
# use cicada::prelude::*;
# use cicada::actors::Step;
# async fn lint(step: &mut Step) -> Result<Option<String>, HandlerError> {
@@7
# }
-->
```rust
use cicada::containers::{ContainerSteps, Run};

let end = step.container("lint", Run::image("rust:1").cmd(["cargo", "clippy"])).await?;
if !end.success() {
    return Ok(Some(format!("{}: {}", end.reason, end.logs))); // such as "exited with code 101: …"
}
Ok(None)
```

`end.code` is the exit code and `end.logs` the end of the output, 200 lines or 16 KiB by default. `id` has at most 93
characters. The container's name is the prefix, the run's key, the step's id and a random part, such as
`job-r1-lint-3f9a0c1d`, so you find it in `docker ps`.

### In host code

`Containers` does the same without a flow, on a node (`&system`), with an HTTP client (`&client`) or in a hook of an
`App` (`&*api`):

<!-- doctest
# use cicada::containers::{ContainerActor, ContainerEnd, ContainerRuntime, ContainerSettings, ContainerStatus};
# use cicada::containers::{FakeRuntime, Label, PREFIX_LABEL};
# use cicada::test::TestActors;
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let fake = FakeRuntime::new();
# let actor = ContainerActor::generic(fake.clone(), ContainerSettings::new("job-")?);
# let test = TestActors::builder().with(|node| node.host(actor)).build().await?;
# let system = test.system().clone();
# let host = async {
@@6
# Ok::<_, Box<dyn std::error::Error>>(end)
# };
# let node = async {
#     for _ in 0..2 {
#         tokio::task::yield_now().await;
#         test.run_until_idle().await;
#         let running = fake.list(&Label::new(PREFIX_LABEL, "job-")).await.unwrap();
#         fake.exit_with(&running[0].name, ContainerStatus::Exited { code: 0 });
#         test.advance_time_by(std::time::Duration::from_secs(3)).await;
#     }
# };
# let (end, ()) = tokio::join!(host, node);
# assert!(end?.success());
# Ok(())
# }
-->
```rust
use cicada::containers::{Containers, Run};

let containers = Containers::new(&system);
let end: ContainerEnd = containers.run(Run::image("alpine:3").cmd(["echo", "hello"])).await?;
println!("{:?}: {}", end.code, end.logs);
let end = containers.run_as("report-2026-12-24", Run::image("report:1")).await?;
```

- `run` runs a new container at each call. It returns once the container is removed and its actor deleted. Two things
  can stay:
  - **The actor, when your code stops or drops the call.** The container goes on to its end: give it a `timeout` when it
    may hang. Find such actors with `myapp get actors --prefix cicada.container/run-`, and delete one once its phase is
    `removed`.
  - **The log, when the actor has an [output store](#outputs-at-the-end)** and no [`output_retention`](#retention). It
    stays in the store under the container's name, such as `job-run-…`, which the end does not tell you. To read the log
    later, use `run_as`. To be rid of old logs, let [the store expire them](#retention).
- `run_as(key, run)` runs the container of that key once. Call it again with the same key, such as after a crash of
  your code, and it waits for the same container or returns its saved end; the `Run` of a later call is ignored. The
  key has only `A-Za-z0-9_.-`.

**When `run` cannot clean up**, it still returns the end, and a warning in the log names the actor that stays and says
why:

- The container stays. `remove_on_end` is off, the container had an end [that keeps it](#removal-at-the-end), such as
  `runtimeErrors`, or Docker could not remove it within 10 seconds. The actor is then what knows the container. For the
  first two, look at the container, send the actor `Remove` and delete it later.
- The actor has an [`output_retention`](#retention) and still has stored outputs to delete.
- The server refused the delete. A `worker` token does not cover it, nor the reads that `run` needs, and one with
  `read,worker` covers only those reads: use an [operator token](app.md#authentication).
- The delete got no answer for a minute. It may have been applied, so the warning says that the actor "may stay".

**The actor of `run_as` stays**, as `cicada.container/<key>` with its end. That makes the call safe to repeat. When you
no longer need that, delete it, and the key runs a new container. Do it some time after the call, once the actor's
phase is `removed`: a container that is not removed yet would stay in Docker.

<!-- doctest
# use cicada::test::TestActors;
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let test = TestActors::builder().build().await?;
# let system = test.system().clone();
@@7
# assert!(!forget(&system, "report-2026-12-24").await?);
# Ok(())
# }
-->
```rust
use cicada::{ActorApiError, ActorCalls};
use cicada::containers::{Container, GenericJob};

/// `false` when there is no such actor.
async fn forget(actors: &dyn ActorCalls, key: &str) -> Result<bool, ActorApiError> {
    actors.delete(&Container::<GenericJob>::named(key)).await
}
```

### Choose what may run

**The ready-made actor runs every image it is asked for.** Whoever may create actors on the node, such as through its
[HTTP API](http.md), runs any program on the machine of your Docker, with a network. That is fine on your own machine.
On a node that others can reach, name the images:

<!-- doctest
# use cicada::containers::{ContainerActor, ContainerSettings, FakeRuntime};
# let docker = FakeRuntime::new();
# let settings = ContainerSettings::new("job-")?;
@@1
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
let actor = ContainerActor::generic(docker, settings).images(["alpine:3", "rust:*", "ghcr.io/acme/*"])?;
```

An entry is a whole name, a name with any tag (`rust:*`) or everything below a path (`ghcr.io/acme/*`). It is compared
with the text of the request: `alpine:3` does not allow `alpine`. Another image ends the container `failed` with the
kind `notStarted` and the reason ``the image `evil:1` is not one this node runs; it allows …``.

The [wire contract](../reference/contracts/cicada.container.json) has the exact request.
[`tests/run.rs`](../../crates/cicada-containers/tests/run.rs) tests both forms on the
[fake runtime](#test-with-the-fake).

## The levels below

Under the one call are two levels, for what it does not cover:

- **The runtime**, `ContainerRuntime`: calls on containers, networks and volumes, found by names you choose. Call it
  from host code or a task of its own, for work such as following logs or collecting files.
- **[The container actor](#the-container-actor)**, `ContainerActor`: one durable actor per container, which creates,
  starts, watches, stops and removes it, and reports its end once to a target you name. You write the job: what
  container a request makes.

The features of `cicada` for this module: `containers` for the module alone, `docker` for `DockerRuntime`, `objects` for
[`ObjectOutputStore`](#share-outputs-between-nodes) (`objects-aws` or `objects-azure` for S3 or Azure Blob), and `test`,
in dev-dependencies, for `FakeRuntime`. Nothing in Cicada needs containers but this module and [agent runs](agents.md)
([ADR 0056](../adr/0056-shared-external-resource-crates.md)).

The rustdoc has more examples (generate it with `cargo doc -p cicada-containers --all-features --no-deps`),
and [`tests/actor.rs`](../../crates/cicada-containers/tests/actor.rs) tests the container actor end to end.

## Choose a runtime

| Runtime | Use it for |
| --- | --- |
| `DockerRuntime` (feature `docker`) | A Docker Engine, local or over plain TCP |
| `FakeRuntime` (feature `test`) | Tests on virtual time; see [Test with the fake](#test-with-the-fake) |
| Your own `impl ContainerRuntime` | Another engine; see [Write or wrap a runtime](#write-or-wrap-a-runtime) |

The trait is an `async_trait` and works as `Arc<dyn ContainerRuntime>`. No public item names a Docker client type.

### Connect to Docker

`DockerRuntime::new()` uses the Docker the `docker` CLI uses, in this order: `DOCKER_HOST` (`unix://`, `tcp://` or
`http://`); else the context `DOCKER_CONTEXT` names; else `/var/run/docker.sock` when it exists; else the CLI's current
context (`docker context use`). So on a Mac with OrbStack, Colima or Docker Desktop it works without a link at
`/var/run/docker.sock`.

`new()` never fails: it looks for Docker at the first call. So your host starts, and every command of its binary works,
while Docker is stopped. Until Docker is up, calls fail with the retryable `DaemonUnavailable`, and each call looks
again. It needs Docker 25 or later and the host's Tokio runtime. Two other constructors return an error instead:

- `connect()` looks for Docker at once, for a host that must not start without it. A socket that does not exist is an
  error then; a daemon that does not answer still shows at the first call.
- `connect_to(host)` takes an endpoint you know, for a setup the CLI's settings do not name.

<!-- doctest
@@5
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust,no_run
use cicada::containers::DockerRuntime;

let local = DockerRuntime::new(); // as the docker CLI finds it, at the first call
let remote = DockerRuntime::connect_to("tcp://build-host:2375")?; // an endpoint you give
let service = DockerRuntime::new().docker_config("/srv/ci/.docker"); // the logins of a service user
```

- A machine with a working local socket keeps using it whatever the current context is; only `DOCKER_CONTEXT` or
  `DOCKER_HOST` move it. Set `DOCKER_CONTEXT` when `docker` and your host must agree.
- There is no TLS. A TLS context, an `https://` or `ssh://` endpoint and a context that cannot be read fail with
  `Other`, naming the context; nothing falls back to the socket. Set `DOCKER_HOST` to a plain endpoint, or use
  `connect_to`. A context whose socket is missing is `DaemonUnavailable`.
- The context is read until a call reached Docker, or once with `connect()`: switching contexts later does not move a
  runtime. `docker_config(dir)` sets only where pulls find logins, not where contexts are found.

**Keep secrets out of logs.** bollard logs request bodies, secret environment included, at `debug` under the target
`bollard`. The logging of `App::run` (`serve`, `worker`) caps that target at `info`, whatever `RUST_LOG`
says, so `RUST_LOG=debug` is safe; the cap cannot be lifted. A host that installs its own `tracing` subscriber puts
`cicada::app::log_filter` on each layer that writes. It takes the syntax of `RUST_LOG`:

<!-- doctest
# fn main() -> Result<(), tracing_subscriber::filter::ParseError> {
@@5
# Ok(()) }
-->
```rust
use tracing_subscriber::prelude::*;

tracing_subscriber::registry()
    .with(tracing_subscriber::fmt::layer().with_filter(cicada::app::log_filter("debug")?))
    .init();
```

The cap is per layer: a layer without `log_filter` writes what its own filter lets through, `bollard=debug` included.
Secrets inside bollard's `info` and higher lines are not redacted; none are known. The backend itself logs nothing, and
its error messages never hold a secret value. The Docker socket gives root on the machine: never mount it into a
container you do not trust.

### Private images

`create` pulls a missing image with the machine's `docker login`, so `docker login <registry>` on the machine is
enough. At each pull it reads `config.json`, as the Docker CLI does, from the folder set with
`DockerRuntime::new().docker_config(dir)`, else `DOCKER_CONFIG`, else `$HOME/.docker`; a login made while the host
runs counts. For the image's registry it takes the helper that `credHelpers` names, else the `credsStore` helper
(Docker Desktop and OrbStack keep logins there), else the `auths` entry. A helper runs as
`docker-credential-<name> get` from `PATH` and is killed after 10 seconds.

A missing or broken file, a registry without an entry or a failing helper gives a pull without credentials, so a
public image still works. The message of a failed pull ends with where its credentials came from or why there were
none, such as `(no credentials for registry.example.com)`; never with a credential. A refused login keeps its kind:
Docker Hub and `registry:2` say "pull access denied" (`ImageNotFound`), others "unauthorized" (`Other`, which the
container actor retries).

- Run `docker login` as the user the host runs as. A service whose `$HOME` is another user's reads that user's
  `~/.docker`: give it the folder with `docker_config` or `DOCKER_CONFIG`.
- On Windows, set one of the two: without them the runtime reads only `$HOME/.docker`, not the profile folder.
- A keychain helper that waits for a prompt is killed after 10 seconds, and the pull runs without credentials.
- Cicada never logs in itself. Credentials never go into the spec, the store, a log line or an error.

### Local images

An image built on the machine, such as `factory/proxy:dev`, has a name that a public registry may hold for someone
else's image: with the default pull policy, a fresh machine without it pulls that image from Docker Hub's `factory`
namespace and runs it. Set `spec.pull = PullPolicy::Never` for local images: a missing one then fails
`create` with `ImageNotFound`, and no registry is contacted. Use `PullPolicy::Always` when a tag such as `:latest`
must be the registry's current image at every create.

### The runtime's machine

`runtime.info().await` returns a `RuntimeInfo` with `arch` (`amd64`, `arm64`, `arm`) and `os` (`linux`), in the
spelling of image platforms, so you can compare them with an image's platform as they are. These are Go's names, not
Rust's `std::env::consts::ARCH` (`x86_64`, `aarch64`); `arm` does not say `v6` or `v7`. The call changes nothing and
also shows that the runtime answers, so a host that offers work only while its runtime answers can call it each round.

`RuntimeInfo` also has `id`: Docker's daemon id from `/info`, the same for every node that talks to that
daemon, or `None` when the runtime gives none. Use it as a placement member's
[resource key](actors.md#placement-pool), so two nodes on one daemon do not offer its places twice. Docker does not
promise the id's format: compare it, never parse it. Fetching it is a second call, to `/info`, which can take seconds on
a busy daemon. The fake has no id until `set_info(RuntimeInfo::new("arm64", "linux").with_id("daemon-1"))`.

Treat every error but `Unsupported` as "not here this round": an unreachable Docker is `DaemonUnavailable`, but one
that answers and is not healthy (an engine that is starting, a Docker below version 25) is `Other`. The call has no
time limit of its own and bollard gives up after 120 seconds, so wrap it in `tokio::time::timeout` for a fast answer.

## Runtime calls

Every call is safe to repeat, so a turn replayed after a crash can call the runtime again without harm:

| Call | What it does |
| --- | --- |
| `create(&spec)` | Creates the container `spec.name`, pulling the image as its pull policy says; keeps an existing container of that name without comparing it or pulling, except one whose [secret files never arrived](#a-start-without-its-secret-files), which it makes again; fails with `Conflict` when the spec carries the [prefix label](#rules-for-hosts) and that container does not carry the same one |
| `copy_in(name, files)` | Writes files into a created container; see [Copy files in](#copy-files-in) |
| `make_dirs(name, dirs)` | Makes missing folders in a created container; see [Make folders](#make-folders) |
| `start(name)` | Starts a created container; a running or ended one is left as it is, so a container runs at most once |
| `inspect(name)` | `Missing`, `Created`, `Running`, `Exited { code }` or `Failed { code, reason }` |
| `has_label(name, &label)` | Whether that container carries the label; `None` when it is missing |
| `logs(name, tail_lines)` | The last lines as one string, for a short report |
| `logs_since(name, cursor, max_lines)` | One page of timed lines; see [Follow a log](#follow-a-log) |
| `logs_tail(name, max_lines)` | The last timed lines, each with the cursor after it, to go on from with `logs_since` or `follow_logs` |
| `follow_logs(name, cursor)` | A stream of timed lines as they are written; see [Stream a log](#stream-a-log) |
| `copy_out(name, path, limits)` | The files at or below a path; see [Copy files out](#copy-files-out) |
| `stop(name, grace)` | Stops a running container; a created one stays `Created`, a missing one is `Ok` |
| `remove(name)` | Removes it by force, with its anonymous volumes; a missing one is `Ok` |
| `list(&label)` | The containers with that label whose status it can report |
| `ensure_network(&spec)`, `ensure_volume(&spec)` | Makes a named network or volume unless it exists |
| `remove_network(name)` | Removes the network named exactly `name`: `Removed`, `Absent` when there is none, or `InUse`, keeping it, while a running container is attached |
| `inspect_network(name)` | Reads a network's `internal` and `isolated` flags and labels as a `NetworkInfo`, or `None` when there is none; creates nothing |
| `sweep(&label)` | Removes the containers, then networks, then volumes with that label, best effort |
| `info()` | The machine; see [The runtime's machine](#the-runtimes-machine) |

`ContainerStatus::Exited` is the program's exit; a stopped container is `Exited` too. `Failed` is the runtime's
failure, such as a dead container, one killed for lack of memory (the reason `OUT_OF_MEMORY`) or one whose
[secret files](#secret-files) never arrived (the reason `SECRET_FILES_LOST`). On Docker, `stop`
sends the image's stop signal as `docker stop` does: exit code 143 after SIGTERM, 130 after SIGINT (`postgres`), 137
when the grace period runs out. Docker says a moment late that a container ran out of memory. So after an exit with code
137 of a container with a memory limit, `inspect` and `list` look again for up to a second before they say `Exited`.

`ContainerSpec::new(name, image)` has public fields. Put secrets in `secret_env`: its `Debug` shows only the names,
and Docker gets the values only in the body of the create call. The hardening fields (`read_only_root`,
`drop_all_capabilities`, `no_new_privileges`, `tmpfs`, `init`, `pids_limit`) are off by default. A memory limit allows
no swap. A `tmpfs` is `noexec` unless its `exec` is set.

`pull` (`PullPolicy`) says when `create` pulls the image of a container it makes: `IfMissing` (the
default) only when the machine lacks it, `Never` not at all (a missing image is `ImageNotFound`), `Always` before every
create that makes one (a failed pull fails the create; the local image is never used instead). A create of an existing
container pulls nothing.

`sysctls` sets namespaced kernel parameters, such as `spec.sysctls.insert("net.ipv4.ip_forward".into(),
"0".into())`. Allowed names are `net.*`, `fs.mqueue.*`, the IPC sysctls (`kernel.msgmax`, `kernel.msgmnb`,
`kernel.msgmni`, `kernel.sem`, `kernel.shmall`, `kernel.shmmax`, `kernel.shmmni`, `kernel.shm_rmid_forced`) and
`kernel.domainname`; Docker sets the hostname, so `kernel.hostname` is refused. Any other name, an empty one, a name
with whitespace, `=` or a control character, or a value with a control character fails `create` with `InvalidSpec`
before anything is made; Docker itself would fail only at start. A name in the set that the kernel lacks still fails at
start. Host sysctls, such as `vm.*`, cannot be set per container. A value may hold spaces, and values are not secret:
`Debug` shows them.

`ulimits` sets resource limits of the container's processes, as Docker's `--ulimit` does: a map from a
limit's name to a `Ulimit::new(soft, hard)`, such as `spec.ulimits.insert("core".into(), Ulimit::new(0, 0))`; -1 means
unlimited. The names are Docker's: `core`, `cpu`, `data`, `fsize`, `locks`, `memlock`, `msgqueue`, `nice`, `nofile`,
`nproc`, `rss`, `rtprio`, `rttime`, `sigpending` and `stack`. Another name, a limit below -1, or a soft limit above
the hard one (-1 counts as unlimited) fails `create` with `InvalidSpec` before anything is made; Docker itself would
fail only at start. The map is empty by default, so the container gets the daemon's limits. Limits are not secret:
`Debug` shows them. The check cannot know the host's limits: a valid limit the host does not allow still fails at
start with the runtime's error, such as `nofile` unlimited, which is always above the kernel's `fs.nr_open`, a hard
limit above the daemon's own on rootless Docker, or a `nice` or `rtprio` value outside the small range Docker takes.

`runtime` names the OCI runtime the daemon runs the container under, such as gVisor's `runsc`
(`spec.runtime = Some("runsc".into())`); `None`, the default, is the daemon's default runtime (`runc` on most machines).
Which runtimes exist is the daemon admin's choice: install gVisor and register `runsc` in Docker's `daemon.json`
([gVisor's install guide](https://gvisor.dev/docs/user_guide/install/)). The name is checked for its form only, by the
public `check_runtime_name`: 1 to 64 characters, a letter or digit first, then letters, digits, `_` or `-`. Another
name fails `create` with `InvalidSpec` before anything is made. A `.` is refused, as Docker would pass such a name to
containerd and fail only at start. A well-formed name the daemon does not know fails `create` with Docker's message
(`unknown or invalid runtime name: …`) as `InvalidSpec`, and leaves no container. The fake checks the form the same way
and takes every well-formed name.

gVisor by default keeps a container's writes to its own file system inside its sandbox, so `copy_out` from the host
side finds nothing. Register `runsc` with `--overlay2=none`:

```json
{ "runtimes": { "runsc": { "path": "/usr/local/bin/runsc", "runtimeArgs": ["--overlay2=none"] } } }
```

No container runs under `runsc` in Cicada's tests; only an unknown runtime is tested against Docker.

**Isolate a network from the host.** Set both `NetworkSpec::internal` and `NetworkSpec::isolated` when
containers must not reach the Docker host and its published ports through this bridge. Docker 28 or later (API 1.48)
then leaves the bridge without a host address, with its IPv4 and IPv6 gateway modes set to `isolated`; the option is off
by default. `ensure_network` returns `InvalidSpec` for `isolated` without `internal`, `Unsupported` when the Docker API
is too old, and `Conflict` when either flag differs on an existing network: Docker cannot change them in place, so
remove the old network first. It also returns `Conflict` when Docker's address pools are used up.

`remove_network` answers a `NetworkRemoval`. A created or exited container keeps no network, as on
Docker, so only a running one makes it `InUse`. An id, or a prefix of one, removes nothing: the Docker backend inspects
the name and deletes the id it found. Docker's 403 and 409 for active endpoints are `InUse`.

**Check a network name before trusting it.** When a caller names a network that its containers must join, read it
with `inspect_network(name)` and refuse it unless it is `Some` with the flags and labels you need, such
as `internal`, `isolated` and your own work's label. Do not use `ensure_network` for the check: it creates a missing
network, so a stale or mistyped name leaves a network behind. `inspect_network` matches the exact name only; on Docker
a network whose id starts with the name counts as missing. Every failure is an error, never `None`, so the check fails
closed: `DaemonUnavailable` when Docker cannot be reached, `InvalidSpec` for a name that matches several networks.
On Docker older than 28 (API 1.48) `isolated` is always `false`, so a check that requires it refuses every network
there. A network can change or vanish between the check and its use: the check is not a lock.

### Errors

A `ContainerError` has a `kind` and a message (`<action> <name>: <Docker's message>` on Docker). Only
`DaemonUnavailable` is worth a retry (`is_retryable()`).

| `ErrorKind` | Meaning |
| --- | --- |
| `DaemonUnavailable` | No connection or a timeout |
| `Conflict` | The container is in the wrong state or missing for this call, its name is another job's, or a path holds a file where a folder is asked |
| `ImageNotFound` | The registry has no such image; Docker Hub and `registry:2` say so for a refused login too |
| `InvalidSpec` | The request is refused before anything is done, such as a bad path or limit |
| `Unsupported` | The runtime does not implement this call, or cannot do it for this container, such as the logs of a container whose log driver keeps none. A retry cannot help |
| `Other` | Anything else, such as a daemon error |

`ErrorKind` is `non_exhaustive`: give a match a wildcard arm.

### Copy files in

Copy files only into a created container, before `start`. A path must be absolute, without a `..` part, and name a
file; `/work/./a` is `/work/a`. Every refusal is `InvalidSpec` and writes none of the files:

- onto a volume or bind mount target (`/work` when a volume sits there), as a file cannot replace a mount point;
  write below it instead;
- at or below a tmpfs with no deeper volume or bind mount, as the tmpfs is mounted at start, over the file;
- on a read-only mount, and with `read_only_root`, anywhere but below a writable volume or bind mount.

Files are owned by root with the mode of each `CopyFile`. `CopyFile`'s `Debug` shows its path, mode and length, never
its contents.

### Make folders

A program that does not run as root cannot write to a folder root made, or to one that does not exist. Before `start`,
`make_dirs(name, dirs)` makes the folders it needs. `CopyDir::new(path)` gives mode 0o755; set `mode` on the binding
(`let mut out = CopyDir::new("/out"); out.mode = 0o777;`) to let any user write.

Only what is missing is made: a missing named folder with its mode, each missing parent with 0o755, owned by root. An
existing folder keeps its owner and mode, also when you name it with another mode: `/tmp` keeps 1777. So calling it
again makes nothing. A symbolic link at a named path or a parent counts as the folder it points to (in `postgres:18`,
`/var/run/app` makes `/run/app`); the walk of one folder follows at most 8 links. Every check runs before anything is
made:

- `Conflict`: a file, or a link to anything but a folder, at a named path or a parent; more than 8 links; a container
  that is not `Created`;
- `InvalidSpec`: a mode above 0o7777, one path named with two modes, and every path `copy_in` refuses;
- `Other` on Docker: a link loop, and Docker's other refusals.

You cannot set the mode of a volume's own root, as a mount target is refused: make a folder inside the volume, or set
the mode in the image.

### Secret files

A hardened container (`read_only_root`, a tmpfs) can get a few small secrets, such as an API key or a Git token, that
never land on the Docker machine's disk. Make the container with `spec.secret_files = true` and a tmpfs
where the files go, writable by the container's user (its `uid`/`gid`, or a `mode`), then start it with
`start_with_files(name, &files)` instead of `start`. Each file goes directly into the folder of a tmpfs, with no volume
or bind mount at or below it (`/run/secrets/key` for a tmpfs at `/run/secrets`, not `/run/secrets/sub/key`): at most
16 files of at most 64 KiB, with distinct paths and modes up to `0o777`. The files are owned by the container's user and
are gone with the container. `start` of such a container runs it with no files, and a container already started gets
no files and none is checked, so a repeat is safe. Files for a container made without `secret_files`, or a file that
breaks a rule, are `InvalidSpec` and start nothing; no message names contents.

Why not `copy_in`: it writes before start, and a tmpfs is mounted at start over what was written; a copy into a running
container with a read-only root fails, and with a writable root it lands in the container's layer on disk.

**No core dumps.** Give a container with secret files the ulimit `core` with soft and hard limit 0
(`spec.ulimits.insert("core".into(), Ulimit::new(0, 0))`). Docker's daemon often runs with an unlimited
core size (`LimitCORE=infinity` in the upstream `docker.service`), and the default core pattern writes into the
working directory, which often sits on a named volume: a crash would then write the process's memory, the secrets
included, to disk. `secret_files` does not set it for you, and no container gets a default ulimit. A process inside
can lower its limits but not raise the hard one.

On Docker the entrypoint becomes a fixed `/bin/sh` script that reads the files from the container's stdin, writes them,
then runs the real command (the spec's or the image's) in its place, through a second `/bin/sh`. The contents travel
only over Docker's attach stream: never in the config, the command line, the logs or a layer.

- The image needs `/bin/sh`, `dd` and `chmod` (busybox or coreutils). One without `/bin/sh`, such as a distroless
  image, fails the start with `InvalidSpec`; one without `dd` or `chmod` exits 1 with a `cicada:` message in its logs.
- If the files never arrive, as when the node dies between the start and the write, the container exits 1 before its
  command runs. `inspect` then says `Failed` with the reason `SECRET_FILES_LOST`, a repeated `create` makes the
  container again, and [the container actor starts it again](#a-start-without-its-secret-files).
- If a file cannot be written, the container exits 1 before its command runs, with a `cicada:` message on stderr. That
  is an ordinary exit 1, and the log tells it apart.
- The command keeps the image's umask, and its stdin is at its end, not a terminal or a pipe it can read.
- `start_with_files` returns once the files are written and stdin is closed; it does not wait for the command.
- Rotating a secret in a running container, and secret stores, are not covered.

### Follow a log

To keep a run's output outside the container while it runs, call `logs_since(name, cursor, max_lines)` with the cursor
of the page before, `None` the first time. A `LogPage` holds up to `max_lines` lines (1 to `LOG_PAGE_MAX`, 1000), each
a `LogLine` with its `time`, its `stream` (`Out` or `Err`) and its `text` as lossy UTF-8 without the newline, and
`next`, the cursor for the next call. Paging to the end gives every line once, in log order. The order within each
stream holds; between stdout and stderr it is Docker's, which can store a stderr line before stdout lines written just
before it.

1. Load the cursor you stored, or start with `None`.
2. Read a page and store its lines and its `next` in one write of your own table, so a restarted follower goes on
   where it stopped. Keep the cursor as a string (`Display` and `FromStr`, or serde); never build or parse it.
3. A page with fewer than `max_lines` lines has read everything there is now. Wait a few seconds and read again; an
   empty page keeps the cursor.
4. Once `inspect` shows the container ended, read once more and stop after that short page, so no last line is lost.

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@28
# use cicada::containers::{ContainerSpec, FakeRuntime};
# let fake = FakeRuntime::new();
# fake.create(&ContainerSpec::new("ci-run-7", "rust:1")).await?;
# fake.start("ci-run-7").await?;
# fake.set_logs("ci-run-7", "compiling\ntest result: ok\n");
# fake.exit_with("ci-run-7", ContainerStatus::Exited { code: 0 });
# let lines = follow(&fake, "ci-run-7", None).await?;
# assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["compiling", "test result: ok"]);
# Ok(())
# }
-->
```rust
use std::time::Duration;

use cicada::containers::{ContainerError, ContainerRuntime, ContainerStatus, LogCursor, LogLine};

/// Follows the container `name` to its end from `cursor`, `None` the first time, and returns its lines.
async fn follow(
    runtime: &dyn ContainerRuntime,
    name: &str,
    mut cursor: Option<LogCursor>,
) -> Result<Vec<LogLine>, ContainerError> {
    let mut lines = Vec::new();
    let mut ended = false;
    loop {
        let page = runtime.logs_since(name, cursor, 500).await?;
        let short = page.lines.len() < 500;
        lines.extend(page.lines); // a host stores these and `page.next` in one write of its own
        cursor = Some(page.next);
        if short && ended {
            return Ok(lines); // a short page read after the end: every line is in
        }
        if short {
            ended = !matches!(runtime.inspect(name).await?, ContainerStatus::Created | ContainerStatus::Running);
            if !ended {
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
}
```

A missing container is `Conflict`, a created one gives an empty page, an out-of-range `max_lines` or a string that is
not a cursor is `InvalidSpec`. A log the runtime can never read (Docker's log driver `none`) is `Unsupported`, and
`logs` gives the same kind: stop following then, as no retry will read it. Retry the other kinds, counting
errors in a row. On Docker each read scans
the log from the cursor's second, so poll every few seconds, not in a tight loop. A line over 16 KiB comes back in
parts. A line stamped before the cursor's second but written after it is missed, log rotation of that second shifts
the cursor, and a cursor after January 2038 is `Other`.

### Stream a log

`follow_logs(name, cursor)` gives a container's log as a stream: the lines after the cursor, then each
line as it is written. Page with `logs_since` to keep a run's output in a store, as in [Follow a log](#follow-a-log).
Stream with `follow_logs` to show it within a second, such as in a live view. Never read the stream in a turn: it
waits as long as the container runs.

The stream is a `LogFollow`, a boxed `Stream` of `FollowedLine`s; read it with the `StreamExt` of `futures` or
`tokio-stream`. Each `FollowedLine` holds the `line` and `next`, the cursor `logs_since` would give after that line.
Keep the `next` of the last line you kept: a follow or a `logs_since` from it goes on without a gap or a repeat.

The stream ends by itself after the last line of a container that ended, also one removed during the follow (Docker
kills it first), and at once, empty, for a created one. A read after the end gives the end again. An end looks the same
in each case, so call `inspect` after it:

- **`Running`**: the read closed, or a created container started since. Call again from the last `next`.
- **`Created`**: wait until the container runs, as the container actor reports it or by calling `inspect` every few
  seconds. A follow of a created container ends at once, so calling again at once loops without a pause.
- **Ended or `Missing`**: done.

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@34
# use cicada::containers::{ContainerSpec, FakeRuntime};
# let fake = FakeRuntime::new();
# fake.create(&ContainerSpec::new("ci-run-7", "rust:1")).await?;
# fake.start("ci-run-7").await?;
# fake.set_logs("ci-run-7", "compiling\ntest result: ok\n");
# fake.exit_with("ci-run-7", ContainerStatus::Exited { code: 0 });
# let mut shown = Vec::new();
# let cursor = watch(&fake, "ci-run-7", None, |line| shown.push(line.text.clone())).await?;
# assert_eq!(shown, ["compiling", "test result: ok"]);
# let page = fake.logs_since("ci-run-7", cursor, 10).await?;
# assert!(page.lines.is_empty(), "the cursor is after the last line shown");
# Ok(())
# }
-->
```rust
use std::time::Duration;

use cicada::containers::{ContainerError, ContainerRuntime, ContainerStatus, ErrorKind, LogCursor, LogLine};
use futures::StreamExt;

/// Shows the log of the container `name` from `cursor` as it is written, until the container ended, and returns the
/// cursor after the last line shown.
async fn watch(
    runtime: &dyn ContainerRuntime,
    name: &str,
    mut cursor: Option<LogCursor>,
    mut show: impl FnMut(&LogLine),
) -> Result<Option<LogCursor>, ContainerError> {
    let mut errors = 0;
    loop {
        let mut follow = runtime.follow_logs(name, cursor).await?;
        while let Some(item) = follow.next().await {
            match item {
                Ok(followed) => {
                    show(&followed.line);
                    cursor = Some(followed.next); // go on from here, without a gap or a repeat
                    errors = 0;
                }
                Err(error) if error.kind == ErrorKind::Unsupported || errors == 3 => return Err(error),
                Err(_) => errors += 1, // a broken read ends the stream: call again from `cursor`
            }
        }
        match runtime.inspect(name).await? {
            ContainerStatus::Running => {}
            ContainerStatus::Created => tokio::time::sleep(Duration::from_secs(3)).await,
            _ => return Ok(cursor), // ended or missing
        }
    }
}
```

A missing container fails the call with `Conflict`. A log the runtime can never read (Docker's log driver `none`)
gives `Unsupported` as the first item: stop, as no retry will read it. Any other error is the last item of its stream:
call again from the last `next`, counting errors in a row. Dropping the stream closes the read. The limits of
`logs_since` hold: the order between stdout and stderr is Docker's, a line stamped before the cursor's second but
written after it is missed, log rotation of that second shifts the cursor, a line over 16 KiB comes in parts, and a
cursor after January 2038 is `Other` on Docker.
`DockerRuntime` follows the log without bollard's 120-second request timeout.

### Copy files out

`copy_out(name, path, limits)` returns the regular files at or below `path` of a created, running or ended container,
until `remove`. The container actor removes a container at its end: give the actor a store to
[keep its outputs](#outputs-at-the-end), or turn [`remove_on_end`](#removal-at-the-end) off and collect them before you
send `Remove`. Each `CopyFile` is whole, with
its absolute path, contents and mode, ready for `copy_in` of another container.

`CopyLimits::new(max_files, max_bytes)` bounds memory whatever the folder holds. A file larger than the bytes left goes
into `skipped` with its size, and the copy goes on, though its bytes still count as read; a file is never cut.
`max_files` bounds `files` and `skipped` together: the next entry past it stops the copy with one last `SkippedFile` for
`path` ("the rest was not read"). `max_read` bounds what a copy reads: by default four times `max_bytes`, it counts the
content bytes of every regular file, kept or skipped, as Docker sends a skipped file's data all the same, and 512 bytes
for each folder below `path`, so a tree of empty folders ends too. A file or folder that would take the count past it
stops the copy before its data, with one last `SkippedFile` for `path` ("the rest was not read: over the read limit of N
bytes"); the files before it are kept. Change it with `CopyLimits::new(1000, 64 << 20).with_max_read(1 << 30)`. So a
huge file early in a folder ends the copy there, and the smaller files after it are not kept; the order of entries is
Docker's. Links are never followed: symbolic and hard links, devices, pipes and entries outside `path` are skipped with
a reason.

A relative path, a `..` part, `/` or a zero limit, `max_read` included, is `InvalidSpec`; a missing container is `Conflict`; a missing path
gives an empty result. An error during Docker's stream fails the whole call. Mind these limits:

- Files on a tmpfs are gone once the container ended: put artifacts on the container's own file system or a volume.
- A file read while it is written can come back short. A program that updates a progress file writes a temporary
  name in the same folder and renames it into place; read it with small limits, such as `CopyLimits::new(1, 64 << 10)`.
- Dropping the future does not stop Docker's read; the archive is read to its end on a blocking thread.

### List and sweep

`list` leaves out a container removed while it lists, and on Docker one whose state Docker does not report; a missing
name in `list` is no proof the container is gone, so `inspect` it. `Swept` names what this sweep removed, per kind,
and what it skipped with Docker's reason (a network with endpoints, a volume in use). Something another caller removed
first is in no list, so two racing sweeps never both name it.

## The container actor

To run an image with a command, use the [one call](#run-a-container-in-one-call). Write a job, an actor type of
your own, when a container needs secrets, input files, networks, mounts or progress.

The container actor reconciles a container toward a goal ([ADR 0057](../adr/0057-a-reconciled-container-actor.md)): a
message only records the goal, and one armed poll at a time asks the runtime what is true and takes one step. The
container's name is the settings' prefix plus the actor's key, so a step that runs again finds what it made, and knows
it by its [prefix label](#rules-for-hosts). The [design guide](design.md#reconcile-an-outside-resource) explains the
pattern.

### Define a job

A `ContainerJob` names the actor type, as a flow does, and builds the spec from a small typed request:

- `const TYPE` and `type Request` (serde and `JsonSchema`; its schema is part of the contract, so the HTTP door checks
  it).
- `const VERSION: u32`, optional (default 1), is the type's [version](core.md#change-a-type): raise it when `Request`
  changes, so a node with the new code takes the type over. `cicada::containers::CONTAINER_VERSION` is the base version,
  the version of Cicada's part of the contract (`ContainerMsg` and `ContainerState`): Cicada raises it, a host never
  does. The test job `RaisedJob` in
  [actor.rs](../../crates/cicada-containers/tests/actor.rs) sets it.
- `spec(name, request)` returns the `ContainerSpec`. The actor sets the spec's name to `name`.
- `inputs(name, request)`, optional, returns `Inputs { dirs, files }`: folders and files the container gets between
  create and start, so a file can go into a fresh folder. `Inputs` is `non_exhaustive`: start from
  `Inputs::default()`. `Inputs::secret_files` holds [secret files](#secret-files) for a tmpfs of the spec:
  with any, the actor sets `secret_files` on the spec and starts with `start_with_files`, and a poll that finds the
  container still `Created` builds them again, so it never runs without them. A file the runtime refuses, or a runtime
  without `start_with_files`, ends the container `failed` as `notStarted` at once. `Inputs::stored` lists
  files of the actor's output store (`with_store`), such as another container's outputs:
  `StoredCopy::new(outputs, path, to, bytes)` writes the file `path` of the key `outputs` at `to`, with the other
  files, mode `0o644`. The actor reads each with `read_file` before it pulls, ensures or creates anything. A file gone,
  one of another size than `bytes`, a read the store refuses (`Invalid`) and an actor without a store end the container
  `failed` as `notStarted`, naming the file; another store error counts and backs off as a runtime error does.
- `networks(request)`, optional, names the networks the actor owns for the container, none by default; the job's `spec`
  attaches the container to them (`Networking::Attach`). The create step ensures each after it built the spec and the
  inputs and before the create, again when the step runs again. `Unsupported` (such as Docker before 28 for an isolated
  network), `InvalidSpec` and `Conflict` (other flags under that name, used-up address pools) end the container `failed`
  as `notStarted` at once, with the runtime's message, and nothing is created; another error counts and backs off. After
  the actor [removed the container](#removal-at-the-end), it removes each network: `InUse` and `Absent` are no errors,
  so when containers share a network, the last one removes it. Once the container is gone, a network's removal counts
  its errors from 0 and, at `max_errors`, logs a warning naming the network and ends `Removed`, leaving the network to
  the operator. The networks come from the request, so `CONTAINER_VERSION` stays; a host that adds networks to a request
  raises its own `VERSION`.
- `timeout(request, settings)`, optional, returns the request's time limit; the default returns the settings'
  `timeout`, and `None` is no limit.
- `outputs(request)`, optional, names the output folder the actor keeps at the end; see
  [Outputs at the end](#outputs-at-the-end).
- `const CLEAR_STORE: bool`, optional, is `true` by default: a new container [starts with an empty output
  store](#a-new-container-starts-with-an-empty-store).
- `const MAX_TURN: Option<Duration>`, optional, is the turn limit of its actors: one hour by default, so the first run
  of a large image needs no setting. `None` keeps the node's default. If you set it, stay above the long turns: the
  create step (a pull of a missing image, the create, the folders and the copies) and a stop, which waits up to
  `stop_grace`; with [outputs](#outputs-at-the-end), the copy at the end is a third. It wins over `--max-turn` and
  `CICADA_MAX_TURN`, so an operator cannot lower it, and zero is refused at registration. It is not part of the
  contract. [A step that takes too long](#a-step-that-takes-too-long) is tried 6 times, then the job ends.

`spec` and `inputs` are sync and run at each create; their results are never stored. After a pull `inputs` runs once
more, right before the start, for the secret files. **Put secrets there, never in the request**: the request is in the
state. Put secret `files` on the container's own file system, not on a volume, as they go with the container while a
named volume outlives it; for a hardened container, use `secret_files`.

A job that runs a commit's tests and gives the program a writable `/out` and the commit as a file:

```rust
use cicada::prelude::*;
use cicada::containers::{ContainerJob, ContainerSpec, CopyDir, CopyFile, Inputs, Outputs};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct Test {
    /// The commit to test.
    commit: String,
}

/// Holds what builds the specs, such as a token; never stored.
struct Tests {
    token: String,
}

impl ContainerJob for Tests {
    const TYPE: &'static str = "ci.tests";
    type Request = Test;

    fn spec(&self, name: &str, test: &Test) -> Result<ContainerSpec, String> {
        let mut spec = ContainerSpec::new(name, "rust:1");
        spec.command = Some(vec!["sh".into(), "-c".into(), "cargo test > /out/report.txt".into()]);
        spec.env.insert("COMMIT".into(), test.commit.clone());
        spec.secret_env.insert("CARGO_REGISTRY_TOKEN".into(), self.token.clone());
        Ok(spec)
    }

    fn inputs(&self, _name: &str, test: &Test) -> Result<Inputs, String> {
        let mut out = CopyDir::new("/out");
        out.mode = 0o777; // the program does not run as root
        let mut inputs = Inputs::default();
        inputs.dirs.push(out);
        inputs.files.push(CopyFile::new("/in/commit.txt", test.commit.clone()));
        Ok(inputs)
    }

    fn outputs(&self, _test: &Test) -> Option<Outputs> {
        Some(Outputs::new("/out")) // kept in the actor's store at the end: 64 MiB in 1000 files, 256 MiB read
    }
}
```

### Host and start

1. Host `ContainerActor::new(job, runtime, settings)`, with the runtime as `Arc<dyn ContainerRuntime>` and
   `ContainerSettings::new("ci-")?`, beside the target type.
2. Create each actor `Container::<Job>::named(key)` with `ContainerState::new(request)`.
3. Send `ContainerMsg::start(&target, "Ended")?`. The target's family takes `Ended(ContainerEnded)`. Or send
   `ContainerMsg::start_with_progress(&target, "Ended", "Progress")?` to get [progress](#progress) too; the family then
   also takes `Progress(ContainerProgress)`.
4. Later, if you like, send `ContainerMsg::Stop` to stop it early. After most ends, the actor
   [removes the container](#removal-at-the-end).

**A flow as the caller.** A flow can run a container job itself, without an actor that passes the end on
([ADR 0085](../adr/0085-a-flow-as-the-caller-of-a-container-actor.md)). Request the container as the run's child
with `ContainerMsg::StartWithReply`; the wait returns the `ContainerEnd`. This flow runs one scan per repository:

<!-- doctest
# use cicada::prelude::*;
# use cicada::containers::{ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Scan { id: String }
# struct Scans;
# impl ContainerJob for Scans {
#     const TYPE: &'static str = "ci.scans";
#     type Request = Scan;
#     fn spec(&self, name: &str, _: &Scan) -> Result<ContainerSpec, String> {
#         Ok(ContainerSpec::new(name, "scanner:1"))
#     }
# }
@@18
-->
```rust
use cicada::actors::{Flow, Step, Target};
use cicada::containers::{Container, ContainerEnd, ContainerMsg, ContainerState};

struct Scanner;

impl Flow for Scanner {
    const TYPE: &'static str = "ci.scanner";
    type Input = Scan;
    type Output = ContainerEnd;

    async fn run(&self, step: &mut Step, scan: Scan) -> Result<ContainerEnd, HandlerError> {
        let job = Container::<Scans>::named(format!("scan-{}", scan.id));
        let initial = ContainerState::new(scan);
        let child = Target::child(&job, &initial);
        let request = step.request("scan", child, |reply| ContainerMsg::StartWithReply { reply }).await?;
        step.wait("scanned", &request).await
    }
}
```

`StartWithReply` acts as `Start` in every other way: it moves the goal to run and arms a poll. No progress is read for
a route, and `CICADA_PROGRESS_FILE` is not set: use an actor target with `start_with_progress` for progress. Register
the flow's type where the container actor runs, or the end is saved as `undelivered`. A container that
[stays after its end](#removal-at-the-end), such as after `runtimeErrors`, waits for a `Remove` from the flow or from
you. A tested flow like it is `Caller` of [actor.rs](../../crates/cicada-containers/tests/actor.rs).

`Start`, `Stop` and `Remove` only move the goal forward (run, then stop, then remove). `Check` brings back a lost poll;
a repeated goal does the same. The settings are `non_exhaustive`, with public fields to set on the binding:

| Field | Default | Meaning |
| --- | --- | --- |
| `prefix` | (given) | Starts with a letter or digit; only `A-Za-z0-9_.-`; [one of its own per job](#rules-for-hosts) |
| `poll_interval` | 2 s | Time between polls of a running container |
| `max_backoff` | 60 s | Longest wait after runtime errors |
| `max_errors` | 10 | Runtime errors in a row before the container ends `failed`. The node logs a warning at the first and at the last |
| `timeout` | none | How long a container may run before it is stopped and ends `timedOut` |
| `stop_grace` | 10 s | The grace period of a stop |
| `log_lines`, `log_bytes` | 200, 16 KiB | The tail of the log kept in the end |
| `stored_log_lines`, `stored_log_bytes` | 100,000, 64 MiB | The most of a container's log kept in the [output store](#the-cap-of-a-stored-log) |
| `output_retention` | none | How long [stored outputs](#retention) stay after the removal |
| `remove_on_end` | on | Whether the container is [removed at its end](#removal-at-the-end), once its log and outputs are collected |

The deadline is asked once, when the container starts, and saved; it never moves when settings or code change. Each
running container costs one turn per `poll_interval`.

The actor's `Poll` leaves no outcome when it ends `done`, so a running container adds nothing to the
outcomes until it ends; the progress and the end it sends are listed as usual. A failed `Poll` is listed. A
runtime error inside a poll shows in the actor's state (`errors`) and in the end it leads to, not as a failed `Poll`
([timers without outcomes](../operations.md#timers-without-outcomes)).

### The end

A container ends once: `exited`, `failed`, `timedOut` or `stopped`. `end.success()` is true for `exited` with code 0
only, and `end.into_success()?` passes everything else on as a permanent error.

The `ContainerEnd` holds the `outcome`, the exit
`code`, a `reason`, the tail of the `logs` and, for `failed`, a `kind`. It is saved and sent to the first `Start`'s
target in the commit that records it, before any removal. An end the target's type refuses (not registered, or not
taking the message) is saved as `undelivered`, and the actor goes on.

With `StartWithReply` the end goes through the flow's route instead of to a target, in the same commit, and alone,
without a key: the flow knows which container it asked. A route the registry refuses is saved as `undelivered`, as for
a target. The reply carries the correlation id of the message that last armed the poll, as an end to a target does,
and has no retry policy of its own. The same route sent again to an ended container sends the saved end again; the run
keeps its first reply.

| `FailureKind` | When |
| --- | --- |
| `notStarted` | The secret files did not arrive in 5 starts; the key cannot name a container; `spec` or `inputs` gave an `Err`; an input path is bad, or a file is at or above a folder; the runtime refused the spec, image, start or inputs; the runtime has no `make_dirs`; another job's container has the name |
| `outOfMemory` | The runtime reported `Failed` with the reason `OUT_OF_MEMORY` |
| `runtimeEnded` | The runtime reported another failure of a started container, such as a dead one |
| `missing` | A started container was gone, or another job's container has its name now |
| `runtimeErrors` | `max_errors` runtime errors in a row, or a step that was [cut off at the turn limit](#a-step-that-takes-too-long) 6 times |

Match `FailureKind` with a wildcard arm, as it is `non_exhaustive`. An old saved `failed` end may have no kind.

The end and progress messages carry the correlation id of the message that last armed the actor's poll:
the `Start`, or a later `Stop`, `Remove`, `Check` or `Start`; a `Start` on an ended job sends the saved end in its own
turn, with its own id. A caller that needs the starter's id on the end gives its later messages to the job the same
correlation id. With `CopyHeaders`, copied headers follow the same way.

**Treat a repeated end as one.** A `Start` sent after the end sends the saved end again to that `Start`'s target, so a
target can get the same end more than once. Keep the first end per key.

Runtime errors never fail a turn: they count, and the next poll waits `min(poll_interval × 2^errors, max_backoff)`. A
start refused with `InvalidSpec` ends the container as `notStarted` at once; another refused start shows on Docker as
`Failed` and ends it `runtimeEnded`. A log read the runtime answers with `Unsupported` does not count: the end is
recorded at once with the logs `(no logs: …)` and the runtime's message.

A replayed create step first inspects the container. One without the actor's prefix label is [another
job's](#rules-for-hosts) and ends this one `notStarted`. Without a container of the name it [empties the
store](#a-new-container-starts-with-an-empty-store) under it first. One past `Created`, started by a step whose commit
was lost, is adopted with a fresh deadline, without calling `spec`, `inputs`, `create`, the copies or `start`. One still
`Created` gets its inputs again, which is safe, and is started. That is also what `DockerRuntime` says of a container
whose start Docker gave up because the node was killed during it.

### A start without its secret files

A node can die after Docker started a container and before the container got its [secret files](#secret-files). The
container then ends without having run its command. The actor makes it again, with `spec` and `inputs` built anew and a
new deadline, and the job goes on. You have nothing to do for it.

**A command that ran is never run again by this.** The actor starts a container again only when the runtime is certain.
On Docker that is when the container exited 1 and its whole log is the message that the script prints when the files do
not come, written since its last start. The message holds a random text that the command cannot know. Every other end is
the end of the job.

- With `spec.init = true` Docker cannot be certain, as the init process shows that random text to the command. Such a
  job ends `exited` with code 1 and the message in its log. The same goes for a container whose log Docker cannot read
  back, such as with the log driver `none`. Leave `init` off for a job with secret files when you can.
- `init` off is then off: a daemon that gives every container an init process (`"init": true` in `daemon.json`) gives
  none to a container with secret files.
- Each such start waits longer before the next. After 5 the job ends `failed` (`notStarted`) with the reason "the secret
  files did not arrive in 5 starts". Look then at what is between the node and Docker, such as a proxy that breaks the
  stream off. From the second start on, the container has its number in the label `cicada.container.start`. The
  settings' `max_errors` does not count these starts.
- When a node starts a container so late that another node has started it already and it has ended, Docker would run it
  a second time. The late node then kills it before it gets its files, so that its command does not run. If the first
  end was not saved yet, the job ends `exited` with code 137.

### A step that takes too long

Each step of the actor runs in one turn, which may take one hour, whatever the node's limit is. The image pull is part
of the create step. When a pull takes longer, or Docker does not answer, the step is cut off and tried again after a
wait of 1 to 32 s, and **the pull starts again from the beginning**. What a cut-off step made is found by its name, not
made twice. A pull that is cut off and then succeeds goes on as if nothing had happened.

After 6 failed tries the job ends `failed` with the kind `runtimeErrors`. The reason names the step and the limit:

> the create step, which pulls the image and starts the container, failed 6 times; last: timeout, past the job's
> MAX_TURN of PT1H

A container it made stays until `Remove`, with its networks. A `Check`, or a `Start` or `Stop` sent again, starts the
count of 6 anew: do not send them on a timer, or a step that hangs never ends the job.

If your images need more than an hour, set a higher limit in the job:

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::containers::{ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Train {}
# struct Training;
@@8
-->
```rust
impl ContainerJob for Training {
    const TYPE: &'static str = "ml.training";
    const MAX_TURN: Option<Duration> = Some(Duration::from_secs(3 * 3600)); // an 80 GB image over a slow line
    type Request = Train;
    fn spec(&self, name: &str, _: &Train) -> Result<ContainerSpec, String> {
        Ok(ContainerSpec::new(name, "trainer:1"))
    }
}
```

What happens after a cut-off depends on the step:

| Step | After its failed tries |
| --- | --- |
| Create, check or stop the container | 6 tries, then the job ends `runtimeErrors`, with a warning in the log |
| [Store its log and outputs](#outputs-at-the-end) | 3 tries, then the end goes out with its own outcome and `outputs.error`, with a warning in the log |
| Remove the container and its networks, or its [stored outputs](#retention) | It keeps trying, without limit, with a warning in the log after every 6 tries |

### Removal at the end

You need no `Remove` for most containers: once the end is recorded and sent, the actor removes the container and its
job's networks, and its phase becomes `removed`. It does so after two kinds of end:

- **The container ran, and its log and outputs are collected.** The tail of its log is in the end. With a
  [store](#outputs-at-the-end), the log up to [its cap](#the-cap-of-a-stored-log) and the outputs folder are in the
  store, and `outputs.error` is `null`. **The rest of a log that was cut at the cap goes with the container.** So does a
  log that `logs` can never read (`Unsupported`). A runtime without `logs_since` puts no log in the store, and the tail
  in the end is then all that is kept. **Without a store, a job's outputs folder goes with the container**: only the
  tail of the log is kept, and the actor warns once in the log when such a job starts.
- **The container never started**, and the job had got its networks or has none. It could not start (`notStarted`), or
  the job was [stopped during the pull](#rules-for-hosts) of its image.

After any other end the container stays until `Remove`, as it may hold the only copy of its log and files. These are
`runtimeErrors`, `missing`, an `outputs.error`, and a log that could not be read (`(no logs: …)` after `max_errors`
tries) and is not whole in a store either. After `runtimeErrors` it may still run: look at it, then send `Remove`.

A job that did not get its networks, such as after a `Conflict`, leaves them alone, as they can be another owner's. A
job stopped before its container was created leaves its networks too, also when an earlier try had made them: send
`Remove` to remove them.

A `Remove` sent after the removal changes nothing, and one sent before the end stops the container, records its end and
removes it. Files that a collection skipped go with the container.

To look into ended containers by hand, or when something else reads them after the end, turn the setting
`remove_on_end` off. Every container then stays until `Remove`:

<!-- doctest
@@4
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use cicada::containers::ContainerSettings;

let mut settings = ContainerSettings::new("ci-")?;
settings.remove_on_end = false; // `docker logs ci-build-7` works after the end; send `Remove` when done
```

A `LogArchiver` alone may miss the last lines, as the container goes before its next round. Give the actor the same
store, or turn `remove_on_end` off. A removal that fails is tried again with the backoff, without limit.

### Progress

A job's program can report its progress while it runs ([ADR 0065](../adr/0065-container-progress-through-a-file.md)).
Ask for it in the `Start`; the owner's family takes the progress under its own variant:

<!-- doctest
# use cicada::prelude::*;
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Ci { run: String }
# impl ActorRef for Ci { const TYPE: &'static str = "ci"; type Message = CiMsg; }
@@11
# assert_eq!(serde_json::to_value(&start)?["progressType"], "TestProgress");
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use cicada::containers::{ContainerEnded, ContainerMsg, ContainerProgress};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum CiMsg {
    TestEnded(ContainerEnded),
    TestProgress(ContainerProgress), // { key, seq, text }
}

let owner = Ci { run: "run-7".into() };
let start = ContainerMsg::start_with_progress(&owner, "TestEnded", "TestProgress")?;
```

- **The file.** The actor sets `CICADA_PROGRESS_FILE` in the container's environment to the job's `PROGRESS_FILE`
  (default `/tmp/cicada-progress`; override the constant in your `impl ContainerJob`), after the job's `spec`, which
  cannot change or hide it. The program writes its progress there in any text format; the actor does not parse it. A
  `PROGRESS_FILE` that is relative, has a `..` part or names no file ends the container `notStarted`.
- **Write it atomically.** Write a temporary name in the same folder, then rename it onto the path; a file read while
  it is written can come back half written:

  ```sh
  printf '{"done": %d, "total": %d}' "$done" "$total" > "$CICADA_PROGRESS_FILE.tmp" && mv "$CICADA_PROGRESS_FILE.tmp" "$CICADA_PROGRESS_FILE"
  ```

- **Not on a tmpfs.** The actor reads the file with `copy_out`, which cannot see a tmpfs. With a read-only root and a
  tmpfs on `/tmp`, set `PROGRESS_FILE` to a path on a volume.
- **When it is read.** At each poll of the running container, and once in the turn that records an end for which the
  container ran (`exited`, `stopped`, `timedOut`, and `failed` with `runtimeEnded` or `outOfMemory`). Each running
  container with progress costs one `has_label` and one `copy_out` per poll. A failed `has_label` counts as a runtime
  error.
- **What is sent.** When the text changed since the last progress sent, the owner gets a `ContainerProgress
  { key, seq, text }`, with `seq` counting from 1. At most 64 KiB is read, as UTF-8 with each invalid sequence and NUL
  replaced by U+FFFD. An empty file is sent only after a progress that was not empty. The state keeps only `seq` and
  a hash, not the text.
- **Best effort.** A missing file, one over 64 KiB or not a regular file, and a failed read send nothing and are not
  runtime errors: progress never ends a container. A progress the target's type refuses is not retried and does not
  hold up the end.
- **Order.** The last progress goes out in the end's commit, before the end. A progress the owner fails to handle is
  retried after a backoff, so it can arrive after a later one or after the end. **Drop a progress whose `seq` is not
  above the last one you handled, and any that arrives after the end.**

### Outputs at the end

An actor with an [output store](#keep-outputs) keeps what a container leaves behind, the rest of its log and the job's
output folder, and the owner learns with the end what was kept
([ADR 0066](../adr/0066-container-outputs-at-the-end.md)). Give the actor the store with `with_store`, and the job an
`outputs` folder, as `Tests` does in [Define a job](#define-a-job):

<!-- doctest
# use cicada::prelude::*;
# use cicada::containers::{ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Test {}
# struct Tests;
# impl ContainerJob for Tests {
#     const TYPE: &'static str = "ci.tests";
#     type Request = Test;
#     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> { Ok(ContainerSpec::new(name, "rust:1")) }
# }
@@7
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use std::sync::Arc;

use cicada::containers::{ContainerActor, ContainerSettings, FakeRuntime, MemoryOutputStore, OutputStore};

let store: Arc<dyn OutputStore> = Arc::new(MemoryOutputStore::new()); // FolderOutputStore in production
let runtime = Arc::new(FakeRuntime::new());
let actor = ContainerActor::new(Tests, runtime, ContainerSettings::new("ci-")?).with_store(store.clone());
```

- **What happens.** At an end the container ran for (`exited`, `stopped`, `timedOut`, and `failed` with
  `runtimeEnded` or `outOfMemory`), the actor holds the end as `pending` in the phase `collecting`. Its next polls
  store the rest of the log up to [the cap](#the-cap-of-a-stored-log) (at most 10,000 lines per turn, the next poll at
  once while more is left), then copy the outputs folder out within its limits and put each file into the store, keyed
  by the container's name. The poll that finishes reads the last progress, records the end with `outputs` and sends it.
  A saved end still means a sent end.
- **The report.** The end's `outputs` is an `OutputsReport`:
  `{"stored": 12, "bytes": 40960, "skipped": 1, "firstSkipped": [{"path": "/out/core", "reason": "…"}], "error": null, "logCut": false}`.
  `skipped` counts every entry the limits or the link rule of `copy_out` left out and every file the store refused,
  each with its reason; `firstSkipped` lists the first 10. `logCut` is true when the stored log stopped at its cap.
- **Without an outputs folder** only the log is stored, and the counts are 0. **Without a store** nothing is collected:
  the end is recorded and sent at once, without `outputs`, and the folder [goes with the
  container](#removal-at-the-end). Ends the container did not run for (`notStarted`,
  `missing`, `runtimeErrors`) never collect.
- **Errors.** A runtime or store error a retry can cure counts as a runtime error and backs off; at `max_errors` in a
  row the end goes out with its outcome unchanged, `error: "(no outputs: failed N times in a row: …)"` and the counts of
  what the store already holds, with a warning in the log. A collecting turn past the job's `MAX_TURN` commits nothing
  and is not a runtime error, but after 3 failed tries of the same poll, timeouts included, the next try makes no copy
  and sends the end with `error: "(no outputs: the collection failed 3 times; last: …)"`, the same counts and a warning
  in the log; so a copy that always takes too long, or a store that hangs, still ends, after about three turn limits.
  The counts are 0 when the store does not answer within 2 seconds. A relative outputs path, a runtime without
  `copy_out`, and a container that someone else removed or whose name [another job took](#rules-for-hosts) end the
  collection at once with the error; a runtime without `logs_since` skips the log. What was stored before an error stays
  stored.
- **Messages meanwhile.** A second `Start` changes nothing: the end goes to the first target. A `Stop` does not cut the
  collection short: the container has stopped already, and the end comes with all outputs. A `Remove` ends the
  collection: the next poll sends the end with its outcome unchanged and
  `error: "(no outputs: a Remove ended the collection)"` and the counts of what the store already holds, and then the
  container is removed. **To keep the outputs, send `Remove` after you got the end.** A `Remove` that came before the
  container ended still collects first.
- **Next to a `LogArchiver`.** Give both the same store: the guarded append stores each line once, and the actor
  stores the lines the archiver had not read when the container ended.
- **Turn limit and memory.** The copy runs in one turn, one hour at most by default: a job's own `MAX_TURN` must be
  above the time a copy of the read limit takes (`max_read`, four times the byte limit by default; `Outputs::new` reads
  at most 256 MiB). A collecting container holds up to its byte limit in memory: size the limits against the node's
  concurrency. Each actor collects in its own turns, so a slow copy holds up only its own container.

The store is yours. The actor deletes stored outputs in two cases only: with a [retention](#retention), and when a [new
container](#a-new-container-starts-with-an-empty-store) takes the name of an old one.

### The cap of a stored log

A container that prints without end cannot hold up its own end or fill your store: the stored log of one container stops
at 100,000 lines or 64 MiB of text, whichever comes first. The store keeps the first lines; the end's `logs` still
holds the last ones. Change the cap on the settings, and give a [`LogArchiver`](#archive-the-logs) on the same store
the same values:

<!-- doctest
@@8
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use cicada::containers::{ArchiveSettings, ContainerSettings};

let mut settings = ContainerSettings::new("ci-")?;
settings.stored_log_lines = 1_000_000;
settings.stored_log_bytes = 256 * 1024 * 1024;
let mut archive = ArchiveSettings::new();
archive.stored_log_lines = settings.stored_log_lines;
archive.stored_log_bytes = settings.stored_log_bytes;
```

A reader sees that a log was cut in two places:

- **The end.** `outputs.logCut` is `true`, also when the outputs could not be collected. The outcome does not change,
  and the outputs folder is copied as usual. When the store does not answer within 2 seconds, `logCut` is what the actor
  saw itself.
- **The store.** `log_end(container)` gives `cut: true`, also while the container still runs under an archiver. A route
  that serves `read_logs` can add a last line for it.

The cap also bounds what the actor reads after the container has ended, 100,000 lines or 64 MiB by default and one page
of 500 lines to see whether there is more. An output store of your own may drop lines, as the one of an
[agent run](agents.md) drops `delta` events. Dropped lines count here, so they cannot hold up the end either: past the cap
the stored log is cut, also when the store holds less. Lines an archiver read while the container ran do not count, so run
one when your containers print a lot that you drop.

An archiver may still be storing the log when the actor reaches the cap. The actor does not wait for it: the end says
`logCut`, and the archiver can store more until the container is removed. A page that the archiver stored first counts for
the actor too, so keep its `page_lines` at 500 or more: with smaller pages a log below the cap can end with `logCut`.

A cut log does not keep the container: it is [removed at its end](#removal-at-the-end) with the lines past the cap, and
the end's `logs` has the last ones. The container stays until `Remove` only when `logs` could not be read, or the
outputs could not be collected.

A log of exactly the cap is not cut. A line that does not fit whole is left out. Once a log is cut nothing is added to
it, also after you raise the cap; a new container under the same name [starts
afresh](#a-new-container-starts-with-an-empty-store). For the whole of a long log, let the program write it to a file in
the outputs folder. The node logs a warning when it cuts a log.

### A new container starts with an empty store

The store keeps what a container left under its name, prefix plus key, also after you delete its actor. When you make
the job again under that key, the actor first removes the old log and files from the store, and then makes the new
container. So you see only the new lines and files, also when the old log was cut. After a [start without its
secret files](#a-start-without-its-secret-files) the two `cicada:` lines of that start can come first, when a
[log archiver](#archive-the-logs) runs. A job that is stopped, removed or refused before it has a container shows
nothing of the old one either, but for two cases:

- **Another job's container has the name.** The job ends `notStarted` and leaves the store alone, as what is stored can
  be [the other job's](#rules-for-hosts).
- **The runtime or the store never answered.** The job ends `runtimeErrors`, and the store can still show the old log.

Mind also:

- **An adopted container keeps its log.** When the container is there already, such as after a crash of the node in the
  create step, nothing is removed.
- **A store that fails** holds up the create, or the stop of a job without a container: it counts as a runtime error and
  backs off, and at `max_errors` in a row the job ends `failed` as `runtimeErrors`.
- **Your own files under that name go too.** Does your host store something under a container's name before its start?
  Set `const CLEAR_STORE: bool = false;` in the job, and use each key once. An [agent run](agents.md) does this for its
  record.
- **Stored inputs from the same name are gone** when the job is made again: read them from the outputs of another
  container ([`Inputs::stored`](#define-a-job)).

### Retention

With a store and `ContainerSettings::output_retention`, the actor deletes a container's stored log and files a set
time after the container's removal. The default, `None`, keeps them until you delete them or a [new
container](#a-new-container-starts-with-an-empty-store) takes the name:

<!-- doctest
# use cicada::prelude::*;
# use cicada::containers::{ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Test {}
# struct Tests;
# impl ContainerJob for Tests {
#     const TYPE: &'static str = "ci.tests";
#     type Request = Test;
#     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> { Ok(ContainerSpec::new(name, "rust:1")) }
# }
# let store: std::sync::Arc<dyn cicada::containers::OutputStore> = std::sync::Arc::new(cicada::containers::MemoryOutputStore::new());
# let runtime = std::sync::Arc::new(cicada::containers::FakeRuntime::new());
@@7
# Ok::<(), Box<dyn std::error::Error>>(())
-->
```rust
use std::time::Duration;

use cicada::containers::{ContainerActor, ContainerSettings};

let mut settings = ContainerSettings::new("ci-")?;
settings.output_retention = Some(Duration::from_secs(7 * 24 * 3600)); // keep a week after the removal
let actor = ContainerActor::new(Tests, runtime, settings).with_store(store);
```

- **When.** The clock starts at the container's removal: right after its end, or at the `Remove` for
  a container that [stayed](#removal-at-the-end), so a container its owner keeps keeps its outputs. The removal saves
  the due time in the state (`outputsUntil`), and a poll then calls `OutputStore::remove` for the container's name. Zero
  deletes in the poll right after the removal. The container is removed from the runtime first, so a `LogArchiver` does
  not store its log again.
- **The saved time decides.** A retention changed or unset after the removal does not move it; a restart keeps it.
  `Check` brings back a lost poll at the saved time, or at once when that passed.
- **Errors.** A store that is `Unavailable` or fails with `Other` is tried again with the backoff, without limit. The
  actor logs a warning at the first error in a row and none for the next ones. A name the store refuses (`Invalid`),
  and a node without a store at the due time, clear the due time with a warning in the log; the outputs then stay.
- **What stays.** The actor's own state, with its end, stays after the deletion.

Mind these limits:

- An actor deleted before its due time leaves its outputs until a new container takes the name: to free the space
  sooner, call `OutputStore::remove` with the container's name (prefix plus key) when you delete it. A container actor
  that a flow run created as its child goes with the run once the run's [keep](actors.md#removing-ended-runs) passed:
  give the flow a keep at least as long as `output_retention`, or its outputs stay as a deleted actor's do. The actor
  does not list outputs whose actor is gone; `FolderOutputStore` and `ObjectOutputStore` expire them, as below, and a
  store of your own lists them itself.
- A container removed by an actor without a store or a retention gets no due time. Neither does one whose end or
  `outputs.error` says that [another job took its name](#rules-for-hosts): what the store holds under that name can be
  the other job's.
- The name is computed from the settings' prefix at the due time: do not change the prefix while outputs wait.

**Outputs whose actor is gone.** Give a `FolderOutputStore` a retention in days and call `expire()` from
an [app task](app.md#run-it-as-a-binary) in the process that writes the root, such as hourly. It removes each container
folder whose last write (the newest change of `logs.ndjson` or `files.json`, else of the folder) is at least that many
days old, and gives the count. The task logs an error and goes on, as a task that returns stops the node:

<!-- doctest
# use std::num::NonZeroU32;
# use std::time::Duration;
# use cicada::app::App;
# use cicada::containers::FolderOutputStore;
# fn app(app: App) -> App {
@@14
# app
# }
-->
```rust
let days = NonZeroU32::new(30).expect("not zero");
let store = FolderOutputStore::new("/var/lib/myapp/outputs").with_retention_days(days);
let app = app.task("expire-outputs", move |_system, stopping| async move {
    loop {
        tokio::select! {
            () = stopping.wait() => return Ok(()),
            () = tokio::time::sleep(Duration::from_secs(3600)) => {
                if let Err(error) = store.expire().await {
                    eprintln!("cannot expire outputs: {error}"); // a real host logs with tracing
                }
            }
        }
    }
});
```

Give the same store, or a clone, to the container actors and the `LogArchiver`. A running container whose log and
files stay quiet for the retention's days loses its stored outputs. Choose more days than the longest quiet run, or call
`expire_except` with what to leave: it gets the name that the store has for each container, `stored_name` of the
container's name. The [list of container jobs](#see-container-jobs-over-http) says which still run.
`expire` touches only real folders (no links) with a name the store makes; other entries of `containers/`, and anything
beside it, stay. It tries every folder, then fails with the first error. Without a retention, or without
`<root>/containers`, it gives 0.

An `ObjectOutputStore` expires the same way: build it with
`ObjectOutputStore::new(Arc::new(store), "outputs").with_retention_days(days)` and run the same task, on one node per
prefix. A container's last write is then the newest `last_modified` of its objects, as the object store lists them.
Its costs and limits are under [share outputs between nodes](#share-outputs-between-nodes).

### Rules for hosts

- **Keep the prefix label.** The actor adds the label `cicada.container.prefix` with its prefix to every spec, after
  `spec`; a job's own labels stay, and a job that sets this label is overruled. The log archiver finds containers by
  it, and the actor leaves a container of its name alone that does not carry it. A `ContainerRuntime` of your own must
  keep labels, and find containers by them in `list` or implement `has_label`.
- **Give each job a prefix that does not start another job's names.** `ci-` with the key `build-7` and `ci-build-` with
  the key `7` both name `ci-build-7`: the job that comes second ends `failed` as `notStarted`, with a reason that says
  the name is taken. The actor checks the prefix label in each poll before it adopts, starts, reads, stops or removes a
  container, and leaves another job's alone. It knows its own by that label only, so two jobs with the same prefix
  and the same key still take each other's.
- **Do not remove a job's container by hand.** Another job can then take its name, and what the first job gets depends
  on when its actor finds out:
  - While the container ran: `failed` as `missing`, with a reason that says the name is taken. A job that asked for
    [progress](#progress) ends so at the next poll. Any other job ends so at the next poll too, unless the other
    container is running: a check would cost each poll one more call, so the actor waits until that container ends, a
    `Stop` or `Remove` comes or the deadline passes. It reads nothing of it.
  - While its [log and outputs are stored](#outputs-at-the-end): the end keeps its outcome, code and `logs`, and
    `outputs.error` says that the name is taken. Nothing of the other container is stored.
  - After its end was recorded: the end does not say it. With a [retention](#retention), the actor then deletes what
    the store holds under the name when the time comes, the other job's outputs included.

  The check and the calls after it are separate: a name that changes hands between them, within one poll, is not seen.
- **Never reuse a key**, also after a delete: a new actor under an old key adopts the old container and reports its
  old end. This holds for a flow run's key too: once a run [removed itself](actors.md#removing-ended-runs), its key
  starts a new run, whose child keys repeat the old ones.
- **Send `Remove` before you delete an actor whose container is not removed yet**, or the container stays. Use the
  spec's labels and `sweep` for leftovers. With a store, what it stored stays until a new container takes the name; to
  free the space, wait for its [retention](#retention) before the delete, or let the store expire it.
- **Keep the target until the end.** A target deleted before it makes the poll's commit fail, which blocks the actor
  until the target exists again. With [`create_on_send`](core.md#create-an-actor) on the target's type nothing blocks:
  the end creates the target again. A target whose type is not registered does not block either: the end is
  `undelivered`.
- **One caller.** A container has a target or a route, never both. Once a `StartWithReply` named a route, another
  route and a `Start` fail for good and change nothing; a `StartWithReply` after a target `Start` fails the same way.
  Their error says "one caller".
- **Keep the flow run until its container is removed.** A reply to a deleted run rejects every commit that records the
  end, so the container's end is blocked for good. Create the container with
  `Target::child(&job, &initial).on_cancel(ContainerMsg::Remove)`: the run outlives it, and
  [stops it when it is cancelled or fails](actors.md#stopping-the-work-of-a-request). Send `ContainerMsg::Remove`
  yourself where the flow stops waiting for the end and goes on. `step.container` does the first for you. A run deleted
  before the container is removed, or one that [removes itself](actors.md#removing-ended-runs) before then, deletes the
  child actor with it and leaves the Docker container behind: give a flow a keep of some minutes, not zero. The [orphan
  watch](#find-containers-without-their-actor) finds such containers.
- **An image pull and the stop grace run inside one turn**, which may take one hour. For a pull that takes longer, raise
  the job's `MAX_TURN`, or the job [ends `failed`](#a-step-that-takes-too-long). The pull keeps one of the node's turns
  busy.
- **A stop during the pull runs nothing.** A `Stop` or a `Remove` waits until the pull is done. The command then does
  not start, the container is removed as at [any other end](#removal-at-the-end), and the job ends `stopped` with the
  reason "stopped before its start".
- **After a long pull on a full node, the start waits behind all work that was due before it.** When it took a second or
  more to make the container, the start is a turn of its own. With a queue of long pulls, containers that are made can
  stay unstarted until those pulls are done. A higher `--concurrency`, or an image that is there already, avoids it.
  When the start waited longer than a second, it goes to the back of the queue once more, so that a `Stop` that came
  meanwhile goes first and the command does not run.
- **A stop can still come too late for the start.** The command then starts, and gets SIGTERM in the next turn. This is
  so in two cases: the image is there already, and the job still waited for its turn when you stopped it, as on a full
  node or while its type is paused; or the stop came while the start waited for the second time.
- **Every node that can claim the actors must reach the same Docker.** See
  [Operations](../operations.md#containers-and-docker-placement).
- **Stop before start creates nothing.** A `Stop` before any `Start` makes the container `stopped`; a later `Start`
  gets that end.

## See container jobs over HTTP

A node can list the container jobs of every type, and say how each ended and where its log is. `cicada-server` does so
as it is. In a host of your own, add the list and the routes:

```rust,no_run
use std::sync::Arc;
use cicada::app::App;
use cicada::containers::{
    ContainerActor, ContainerJobs, ContainerRoutes, ContainerRuntime, ContainerSettings, DockerRuntime,
};

fn main() -> std::process::ExitCode {
    let docker: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::new());
    let settings = ContainerSettings::new("job-").expect("a valid prefix");
    let jobs = ContainerActor::generic(Arc::clone(&docker), settings);
    let routes = ContainerRoutes::new(docker).actor(&jobs); // one `actor` call per container actor
    App::new()
        .host(jobs)
        .project(ContainerJobs) // keeps the list
        .routes(move |system| routes.build(system)) // GET /containers, one job, its log and its files
        .run()
}
```

These are the jobs that failed, and one job:

```sh
curl 'http://localhost:8080/containers?status=failed&status=timedOut&limit=20'
curl 'http://localhost:8080/containers/cicada.container/build-42'
```

```json
{"items": [{"address": "cicada.container/build-42", "type": "cicada.container", "key": "build-42", "status": "failed",
            "name": "job-build-42", "code": 2, "createdAt": "2026-01-05T09:00:00Z",
            "startedAt": "2026-01-05T09:00:03Z", "endedAt": "2026-01-05T09:01:10Z", "removed": true, "parent": null,
            "labels": {"team": "web"}}],
 "next": null, "complete": true}
```

`status` is one word for where the job is:

| Status | The job |
| --- | --- |
| `new` | exists, and nothing was asked of it |
| `starting` | was asked to run, and its container has not started: its image is pulled, or it is tried again. Also a job that you stop before its start, until its end is recorded |
| `running` | runs, or ended a moment ago and was not looked at yet |
| `collecting` | ended; its log and its files go into the output store |
| `succeeded` | exited with code 0 |
| `failed` | exited with another code, was ended by the runtime, or could not run |
| `timedOut` | ran past its time limit and was stopped |
| `stopped` | was stopped on request |

`GET /containers` gives the jobs that were created last first, and takes these filters. A job must match all of them:

| Parameter | Only jobs |
| --- | --- |
| `type` | of this type; repeat it for more, a job of any of them |
| `status` | of this status; repeat it for more, a job of any of them |
| `prefix` | whose address starts with it, such as `cicada.container/build-` |
| `label` | with this label, `name=value`; repeat it for more, all of which must match |
| `createdSince`, `createdUntil` | that were created at or after the first, and before the second |

`order`, `limit`, `cursor` and `complete`, and the refusals, are those of
[the list of flow runs](http.md#list-and-count-runs). `GET /projections/cicada.container-jobs/changes`
[sends a hint](http.md#follow-a-projection) for each job that changed.

One job also has its `goal`, its `end` with the exit code, the reason and the last lines of its log, the `deadline`, the
`errors` in a row, the node it is `pinnedTo`, and `log`: where this node reads the log.

| `log.source` | The log |
| --- | --- |
| `container` | is live in the container, which this node's runtime reaches |
| `store` | is in the [output store](#keep-outputs) only, with `lines`, `bytes` and whether it was `cut` |
| `tail` | is gone but for the last lines, in `end.logs` |
| `none` | is not here: the container was not made, or it runs on another machine and nothing stores its log |

- **The request is in no answer of these routes**, as its environment can hold tokens. `GET /actors/{type}/{key}` has
  it. But the answer for one job can quote a part of it: `end.reason` and `end.outputs` are in the words of Docker or of
  your job's `spec`, which can name the image, a program or a path on the host. Keep tokens out of what your `spec`
  returns as an error. The last lines of the log are there too, with whatever your program printed.
- **Jobs of a worker over HTTP are in the list too**, also when no node knows their type: the list finds the types by
  their contract. For such a job the routes look in the runtime of `ContainerRoutes::new` and the store of
  `ContainerRoutes::outputs`.
- **Name each type that the host runs**: with `actor(&actor)`, which takes the actor's own prefix, runtime and store, or
  on a node that does not host it with `job::<MyJob>(&settings)`.
- **`name`, `startedAt` and `endedAt` are saved with the job.** A job that was started before 0.42.0 has no times. Its
  name comes from the prefix of its type now, and is `null` when the host did not name the type.
- **An ended job without `startedAt` may have run.** When a node dies right after the start, or Docker gives errors, the
  actor may not see the container until its end. `end` says what happened.
- **Docker that does not answer** holds an answer up for two seconds at most; the log then counts as not here. The node
  logs a warning.
- **Tokens.** The list and the [files](#download-the-files-of-a-job) take a `read` token; one job and its log a `read`
  or a `worker` token.

An [agent run](agents.md) starts containers of two types. Add both with one call:
`agent_runs.add_containers(ContainerRoutes::new(docker))`.

On the command line there are `get containers`, `get container`, [`logs`](#read-the-log-of-a-job), and
[`get files` and `download`](#download-the-files-of-a-job), in TypeScript
[`cicada.containers`](typescript.md#list-the-container-jobs), and in Rust:

<!-- doctest
# async fn example(actors: cicada::client::ActorClient) -> cicada::client::ClientResult<()> {
@@7
# Ok(()) }
-->
```rust,no_run
use cicada::api::containers::ContainerJobStatus;
use cicada::client::ContainersQuery;

let failed = ContainersQuery::new().job_type("cicada.container").status(ContainerJobStatus::Failed);
for job in actors.list_containers(&failed).await?.items {
    println!("{}: exit code {:?}", job.key, job.code);
}
```

```sh
cicada get containers --status failed --status timedOut
cicada get container cicada.container/build-42 -o yaml
```

The tests are in [`tests/container_jobs.rs`](../../crates/cicada-containers/tests/container_jobs.rs).

### Read the log of a job

The same routes give the log of a job, while its container runs and after it. This prints the last ten lines, and then
each new one until the job has ended:

```sh
cicada logs cicada.container/build-42 -f --tail 10
```

In TypeScript this is [`cicada.containers.followLog`](typescript.md#follow-the-log-of-a-container-job), and in Rust:

<!-- doctest
# async fn example(actors: cicada::client::ActorClient, job: cicada::ActorAddress) -> cicada::client::ClientResult<()> {
@@12
# Ok(()) }
-->
```rust,no_run
use cicada::client::{ContainerLogEvent, ContainerLogQuery};
use futures::StreamExt;

let last = ContainerLogQuery::new().tail(10);
let Some(mut log) = actors.follow_container_log(&job, &last).await? else { return Ok(()) }; // no such job
while let Some(event) = log.next().await {
    match event? {
        ContainerLogEvent::Line(line) => println!("{}", line.text),
        ContainerLogEvent::End(end) => println!("ended: {:?}, lines missing: {}", end.status, end.cut),
        _ => {}
    }
}
```

All three connect again after a lost connection, and go on after the last line. They need these two routes:

| Route | It gives |
| --- | --- |
| `GET /containers/{type}/{key}/log` | A page of lines, at most `limit` (1 to 1000, 1000 by default) |
| `GET /containers/{type}/{key}/log/stream` | The lines so far and each new one, as Server-Sent Events |

```sh
curl 'http://localhost:8080/containers/cicada.container/build-42/log?tail=100'
curl -N 'http://localhost:8080/containers/cicada.container/build-42/log/stream'
```

```json
{"items": [{"text": "error: tests failed", "stream": "err", "time": "2026-01-05T09:01:09.120Z",
            "position": "57.1767603669:1"}],
 "next": null, "position": "57.1767603669:1", "source": "store", "cut": false, "ended": true}
```

- **`source` says where the node read the log**, with the words of the table above. A node whose Docker has the
  container gives the stored lines first and then the container, up to now. Another node gives the [output
  store](#keep-outputs), which an [archiver](#archive-the-logs) fills while the container runs: there a line comes about
  4 seconds later. Without a store there is nothing until the end, and then the tail in it.
- **To go on**, give the `next` of a page as `cursor`, or the `position` of any line. It holds on every node. While
  `ended` is `false`, read again from the page's `position` for newer lines. Take a position as it is: its form can
  change. A line that Docker stamped more than a second before the lines around it is missed by a reader that goes on
  from a position, also after a new connection ([Follow a log](#follow-a-log)). After a `tail`, and where the stored
  lines end, a line stamped in an earlier second than the first line read there is missed too, also without a new
  connection.
- **A page can have fewer lines than `limit`, or none, while there are more.** One request reads only a part of a long
  log. Only `next` says whether the log goes on.
- **`tail`** starts that many lines before the end, 1 to 1000. It does not go with `cursor` or `limit`. A stream from
  before the container was made gives every line, as there were no last ones then. When the job has ended and only an
  archiver filled the store, the lines are those in the job's end: at most 200, without a time, also when the store has
  them all.
- **`cut` says that lines can be missing after the last one**: the stored log stopped at
  [its cap](#the-cap-of-a-stored-log) and the container is gone, the container was gone before its log was stored, the
  store failed at the end of the job, or this node has nothing of what came after your position. Where only an archiver
  filled the store, `cut` is always `true` after the end, as nothing says how far it came.
- **`source` is `tail`** when only the last lines are left, from the end of the job. Lines before them can be missing,
  and none has a position.
- **The events of the stream** are `source` (first, and when it changes, with the node the job is pinned to), `line`
  with its position as `id`, `end` with the status of the job, and `failed`. While no line is there yet, `source` has
  the position to go on from as its `id`. Only `end` is the end of the log. After any
  other end, connect again with the last `id` in the header `Last-Event-ID`; an `EventSource` in a browser does so by
  itself, also after `end`, so close it there.
- **A node whose Docker does not answer reads the output store**, like a node without Docker.
- **At most 32 streams follow a container at once.** The ones after them see new lines every 2 seconds.
- **A job that is gone** still has its stored log, when the host named its type. Its `cut` is `true` on the last page
  and at the end of a stream, and `false` on a page with a `next`: what the job said about its log is gone too, so
  nothing says that it is whole. A job whose name another job's container took, or that never ran, has none.
- **A line over 16 KiB** comes in parts, as Docker keeps it.
- **A log holds what your program printed.** Whoever has a token that reads can read it.

The tests are in [`tests/container_log.rs`](../../crates/cicada-containers/tests/container_log.rs).

### Download the files of a job

What a job leaves in [its outputs](#keep-outputs) can be listed and saved from another machine, such as a report, or
the patch of an [agent](agents.md):

```sh
cicada get files ci.build/main
cicada download ci.build/main /out/report.html
```

```text
PATH              SIZE   MODE
/out/report.html  48210  0644
```

`download` saves the file in the current folder, and replaces none there without `--force`. `--to` gives it another
place, and `--to -` prints it. In TypeScript there are
[`cicada.containers.files` and `.download`](typescript.md#download-the-files-of-a-container-job), and in Rust:

<!-- doctest
# async fn example(actors: cicada::client::ActorClient, job: cicada::ActorAddress) -> Result<(), Box<dyn std::error::Error>> {
@@11
# Ok(()) }
-->
```rust,no_run
use std::io::Write;

let Some(list) = actors.list_container_files(&job).await? else { return Ok(()) }; // no such job
for file in &list.items {
    println!("{}: {} bytes", file.path, file.size);
}
let Some(mut report) = actors.download_container_file(&job, "/out/report.html").await? else { return Ok(()) };
let mut saved = std::fs::File::create("report.html")?;
while let Some(part) = report.chunk().await? {
    saved.write_all(&part)?;
}
```

They need these two routes:

| Route | It gives |
| --- | --- |
| `GET /containers/{type}/{key}/files` | The path, the size and the mode of each file, by path |
| `GET /containers/{type}/{key}/files/content?path=` | The contents of one file |

```sh
curl 'http://localhost:8080/containers/ci.build/main/files'
curl -OJ 'http://localhost:8080/containers/ci.build/main/files/content?path=/out/report.html'
```

```json
{"items": [{"path": "/out/report.html", "size": 48210, "mode": 420}], "complete": true, "stored": true}
```

- **The files are stored when the container ends.** Until the job has ended, `complete` is `false` and the list is
  empty or not whole. `mode` is a number: 420 is `0644`.
- **The job says what to keep, and the host where.** Give the job its [`outputs`](#outputs-at-the-end), and the
  actor an output store. Without a store `stored` is `false` and the list is empty. `cicada-server` has one
  [when `CICADA_OUTPUTS` names it](server.md#keep-logs-and-files), as in its image.
- **A store that failed half way** keeps what it had by then: the files are in the list, and `stored` is `true`. The
  `end.outputs` of the job says why the rest is missing.
- **When `stored` is `true` and the list is empty**, the job left no file, or this node reads another store than the one
  that has them. Give each node that has the routes the same store.
- **A browser saves the file and never opens it.** The files come from the program in the container, and a page of its
  making must not run at the address of your node. So each answer is an attachment, and only text files (`.txt`, `.log`,
  `.md`, `.json`, `.jsonl`, `.csv`, `.patch`, `.diff`) and PNG, JPEG, GIF and WebP images have a type of their own.
  HTML, SVG and all else is `application/octet-stream`.
- **These files can hold secrets**, and whoever has a `read` token can read them all. The
  [session of an agent](agents.md#the-folders) holds its prompt and what its tools printed. A `worker` token does
  not reach them.
- **A large file is read part by part**, so a download takes little memory. A store of your own does the same with
  [`open_file`](#keep-outputs). When the store fails on the way, the connection breaks off: the commands and both
  clients then give an error, and not a short file.
- **A job that is gone** still has its files, when the host named its type. A job whose name another job's container
  took has none.
- **The refusals** are `400` for a `path` that is not absolute or has `..`, `404` with the type `no-such-file` or
  `no-such-instance`, and `503` with `output-store-unavailable` when the store does not answer.

The tests are in [`tests/container_files.rs`](../../crates/cicada-containers/tests/container_files.rs).

## Keep outputs

A host keeps each container's log lines, log cursor and output files outside the container, in an `OutputStore`, keyed
by the container's name, so one store serves every job. Use it as `Arc<dyn OutputStore>`. A
[`LogArchiver`](#archive-the-logs) fills it with the logs of a job's containers. Use
[`FolderOutputStore`](#keep-outputs-in-a-folder) in production: files under a folder, one folder per container, on one
node. [`ObjectOutputStore`](#share-outputs-between-nodes) (feature `objects`) keeps them on an object store
that several nodes share, such as [S3 or Azure Blob](#keep-outputs-on-s3-or-azure-blob). A store of your own, such
as a database table, follows the rules of [one write](#one-write-for-lines-and-cursor) and
[names and paths](#names-and-paths), and is [tested](#test-a-store) like Cicada's.

| Method | What it does |
| --- | --- |
| `log_end(container)` | The stored cursor (`None` when nothing is stored), the number of stored `lines`, the `bytes` of their texts, and whether the log is `cut`; a writer appends after the cursor and reads the container on from `read_from()` |
| `append_logs(container, after, page)` | Stores a `LogPage`'s lines, its `next` cursor and its `cut` in one write; see below |
| `keeps()` | The rule by which it drops lines, for a store that does; `None` by default, as Cicada's stores keep every line. Without it a reader that goes from the container to such a store misses lines. A store that wraps another gives the rule of that one, or a closure that asks both |
| `read_logs(container, from, limit)` | Up to `limit` `StoredLine`s from line number `from` (0-based, stored order); none past the end |
| `put_file(container, file)` | Stores a `CopyFile`, as `copy_out` gives them, replacing one at the same path |
| `files(container)` | The path, size and mode of each stored file, in path order |
| `read_file(container, path)` | The file, or none |
| `open_file(container, path)` | The file as `read_file` finds it, with its size and a stream of its contents, for [a download](#download-the-files-of-a-job) and for the [transcript of an agent run](agents.md#reading-a-transcript). The default reads the whole file first, so write your own when files are large. A store that wraps another passes the call on |
| `remove(container)` | Deletes lines, cursor and files; afterwards the cursor is `None` again. Nothing stored is `Ok` |

This follows a container's log into the in-memory store of the tests, `MemoryOutputStore`, and checks the store's
rules:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@17
# Ok(())
# }
-->
```rust
use cicada::containers::{
    ContainerRuntime, ContainerSpec, FakeRuntime, MemoryOutputStore, OutputErrorKind, OutputStore, check_output_store,
};

let runtime = FakeRuntime::new();
runtime.create(&ContainerSpec::new("job-1", "alpine:3")).await?;
runtime.set_logs("job-1", "hello\nworld");

let store = MemoryOutputStore::new();
let end = store.log_end("job-1").await?;
let page = runtime.logs_since("job-1", end.read_from(), 500).await?;
assert_eq!(store.append_logs("job-1", end.cursor.as_ref(), &page).await?, 2);
let again = store.append_logs("job-1", end.cursor.as_ref(), &page).await.unwrap_err();
assert_eq!(again.kind, OutputErrorKind::Conflict);
assert_eq!(store.read_logs("job-1", 1, 10).await?[0].line.text, "world");

check_output_store(&store).await; // the rules of the trait hold
```

### Keep outputs in a folder

`FolderOutputStore` (no feature needed) keeps the outputs in files under a root folder.
`FolderOutputStore::new(root)` touches no disk and cannot fail: the first write makes the folders, and a read of a
missing root or container gives nothing stored. Clones, and other values on the same root in one process, share their
outputs and locks. This keeps a file and finds the container's folder:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let dir = tempfile::tempdir()?;
# let root = dir.path();
@@5
# Ok(())
# }
-->
```rust
use cicada::containers::{CopyFile, FolderOutputStore, OutputStore};

let store = FolderOutputStore::new(root); // such as /var/lib/myapp/outputs
store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
assert!(store.folder("Job")?.ends_with("containers/job-ad617a0fdd57e3f4"));
```

`folder(container)` is `<root>/containers/<safe name>`, whether it exists or not, and `Invalid` for a bad name. The
safe name is the container name's first 64 characters in lower case, `-`, and the first 16 hex digits of the SHA-256 of
the whole name: `Job` is `job-ad617a0fdd57e3f4` and `job` is `job-5e8c9902207afaeb`, so the two stay apart on a
case-insensitive file system. The layout is stable, as later versions keep reading it:

```text
<root>/containers/<safe name>/
  logs.ndjson      one line per append: {"next":"<cursor>","stored":{"lines":<u64>,"bytes":<u64>},"cut":true,
                   "lines":[<LogLine>, ...]}; `stored` counts up to and with it, `cut` only when true
  files.json       {"<cleaned path>":{"size":<u64>,"mode":<u32>,"sha256":"<64 hex>"}, ...}
  blobs/<sha256>   the contents of the files, once per distinct contents
  tmp/             temp files before their rename
```

- **Whole writes.** Every write is on disk when the call returns. An append is one synced line; a log that ends in a
  cut-off line, after a crash, is read up to it, and the next append drops it. Files and `files.json` are written to
  `tmp/` and renamed into place. A replaced file's old blob stays until the container's folder goes.
- **Long logs.** An append and `log_end` read only the last record, whatever the length of the log. When a
  crash cut that record off, or an earlier version of Cicada wrote it, they read the whole log until the next append.
  `read_logs` finds its first line without reading what comes before it, so a page costs the same anywhere in the log,
  and the readers of a container do not wait for each other. Only a log that an earlier version of Cicada began, without
  `stored`, can still be read from its start for each page.
- **The folder is the store's.** `remove` and [`expire`](#retention) delete a container's folder whole: keep nothing of
  your own in it.
- **One process writes the outputs of a container.** The locks are shared within the process, not between processes. So
  one process writes for a container: the one that hosts its actor, with the `LogArchiver`. Run one node with the root,
  or pin the container actors of the job types that use it to one node. Two processes of one machine may share a root
  when each has job types of its own, and one of them calls [`expire_except`](#retention) with what still runs. A root on
  a mount shared by several nodes that host one type is not supported: there the append guard of
  [one write](#one-write-for-lines-and-cursor) does not hold across nodes. Other processes may read a root.
- **Errors.** A failed file operation is `Unavailable`; a damaged `files.json` (not JSON, or a bad hash) and a missing
  blob are `Other`. Messages name the container, never a path on the host.

### Share outputs between nodes

`ObjectOutputStore` (feature `objects`) keeps the outputs on an object store that
every node reaches, so a run placed on another node keeps outputs the first can read. The host builds and configures
the object store with the re-exported `cicada::containers::object_store` (0.14), so Cicada holds no credential and both
use one version, and gives it with a prefix: `ObjectOutputStore::new(Arc::new(store), "outputs")` touches nothing until
a call. Every value on the same object store and prefix, on any node, shares the outputs, and the guard of
[one write](#one-write-for-lines-and-cursor) holds between nodes: two writers after one cursor give one `Ok` and one
`Conflict`, and the `Conflict` stores nothing. This keeps a file on object_store's in-memory store and checks the rules:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@10
# Ok(())
# }
-->
```rust
use std::sync::Arc;

use cicada::containers::object_store::memory::InMemory;
use cicada::containers::{CopyFile, ObjectOutputStore, OutputStore, check_output_store};

let store = ObjectOutputStore::new(Arc::new(InMemory::new()), "outputs");
store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
assert_eq!(store.read_file("Job", "/out/report.txt").await?.unwrap().contents, b"done");

check_output_store(&store).await; // the rules of the trait hold
```

On one machine, or in a test, use
`LocalFileSystem::new_with_prefix(folder)?.with_fsync(true).with_automatic_cleanup(true)`: fsync puts each write on
disk before the call returns, and cleanup removes the empty folders that `remove` leaves. Deletes are not synced, so a
power loss can bring back a deleted object; the trait promises all or nothing after a crash of the process. The
layout is stable and in the rustdoc of `ObjectOutputStore`
([ADR 0095](../adr/0095-an-object-store-layout-for-container-outputs.md)): one object per log page, created only if
absent under a key the page before fixes, a `gen` object whose delete makes `remove` one write, and one object per
file under the SHA-256 of its path.

- **Create-only writes.** The guard rests on `PutMode::Create` (create only if absent). A backend without it, such as
  `HttpStore`, fails every append and every first write of a container with `Other`, its message naming create-only
  writes, so the guard is never lost silently. A backend that ignores it would overwrite and lose lines without an
  error: [check it at start](#keep-outputs-on-s3-or-azure-blob).
- **Reads see every write.** The backend must give read-after-write and lists that show every completed write, as
  `InMemory`, `LocalFileSystem`, S3, Azure Blob and GCS do.
- **Two folders are the store's.** `remove` and `expire` delete every object under the container's folder in
  `<prefix>/containers/`, and `<prefix>/probes/` holds the check's probe: keep nothing of your own there. Other data
  under the prefix stays.
- **One value per node.** A value remembers each log's end in memory, for up to 1024 containers, and its
  clones share what it remembers. A new value, as after a restart of the node, starts cold. So give one value, or its
  clones, to the `LogArchiver` and the container actors of a node. Memory is per process: after a restart each node
  pays one cold round per container. An end that another value made stale costs a listing, or a `Conflict` that stores
  nothing; a line is never lost or repeated.
- **Requests.** `log_end` 4 (1 when nothing is stored), 2 with a remembered end, 5 when another value appended after
  it; `append_logs` 6 (5 for the first), 3 with a remembered end; `read_logs` 3, one per page it reads and one list per
  block of 1000 pages crossed; `put_file` 2 (3 for a container's first write); `files` 2 and one per file (more for a
  header over 4 KiB); `read_file` and `open_file` 2; `remove` 3 and the deletes (2 when nothing is stored), once
  before each new container too. A running container costs 2 requests and no list per idle round of the `LogArchiver` (2 s), 5 for a
  round that stores a page, and 3 for each further page in that round. The first round of a new value that stores a page
  costs 7. The first round of a new container costs 9, as its log starts with an empty page.
- **Expire.** Give the store a retention with `with_retention_days(days)` and call `expire()` from an app
  task, as for [`FolderOutputStore`](#retention). It removes, as `remove` does, each container under
  `<prefix>/containers/` whose newest object, by the `last_modified` the object store lists, is at least that many
  days old, and gives the count; without a retention it gives 0 and makes no request. It reads no object: one list of
  `<prefix>/containers/` per run (a request per 1000 objects), and per old container a second list just before its
  removal, then 3 requests and the deletes. A long, live log stays, as its newest page is new. A container written
  between the two lists stays, and one already gone is not counted. Keys under `containers/` that the store does not
  make stay, and so do `probes/` and other data. It tries every container, then fails with the first error, which
  names the container by its safe name. A lifecycle rule by age on the bucket is no substitute: it deletes old pages of
  a live log too.
- **Expire takes no lock.** A write that lands between the second list and the removal is lost, and so are the outputs
  of a running container that stays quiet for the days: choose more days than the longest quiet run. An append that
  overlaps the removal gets `Conflict` and writes nothing, on any node; the archiver then stores the running
  container's log again from its start. Every node that runs the task lists the whole prefix, so run it on one node,
  or at a longer period. Several at once are safe, but their counts may include a container another one removed. The
  times are the object store's, compared with the node's clock; a time in the future keeps the container.
- **Errors.** Only an I/O error of a transient kind (a timeout, an interruption, a busy or full disk, a lost
  connection), and with `objects-aws` or `objects-azure` the [HTTP failures](#keep-outputs-on-s3-or-azure-blob) below,
  is `Unavailable`; every other error is `Other`. A call that finds the container changed under it, such as by a
  `remove`, runs again, and fails with `Unavailable` after 3 tries. Cicada's archiver and container actor retry both
  kinds. Messages name the container, never a key or a host path; the full error goes to `tracing` at debug level.
- **Versions.** The public API names `object_store` types, so Cicada moves to a new minor version of object_store only
  in a minor release of its own.

### Keep outputs on S3 or Azure Blob

The features `objects-aws` and `objects-azure` turn on object_store's S3 and Azure
Blob backends, on the rustls the workspace already builds (no OpenSSL), and map their HTTP failures to `Unavailable`.
Turn on these features, not `object_store/aws` or `object_store/azure` directly: with only `objects` and
object_store's own feature the store builds, but an HTTP timeout is `Other` instead of `Unavailable`. The host builds
the object store from its own configuration (environment, instance role, managed identity), so Cicada holds no
credential. Call `check_create_only` once at start and stop on an error: it finds a store that would overwrite on a
create-only write, and so lose lines without an error. On S3:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@9
# Ok(())
# }
-->
```rust,no_run
use std::sync::Arc;

use cicada::containers::ObjectOutputStore;
use cicada::containers::object_store::aws::AmazonS3Builder;

// AWS_REGION, AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY, or the instance's role; AWS_CONDITIONAL_PUT stays unset.
let s3 = AmazonS3Builder::from_env().with_bucket_name("myapp-outputs").build()?;
let store = ObjectOutputStore::new(Arc::new(s3), "outputs");
store.check_create_only().await?; // once at start: stop when the bucket loses create-only writes
```

On Azure Blob:

<!-- doctest
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@9
# Ok(())
# }
-->
```rust,no_run
use std::sync::Arc;

use cicada::containers::ObjectOutputStore;
use cicada::containers::object_store::azure::MicrosoftAzureBuilder;

// AZURE_STORAGE_ACCOUNT_NAME, and a key, a secret or the managed identity (AZURE_CLIENT_ID for a user-assigned one).
let azure = MicrosoftAzureBuilder::from_env().with_container_name("myapp-outputs").build()?;
let store = ObjectOutputStore::new(Arc::new(azure), "outputs");
store.check_create_only().await?;
```

**Managed identity on Azure.** With no key, token, client secret or SAS, `MicrosoftAzureBuilder` falls back to the
managed identity of the VM or container; set `AZURE_CLIENT_ID` (or `with_client_id`) for a user-assigned one. On AKS
with workload identity, `from_env` reads `AZURE_FEDERATED_TOKEN_FILE`, `AZURE_CLIENT_ID` and `AZURE_TENANT_ID`;
`AZURE_CREDENTIAL_TYPE` can force `managed_identity` or `workload_identity`. The identity needs a data role on the
container, such as Storage Blob Data Contributor. This is object_store's own path; Cicada's tests do not cover it.

- **Keep conditional writes on S3.** Leave `aws_conditional_put` (`AWS_CONDITIONAL_PUT`) at its default `etag`. With
  `disabled`, every append, every first write of a container and `check_create_only` fail with `Other` naming
  create-only writes, before any request: nothing is lost, and nothing is stored.
- **Another S3-compatible store** must answer `If-None-Match: *` on a PUT atomically (one of racing writers wins, the
  others get 412 or 409), give read-after-write and list-after-write, and support `DeleteObjects`.
  `check_create_only` proves only that the condition is honoured once, not under a race; the rest rests on the store's
  documents. RustFS and Azurite pass the E2E class `ObjectStoreDockerTest`; AWS S3 and Azure Blob document all three.
  MinIO passed it once, but the class does not run it. S3 Express One Zone directory buckets and Azure accounts with a
  hierarchical namespace are not tested.
- **The check's probe.** `check_create_only` creates `<prefix>/probes/<32 hex digits>` twice with `PutMode::Create`
  and deletes it: 3 requests, no container touched, with the put and delete rights that `append_logs` and `remove`
  need anyway. The store never runs it on its own. A crash before the delete, a first create that timed out after it
  landed, or a failed delete leaves one small object there; nothing reads it and `remove` does not touch it, so delete
  it or let a lifecycle rule do so.
- **No credential off the cloud.** Without one, S3 tries the instance metadata endpoint and Azure a managed identity;
  off AWS or Azure both fail only after about 3 minutes of object_store's retries, and the call is `Unavailable`. Set
  the credential, or lower the retries: the builder's `with_retry` takes an `object_store::RetryConfig`.
- **HTTP failures.** A failed connection, a failed request, a timeout or an interrupted request is `Unavailable`. A 401
  or 403 (a wrong key or a missing right) and an HTTP status left after object_store's own retries (by default it
  retries 5xx and 429 up to 10 times within 3 minutes) are `Other`. Cicada's archiver and container actor retry both.
- **TLS.** The host's image needs CA certificates, such as `ca-certificates` on Debian: the TLS client verifies with
  the platform's store.
- **Versioned buckets.** Removed outputs stay as old versions until a lifecycle rule ends them.
- **Emulators.** Never use their well-known keys (Azurite's default account, RustFS's or MinIO's default credentials)
  outside tests.

### Archive the logs

You do not write the log pages yourself: a `LogArchiver` follows the log of every container of a container job and
keeps it in your `OutputStore`, so the log survives the container's removal and your route can serve it with
`read_logs`. It runs as a task of its own and writes to the store, not to actor state. Run it as an
[app task](app.md#run-it-as-a-binary), with the runtime you give the container actor and the actor's prefix:

<!-- doctest
@@13
-->
```rust,no_run
use std::sync::Arc;

use cicada::app::App;
use cicada::containers::{ArchiveSettings, ContainerRuntime, DockerRuntime, LogArchiver, OutputStore};

fn app(store: Arc<dyn OutputStore>) -> Result<App, Box<dyn std::error::Error>> {
    let runtime: Arc<dyn ContainerRuntime> = Arc::new(DockerRuntime::new()); // also given to ContainerActor
    let archiver = LogArchiver::new(runtime, store, "ci-", ArchiveSettings::new())?;
    Ok(App::new().task("logs", move |_system, stopping| async move {
        archiver.run(async move { stopping.wait().await }).await;
        Ok(())
    }))
}
```

A host without `App` spawns `archiver.run(stop)` on Tokio itself. On the fake, with a stop after one second:

<!-- doctest
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@18
# Ok(())
# }
-->
```rust
use std::sync::Arc;
use std::time::Duration;

use cicada::containers::{
    ArchiveSettings, ContainerRuntime, ContainerSpec, FakeRuntime, LogArchiver, MemoryOutputStore, OutputStore,
    PREFIX_LABEL,
};

let runtime = FakeRuntime::new();
let mut spec = ContainerSpec::new("ci-1", "alpine:3");
spec.labels.insert(PREFIX_LABEL.into(), "ci-".into()); // as the container actor does
runtime.create(&spec).await?;
runtime.set_logs("ci-1", "hello\nworld");

let store = MemoryOutputStore::new();
let archiver = LogArchiver::new(Arc::new(runtime), Arc::new(store.clone()), "ci-", ArchiveSettings::new())?;
archiver.run(tokio::time::sleep(Duration::from_secs(1))).await;
assert_eq!(store.read_logs("ci-1", 0, 10).await?[1].line.text, "world");
```

- **Which containers.** The container actor labels every container it creates with `cicada.container.prefix`
  (`PREFIX_LABEL`) and its prefix. The archiver lists the containers with that label, so give it the same prefix as
  the job's `ContainerSettings`.
- **A container made again.** When a job is made again under its key, the archiver reads the new container from its
  first line while it runs, also when it was done with the old one a moment before. A late write of the old log stores
  nothing once the actor [emptied the store](#a-new-container-starts-with-an-empty-store), unless the new log has
  reached the same second and the same count of lines in it that this write goes on from. With a `ContainerRuntime` of
  your own, set `id` on each `ContainerSummary` that `list` gives, or the archiver sees only the name.
- **Rounds that never wait.** Every `interval` (2 s) a round lists the containers and starts a read for each one that
  is neither drained nor still being read, up to `max_parallel` (16) at once, without waiting for them: a slow log
  holds up only itself. A read appends each page of `logs_since` (`page_lines`, 500 lines) from the stored cursor. A
  running container is read again each round; an ended one is drained once, then skipped, and so is one whose stored log
  reached [the cap](#the-cap-of-a-stored-log), also while it runs.
- **Once and in order.** Every line is stored once and in order, also after a restart, which reads on from the stored
  cursor, and with two archivers on one store, where the second writer of a page gets `Conflict` and reads again.
- **Errors never end it.** Only `stop` ends `run`. A log that is `Unsupported` (Docker's log driver `none`) is logged
  once and not read again; a container that is gone is dropped; a name the store refuses (`Invalid`) skips the
  container. Every other error, and a failed `list`, is tried again in a later round; from the fifth failure in a row
  the wait doubles, up to 60 s. Errors are logged through `tracing`.
- **One per Docker daemon.** Each archiver repeats every log scan of its daemon, and Docker scans a log from the
  cursor's second on each read. Run one archiver per daemon, not one per node; two stay correct but cost twice.

`ArchiveSettings::new()` gives the defaults, with public fields to change; `LogArchiver::new` refuses a `page_lines`
outside 1 to `LOG_PAGE_MAX`, a zero `interval` and a zero `max_parallel` with `InvalidArchive`. Mind these limits:

- A container without the prefix label is not archived.
- Lines a container writes after the last read are lost when the container is removed before the next round, as its
  actor does [at the end](#removal-at-the-end): give the actor the same store, and it stores them itself.
- Do not `remove` a container's outputs while the container exists: its cursor would be `None` again, and the archiver
  would store the log from the start once more.

### One write for lines and cursor

`append_logs` stores the lines and the cursor together or not at all, and only when the stored cursor equals `after`
(`None` for a container with nothing stored). Otherwise it fails with `Conflict` and stores nothing. So a writer that
crashed after a write reads `log_end` again and goes on without a repeated or lost line, and two writers of one
container cannot interleave: the second gets `Conflict`. An empty page stores its cursor alone. The archiver and the
container actor start each log with one, so a container without output has a cursor and no lines. That cursor is not the
runtime's: read a container's log on from `LogEnd::read_from()`, which is `None` then, and append after `cursor`.

`log_end` gives the `cut` of the last page, and runs before each read of a log: keep the counts of lines and bytes beside
the cursor, so it need not read the lines. Implement `append_logs` as one transaction (a database) or one atomic replace
(a folder). No test can prove atomicity across a crash or the guard under writers in parallel on several nodes: your
store must promise both.

### Names and paths

A container name and a file path can come from a user, such as through your HTTP route, and a folder store turns them
into file paths. Every method checks them first and fails with `Invalid` before it touches anything:
`check_container_name` (a letter or digit first, then only `A-Za-z0-9_.-`: no `/`, never `..`) and `clean_output_path`
(absolute, no `..` part, not `/`; empty and `.` parts dropped, so `/a`, `//a` and `/./a` are one file, `/a`). Call both
in your store and use the cleaned path as the key; `files` and `read_file` give the cleaned path, not the one put.
A container name over 200 characters and a path with a control character (NUL included) are `Invalid`
too. A store on a case-insensitive file system (the defaults of macOS and Windows) must keep `/out/Job` and `/out/job`,
and the containers `Job` and `job`, apart.

`OutputError` has a `kind`: `Invalid` (a name or path outside the rules), `Conflict` (a stale `after`), `Unavailable`
(the store could not be reached; the only kind `is_retryable` calls retryable) and `Other`.

### Test a store

`MemoryOutputStore` (feature `test`) is an in-memory store; clones share their outputs. `check_output_store(&store)`
runs every rule against any store and panics naming the rule it broke, so you check your own store the way Cicada
checks its store backends. Call it in a `#[tokio::test]`. It uses container names of its own
(`cicada-output-check-a` and `-b`) and removes them before and after, so it can run on a store that holds other data.
It does not check atomicity after a crash, the guard under parallel writers, or a file at `/a` next to one at `/a/b`.

## Find containers without their actor

A container that carries a job's prefix label but has no container actor (left by a lost store, a test, an actor
deleted by hand) runs on unnoticed. `OrphanWatch` lists the job's containers every `interval` (5 minutes)
and reads the actor of each one, `J::TYPE` keyed by the name without the prefix. A container whose actor is missing in
two rounds in a row is reported once: a warning in the log and one call of your `on_orphan` with its name. It never
removes a container: decide with `sweep` or by hand.

<!-- doctest
# use std::sync::{Arc, Mutex};
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::containers::{ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Test {}
# struct Tests;
# impl ContainerJob for Tests {
#     const TYPE: &'static str = "ci.tests";
#     type Request = Test;
#     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> { Ok(ContainerSpec::new(name, "rust:1")) }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@17
# Ok(())
# }
-->
```rust
use cicada::containers::{ContainerRuntime, FakeRuntime, OrphanSettings, OrphanWatch, PREFIX_LABEL};
use cicada::test::TestActors;

let runtime = FakeRuntime::new();
let mut spec = ContainerSpec::new("ci-left", "rust:1");
spec.labels.insert(PREFIX_LABEL.into(), "ci-".into()); // as the container actor does
runtime.create(&spec).await?; // but no actor ci.tests/left exists

let orphans = Arc::new(Mutex::new(Vec::new()));
let seen = orphans.clone();
let watch = OrphanWatch::<Tests>::new(Arc::new(runtime.clone()), "ci-", OrphanSettings::new(), move |name: &str| {
    seen.lock().unwrap().push(name.to_owned()); // or your own alert
})?;
let test = TestActors::builder().build().await?;
watch.run(test.system().clone(), tokio::time::sleep(Duration::from_secs(6 * 60))).await;
assert_eq!(*orphans.lock().unwrap(), ["ci-left"]); // at the second round, 5 minutes in
assert!(runtime.inspect("ci-left").await.is_ok()); // and not removed
```

In a host, run it as an [app task](app.md#run-it-as-a-binary) like the [log archiver](#archive-the-logs), with the node
from `system.store_node()` and `stopping.wait()` as the stop, once per Docker daemon. `on_orphan` is a plain function:
to send a message, spawn a task or push into a channel from it. `OrphanWatch::new` refuses a zero `interval`. Mind these
limits:

- What it reported is kept in memory: after a restart each orphan is reported once more. An orphan whose actor
  appears is dropped, and reported again only after its actor is gone for two rounds again; a removed one is forgotten.
- A failed `list` or actor read is logged and does not count as a round.
- Two stores on one Docker daemon with the same prefix (staging and production) see each other's containers as
  orphans: give each its own prefix.
- Containers without the prefix label are never seen. A labelled name without the prefix is skipped with
  one warning.

## Write or wrap a runtime

Implement `ContainerRuntime` for another engine. `logs_since`, `follow_logs`, `copy_out`, `make_dirs`, `info` and
`inspect_network` have defaults that fail with `Unsupported`, so a runtime written for an older version compiles
unchanged; `logs_tail` has a default that pages the log from its start, at most 100,000 lines, so implement it when your
engine reads a log from its end; `start_with_files` has a default that calls `start` when there are no files and fails
with `Unsupported` otherwise. The container actor ends a container `notStarted` only when `make_dirs` is unsupported, or
`start_with_files` for a container with secret files. Report a container killed for lack of memory as
`ContainerStatus::Failed` with the reason `OUT_OF_MEMORY` exactly, or the actor cannot report `outOfMemory`. Report a
container whose secret files never arrived with the reason `SECRET_FILES_LOST`, but only when you are certain that its
command never ran, as the actor then [starts it again](#a-start-without-its-secret-files); `create` must then
remove that container and make it again, also from a spec without `secret_files`. Without that certainty, report its own
exit. Make `ensure_network` honour `NetworkSpec::isolated` or return `Unsupported`: a runtime written before it may
ignore the flag and create a weaker network. `remove_network` is required, with no default, as one that removes nothing
would leave a network behind for each container of a job that has one; a test runtime that keeps no networks can answer
`Ok(NetworkRemoval::Absent)`.

**A wrapper must forward every method.** A runtime that wraps `DockerRuntime` to add logging, metrics or a pin must
forward `info`, `logs_since`, `logs_tail`, `follow_logs`, `copy_out`, `make_dirs`, `inspect_network` and
`start_with_files` too; otherwise the trait's defaults answer `Unsupported`, and `logs_tail` reads a long log whole. It
forwards `remove_network` like the other required methods.

## Test with the fake

`FakeRuntime` is an in-memory runtime without timers, so it runs under paused time with
[`TestActors`](core.md#testing-with-testactors). Clones share one state, and it refuses the same paths and pages
the same way as the Docker backend. It models no images, so a pull policy changes nothing there; it refuses the same
sysctls and ulimits as the Docker backend.

| Method | Effect |
| --- | --- |
| `exit_with(name, status)` | Ends a container with that status; `Failed` with the reason `SECRET_FILES_LOST` is a start without its secret files |
| `set_logs(name, text)` | Replaces its log with `Out` lines at the Unix epoch |
| `push_log(name, LogLine::new(time, stream, text))` | Adds one timed line |
| `fail_follows(name, kind)` | Breaks the open follows of a container with an error item of `kind` |
| `put_file(name, CopyFile)` | Adds a file as if the program wrote it |
| `set_info(RuntimeInfo)` | Changes the machine; `amd64` on `linux` before |
| `fail_next(Method, kind)`, `fail_always(Method, kind)`, `clear_failures()` | Scripts failures per call |
| `secret_files(name)` | The secret files `start_with_files` gave the container |
| `calls()` | Every call, as `Call` values; `StartWithFiles` lists paths and lengths only |

`inspect_network` answers from the networks given to `ensure_network`; script its failures with
`Method::InspectNetwork`.

A follow streams the log's lines, then each `push_log` line, until `exit_with`, `stop`, `remove` or a `sweep` ends the
container; `set_logs` changes only later follows. `fail_follows` gives the open follows the error in place of their
unread lines, then the end, so a test can make a follower call again. Script a failed call with `Method::FollowLogs`.

This test hosts the container actor on the fake, with a target that keeps the ends, and drives one container to its
exit on virtual time (the `Tests` job of [Define a job](#define-a-job)):

<!-- doctest
# use std::time::Duration;
# use cicada::prelude::*;
# use cicada::containers::{ContainerEnded, ContainerJob, ContainerSpec};
# use serde::{Deserialize, Serialize};
# #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
# struct Test { commit: String }
# struct Tests { token: String }
# impl ContainerJob for Tests {
#     const TYPE: &'static str = "ci.tests";
#     type Request = Test;
#     fn spec(&self, name: &str, _: &Test) -> Result<ContainerSpec, String> { Ok(ContainerSpec::new(name, "rust:1")) }
# }
# #[derive(Debug, Clone, Serialize, Deserialize)]
# struct Ci;
# impl ActorRef for Ci { const TYPE: &'static str = "ci"; type Message = CiMsg; }
# #[derive(Debug, Serialize, Deserialize, JsonSchema)]
# #[serde(tag = "type")]
# enum CiMsg { Ended(ContainerEnded) }
# #[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
# struct Ends { ends: Vec<ContainerEnded> }
# struct CiActor;
# impl Actor for CiActor {
#     type Ref = Ci;
#     type State = Ends;
#     async fn handle(&self, turn: &mut Turn<Self>, message: CiMsg) -> HandlerResult {
#         let CiMsg::Ended(ended) = message;
#         turn.state_mut().ends.push(ended);
#         Ok(())
#     }
# }
# #[tokio::main(flavor = "current_thread", start_paused = true)]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
@@25
# Ok(())
# }
-->
```rust
use std::sync::Arc;

use cicada::containers::{
    Container, ContainerActor, ContainerMsg, ContainerRuntime, ContainerSettings, ContainerState, ContainerStatus,
    FakeRuntime, Outcome,
};
use cicada::test::TestActors;

let fake = FakeRuntime::new();
let runtime = Arc::new(fake.clone());
let settings = ContainerSettings::new("ci-")?;
let job = Tests { token: "t0ken".into() };
let test = TestActors::builder().with(move |node| node.host(ContainerActor::new(job, runtime, settings)).host(CiActor));
let test = test.build().await?;
test.create(&Ci, &Ends::default()).await;

let tests = Container::<Tests>::named("run-7");
test.create(&tests, &ContainerState::new(Test { commit: "abc123".into() })).await;
test.send(&tests, ContainerMsg::start(&Ci, "Ended")?).await;
test.run_until_idle().await;
assert_eq!(fake.inspect("ci-run-7").await?, ContainerStatus::Running);

fake.exit_with("ci-run-7", ContainerStatus::Exited { code: 0 });
test.advance_time_by(Duration::from_secs(2)).await;
assert_eq!(test.state::<_, Ends>(&Ci).await.ends[0].end.outcome, Outcome::Exited);
```

The fake has no links and holds only regular files. On an ended container it leaves out files whose deepest mount is
a tmpfs, as Docker does. See [`tests/actor.rs`](../../crates/cicada-containers/tests/actor.rs) for a node with the
fake, a job and a target.
