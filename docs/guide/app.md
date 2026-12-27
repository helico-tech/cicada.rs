# App: run and operate a binary

Use `cicada::app` (feature `app`) when you want actor hosting, HTTP and operator commands in one binary.
A team that writes no Rust runs [the stock server](server.md) instead.
Enable `sqlite` or `postgres` for a store and `tui` for the terminal UI; none is enabled by default.

## Run it as a binary

Host your actor and call `run()`, then start it with `dev`. This example uses the actor from
[sync.rs](../../examples/src/sync.rs); your application hosts its own actor from the [core
tutorial](core.md#define-an-actor-type).

```rust,no_run
use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn main() -> std::process::ExitCode {
    App::new().host(ReportsActor).run()
}
```

### Start a node while you develop

```console
$ cargo run -- dev
Listening on http://127.0.0.1:8080
Store: /home/me/myapp/.cicada/dev.db
Types: reports
Dev mode, not for production: no tokens, and a changed contract replaces the stored one
```

The [operator commands](#command-line-and-terminal-ui) in another terminal find this node by themselves. `dev` needs no
setting:

- **The store** is the SQLite file `.cicada/dev.db` in the folder where you run it, and it stays when you stop. `dev`
  makes the folder with a `.gitignore`, so git does not see it. Build with the feature `sqlite`.
- **`--reset`** deletes that store first, to start over.
- **No tokens.** `dev` ignores `App::tokens` and never calls the function of `App::tokens_with`. Requests of
  [web pages](#web-pages-and-a-node-without-auth) are refused.
- **Another address:** `--listen 127.0.0.1:9000`, or port `0` for a free one. The commands then need `--server`. On an
  address that other machines reach, all of them can use the API.
- **A failed turn** is a line in [the log](#the-turn-log), next to the lines above.

**Change a type and start again.** When you change a state or message type, `dev` takes the new contract, without a
higher `VERSION`. A warning names the type:

```text
WARN Type reports: the contract changed at version 1 and replaces the registered one (sha256:… by sha256:…). A stored …
```

It also takes a lower version, as after a switch of branches. A stored state or message that does not fit the new type
fails its turn, and the log says why: give a new field `#[serde(default)]`, or run `dev --reset`. Before you deploy the
change, [raise `VERSION`](core.md#change-a-type): `serve` refuses a changed contract without it.

A [worker over HTTP](#a-worker-over-http) on a `dev` node gets the same: start it again after a change, and the node
takes its contract. The worker that still runs the old code stops, and its error says that the contract was replaced. A
type that the node hosts itself is not replaced by a worker: start the node again instead.

`dev` reads none of the `CICADA_…` variables, so a shell that is set up for a real store does not reach it. Your
`App::node_config`, `on_start`, tasks and routes apply as in `serve`. For any other setting or store, use `serve`.

If a layer of your own authenticates (`App::host_auth()`), it runs in `dev` too. Leave it out there with `ctx.dev`:

```rust,no_run
use axum::Router;
use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn with_login(router: Router) -> Router {
    router // your layer
}

fn main() -> std::process::ExitCode {
    App::new()
        .host(ReportsActor)
        .host_auth()
        .http_with(|router, _system, ctx| if ctx.dev { router } else { with_login(router) })
        .run()
}
```

### Commands

| Command | Behavior |
| --- | --- |
| `myapp dev` | Run actors and the HTTP API on your own machine [while you develop](#start-a-node-while-you-develop) |
| `myapp serve --store actors.db` | Run actors and the HTTP API at `127.0.0.1:8080`, with the host's [auth](#authentication) |
| `myapp serve --store actors.db --no-auth` | The same with no auth, for a test or a network you trust |
| `myapp serve --store actors.db --types none` | Serve the API without running actors |
| `myapp worker --store actors.db --types reports` | Run selected actors; serve no HTTP |
| `myapp worker --server https://actors.internal` | Run through the HTTP API, with no database access |
| `myapp run flows.onboarding/user-42 --input JSON --wait` | [Start a flow run](#flow-runs-on-the-command-line) and wait for its output |
| `myapp get actors` | Run an operator command against the node on this machine |
| `myapp get actors --server https://actors.internal` | Run an operator command against another server |

`--types` accepts `all` (default), comma-separated type names, or `none` for serve only.
A binary without hosted types, including the standalone `cicada`, has no dev, serve or worker.

`serve` starts only with auth: the host gives tokens with `App::tokens`, or the operator passes `--no-auth`.
See [authentication](#authentication).

**Lifecycle.** SIGTERM/SIGINT stops claims, drains turns within the grace period, then cancels them. Serve keeps HTTP
answering during the node stop, with `/ready` returning 503; afterward it drains HTTP for up to 5 s and closes the
store. Worker serves no `/ready`. See [deployment](../operations.md#deploying) for platform stop timeouts. At the stop,
background tasks see `Stopping` as claims stop and get the same grace period as the turns; one still running then is
aborted with a warning. Serve keeps answering HTTP until the node and the tasks have stopped, and closes the store
after both. A task's error after the stop is a warning, not a failure.

**Host hooks.** `on_start` runs after the local node starts and before serve listens, and in a
[worker over HTTP](#a-worker-over-http) after the worker started leasing; use it to create required actors.
Errors stop the node. It gets the node as an `Arc<dyn ActorApi>` ([ADR
0086](../adr/0086-one-actor-api-for-start-up-code.md), see [the actor API](core.md#the-actor-api-of-start-up-code)):
`system.create(&r, &state).await?` is `true` when it created the actor and `false` when the actor existed, and a refusal
such as `NoSuchType` is an error, so `?` stops the start on it. Work beyond the trait's calls takes the node from
`system.store_node()`. `observe`, `node_config`, `version` and `node_help` configure the host; `node_help(text)` prints
a text after the help of `dev`, `serve` and `worker`, such as where the host's own config comes from (the last
call wins). Use `run_async` from an async main;
`run_with` supplies arguments, environment, output and stop handling for tests. Avoid expensive setup for operator
commands by checking `cicada::app::node_command` before building dependencies. `cicada::app::node_store` says whether
the command runs on SQLite, on PostgreSQL or over HTTP, and `cicada::app::node_types` gives the types that it names.

**Background tasks.** Work that runs next to the node, such as a loop that takes jobs from outside, belongs in
`App::task` ([ADR 0064](../adr/0064-background-tasks-of-an-app.md)), not in a task spawned from
`on_start`: nothing watches that one, so a crash leaves the node running with `/ready` at 200. A task starts in `serve`
and in every worker, after every `on_start`, in the order of the calls, and before serve listens. It gets
the node as an `Arc<dyn ActorApi>` and a `Stopping`, and must run until the stop: watch `stopping.wait()` and return
when it completes. Work beyond the trait's calls takes the node from `system.store_node()`, which is `None` in a
worker over HTTP.

```rust,no_run
use std::time::Duration;

use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn main() -> std::process::ExitCode {
    App::new()
        .host(ReportsActor)
        .task("runner", |system, stopping| async move {
            // Store-only calls need the node on the store; over HTTP there is none.
            let node = system.store_node().ok_or_else(|| anyhow::anyhow!("the runner needs the store"))?;
            loop {
                tokio::select! {
                    () = stopping.wait() => return Ok(()), // the stop began: end in good order
                    () = tokio::time::sleep(Duration::from_secs(5)) => {
                        let _ = node.now().await?; // take outside work here, using the node
                    }
                }
            }
        })
        .run()
}
```

A task that returns, fails or panics before the stop stops the node in good order and fails the command with exit code 1
and `task <name> ended before the stop`, so the process supervisor restarts it; there are no restarts inside the
process. Two tasks with one name refuse `dev`, `serve` and `worker` with exit code 2; operator commands run no task. A
task that ignores `Stopping` is aborted at the end of the grace period; one that never yields cannot be aborted.

### Projections in an app

`App::new().host(SigridRepoActor).project(CodeFindings)` declares a
[projection](core.md#projections-lists-for-a-screen). The node of `serve` and of `worker` on the store runs it, also
under `--types none` or a `--types` that leaves the source types to other nodes; such a node runs no turns but still
runs the projections. A worker over HTTP has no store and runs none. Every source a projection names must be a type of
some `App::host`, or `serve` and `worker` refuse to start with exit code 2, before they open the store:
`projection code-findings: its source x is a type that no App::host names`. A source that another program hosts, such
as a worker in another language, is not refused when the projection also names it in `Projection::external_sources`. A type
that a projection [takes by its contract](core.md#types-found-by-their-contract) may be hosted anywhere, as the flows of
[`FlowRuns`](actors.md#list-the-runs). Each node of the app repeats the
work of each projection, the price of having no lease (ADR 0102). Example:
[`crates/cicada-app/tests/projections.rs`](../../crates/cicada-app/tests/projections.rs).

`serve` gives the rows to clients over [HTTP](http.md#read-projections-over-http), and the operator reads them with
`cicada get rows` ([below](#projections-on-the-command-line)).

### Commands of the host

A host adds commands of its own with `App::command(name, about, run)`, also in a binary without types: a
`launch` that starts a run of a task file and follows it, for example. A `clap::Args` type parses the command's arguments; `run` is async
and gets them and a `CommandContext`, which finds the server, token and headers as the operator commands do:

```rust,no_run
use std::time::Duration;

/// Starts a run of a task file and follows it.
#[derive(clap::Args)]
struct LaunchArgs {
    /// The task file.
    file: std::path::PathBuf,
}

fn main() -> std::process::ExitCode {
    cicada::app::App::new()
        .command("launch", "Run a task file", |args: LaunchArgs, ctx| async move {
            let client = ctx.default_server("http://127.0.0.1:8080").client(Duration::from_secs(30))?;
            anyhow::ensure!(client.health().await?, "the node is not healthy");
            println!("running {}", args.file.display());
            Ok(())
        })
        .run()
}
```

- **Exit codes.** `Ok` exits 0; `Err` exits 1, printed as `error: …`; arguments the type refuses are a usage error, 2,
  and `run` is not called. A panic propagates.
- **An exit code of its own.** A command that has printed its outcome and must still exit non-zero returns
  `cicada::app::Exit(code)`, as `Err(Exit(1).into())` or `Err(Exit(1))?`: the binary exits with that code and prints
  nothing on standard error. `run_with` gives `Err(AppError::Failed(_))` whose `exit_code()` is the code. Only an
  `Exit` returned as it is counts. Under `.context(…)`, in the `source()` chain of another error, wrapped by
  `anyhow::Error::msg` or boxed, it is an ordinary error (`error: …` with every message, exit code 1), so the host's
  own words are never dropped. It works for host commands only: an `Exit` from a start hook, `App::tokens_with` or
  `App::node_config_for` is an ordinary error (`error: exit code 4`, exit code 1), and one from a task of `App::task`
  is handled as any other task error. A code of 0 is allowed; callers read 2 as a usage error.
- **Help.** `myapp --help` lists the host's commands after the built-in ones and before `help`, in the order of the
  calls, with the host's `about`. The host's `name` and `about` win over the type's `#[command(name, about)]`; a long
  help from the type's doc comment stays the long help of `myapp launch --help`, which also shows the type's arguments
  and `--context`, `--server` and `--token`.
- **Server and token.** The command takes `--context`, `--server` and `--token` before or after its name (the one after
  it wins) and refuses `-o`. `ctx.server()` and `ctx.client(timeout)` resolve them as in [server and
  credentials](#server-and-credentials), with `default_server` last; the client sends the token as `Authorization:
  Bearer <token>` and the context's headers, with the timeout on each request. They resolve on each call, so a command
  that never calls them never fails for want of a server. With no server at all they fail with a hint: unlike the
  operator commands, they do not try `http://127.0.0.1:8080` on their own. The context's `Debug` shows no token and no
  variable.
- **Default token.** `ctx.default_token(token)` gives the token when no `--token`, `CICADA_TOKEN` or
  context gives one, such as the token of a local node. A context with a server and no token takes it; a context whose
  headers hold `Authorization` keeps that header. It does not change the server. A blank token counts as none, so the
  requests carry no `Authorization`, and the context's `Debug` shows it as `***`. It is trimmed like every
  other token, so `ctx.default_token(std::fs::read_to_string(path)?)` needs no `trim()`, and a context whose token is
  blank takes it too. The token goes to whatever server resolves, and a flag, a variable or a context can name another
  host than the one it belongs to: check `ctx.server()` first, as in the example below.
- **Not a node command.** `cicada::app::node_command` answers no for it, so `run` sets up no logging and no signal
  handler: Ctrl-C ends the process.
- **Refused names and flags.** Before it reads any command line, help and version included, the binary exits 2 and
  names the command and the name, alias or flag, when:
  - a host command's name or alias, hidden or visible, is the name or alias of a built-in command (`serve`, `worker`,
    any operator command, `tui`, `help`, whatever the features and the types) or of another host command;
  - two host commands share a subcommand flag (`short_flag`, `long_flag` or one of their aliases);
  - a host command's own subcommand flag, or an argument's id, long or short flag, or alias (long or short, hidden or
    visible), is a reserved flag: `--context`, `--server`, `--token`, `-o`/`--output`, `-h`/`--help` or
    `-V`/`--version`.

  This fails every command line, `serve` included; the check covers aliases and subcommand flags. For a
  default server, use `default_server`, not a `--server` of your own. The subcommands of the host's type are not
  checked.
- **Later versions.** A built-in command or global flag that a later version adds breaks a host that uses its name:
  that binary then exits 2 on every command line. Such a version lists it as a breaking change.

A command for a local node can send that node's token and report a failure through its exit code. This one adds the
token only when the server it resolves is on loopback, prints the number of failed outcomes and exits 1 when there are
any:

```rust,no_run
use std::time::Duration;

use cicada::app::Exit;

/// Counts the failed outcomes of the local node.
#[derive(clap::Args)]
struct FailuresArgs {}

fn main() -> std::process::ExitCode {
    cicada::app::App::new()
        .command("failures", "Count the failed outcomes", |_: FailuresArgs, ctx| async move {
            let ctx = ctx.default_server("http://127.0.0.1:8080");
            let server = reqwest::Url::parse(&ctx.server()?)?;
            let host = server.host_str().unwrap_or_default().trim_matches(['[', ']']);
            let ctx = if host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
                let token = std::fs::read_to_string(".myapp/token").unwrap_or_default();
                ctx.default_token(token.trim())
            } else {
                ctx
            };
            let failed = ctx.client(Duration::from_secs(30))?.stats("").await?.failed;
            println!("{failed} failed");
            if failed == 0 { Ok(()) } else { Err(Exit(1).into()) }
        })
        .run()
}
```

`reqwest::Url` comes from the `reqwest` crate. A missing or empty token file gives a blank token, so the request goes
without one. `server()` and `client()` each read the config file, so a file changed between the two calls is not
noticed. A request to a loopback address still goes through a proxy named by `HTTP_PROXY` or `ALL_PROXY` unless
`NO_PROXY` covers the host, as for the operator commands.

### Authentication

The API can change and delete everything, so `serve` starts only with auth ([ADR
0090](../adr/0090-serve-requires-auth.md)). Choose one:

| Choice | Set by | Effect |
| --- | --- | --- |
| `App::tokens(lines)` | the host | `serve` checks scoped bearer tokens ([ADR 0087](../adr/0087-scoped-bearer-tokens-for-serve.md)) |
| `App::tokens_with(f)` | the host | as `App::tokens`, with lines that only `serve` asks `f` for |
| `App::host_auth()` | the host | a layer of the host in `App::http` authenticates; `serve` only starts |
| `serve --no-auth` or `CICADA_NO_AUTH=true` | the operator | no auth, for tests, on a machine or a network you trust |

For your own machine there is [`dev`](#start-a-node-while-you-develop), which needs none of them. Without any of them,
`serve` exits with code 2 before it opens the store, and the error names all three. `--no-auth`
or `CICADA_NO_AUTH=true` next to `App::tokens`, `App::tokens_with` or `App::host_auth()` is refused the same way, and
the function of `App::tokens_with` is then not called. `CICADA_NO_AUTH` takes `true` or `false` (blank is unset), and
the flag wins over the variable. With no auth, `serve` logs a warning at every start, on loopback too: every program
that reaches the address can use the API. Only [web pages](#web-pages-and-a-node-without-auth) are refused. `worker` has
no `--no-auth`.
`serve --token` is refused: a client token does not protect a server.

When others run your binary, tell them how to give it a token: `App::auth_help("set MYAPP_TOKEN to a secret text")`.
`serve` then says this when it has no auth, in place of the methods of `App`.

**Tokens.** `App::tokens` takes the lines from the host's own config: a variable, a secret, or a file the host reads.
Each line is `<scopes> sha256:<64 hex digits> [name] [hosts=…] [calls=…]`; blank lines and lines starting with `#` are
skipped:

```text
operator     sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08  arjan
read         sha256:60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752  dashboard
read,worker  sha256:fd61a03af4f77d870fc21e05e7e80678095c92d808cfb3b5c279ee04c74aca13  shop-backend
```

- **The scopes** are one or more of `read`, `worker` and `operator`, with commas and no spaces. `read` and `worker` do
  not include each other. A program that sends a message and waits for its outcome needs both.
- **The name** is for [the log](#who-changed-what): 1 to 64 letters, digits, `.`, `_`, `-` and `@`, but not `unknown`,
  `unnamed`, `none` or `host`, in capitals or not, which the log uses itself. You may leave it out.
- **`hosts=` and `calls=`** [limit a `worker` token to types](#limit-a-worker-token-to-types). Without them it reaches
  every type.

Make a random token of at least 32 characters and put the line with its hash in that config (on macOS,
`shasum -a 256` instead of `sha256sum`):

```sh
TOKEN=$(openssl rand -hex 32)                       # give this to the worker (CICADA_TOKEN)
printf 'worker sha256:%s vm1\n' "$(printf %s "$TOKEN" | sha256sum | cut -d' ' -f1)"   # a line for App::tokens
```

A host that keeps the lines in a file mounted as a secret reads it and passes the text:

```rust,no_run
use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn main() -> anyhow::Result<std::process::ExitCode> {
    let lines = std::fs::read_to_string("/etc/myapp/cicada-tokens")?;
    Ok(App::new().host(ReportsActor).tokens(lines).run())
}
```

`App::tokens_with(f)` takes the lines from a function that only `serve` calls, so that `worker`, the
operator commands, the host's commands, the help and the version never read the host's secret store:

```rust,no_run
use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn main() -> std::process::ExitCode {
    App::new()
        .host(ReportsActor)
        .tokens_with(|| Ok(std::fs::read_to_string("/etc/myapp/cicada-tokens")?)) // read only by serve
        .run()
}
```

`serve` calls the function once, synchronously, where it parses the lines of `App::tokens`: after it checks the command
line, `CICADA_TOKENS_FILE` and the opt-out, and before `App::node_config_for` and the store. Keep it to reading a file,
a variable or a secret store. Its error fails `serve` with exit code 1 (`error: <its error>`); a panic propagates. Its
lines are checked as those of `App::tokens`, and an error names `App::tokens_with`.

| Scope | Routes |
| --- | --- |
| none | `GET` and `HEAD /health`, `GET` and `HEAD /ready` |
| `read` | Every `GET` in the [OpenAPI document](http.md#http-api) of the node, that document included |
| `worker` | `GET /openapi.json`, [`GET /node`](http.md#ask-a-node-what-it-is), `GET /types`, `GET /types/{name}`, `PUT /types/{name}`, `POST /leases`, `POST /leases/renew`, `POST /leases/release`, `POST /leases/complete`, `PUT /actors/{type}/{key}`, `POST /actors/{type}/{key}/messages`, `PUT /watches`; with [`App::routes(cicada::actors::flow_routes)`](http.md#flow-runs-over-http) also `GET /flows/types`, `PUT` and `GET /flows/{type}/{key}` and `POST /flows/{type}/{key}/signals`, `cancel` and `retry`, and with the [container routes](containers.md#see-container-jobs-over-http) `GET /containers/{type}/{key}` and its `log` and `log/stream`, and with the [routes of agent runs](agents.md#a-run-over-http) all four |
| `operator` | Every route, routes added later included, and a request that matches no route. A route of your own in `App::routes` needs it, unless [its description](http.md#add-your-own-routes-to-the-document) states another scope |

`HEAD` needs what `GET` needs.

- **What a read token can do.** It changes nothing and sees everything: **the state of every actor and the payload of
  every message, with the secrets in them**, the output of every flow run, and the log and [the stored
  files](containers.md#download-the-files-of-a-job) of every container job and agent run. Give it to a dashboard or a
  colleague, not to a guest.
- **What a worker token can do**, unless its line [limits it to types](#limit-a-worker-token-to-types). Workers have
  trusted write authority ([ADR 0040](../adr/0040-remote-turns-over-http.md)): a worker token leases turns of any
  registered type, reading their state and messages, registers contracts, and creates and sends to any type, the
  ready-made actors included, so on a server that hosts the container actor it starts containers. A send alone creates
  an actor too, when its type has a [first state](core.md#create-an-actor). The scope keeps workers off the admin routes
  (delete, cancel, purge) and off the listings and `/changes`, not off the data. The routes of flow runs stay within
  that. With the routes above it can already create a run, send it any message and lease its turns with their state. So
  it may also read the input, the steps and their results of a run whose key it knows, and why the run is stuck, with
  the error of its last turn. A retry sends again only a message to that run. Other messages and their outcomes, and
  `GET /actors/{type}/{key}`, need `read`.
- **Refusals.** No token, a scheme other than `Bearer`, a token under 32 characters or an unknown token is `401`
  (`urn:cicada:problem:unauthorized`); a token without a scope of the route is `403` (`urn:cicada:problem:forbidden`),
  and the detail names the scopes that are enough. Neither answer nor any log line holds the token.
- **The lines.** `serve` parses them once, before it opens the store: a line that does not parse, a hash given twice
  or lines without a token fail it with exit code 2, naming `App::tokens` and the line number, never quoting the line.
  The last call of `App::tokens` or `App::tokens_with` wins. The lines hold unsalted SHA-256 hashes, which are safe
  for random tokens only. The start log says how the API is protected: the token check with its counts, also of the
  tokens that are limited to types, the host, or the `--no-auth` warning.
- **No tokens file.** `--tokens-file` is an unknown flag, and a non-blank `CICADA_TOKENS_FILE` fails
  `serve` with exit code 2. Move the lines into the host's config, or read the file in the host as above.
- **Rotation.** There is no reload and no expiry. List both hashes, with the same name if you like, restart the servers,
  move the clients, remove the old hash and restart again. With several nodes restart them one by one, and nobody
  notices.
- **With `App::routes`.** `App::routes(|system| router)` merges routes of your own next to the API, behind the check:
  each needs an `operator` token, also for a `GET`, unless [its
  description](http.md#add-your-own-routes-to-the-document) states another scope, as those of the [routes of flow
  runs](http.md#flow-runs-over-http) do: they take a `worker` token, and the read a `read` token too. Add these in a
  `routes` call of their own, as they lose the description inside a plain `Router`. On a node without auth the check for
  [web pages](#web-pages-and-a-node-without-auth) covers them all.
- **With `App::http`.** The check wraps the API router before the host's functions fold over it: a host's layers wrap
  outside and run first, and routes the host merges are not checked. `/ready` is public outside both; a host route named
  `/ready` cannot replace it. For your own layer, apply it after merging the routes it must protect; see [HTTP
  composition](http.md#run-it-in-an-axum-service) and the [sample’s middleware](../../sample-service/src/lib.rs).
- **The host's own auth.** A host whose layer authenticates calls `App::host_auth()`, so that `serve` starts and logs
  `API token check off: the host authenticates`. It changes no request: covering the API and the routes it merges is
  the host's job. With `App::host_auth()` and `App::tokens` both checks run, the host's layer first, so a request must
  pass both. A request carries one `Authorization` header, so a host layer that also reads it rarely fits next to the
  token check.

#### Limit a worker token to types

A `worker` token reaches every type. When the programs on one node should not have the same rights, name the types on
the line of the token:

```text
worker  sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08  runner
worker  sha256:60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752  shop    hosts=shop.*  calls=jobs.build
```

The program with the token `shop` runs its own types below `shop.`, and starts runs of the flow `jobs.build`, which
`runner` hosts. It reaches nothing else.

| Word | Takes | Gives |
| --- | --- | --- |
| `hosts=` | a type, or `shop.*` for the types below `shop.`, without `shop` itself | Register the type, run its turns, and pause, resume, purge and delete its actors from a turn. And what `calls=` gives |
| `calls=` | a type by its whole name, without `*` | Create an actor, send to it and watch it; start, read, signal, cancel and retry a flow run; read a container job and its log; read the transcript and the files of an agent run, and stop it |

- **Repeat a word for more types.** One word is enough to limit the token: `calls=` alone fits a program that only
  starts work. A limit goes with the scope `worker` alone. With `read` or `operator` on the line, or a word that does
  not parse, `serve` does not start.
- **It counts for what a turn does too.** When a turn sends to, creates or watches an actor beyond the line, nothing of
  that turn is applied. The message ends `failed` with the reason, and a run whose own step did that is stuck with it:
  `the token shop may not call crm.report; its line has hosts=shop.* calls=jobs.build`. Correct the line, start the node
  again and [retry the message](../operations.md#retry-after-an-incident).
- **What it only calls starts new.** A create of a flow run has its input, and one of a container job its request. The
  client, `request_flow` and the steps of a flow do that by themselves. The type must be registered first.
- **The results of the steps of a run** (`include=results`) need `hosts=`. The output, the input and the steps without
  their results do not.
- **The routes of one container job and of an agent run** serve a limited token a type that it calls and that another
  program hosts. For a type that it hosts itself, read them with a `read` token.
- **A watch** names one actor, or a prefix inside your `hosts=….*`. `*` is refused.
- **A route of your own** that needs a token is closed to a limited one, whatever its description says. So are the routes
  of flow runs, container jobs and agent runs when you put them [under a
  prefix](http.md#add-your-own-routes-to-the-document) in `App::routes`. The whole API under a prefix, in `App::http`,
  changes nothing.

**A flow needs `calls=` for each ready-made type that its steps use**: `cicada.container` for a container step,
`cicada.permits` for a permit and `cicada.placement` for a place. Each of these gives the token more than the step does:
[see below](#what-a-limit-is-not).

**Who hosts what others ask needs `calls=` for the types that ask**, as an answer is a message to them. So the token of
`runner`, if you limit it, needs one for each type of `shop.` that starts a build in a flow or an actor and waits for
its end. Without it the run is `done`, the one that asked goes on waiting, and neither shows as stuck. The turn that
sends the end is among the [failed messages](../operations.md#retry-after-an-incident), a `Continue` of the run, with
the reason. Correct the line, start the node again and retry that message.

##### What a limit is not

**A type in `calls=` acts with the rights of its host.** So a token that calls one of these ready-made types reaches
more types than its line names:

| In `calls=` | What it does for whoever calls it |
| --- | --- |
| `cicada.topic`, `cicada.scheduler`, `cicada.rate-limiter`, `cicada.debouncer`, `cicada.batcher`, `cicada.job-graph`, `cicada.heartbeat-watch` | Sends a message that you write to any actor |
| `cicada.dead-letters` | Sends any message again |
| `cicada.supervisor` | Creates actors of any type and sends to them |
| `cicada.event` | Starts a run of any flow |
| `cicada.permits`, `cicada.placement` | Sends its answer to any actor, as a message of a type that you name |
| `cicada.container` | The same with the end of a container, and starts containers with [every image that the host allows](server.md#who-can-run-what) |
| `cicada.agent-run` | Runs agents with everything that [the catalog](server.md#run-agents) allows, gives the transcript and the files of every run, and sends the end of a run to the actor that its caller names |
| `cicada.agent-container`, `cicada.agent-run.door` | The two parts of an agent run, for the runner alone. An app starts `cicada.agent-run`. |

**A flow that it calls sends its end to the actor that the caller names**, as `FlowDone`, `FlowFailed` or
`FlowCancelled`, or as the `Reply` to a flow.

- **What it removes goes with its children.** When an actor that it hosts stops, or one of its turns deletes it, the
  actors that it created as children go too, and theirs, of every type.
- **It is per type and not per key.** Two programs that call `jobs.build` can read and cancel each other's runs when
  they know the key. The same holds for the transcript, the files and the stop of an agent run.
- **What a caller writes in an input is what it says.** The flow must allow only what every caller may ask for.
- **It protects the HTTP API alone.** On one machine, run the programs as different users of the system: who can read
  the store file, the Docker socket or the environment of another process needs no token.

#### Who changed what

Each request that changes something and needs the scope `operator`, such as a delete, a pause or a purge, gives one line
in the log of the node that answered, at `info` with the target `cicada::audit`:

```text
INFO cicada::audit: token=arjan method=POST path=/actors/order/42/mailbox/purge status=200
```

A request that the token check refuses has a line too, with its `401` or `403`. One that is refused before it gets there
has none: by the [check for web pages](#web-pages-and-a-node-without-auth), or by a layer of your own, such as the login
of `App::host_auth()`.

**`status=unanswered` is a request that ended without an answer**, as the client went away, the node stopped or the
handler panicked: the change may have been made, so look at the actor.

`path` is the one the client asked for. Characters outside ASCII are percent-encoded in it, and a path of more than
1 KiB ends with `<cut>`. The body, the query and the token are never in the line. `token` is the name on the line of the
token, and else `unnamed`, `unknown` (no token, or one that the node does not know), `none` (a node without auth) or
`host` (your own login, which has to log the name itself).

Creates, sends, leases and the actions on one flow run have no line: a `worker` token does those, and the turn log shows
them. A bulk call shows its path and not what it touched, and a call in Rust on `ActorSystem` shows nothing.

A filter such as `RUST_LOG=warn` hides these lines; `RUST_LOG=warn,cicada::audit=info` keeps them.

#### Web pages and a node without auth

A web page that you open can send requests to a node on your own machine. `dev`, and `serve` with `--no-auth`, answer
`403` to them, on the API and on the routes that the host merges ([ADR
0112](../adr/0112-a-node-without-tokens-refuses-web-pages.md)). You set nothing for it: `curl`, the command line, the
terminal UI, the Rust client and workers pass, from other containers too. A request passes when all of these hold:

- **Its `Host` is a local name:** `localhost`, any IP address, a name without a dot (`actors`, a service of Compose), or
  a name that ends in `.localhost` or `.internal` (`host.docker.internal`). The port does not matter.
- **Its `Origin`, when it has one, is the node itself:** the same host and port as `Host`.
- **Its `Sec-Fetch-Site` is not `cross-site`.** Browsers send this header.

The `403` is a problem of type `urn:cicada:problem:forbidden`, and its detail names the header. If you call the node by
another name, `node.example.com` or `mac.local`, allow it:

```sh
myapp serve --store actors.db --listen 0.0.0.0:8080 --no-auth --allowed-hosts node.example.com
```

What it does not do:

- It is no auth. Every program that reaches the port passes, so use `--no-auth` only on a network you trust, never
  where others can reach the node. Someone on that network who can answer for a name without a dot can also get a page
  past the check.
- It does not stop every `GET` of a page, though the page cannot read the answer. So a `GET` route of yours must change
  nothing.
- A link on another site to your dashboard gets `403`: open the dashboard from the address bar. A page on another port,
  such as that of a dev server, gets it too, unless the dev server passes the calls on with their `Host` unchanged.
- `/ready` is not checked, so that a probe reaches it by any name.

**Routes of the host without a login.** A node with tokens, or with `App::host_auth()`, does not run this check, and its
token check never covers the routes that the host merges. Anyone who reaches the node can open them, so give them a
login of their own: a layer that a browser can pass, with a cookie for example. A page load cannot send a bearer token.

A tool for one developer can do without a login when `serve` listens on loopback, so that no other machine reaches it.
Loopback alone is not enough, as a web page in your browser reaches it: put the routes behind `refuse_web_pages`, the
same check with the same allowed names. `App::http_with` gives the host's function an `HttpContext` that has it:

<!-- doctest
# use axum::Router;
# fn dashboard() -> Router { Router::new() }
@@14
-->
```rust,no_run
use cicada::app::App;
use cicada_examples::sync::ReportsActor;

fn main() -> std::process::ExitCode {
    App::new()
        .host(ReportsActor)
        .http_with(|router, _system, ctx| {
            if !ctx.listen.ip().is_loopback() {
                return router; // other machines could open the dashboard, and it has no login
            }
            router.merge(ctx.refuse_web_pages(dashboard()))
        })
        .run()
}
```

`ctx.listen` is the address `serve` is bound to, with the real port when `--listen` asks for port 0. `is_loopback()` is
false for `0.0.0.0`, `::` and `::ffff:127.0.0.1`, so a node in a container that publishes a port gets no such routes.
`listen` says where `serve` is bound, not who connects: behind a local proxy every peer is loopback, so routes that the
proxy publishes need a login. `ctx.token_check` says whether `serve` checks the tokens of `App::tokens`; it says nothing
about the host's own layers. Functions of `App::http` and `App::http_with` apply in the order of the calls: a layer
added by one covers the routes the other added before it. Neither runs in a `worker`. `HttpContext` cannot be built
outside `App`, so test the host's rule as a function of a `SocketAddr`.

### Settings

Flags override non-blank environment variables. For node settings, variables override the host’s `NodeConfig`, then
library defaults. Durations accept `250ms`, `5s`, `7d`, or ISO-8601 (`PT5S`).
`CICADA_NODE_LABEL` is read as given: empty is unset, whitespace-only is an error, and outer spaces are kept.
An invalid label from a flag or variable is a usage error; an invalid label in the host's `NodeConfig` fails startup.

| Flag | Variable | Default | Meaning |
| --- | --- | --- | --- |
| `--store` | `CICADA_STORE` | required, but for a worker over HTTP | `postgres://…` or `postgresql://…` (PostgreSQL 12 or later), `sqlite:FILE`, or the path of a SQLite file. Another value with `://`, or one that starts with `postgres:`, is refused and never printed, as it may hold a password |
| `--store-schema` | `CICADA_STORE_SCHEMA` | `public` | the schema, on PostgreSQL |
| `--store-pool-size` | `CICADA_STORE_POOL_SIZE` | what the node needs: its concurrency plus 4 plus 1 for each projection, and at least 20; with `--types none` the concurrency does not count | the connections of this node, on PostgreSQL; a smaller value is used as given, and the node then warns at start |
| `--retention` | `CICADA_RETENTION` | 7 days | how long outcomes are kept, also the window in which a message id is known (S10); set one value on every node |
| `--listen` | `CICADA_LISTEN` | `127.0.0.1:8080` | the address `serve` listens on |
| `--max-body` | `CICADA_MAX_BODY` | `1048576` (1 MiB) | the most bytes of a request body on the routes of the API, else `413`; it does not cover a route you add with `App::http`; a worker over HTTP reports its whole turn in one body, so raise it for large states |
| `--allowed-hosts` | `CICADA_ALLOWED_HOSTS` | none | more names, with commas, by which a node [without auth](#web-pages-and-a-node-without-auth) is called; no scheme, port or `*` |
| `--turn-log` | `CICADA_TURN_LOG` | `on` | `on` or `off`: the [log line of each failed turn](#the-turn-log); wins over the host's `App::quiet_turns()` |
| `--types` | `CICADA_TYPES` | `all` | the types of the node: `all`, type names with commas, or (`serve` only) `none`; `all` and `none` are keywords only as the whole value |

| Flag | Variable | `NodeConfig` field |
| --- | --- | --- |
| `--node-id` | `CICADA_NODE_ID` | `node_id` |
| `--node-label` | `CICADA_NODE_LABEL` | `label` |
| `--concurrency` | `CICADA_CONCURRENCY` | `concurrency` |
| `--lease-ttl` | `CICADA_LEASE_TTL` | `lease_ttl` |
| `--heartbeat-interval` | `CICADA_HEARTBEAT_INTERVAL` | `heartbeat_interval` |
| `--poll-interval` | `CICADA_POLL_INTERVAL` | `poll_interval` |
| `--shutdown-grace-period` | `CICADA_SHUTDOWN_GRACE_PERIOD` | `shutdown_grace_period` |
| `--max-turn` | `CICADA_MAX_TURN` | `default_max_turn` |
| `--max-lost-claims` | `CICADA_MAX_LOST_CLAIMS` | `max_lost_claims`: a number, or `off` |

See [configuration defaults](core.md#configuration) and [generated help](../reference/cli.md) for exact options. On an
unavailable PostgreSQL database, startup retries a second after each attempt, starting no new attempt after one minute.
Individual attempts can make the total longer. Logs use `tracing` on stdout, with `RUST_LOG`. When it is unset, blank or
does not parse, the filter is the host's `App::log_default(directives)` (the syntax of `RUST_LOG`, such as
`info,myapp=debug`), else `info,sqlx=warn`. A `RUST_LOG` that parses wins. An empty or blank one counts as unset, and so
do blank directives of `App::log_default`. For no logs, set `RUST_LOG=off`. Directives of `App::log_default` that do not
parse fail `dev`, `serve` and `worker` with exit code 2 before the store opens, whatever `RUST_LOG` says, and the error
names `App::log_default`; other commands do not check them. The target `bollard` never logs below `info`, whatever
`RUST_LOG` says, as its debug lines hold container secrets; `cicada::app::log_filter` is that filter for a host's own
subscriber (see [containers](containers.md)).

`serve` writes `Listening on http://<address>` to stdout once it takes requests. A closed stdout does not
stop it: with a `| head -1`, a log shipper that restarts or a closed terminal, that line and the log lines written to
stdout are dropped, a warning `cannot write "Listening on" to the output` is logged, and the node goes on serving. It
still stops with exit code 0 on SIGTERM. The warning goes through the host's subscriber, so when that writes to the
same closed stdout, the warning is dropped too. Help and `--version` still fail on a write error.

**Node config from the hosted types.** Use `App::node_config_for` when a node setting depends on the
types selected by `--types` or `CICADA_TYPES`, such as loading a placement identity only on runs that host the runner.
It gets the names in the order of the `App::host` calls, and an empty slice for a serve-only run with `--types none`.
It runs once for `serve` or `worker`, after the local startup checks and before waiting for the store or the server;
operator commands, help and version skip it. A returned error fails the command with exit code 1. The last call to
either `node_config` or `node_config_for` sets the host config; flags and variables still win over its fields, and an
HTTP worker uses the same subset of fields as with `node_config`.

<!-- doctest
@@19
-->
```rust,no_run
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use cicada::runtime::NodeConfig;
use cicada::actors::NodeIdentity;
use cicada::app::App;

fn with_runner_identity(app: App, dir: PathBuf, identity_slot: Arc<OnceLock<NodeIdentity>>) -> App {
    app.node_config_for(move |types| {
        if types.contains(&"factory.runner") {
            let identity = NodeIdentity::load_or_create(&dir)?;
            let config = NodeConfig { node_id: identity.node_id(), ..NodeConfig::default() };
            identity_slot.set(identity).map_err(|_| anyhow::anyhow!("runner identity was already set"))?;
            Ok(config)
        } else {
            Ok(NodeConfig::default())
        }
    })
}
```

Share the slot with the placement member's task of that run, and use a fresh slot for each run when a process builds a
fresh `App` to run again, so the identity is released and the next run can lock the folder. With `--node-id other`
the callback still loads and locks the identity when the runner is selected, and the node uses `other`.

Exit codes: **0** success or requested stop, **2** invalid usage/environment, **1** operational/startup failure.

### The turn log

`dev`, `serve` and `worker` log every turn that fails, on one line with the reason. You add nothing for it:

```text
WARN cicada::turns: turn failed, not retried: card declined actor="order/42" msg="Pay" id="6d0…" from="outside" took=12
INFO cicada::turns: turn failed, retried: no answer from the bank actor="order/43" msg="Pay" id="f31…" retry="in PT5S"
```

A line holds the actor, the message type (`msg`), the message id (`id`), the reason, and whether the message is tried
again (`retried`, with `retry` for when). You also get a line when a stored state or a message does not fit your types
any more, and when a changed flow does not match what a run has saved. Payloads and states are never logged, but the
reason is the text of your error.

A turn that ends well gives no line. Neither does a flow run that ends `failed`, as its turns succeed: it has warnings
of its own. One says which step failed for good, ``Step `charge` of orders/42 failed at attempt 7 for good: …``, and one
that the run failed, ``The flow run orders/42 failed at step `charge`: …``. The run [keeps its
reason](actors.md#list-the-runs), and you can [retry it](actors.md#retry-a-failed-run) after a fix. To see every turn,
set `RUST_LOG=info,cicada::turns=debug`.

To turn the log off, call `App::quiet_turns()`, or run with `--turn-log off` or `CICADA_TURN_LOG=off`. The flag wins
over the variable, and both win over the host, so `--turn-log on` brings the log back. The log also puts the actor and
the message type on the lines your handler logs; without it they carry neither.

### A worker over HTTP

The same App runs over HTTP, its hooks and tasks included:

```sh
myapp worker --server https://actors.internal --token "$TOKEN"
myapp worker --context prod --types reports
```

| Selection | Result |
| --- | --- |
| Explicit `--store` | Local store |
| Explicit `--server` or `--context` | HTTP |
| Both explicit modes | Usage error |
| No explicit mode, non-blank `CICADA_STORE` | Store, even with operator server/context variables |
| Otherwise `CICADA_SERVER` or `CICADA_CONTEXT` | HTTP |
| Only token or config’s current context | No mode selected; usage error |

A worker on the store reads neither the operator config nor `CICADA_TOKEN`; `--token` is invalid there.
For HTTP mode, resolve server/context/token as for [operator commands](#command-line-and-terminal-ui).

The server owns TTL, heartbeat, claim limit, retention and store configuration: their flags are rejected and their
variables ignored. Worker id, concurrency, poll interval, maximum turn and grace period still apply.
An HTTP worker has no node row. It is in [`cicada get workers`](../operations.md#worker-list) from its first request for
work, with its label, its host name and, with `-o wide`, its runtime, its versions and its concurrency. Its label comes
from where that of a node comes from, and `App::version` gives the version of your application:

```sh
myapp worker --server https://actors.internal --node-id vm-1 --node-label scans --concurrency 4
cicada get worker vm-1 -o wide   # what it is, and the turns it runs now with their start
```

Hooks and tasks run over HTTP too ([ADR 0088](../adr/0088-start-hooks-in-workers-over-http.md)). The worker waits for
the server, registers its contracts and starts leasing, then runs each `on_start` in order and then the tasks, with a
[`HttpActorApi`](http.md#the-actor-api-over-http) that creates, sends, watches, reads and deletes through the server.
Turns may already run while the hooks run, as on the store. `store_node()` is `None` there, so a hook that needs the
store checks it and decides. The server checks state and payload against the registered schema, also for types the
worker does not host, and a transport failure is `Unavailable`: a hook that retries a send gives it an id. A [worker
token](#authentication) covers create, send and watch. `read_state`, and with it the `status` and `result` of a [flow
run](actors.md#start-a-run-and-await-its-result) on a server without the [routes of flow
runs](http.md#flow-runs-over-http), needs the scope `read` too, and `delete_actor` an operator token.

- A stop during a hook drops it and stops the worker with exit code 0.
- A hook error stops the worker with exit code 1 and that error.
- A worker that stops by itself, such as on a `Fatal` lease error like a `403`, drops a running hook and exits 1 with
  `the worker stopped: …`; during the tasks it sets `Stopping` and gives them the grace period, then exits 1.
- At a stop, `Stopping` is set, and the worker's stop and the tasks' grace period run together. A task that ends early
  stops the worker with exit code 1 (`task <name> ended before the stop`).

The HTTP client disables redirects and retries of its own. Requests have a 30 s total timeout, with a 10 s turn-call
timeout. Startup probes `GET /types` while unavailable, with no new probe after a minute, then registers contracts
once. A refusal or conflict fails startup. The worker needs access to type reads/registration and every lease route.

SIGTERM/SIGINT drains the worker and leaves the source running. A fatal lease error stops it with exit 1.
It has no node row or readiness endpoint. The [HTTP guide](http.md#run-a-worker-over-http) covers uncertainty and limits;
[remote_worker.rs](../../examples/src/remote_worker.rs) shows library-level construction.

`--types` or `CICADA_TYPES` picks the types a worker runs; by default it runs every type the app hosts.

## Command line and terminal UI

Install the operator from the checkout:

```sh
cargo install --path crates/cicada-app --features tui
cicada get actors
cicada tui
```

Without a server the commands use `http://127.0.0.1:8080`, where `serve` listens by default. For another one, pass
`--server`, set `CICADA_SERVER` or [add a context](#server-and-credentials).

![Cicada TUI showing sync/acme, its persisted state, and a paused mailbox with three pending messages](../assets/tui.png)

The actor view keeps state, mailbox, outcomes and children together. This capture uses the sample service on
an isolated SQLite store; [capture instructions](../assets/README.md) explain how to refresh it.

All operator commands call HTTP. Omit `--features tui` to build without terminal libraries.
Use [generated CLI help](../reference/cli.md) for flags and command details.

| Task | Command |
| --- | --- |
| Inspect | `get actors`, `get actors --paused`, `get actor ADDR`, `get tree ADDR`, `get mailbox ADDR`, `get message ID`, `get projections`, `get rows NAME` |
| Inspect in full | `describe actor ADDR` (YAML); add `-o json` for JSON |
| [Flow runs](#flow-runs-on-the-command-line) | `run ADDR --input JSON`, `get runs`, `get run ADDR`, `signal run ADDR NAME --value JSON`, `cancel run ADDR`, `retry run ADDR`; for many `cancel runs`, `retry runs` |
| [Container jobs](containers.md#see-container-jobs-over-http) | `get containers --status failed`, `get container ADDR`, `get files ADDR`, `download ADDR PATH` |
| Create/send | `create actor ADDR --state JSON`; `send ADDR --type TYPE --payload JSON`, with `--create` and `--wait` |
| Recover | `retry message ID`, `retry messages` with [filters](../operations.md#retry-after-an-incident), `dismiss message ID`, `dismiss messages`, [`replace state ADDR --file FILE`](../operations.md#repair-the-state-of-an-actor), `deliver-now ID`, `resume ADDR`, `resume actors`, `resume type NAME` |
| Control | `pause ADDR`, [`pause type NAME`](../operations.md#pause-a-type), `purge ADDR`, `cancel turn ADDR`, `delete actor ADDR`; for many [`pause actors`, `delete actors`](../operations.md#pause-resume-or-delete-many-actors); `delete projection NAME` |
| Diagnose | `get outcomes --status failed --handled false` for the open failures, `--address ADDR` for one actor, `--desc` for the newest first ([more filters](../operations.md#open-failures)); `get messages --overdue` for what waits; `get turns`, `get nodes`, `get workers`, `get worker ID`, `stats`, `health` |

Create an actor, send it a message and see what its handler did, in one command:

```sh
cicada send counter/a --type Add --payload '{"amount":5}' --create='{"total":0}' --wait
```

```text
actor counter/a created
message 0b6f… sent, due 2026-01-05T09:00:00Z
message 0b6f… done
```

- **`--create[=STATE]`** creates the actor when it does not exist, with the state `{}` unless you give one. An actor
  that exists keeps its state. A message that the server refuses, such as one of an unknown type, creates nothing.
  - A type with [`create_on_send`](core.md#create-an-actor) needs no `--create`: the message creates the actor with the
    first state of the type. With `--create` the actor starts with the state you give, or `{}`.
  - For such a type the command creates the actor before it sends. So the actor stays when the server then refuses the
    payload, or answers a repeated `--id`. A state that the type does not take fails the command, also when the actor
    exists.
- **`--wait[=DURATION]`** waits until the message has an outcome, for at most 30 s unless you give a time (`5s`,
  `PT5S`). A message that ends `done` exits 0. One that ends otherwise exits 1 with the reason:
  `error: message ID failed: …`. So does one that is not finished in time: `error: timed out after 5s: message ID is
  still pending`. It then stays in the mailbox and may still run. A failed attempt that will be tried again is not
  an outcome; the line of the timeout shows its error. The wait also ends, with exit code 1, at the first read of the
  status that fails: `error: message ID is sent, but its outcome could not be read: …`. The message is not lost: look
  it up with `get message ID`.
- **`-o json`** prints one object at the end, also when the message failed: `id`, `deliverAt` and `duplicate`, with
  `created` for `--create`, and `status` and `error` for `--wait`. When the time runs out, `error` is that of the last
  failed attempt, or `null`.

Write the value after an `=`: `--wait 5s` reads `5s` as an argument of its own.

Stored text cannot drive your terminal. A message id or an error may hold control characters: tables, the lines a
command prints and its `error:` line show them as `\n`, `\r`, `\t` or `\u{hex}`, such as `\u{1b}[2J`, and YAML quotes
them. An `error:` line keeps its line breaks and tabs. `cicada logs` escapes the lines of a container on a terminal
alone, and keeps their tabs and colours; into a pipe or a file, it writes them as they are. `-o json` is for a script:
it escapes only what JSON must, so U+007F to U+009F stay as they are.

Choose a pin when creating a new instance, for example:

```sh
cicada create actor reports/host-a --state '{}' --pinned-to host-a
cicada get actor reports/host-a -o wide
```

The wide table shows `PINNED-TO` after `PARENT`; `describe actor` and JSON show `pinnedTo`, and the TUI actor screen
shows `Pinned to`. An existing actor keeps its pin. A blank, over-200-character or NUL pin is a usage error (exit 2).
There is no pin filter: use the state listing and mailbox to [diagnose waiting pinned work](../operations.md#pinned-actors-that-wait).

Give a new instance [labels](core.md#label-an-actor) and list actors by them:

```sh
cicada create actor reports/acme --state '{}' --label repo=monorepo --label workflow=sigrid
cicada get actors --label repo=monorepo --label workflow=sigrid
```

Each `--label` is `name=value`, split at the first `=`; repeat it for more. `get actors --label` lists the actors with
every label, across types, and combines with `--prefix`, `--limit` and `--all`. A bad label or a name given twice is a
usage error (exit 2) for both commands. Against an older server that ignores the filter, `get actors --label` fails
(exit 1) rather than list every actor. `describe actor`, `get actor ADDR -o json` (or `-o yaml`) and the TUI's describe
screen show `labels`; the tables and the facts on the TUI's actor screen leave them out.

`get tree ADDR` prints an actor and everything under it, children in address order, with the labels each
actor adds to its parent's:

```text
$ cicada get tree account/t
account/t            repo=r team=x
├─ account/t:a       kind=a
│  └─ account/t:a:x  step=x
└─ account/t:b       kind=b
```

The first line shows all the actor's labels. A child inherits its parent's labels, so each line under it shows only the
labels whose value differs from its parent's. `--max` (500 by default) bounds the actors read in all, the first one
included; it is not a page like `--limit`. A walk that stops there ends with `… stopped at 500 actors; raise --max` and
still exits 0. `--root` first follows the actor's parents up (at most 64), starts the tree at the top and marks the
actor with `◀`; its branch is read before its siblings, so the limit does not hide it. `-o json` and `-o yaml` give one
nested object `{address, labels, children}` with every label of each actor; `jq '.. | .address?'` lists every address.
An absent actor exits 1.

The tree is read with one request per actor and a children page per actor, so it is a snapshot over many reads, not
one consistent read: an actor created during the walk may be missing, and one deleted shows as `ADDR (gone)`. It uses
only the actor and children routes. The TUI does not show it.

`get types` has a `VERSION` column after `NAME` (wide adds `HASH`): the type's [version](core.md#change-a-type), such as
`2`, or `2+1` for a type with a base version.

`describe actor` and `get actor ADDR -o json` (or `-o yaml`) also show `lastTurnAt`, the time of the
actor's [latest turn](core.md#list-actors-with-their-state) (`null` before the first), and so does the TUI's describe
screen, which shows the whole actor view. The tables and the facts on the TUI's actor screen leave it out.

A delete includes descendants. Retry creates a new message; purge/cancel/delete have distinct effects:
read [the incident guide](../operations.md#on-call) first. Listings show one page; `--all` traverses every page.
Missing items and API failures exit 1. Usage errors exit 2.

A usage error hides URL passwords: `postgres://u:pw@h/db` prints as `postgres://u:***@h/db`, including passwords
with a raw `'` and each address in a list. This covers only `scheme://user:password@host` in usage errors;
other output and libpq-style settings are not scrubbed. Percent-encode `/`, `?`, `#`, `"`, `` ` `` and spaces
in passwords, as URLs require.

### Flow runs on the command line

Eight commands list, start and steer the [flow](actors.md#flows) runs of a server, by `TYPE/KEY`: the flow's type name
and a key of your choice. The server must have the [routes of flow runs](http.md#flow-runs-over-http); one without them
gives an error that names the line to add.

```sh
myapp run flows.onboarding/user-42 --input '{"email":"a@example.com"}'
myapp get run flows.onboarding/user-42
myapp signal run flows.onboarding/user-42 approval --value '{"ok":true}'
myapp get run flows.onboarding/user-42 --wait=5m
myapp cancel run flows.onboarding/user-42
myapp retry run flows.onboarding/user-42 --wait
myapp get runs --type flows.onboarding --status failed
myapp get runs --stuck
myapp retry runs --prefix flows.onboarding/ --ended-until 2026-01-07T11:30:00Z
myapp cancel runs --prefix flows.onboarding/ --label tenant=acme
```

- **`--input` and `--value`** are JSON, and `null` when you leave them out. A text needs its quotes: `--input '"ann"'`.
- **`--label NAME=VALUE`** on `run` gives the run a label to find it by, with `get runs --label`; repeat it for more.
- **A run that exists** goes on with its first input: `run` says so, does not use the new one, and exits 0.
- **`--wait[=DURATION]`** on `run`, `get run` and `retry run` waits for the end, for at most 30 s unless you give a time,
  and prints the output of the run as JSON. It exits 1 when the run fails (`error: run ADDR failed: …`), was cancelled,
  or has not ended in time; the run then goes on. After a retry it waits for the new end.
- **`-o json`** prints one object at the end: with `--wait`, and for `get run`, the run as [the
  route](http.md#flow-runs-over-http) gives it.
- **`get run`** without `--wait` also prints the steps of the run, and what keeps it: it is stuck, its mailbox is
  paused, or a step fails and is tried again.
- **A stuck run** will not go on by itself. `get runs --stuck` finds them, and `retry run` moves one on
  ([find a stuck run](actors.md#find-a-stuck-run-and-move-it-on)).
- **`retry runs` and `cancel runs`** act on many runs, by filter or by `--run TYPE/KEY`, at most 1000 per call
  ([retry or cancel many flow runs](../operations.md#retry-or-cancel-many-flow-runs)). They need an `operator` token.
- **`get runs`** lists the runs of every flow, newest first; `--asc` turns it around. `--type`, `--status` and
  `--label` repeat. `--prefix`, `--parent`, `--started-since`, `--started-until`, `--ended-since` and `--ended-until`
  narrow the list further. It gives 100 runs; `--limit` changes that and `--all` gives every one. The server must
  [keep the list](actors.md#list-the-runs). While it still builds the list, a line on standard error says that runs may
  be missing.

### Projections on the command line

`get projections` lists the [projections](core.md#projections-lists-for-a-screen) the server declares,
with their status, and `get rows NAME` reads one's rows:

```text
$ cicada get projections
NAME           VERSION  STATE     BEHIND  FAILING
code-findings  1        complete  0       0

$ cicada get rows code-findings --filter repo=monorepo --limit 20
SOURCE                KEY     ORD  ROW
sigrid.repo/monorepo  f-1042  3    {"repo":"monorepo","state":"proposed"}
```

When the store also holds projections that the server does not declare, a line on standard error says how many.
`get projections --undeclared` lists them, with their versions and ages, and `delete projection NAME`
[removes one](../operations.md#remove-a-projection).

`--filter FIELD=VALUE` repeats, each field once, and every field must be one of the projection's filters. `--desc`
reverses the order; `--limit` and `--all` page as the other listings do, and `-o json` gives the items. A malformed
name (`Balances`, `a/b`) is a usage error before any request. A page of a version still being built prints
`version N of NAME is still being built: rows may be missing` on standard error, in every output format. With `--all`,
a newer version that completes between two pages fails the command: `projection NAME changed versions while it was
read; run the command again`. The ROW column, and the STATE column of `get actors -o wide`, write DEL and the C1
controls as JSON escapes (`\u007f`), so the cell stays JSON and no control reaches the terminal. The output is that of
`the_projections_and_their_rows_are_listed_filtered_and_paged` in
[`crates/cicada-app/tests/cli.rs`](../../crates/cicada-app/tests/cli.rs).

`delete projection NAME` removes every stored version of a projection the server does not declare, with its rows, and
prints `projection NAME removed: 2 versions`; with `-o json` it prints `{"name", "versions"}`, while the other `delete`
commands ignore `-o`. It fails with `projection NAME not found` when nothing is stored, and with `projection NAME is
declared by the server; remove it from the app on every node first`. Read [remove a
projection](../operations.md#remove-a-projection) before you run it.

### Server and credentials

Resolve each field independently:

| Field | Precedence |
| --- | --- |
| Server | `--server`, `CICADA_SERVER`, context server, `http://127.0.0.1:8080` |
| Context | `--context`, `CICADA_CONTEXT`, config current context |
| Token | `--token`, `CICADA_TOKEN`, context token |
| Config path | `CICADA_CONFIG`, `$XDG_CONFIG_HOME/cicada/config.toml`, `~/.config/cicada/config.toml` |

Every token is trimmed, and a blank one (empty or only whitespace) counts as none, so the next source
applies: `--token "$T"` with `T` unset falls through to `CICADA_TOKEN`, and in `myapp --token X run --token ""` the
blank flag after the command wins over `X`, so the token comes from `CICADA_TOKEN` or the context. `config set-context`
stores its token trimmed, and none when it is blank. A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset for
every command, not only `worker`; a non-blank one, and the flags `--server` and `--context`, are used as given, so a
blank flag fails (`no context ' '`, or an invalid URL). The context's headers are sent as they are.

In a [command of the host](#commands-of-the-host), `CommandContext::default_server(url)` adds a last source for the
server: it applies only when neither `--server`, `CICADA_SERVER` nor a context (named, or the config's current one)
gives one. `CommandContext::default_token(token)` likewise adds a last source for the token: it applies
only when neither `--token`, `CICADA_TOKEN` nor the context gives one, and an `Authorization` header of the context
counts as one. The operator commands have no default token.

When nothing names a server, the operator commands use `http://127.0.0.1:8080`. Any program can listen there, so they
do not send it `CICADA_TOKEN`: for a local node with tokens, pass `--token` or name the server with `--server` or
`CICADA_SERVER`. When no node answers there, a command fails with ``no server is named and http://127.0.0.1:8080 does
not answer: start a node with `myapp dev`, or pass --server``. When another program answers, its answer follows
`no server is named, so the command went to http://127.0.0.1:8080`.

A command of the host does not try the local address on its own: without a server it fails with ``no server: pass
--server, set CICADA_SERVER, or add a context with `myapp config set-context` ``. `worker` never tries it either: it
needs a store or a server that you name, see [a worker over HTTP](#a-worker-over-http).

Context headers/token still apply when its URL is overridden. A missing file is empty; an unreadable file or unknown
context fails. `config set-context` replaces a context; `config use-context` switches it. Writes replace the file’s
comments, preserve symlinks and set Unix permissions to 0600.

### Terminal keys

| Keys | What |
| --- | --- |
| `:actors`, `:paused`, `:stats`, `:messages`, `:outcomes [status]`, `:turns`, `:watches`, each with an optional prefix; `:nodes`, `:workers`, `:types` | A listing; `:paused` has the paused actors and `:stats` the counts per type, where Enter opens the type, or the failures of one that is no longer registered; Tab completes; Enter on a watch opens its watcher |
| `:actor ADDR`, `:mailbox ADDR`, `:message ID`, `:node ID`, `:worker ID`, `:type NAME` | One item |
| `enter`, `esc`, `q` | Open the selected row; clear the filter or go back; `q` on the first screen and `ctrl-c` quit |
| `j` `k` `↑` `↓`, `g` `G`, `pgup` `pgdn` | Move |
| `/`, `<` `>`, `s`, `w` | Filter rows as you type; sort column; sort order; wide columns |
| `tab` | The next tab of an overview (an actor's mailbox, outcomes and children) |
| `d` | Describe: the item as YAML; `t` switches to JSON, `w` wraps |
| `m`, `a`, `b`, `P` | An actor's mailbox; a message's actor; its cause; an actor's parent |
| `c`, `r`, `n` | Cancel, retry, deliver now a message |
| `p`, `u`, `x` | Pause, resume, purge an actor's mailbox |
| `ctrl-k`, `ctrl-d` | Stop the running turn; delete an actor or remove a type |
| `ctrl-r`, `?` | Refresh now; help |

Actions apply to the selected row, or the displayed item, after confirmation (default No).
A listing shows at most 1,000 rows, and a `+` after the count, as in `actors(all)[1000+]`, says that there are more. Go
to a narrower listing, such as `:actors order/`, or use [`get actors --all`](#command-line-and-terminal-ui). Outcomes
are the newest 1,000, the newest on top. A server of before 0.41.0 answers the oldest first, here and for
`get outcomes --desc`; upgrade it to see the newest.
The display refreshes every 2 s and the header every 10 s. Sending and bulk actions are CLI only.

## Sample service

The [sample service](../../sample-service/) hosts the worked examples and E2E actors:

```sh
cargo run -p cicada-sample-service -- dev
```

The default binary, `cicada-sample-service`, creates required singletons and the dead-letters watch for hosted types.
`GET /` and `/ready` are public. `dev` needs no setting. `serve` needs one of three variables: `API_TOKEN` (one bearer
token on the API, through `App::host_auth()`; `dev` leaves it out), `SAMPLE_TOKENS` (scoped tokens, the lines of
`App::tokens`) or `CICADA_NO_AUTH=true`. `API_TOKEN` with `SAMPLE_TOKENS` is refused. The image does not start open: set
one of them in `docker run` or compose. Set `OTEL_EXPORTER_OTLP_ENDPOINT` for telemetry; the protocol must be unset or
`http/protobuf`. The image defaults to `0.0.0.0:8080`, `/data/actors.db`, and a 3 s shutdown grace period. Legacy
unprefixed variables are rejected; see the [upgrade procedure](../how-to/upgrading.md).

Use the second binary, `cicada-sample-executor`, to run sample types through an existing API:

```sh
cargo run -p cicada-sample-service --bin cicada-sample-executor -- worker --server http://localhost:8080 --types e2e.counter
```

It has the same catalog, routes, `API_TOKEN` and `SAMPLE_TOKENS` protection and full App command line, but no bootstrap
in any mode: it creates no sample singletons or wildcard dead-letter watch. A store-connected sample node hosting the
needed types, or an API caller, creates what the workload needs; registering contracts creates no actor. The
original binary runs `worker --server` too, with its start hook: the singletons, the dead-letters watch and, over HTTP
only, the counter `e2e.counter/started-<worker id>` with one step, which exists for E2E.

Both binaries also host the ready-made heartbeat watch, `cicada.heartbeat-watch`, selected by `--types` like any
other type. Hosting it creates no watch and sends no `Beat`: create `cicada.heartbeat-watch/<name>` with its
silence, target and alarm, make sure the target exists, and send `Beat` to start a round. See
[Heartbeat watch](actors.md#heartbeat-watch) for how it monitors handled Beats.

An HTTP worker sends `CICADA_TOKEN` (or `--token`) and needs none of the three auth variables, as it serves nothing;
`API_TOKEN` and `SAMPLE_TOKENS` protect a served API and are never the client token.
It has no listener, so its in-memory `EffectLog` cannot be read through `/e2e/effects`; inspect the actors' durable
state on the server. This path opens no store, although the sample package still builds both SQL features.
See [image deployment](../operations.md#deploying) for the entrypoint and health-check settings.

The E2E actors record `Turn::node_id()`: the node or worker that ran each turn, never the HTTP server's id for a
remote turn. App resolves `--node-id`, then `CICADA_NODE_ID`, then a random id. A differing flag starts and wins over
the variable. The legacy node-id arguments of `SlowActor::new`, `CounterActor::new`, `RecorderActor::new`,
`Catalog::new` and `Catalog::with_fakes` remain accepted but are ignored.

## Running it

Continue with [operations](../operations.md) for sizing, deployment and incident diagnosis.
