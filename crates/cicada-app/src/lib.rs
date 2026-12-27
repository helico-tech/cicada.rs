//! Turns a set of Cicada actors into a binary (layer 2 of ADR 0018, ADR 0027).
//!
//! ```no_run
//! # use cicada::prelude::*;
//! # use serde::{Deserialize, Serialize};
//! # #[derive(Debug, Clone, Serialize, Deserialize)]
//! # struct Counter { name: String }
//! # impl ActorRef for Counter { const TYPE: &'static str = "counter"; type Message = CounterMsg; }
//! # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
//! # #[serde(tag = "type")]
//! # enum CounterMsg { Add { amount: i64 } }
//! # struct CounterActor;
//! # impl Actor for CounterActor {
//! #     type Ref = Counter;
//! #     type State = NoState;
//! #     async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult { Ok(()) }
//! # }
//! fn main() -> std::process::ExitCode {
//!     cicada_app::App::new().host(CounterActor).run()
//! }
//! ```
//!
//! The binary has these commands:
//!
//! - `dev` starts a node for one developer (ADR 0114): it hosts every type and serves the HTTP API on `127.0.0.1:8080`,
//!   with the SQLite store `.cicada/dev.db` in the current folder (the feature `sqlite`), behind the web page check.
//!   It checks no tokens, reads no `CICADA_…` variable, and replaces a registered contract that conflicts, with a
//!   warning. It takes `--listen`, and `--reset` to delete the store first. Never deploy it.
//! - `serve` hosts the types, serves the HTTP API at the root and a public `/ready`, and stops in good order on SIGTERM
//!   or SIGINT. It listens on `127.0.0.1:8080` unless `--listen` or `CICADA_LISTEN` says otherwise. It starts only
//!   with auth (ADR 0090): bearer tokens with one or more of the scopes `read`, `worker` and `operator` from the host's
//!   [`App::tokens`] (ADR 0087, ADR 0126), or a layer of the host's own in [`App::http`] that it states with
//!   [`App::host_auth`]. `--no-auth` or `CICADA_NO_AUTH=true` runs it without; it then warns at every start and refuses
//!   the requests of web pages (ADR 0112).
//! - `worker` hosts the types and serves nothing: on the store, or through a server's HTTP API with a
//!   [`cicada::runtime::Worker`] (ADR 0042). `--store` selects the store, `--server` or `--context` HTTP (not both);
//!   without them a non-blank `CICADA_STORE` wins over `CICADA_SERVER` and `CICADA_CONTEXT`. Over HTTP the server,
//!   token and headers resolve as for the operator commands, the settings the server owns (`--lease-ttl`,
//!   `--retention`, the store's, …) are refused, and no store is opened (no store feature is needed). It lists the
//!   server's types while they answer "unavailable", a second apart and no try after a minute, then registers its
//!   contracts, runs [`App::on_start`] and [`App::task`] with a [`cicada_client::HttpActorApi`] (ADR 0088), and runs
//!   until the stop or until the worker stops by itself.
//! - The operator commands of `cicada` (`get`, `send`, `create`, …), which talk to a node only over HTTP, through
//!   [`cicada_client::ActorClient`], also in a binary that serves. The server comes from `--server`, `CICADA_SERVER` or
//!   a context of the config file, else it is `http://127.0.0.1:8080`, which gets a token only from `--token`.
//! - The host's own commands of [`App::command`], with the arguments of a `clap` type and a [`CommandContext`] that
//!   finds the server as the operator commands do, but for that last address: without a server it fails, unless the
//!   host gives a [`CommandContext::default_server`].
//!
//! The store comes from `--store` or `CICADA_STORE` (a `postgres://` address, `sqlite:FILE` or the path of a SQLite
//! file), the types from `--types` or `CICADA_TYPES`, and each setting of the node from its flag or its variable
//! `CICADA_…`, else the host's config from [`App::node_config`] or [`App::node_config_for`], else the default.
//! `node_config_for` sees the selected types after local settings checks and before the store or server wait.
//! On PostgreSQL, `serve` and `worker` wait for a
//! store that answers "unavailable", as containers start in any order: they try again every second and start no try
//! after a minute, but one try can take seconds (about 10 s for an address that does not answer), so the wait is about
//! a minute and can be longer, and a wrong password counts as unavailable and is tried again like an unreachable
//! database. A binary without types has no `dev`, `serve` or
//! `worker`: the plain `cicada` binary is one. The stores are the features `sqlite` and `postgres`, and the terminal UI
//! of the operator commands the feature `tui`; none is on by default. The help, the usage errors and the hints name the
//! binary as it was called.

mod cli;
#[cfg(all(test, feature = "tui"))]
mod cli_reference;
mod command;
mod config;
mod logging;
mod node;
mod operator;
mod output;
mod settings;
mod tokens;
mod tree;
#[cfg(feature = "tui")]
mod tui;
mod web_check;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use std::process::ExitCode;
use std::sync::Arc;

use axum::Router;
use cicada::observer::{TurnLog, TurnObserver};
use cicada::projection::Projection;
use cicada::runtime::NodeConfig;
use cicada::{Actor, ActorApi, ActorSystem, ActorType};
use cicada_axum::{ApiConfig, ApiRoutes};

use crate::command::{Extras, HostCommand, Parsed};
pub use crate::config::CommandContext;
pub use crate::logging::log_filter;
use crate::node::{Dev, HostTask, HostedProjection, HostedType, HttpFn, HttpSide, OnStartFn, Parts, RoutesFn, Stop};
pub use crate::node::{HttpContext, Stopping};
use crate::settings::{Kind, ParsedSettings, Settings, WorkerMode};
use crate::tokens::{Auth, HostTokens};
use crate::web_check::AllowedHosts;

/// Environment variables, by name: the process environment in [`App::run`], a literal map in tests.
pub type Env = BTreeMap<String, String>;

/// A binary: the types it hosts, what the host adds to a node, and what `--version` prints. [`Self::run`] runs it.
pub struct App {
    types: Vec<HostedType>,
    projections: Vec<HostedProjection>,
    observers: Vec<Arc<dyn TurnObserver>>,
    quiet_turns: bool,
    node_config: Option<NodeConfigSource>,
    routes: Vec<RoutesFn>,
    http: Vec<HttpFn>,
    on_start: Vec<OnStartFn>,
    tasks: Vec<HostTask>,
    tokens: Option<HostTokens>,
    host_auth: bool,
    auth_help: Option<String>,
    version: Option<String>,
    commands: Vec<HostCommand>,
    node_help: Option<String>,
    log_default: Option<String>,
    /// Whether the command writes to a terminal.
    terminal: bool,
}

type NodeConfigFn = Box<dyn FnOnce(&[&'static str]) -> anyhow::Result<NodeConfig> + Send>;

enum NodeConfigSource {
    Fixed(NodeConfig),
    ForTypes(NodeConfigFn),
}

impl fmt::Debug for NodeConfigSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(config) => fmt::Debug::fmt(config, f),
            Self::ForTypes(_) => f.write_str("node_config_for(..)"),
        }
    }
}

impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("App")
            .field("types", &self.types.iter().map(|t| t.name).collect::<Vec<_>>())
            .field("projections", &self.projections.iter().map(|p| p.name).collect::<Vec<_>>())
            .field("observers", &self.observers.len())
            .field("quiet_turns", &self.quiet_turns)
            .field("node_config", &self.node_config)
            .field("routes", &self.routes.len())
            .field("http", &self.http.len())
            .field("on_start", &self.on_start.len())
            .field("tasks", &self.tasks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>())
            .field("tokens", &self.tokens.as_ref().map(HostTokens::method))
            .field("host_auth", &self.host_auth)
            .field("auth_help", &self.auth_help)
            .field("version", &self.version)
            .field("commands", &self.commands.iter().map(|c| c.command.get_name()).collect::<Vec<_>>())
            .field("node_help", &self.node_help.is_some())
            .field("log_default", &self.log_default)
            .finish()
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// A binary that hosts no type yet: it has the operator commands only.
    pub fn new() -> Self {
        Self {
            types: Vec::new(),
            projections: Vec::new(),
            observers: Vec::new(),
            quiet_turns: false,
            node_config: None,
            routes: Vec::new(),
            http: Vec::new(),
            on_start: Vec::new(),
            tasks: Vec::new(),
            tokens: None,
            host_auth: false,
            auth_help: None,
            version: None,
            commands: Vec::new(),
            node_help: None,
            log_default: None,
            terminal: false,
        }
    }

    /// Adds a type, as [`cicada::runtime::ActorSystemBuilder::host`] (or [`cicada::runtime::WorkerBuilder::host`] for a
    /// worker over HTTP). A binary with a type has `dev`, `serve` and `worker`, which host every type unless `--types`
    /// names some.
    pub fn host<A: Actor>(mut self, actor: impl Into<ActorType<A>>) -> Self {
        let actor = actor.into();
        let name = actor.type_name();
        self.types.push(HostedType { name, host: Box::new(move |hosting| hosting.host(actor)) });
        self
    }

    /// Declares a projection (ADR 0102; see [`cicada::projection`]), as
    /// [`cicada::runtime::ActorSystemBuilder::project`]: the node of `serve` and of a `worker` on the store keeps its
    /// rows current, also when `--types` leaves its source types to other nodes; a worker over HTTP has no store and
    /// runs none. `dev`, `serve` and `worker` refuse, before they open the store, a projection with a source type that
    /// no [`Self::host`] names (exit code 2), unless the projection says that another program hosts it
    /// ([`Projection::external_sources`]).
    pub fn project<P: Projection>(mut self, projection: P) -> Self {
        let external = projection.external_sources();
        let hosted = projection.sources().iter().filter(|source| !external.contains(source));
        let sources = hosted.map(|s| (*s).to_owned()).collect();
        self.projections.push(HostedProjection {
            name: P::NAME,
            sources,
            declare: Box::new(move |builder| builder.project(projection)),
        });
        self
    }

    /// Adds an observer of the turns of the node or of a worker over HTTP, as
    /// [`cicada::runtime::ActorSystemBuilder::observe`]; for telemetry, `cicada_otel::ActorTelemetry`. The turn log is
    /// there already, before the observers added here ([`Self::quiet_turns`] turns it off).
    pub fn observe(mut self, observer: impl TurnObserver) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    /// Turns off the turn log. `dev`, `serve` and `worker` log their turns with a [`TurnLog`]: at the default level a
    /// failed turn is one line with the actor, the message and the reason, and a turn that ends well is none. The
    /// operator's `--turn-log on` or `CICADA_TURN_LOG=on` wins over this, and `off` turns the log off without it.
    pub fn quiet_turns(mut self) -> Self {
        self.quiet_turns = true;
        self
    }

    /// The host's `NodeConfig`. A flag of `serve` or `worker`, and its variable `CICADA_…`, override a field of it. A
    /// worker over HTTP takes only its id, label, concurrency, poll interval, longest turn, grace period and cancel
    /// timeout. The last call to this or [`Self::node_config_for`] wins.
    pub fn node_config(mut self, config: NodeConfig) -> Self {
        self.node_config = Some(NodeConfigSource::Fixed(config));
        self
    }

    /// Chooses the host's `NodeConfig` from the types selected for this run, in [`Self::host`] order. `serve` and
    /// `worker` call `f` synchronously once, after checking the command line, environment, HTTP target or store
    /// feature, and before waiting for the store or server. Operator commands, help and version skip it.
    ///
    /// A returned error fails the command with exit code 1. A panic propagates. Flags and their `CICADA_…` variables
    /// still override fields, and a worker over HTTP uses the same fields as [`Self::node_config`]. The last call to
    /// either method wins.
    pub fn node_config_for(
        mut self,
        f: impl FnOnce(&[&'static str]) -> anyhow::Result<NodeConfig> + Send + 'static,
    ) -> Self {
        self.node_config = Some(NodeConfigSource::ForTypes(Box::new(f)));
        self
    }

    /// Merges routes next to the API of `dev` and `serve`, behind the same protection as the API. The routes of flow
    /// runs are one line, with the feature `http` of `cicada-actors`:
    ///
    /// ```
    /// cicada_app::App::new().routes(cicada_actors::flow_routes);
    /// ```
    ///
    /// `f` gets the node and returns the routes: a plain [`Router`], or [`ApiRoutes`], a router with its OpenAPI
    /// document, as `flow_routes` returns. The node merges such a document into the one at `GET /openapi.json`; the
    /// routes of a plain router are in no document. With [`Self::tokens`] a route needs the token that its description
    /// states, a `worker` token for those of flow runs (ADR 0122), and one without a description needs an `operator`
    /// token, also for a `GET`; without tokens the check for web pages covers them (ADR 0112). A layer that
    /// [`Self::http`] puts on the router covers them as it covers the API. That is the difference from a route merged
    /// in [`Self::http`], which no token check covers.
    ///
    /// An [`ApiRoutes`] that is merged or nested into a plain [`Router`] loses its description: the routes work, but need
    /// an `operator` token and are in no document. So give `flow_routes` a call of its own beside that of your router,
    /// and use [`ApiRoutes::nest`] for a prefix:
    ///
    /// ```
    /// # use axum::Router;
    /// # fn reports() -> Router { Router::new() }
    /// cicada_app::App::new()
    ///     .routes(|_system| reports())
    ///     .routes(|system| cicada_actors::flow_routes(system).nest("/v1"));
    /// ```
    ///
    /// A path that the API has already fails the command, as described there, and so do two
    /// documents that give one schema name to different schemas, with that name in the error. Routes of several calls
    /// are all merged.
    pub fn routes<R: Into<ApiRoutes>>(mut self, f: impl FnOnce(ActorSystem) -> R + Send + 'static) -> Self {
        self.routes.push(Box::new(|system| f(system).into()));
        self
    }

    /// Lets the host change the HTTP side of `serve`: `f` gets the router of the API and the node, and returns the
    /// router to serve. A layer put on the router covers the API and what was merged before it; routes merged after it
    /// are not covered, as in axum. The API can change and delete everything, so `serve` starts only with auth (ADR
    /// 0090): with [`Self::tokens`], the token check wraps the API before `f` runs, so a layer of the host runs first,
    /// and a route `f` merges is not checked (ADR 0087); a host whose layer authenticates calls [`Self::host_auth`].
    /// `/ready` is answered by `App` outside this router and before it: no layer of the host covers it, and a route `/ready` of the host is never
    /// reached. A route that the API has already makes axum panic while the router is built: the panic hook of the
    /// process prints axum's message to standard error, and then the command fails with that message as its error (exit
    /// code 1), before the node starts. `App` leaves the hook alone, as it is shared by every thread of the process.
    /// Functions of several calls apply in the order of the calls. [`Self::http_with`] also gives `f` the address
    /// `serve` listens on.
    pub fn http(mut self, f: impl FnOnce(Router, &ActorSystem) -> Router + Send + 'static) -> Self {
        self.http.push(Box::new(move |router, system, _: &HttpContext| f(router, system)));
        self
    }

    /// As [`Self::http`], with an [`HttpContext`]: the address `serve` is bound to, whether it checks the tokens of
    /// [`Self::tokens`], and a check for routes that have none. Functions of this method and of [`Self::http`] apply in
    /// the order of the calls.
    ///
    /// Loopback alone does not make a route without a login safe: it keeps other machines out, but a web page in a
    /// browser on this machine reaches it. A node without auth (`--no-auth`) refuses what a web page sends, on the
    /// host's routes too (ADR 0112). A node with tokens, or with [`Self::host_auth`], runs no check on routes that the
    /// host merges: give them a login of their own, or, on loopback, put them behind
    /// [`HttpContext::refuse_web_pages`]. That check lets every program pass, so it is no login:
    ///
    /// ```
    /// # use axum::Router;
    /// # fn dashboard() -> Router { Router::new() }
    /// cicada_app::App::new().http_with(|router, _system, ctx| {
    ///     if !ctx.listen.ip().is_loopback() {
    ///         return router; // other machines could open it, and it has no login
    ///     }
    ///     router.merge(ctx.refuse_web_pages(dashboard()))
    /// });
    /// ```
    pub fn http_with(mut self, f: impl FnOnce(Router, &ActorSystem, &HttpContext) -> Router + Send + 'static) -> Self {
        self.http.push(Box::new(f));
        self
    }

    /// The bearer tokens that `serve` requires on the API (ADR 0087, ADR 0090), from the host's own config: one
    /// `<scopes> sha256:<64 hex digits> [name] [hosts=…] [calls=…]` per line; blank lines and lines starting with `#`
    /// are skipped. The scopes are one or more, with commas, of `read` (every route that reads, with all states and
    /// messages), `worker` (the routes a worker needs) and `operator` (every route); `read` and `worker` do not include
    /// each other. The hex is of either case. A line holds the SHA-256 of a token, never the token: `printf %s "$TOKEN"
    /// | sha256sum` computes it. The name, 1 to 64 letters, digits, `.`, `_`, `-` and `@`, says who used the token in
    /// the log line of each write that needs `operator`, of the target `cicada::audit` (ADR 0126); two lines may have
    /// one name, and `unknown`, `unnamed`, `none` and `host` are refused in any case of the letters, as the log uses
    /// them itself.
    /// `GET /health` and `/ready` stay open, and routes the host merges with [`Self::http`] are not checked.
    ///
    /// A line with the scope `worker` alone may end with words that limit its token to actor types (ADR 0146):
    /// `hosts=TYPE`, or `hosts=PREFIX.*` for the types below `PREFIX`, for those whose turns it runs, and `calls=TYPE`
    /// for those it only starts, sends to and watches. A word may be repeated. A line without them has no limit.
    ///
    /// `serve` parses the lines before it opens the store: a line that does not parse, a hash given twice, or lines
    /// without a token fail it with exit code 2 and an error that names `App::tokens` and the line number, never its
    /// text. `worker` and the operator commands do not read them. The last call of this or [`Self::tokens_with`] wins.
    /// With `--no-auth` or `CICADA_NO_AUTH=true` it is a usage error; with [`Self::host_auth`] both checks run. `dev`
    /// ignores the tokens.
    ///
    /// ```no_run
    /// # fn main() -> std::io::Result<()> {
    /// // The host keeps the hashes in its own config.
    /// let lines = std::fs::read_to_string("/etc/myapp/cicada-tokens")?;
    /// let app = cicada_app::App::new().tokens(lines);
    /// # Ok(())
    /// # }
    /// ```
    pub fn tokens(mut self, lines: impl Into<String>) -> Self {
        self.tokens = Some(HostTokens::Lines(lines.into()));
        self
    }

    /// As [`Self::tokens`], with lines that `serve` asks `f` for, so that no other command reads the host's secret
    /// store: `serve` calls `f` synchronously once, where it parses the lines of [`Self::tokens`], after checking the
    /// command line, `CICADA_TOKENS_FILE` and the opt-out, and before [`Self::node_config_for`] and the store. `dev`,
    /// `worker`, the operator commands, the host's commands, the help and the version never call it.
    ///
    /// An error of `f` fails `serve` with exit code 1; a panic propagates. Its lines are checked as those of
    /// [`Self::tokens`], and an error names `App::tokens_with` and the line number, never its text (exit code 2).
    /// `--no-auth` or `CICADA_NO_AUTH=true` with it is a usage error, and `f` is not called; with [`Self::host_auth`]
    /// both checks run. The last call of this or [`Self::tokens`] wins.
    ///
    /// ```no_run
    /// let app = cicada_app::App::new().tokens_with(|| {
    ///     // Read only by `serve`.
    ///     Ok(std::fs::read_to_string("/etc/myapp/cicada-tokens")?)
    /// });
    /// ```
    pub fn tokens_with(mut self, f: impl FnOnce() -> anyhow::Result<String> + Send + 'static) -> Self {
        self.tokens = Some(HostTokens::With(Box::new(f)));
        self
    }

    /// The host's statement that a layer of its own, added with [`Self::http`], authenticates the API, so `serve`
    /// starts without [`Self::tokens`] (ADR 0090). It changes no request: it only lets `serve` start, and logs at the
    /// start that the host authenticates. In `dev` the layer still runs, unless the host leaves it out by
    /// [`HttpContext::dev`]. Whether the layer covers the API is the host's to make sure of, and so is a
    /// check on the routes it merges. With [`Self::tokens`] both checks run; with `--no-auth` or `CICADA_NO_AUTH=true`
    /// it is a usage error.
    pub fn host_auth(mut self) -> Self {
        self.host_auth = true;
        self
    }

    /// How the user of this binary gives it tokens, such as `set MYAPP_TOKEN to a secret text`. Without auth `serve`
    /// refuses to start and names [`Self::tokens`] and [`Self::host_auth`], which only its developer knows; it says this
    /// text instead, there and when the tokens are given together with `--no-auth`. The last call wins.
    ///
    /// ```
    /// cicada_app::App::new().auth_help("set MYAPP_TOKEN to a secret text of at least 32 characters");
    /// ```
    pub fn auth_help(mut self, text: impl Into<String>) -> Self {
        self.auth_help = Some(text.into());
        self
    }

    /// Runs `f` once after the node started, in `serve` before it listens, in a `worker` on the store, and in a
    /// `worker` over HTTP after the worker registered its contracts and started leasing: to create an actor that must
    /// exist, for example. `f` gets the node as an [`ActorApi`] (ADR 0086), over HTTP a
    /// [`cicada_client::HttpActorApi`] (ADR 0088); work beyond its calls takes the node from
    /// [`store_node`](cicada::ActorApi::store_node), which is `None` over HTTP. An error stops the node or the worker
    /// and fails the command (exit code 1); a stop while it runs drops it (exit code 0), and so does a worker over HTTP
    /// that stops by itself, which fails the command with its error. Functions of several calls run in the order of
    /// the calls.
    ///
    /// ```no_run
    /// # use cicada::prelude::*;
    /// # use serde::{Deserialize, Serialize};
    /// # #[derive(Debug, Clone, Serialize, Deserialize)]
    /// # struct Counter { name: String }
    /// # impl ActorRef for Counter { const TYPE: &'static str = "counter"; type Message = CounterMsg; }
    /// # #[derive(Debug, Serialize, Deserialize, JsonSchema)]
    /// # #[serde(tag = "type")]
    /// # enum CounterMsg { Add { amount: i64 } }
    /// # fn app(app: cicada_app::App) -> cicada_app::App {
    /// app.on_start(|system| async move {
    ///     let total = Counter { name: "total".into() };
    ///     system.create(&total, &NoState {}).await?;
    ///     Ok(())
    /// })
    /// # }
    /// ```
    pub fn on_start<F, Fut>(mut self, f: F) -> Self
    where
        F: FnOnce(Arc<dyn ActorApi>) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.on_start.push(Box::new(move |system| Box::pin(f(system))));
        self
    }

    /// Adds a task named `name` that lives as long as the node (ADR 0064): for work next to the node, such as a loop
    /// that takes jobs from outside. In `serve` and in `worker` on the store or over HTTP, `f` gets the node as an
    /// [`ActorApi`] (over HTTP a [`cicada_client::HttpActorApi`]) and a [`Stopping`] once every
    /// function of [`Self::on_start`] has finished, in the order of the calls, and is polled once before `serve`
    /// listens. Work beyond the calls of the trait takes the node from [`store_node`](cicada::ActorApi::store_node),
    /// which is `None` over HTTP.
    ///
    /// The task is meant to run until the stop. If it returns `Ok`, returns `Err` or panics before the stop, the node
    /// stops in good order, as at a signal, and the command fails (exit code 1) with
    /// `task <name> ended before the stop: <error>`, so a supervisor of the process restarts it.
    ///
    /// At a stop, `Stopping` is set when the node's stop begins: the node claims no more and `/ready` answers 503 at
    /// once. The tasks share the node's shutdown grace period: a task still running at its end is aborted with a
    /// warning that names it, and the store closes after the tasks and the node. An error or a panic after the stop is
    /// logged as a warning and leaves the exit code alone. A task can still use the node while it ends. A worker over
    /// HTTP that stops by itself sets `Stopping` too, gives the tasks the grace period and fails the command.
    ///
    /// Two tasks with one name refuse `dev`, `serve` and `worker` (exit code 2); the operator commands run no task.
    ///
    /// ```no_run
    /// # fn app(app: cicada_app::App) -> cicada_app::App {
    /// app.task("runner", |system, stopping| async move {
    ///     let node = system.store_node().ok_or_else(|| anyhow::anyhow!("the runner needs the store"))?;
    ///     loop {
    ///         tokio::select! {
    ///             () = stopping.wait() => return Ok(()),
    ///             () = tokio::time::sleep(std::time::Duration::from_secs(1)) => {
    ///                 let _ = node.now().await?;
    ///             }
    ///         }
    ///     }
    /// })
    /// # }
    /// ```
    pub fn task<F, Fut>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: FnOnce(Arc<dyn ActorApi>, Stopping) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.tasks
            .push(HostTask { name: name.into(), run: Box::new(move |system, stopping| Box::pin(f(system, stopping))) });
        self
    }

    /// A text printed after the help of `dev`, of `serve` and of `worker` (after the text of `worker` on its modes, a
    /// blank line between), for `-h` and `--help`: where the host's own config comes from, for example. The top help
    /// and the help of the other commands do not show it. The last call wins.
    pub fn node_help(mut self, text: impl Into<String>) -> Self {
        self.node_help = Some(text.into());
        self
    }

    /// The directives of the log filter (the syntax of `RUST_LOG`, such as `info,myapp=debug`) when `RUST_LOG` is
    /// unset, blank or does not parse, in place of `info,sqlx=warn`, for the logging that [`Self::run`] sets up for
    /// `dev`, `serve` and `worker`. A `RUST_LOG` that parses and is not blank wins; one that is empty or only spaces
    /// counts as unset, so a node that should log nothing sets `RUST_LOG=off`. Blank directives count as none:
    /// `info,sqlx=warn` applies. The cap of [`log_filter`] on `bollard` stays. The last call wins.
    ///
    /// Directives that do not parse fail `dev`, `serve` and `worker` with exit code 2 before anything starts, also in
    /// [`Self::run_with`] and whatever `RUST_LOG` says; the error names `App::log_default` and quotes them. The other
    /// commands, the help and the version do not check them.
    pub fn log_default(mut self, directives: impl Into<String>) -> Self {
        self.log_default = Some(directives.into());
        self
    }

    /// What `--version` prints, and the `appVersion` of `GET /node`. When it is not called, `--version` prints
    /// `cicada-app` and the version of this crate, and `appVersion` is null, as `App` does not know the version of the
    /// host.
    pub fn version(mut self, text: impl Into<String>) -> Self {
        self.version = Some(text.into());
        self
    }

    /// Adds a command of the host named `name`, next to the built-in ones, also in a binary without types: a
    /// `launch` that starts a run of a task file and follows it, for example. The type of the closure's arguments, a
    /// `clap::Args`, parses the arguments of the command; `run` gets them and a [`CommandContext`], which finds the
    /// server, the token and the headers as the operator commands do. When nothing names a server it fails, where the
    /// operator commands use `http://127.0.0.1:8080`; [`CommandContext::default_server`] gives it one.
    ///
    /// `Ok` gives exit code 0; `Err` gives 1, printed as `error: …`, unless the error is an [`Exit`] returned as it is,
    /// which gives its own code and prints nothing; arguments that the type refuses are a usage error, 2, and `run` is
    /// not called. A panic propagates. `myapp --help` lists the command after the built-in ones and
    /// before `help`, in the order of the calls, with `about`: `name` and `about` win over the type's
    /// `#[command(name, about)]`, and a long help from its doc comment stays the long help of `<name> --help`. The
    /// command takes `--context`, `--server` and `--token`, before or after it, and refuses `-o`.
    /// [`node_command`] answers no for it, so [`Self::run`] sets up no logging and no signal handler: Ctrl-C ends the
    /// process.
    ///
    /// Before it reads any command line, the binary refuses with exit code 2, naming the command: a name or alias,
    /// hidden or visible, that is a name or alias of a built-in command (`dev`, `serve`, `worker`, every operator
    /// command, `tui` and `help`, whatever the features and the types); a name, alias or command flag that another host
    /// command has; a flag of the command itself (`short_flag`, `long_flag` or one of their aliases) that is one of the
    /// flags below; and an argument of the type with the id, long or short flag, or alias of `--context`, `--server`,
    /// `--token`, `-o`/`--output`, `-h`/`--help` or `-V`/`--version`. The type's own subcommands are not checked. A
    /// built-in command or a global flag that a later version adds breaks a host that uses its name: that binary then
    /// exits with 2 on every command line.
    ///
    /// ```no_run
    /// use std::time::Duration;
    ///
    /// /// Starts a run of a task file and follows it.
    /// #[derive(clap::Args)]
    /// struct LaunchArgs {
    ///     /// The task file.
    ///     file: std::path::PathBuf,
    /// }
    ///
    /// fn main() -> std::process::ExitCode {
    ///     cicada_app::App::new()
    ///         .command("launch", "Run a task file", |args: LaunchArgs, ctx| async move {
    ///             let client = ctx.default_server("http://127.0.0.1:8080").client(Duration::from_secs(30))?;
    ///             anyhow::ensure!(client.health().await?, "the node is not healthy");
    ///             println!("running {}", args.file.display());
    ///             Ok(())
    ///         })
    ///         .run()
    /// }
    /// ```
    pub fn command<C, F, Fut>(mut self, name: impl Into<String>, about: impl Into<String>, run: F) -> Self
    where
        C: clap::Args,
        F: FnOnce(C, CommandContext) -> Fut + Send + 'static,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let name = name.into();
        let command = C::augment_args(clap::Command::new(name.clone())).name(name).about(about.into());
        self.commands.push(HostCommand {
            command,
            run: Box::new(move |matches, context| {
                let args = C::from_arg_matches(matches)?;
                Ok(Box::pin(run(args, context)))
            }),
        });
        self
    }

    /// Builds a runtime, reads the arguments and the environment of the process, and runs the command. For `dev`,
    /// `serve` and `worker` it sets up logging (`tracing` to standard output, filtered by `RUST_LOG`; when it is unset,
    /// blank or does not parse, by the directives of [`Self::log_default`] when they parse and are not blank, else by
    /// `info,sqlx=warn`; with the cap of [`log_filter`] on `bollard`, unless the process has logging already) and stops
    /// the node on SIGTERM or SIGINT; for an operator command or a host command it installs nothing. Returns the exit
    /// code: 0 for success, the help, the version and a node that was stopped, 2 for a command line that cannot be
    /// used, 1 for a command that failed, and the code of a host command's [`Exit`]; an error is printed to standard
    /// error as `error: …`, except that `Exit`. It must not be called inside a runtime.
    pub fn run(self) -> ExitCode {
        match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(runtime) => runtime.block_on(self.run_async()),
            Err(e) => {
                eprintln!("error: cannot start the runtime of tokio: {e}");
                ExitCode::FAILURE
            }
        }
    }

    /// [`Self::run`] on the caller's runtime: for a host whose `main` is async, or whose actors are built with `await`.
    pub async fn run_async(mut self) -> ExitCode {
        self.terminal = std::io::IsTerminal::is_terminal(&std::io::stdout());
        let args: Vec<OsString> = std::env::args_os().collect();
        let shutdown: Pin<Box<dyn Future<Output = ()> + Send>> = if !self.types.is_empty() && node_command(&args) {
            logging::init(self.log_default.as_deref());
            Box::pin(shutdown_signal())
        } else {
            Box::pin(std::future::pending())
        };
        exit_code(self.run_with(args, process_env(), std::io::stdout(), shutdown).await)
    }

    /// The command on the caller's runtime, with everything from outside passed in. `args` starts with the name of the
    /// program, as [`std::env::args_os`] does. `shutdown` stops `dev`, `serve` and `worker`, and is watched from the
    /// moment the command begins; the other commands do not look at it. It never ends the process and sets up no
    /// logging: the help and the version go to `out` and return `Ok`, and `serve` writes `Listening on
    /// http://<address>` there when it takes requests (`dev` adds its store, its types and that it is not for
    /// production); a failed write of that line is logged as a warning and ignored, and `serve` goes on serving.
    // The signature promises a future that is `Send` and `'static`, and the compiler checks it.
    #[allow(clippy::manual_async_fn)]
    pub fn run_with(
        mut self,
        args: Vec<OsString>,
        env: Env,
        out: impl Write + Send + 'static,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> impl Future<Output = Result<(), AppError>> + Send + 'static {
        async move {
            let mut out = out;
            let name = command::program_name(&args);
            let names: Vec<&'static str> = self.types.iter().map(|t| t.name).collect();
            command::check_hosts(&self.commands).map_err(AppError::usage)?;
            let extras = Extras { commands: &self.commands, node_help: self.node_help.as_deref() };
            match command::parse(&args, !names.is_empty(), extras).map_err(AppError::usage)? {
                Parsed::Help(help) => write!(out, "{help}").map_err(|e| AppError::Failed(e.into())),
                Parsed::Version => {
                    let version =
                        self.version.unwrap_or_else(|| concat!("cicada-app ", env!("CARGO_PKG_VERSION")).into());
                    writeln!(out, "{version}").map_err(|e| AppError::Failed(e.into()))
                }
                Parsed::Operator(cli) => operator::run(*cli, &name, !names.is_empty(), &env, &mut out, self.terminal)
                    .await
                    .map_err(AppError::Failed),
                Parsed::Host { index, matches, flags } => {
                    let host = self.commands.swap_remove(index);
                    let context = CommandContext::new(name, env, flags);
                    let run = (host.run)(&matches, context).map_err(|e| AppError::usage(command::usage(&e)))?;
                    run.await.map_err(host_failure)
                }
                Parsed::Dev(args) => {
                    self.check_node_settings()?;
                    self.add_turn_log(None, &Env::new())?;
                    let stop = Stop::watch(shutdown);
                    let folder = std::env::current_dir()
                        .map_err(|e| AppError::Failed(anyhow::anyhow!(e).context("the current folder is not known")))?;
                    let parsed = settings::dev(&args, &folder, &names).map_err(AppError::usage)?;
                    let settings = self.store_settings(parsed, &settings::built_in())?;
                    let http = HttpSide {
                        config: ApiConfig { app_version: self.version.clone(), ..ApiConfig::default() },
                        auth: Auth::Off,
                        allowed_hosts: AllowedHosts::default(),
                        dev: Some(Dev { reset: args.reset }),
                    };
                    node::serve(self.into_parts(), settings, http, &mut out, stop).await
                }
                Parsed::Serve(args) => {
                    self.check_node_settings()?;
                    self.add_turn_log(args.node.turn_log, &env)?;
                    let stop = Stop::watch(shutdown);
                    let parsed = settings::parse(Kind::Serve, &args.node, args.listen, &env, &names)
                        .map_err(|e| or_dev(AppError::usage(e), &name))?;
                    let config = settings::api(args.max_body, &env).map_err(AppError::usage)?;
                    let config = ApiConfig { app_version: self.version.clone(), ..config };
                    let allowed_hosts = settings::allowed_hosts(args.allowed_hosts, &env).map_err(AppError::usage)?;
                    let auth = settings::auth(
                        self.tokens.take(),
                        self.host_auth,
                        args.no_auth,
                        self.auth_help.as_deref(),
                        &env,
                    )
                    .map_err(|e| or_dev(e, &name))?;
                    let settings = self.store_settings(parsed, &settings::built_in())?;
                    let http = HttpSide { config, auth, allowed_hosts, dev: None };
                    node::serve(self.into_parts(), settings, http, &mut out, stop).await
                }
                Parsed::Worker(args) => {
                    self.check_node_settings()?;
                    self.add_turn_log(args.node.turn_log, &env)?;
                    let stop = Stop::watch(shutdown);
                    match settings::worker_mode(&args, &env).map_err(AppError::usage)? {
                        WorkerMode::Store => {
                            let parsed = settings::parse(Kind::Worker, &args.node, None, &env, &names)
                                .map_err(AppError::usage)?;
                            let settings = self.store_settings(parsed, &settings::built_in())?;
                            node::worker(self.into_parts(), settings, stop).await
                        }
                        WorkerMode::Http => {
                            let parsed = settings::parse_http(&args.node, &env, &names).map_err(AppError::usage)?;
                            let target = settings::http_target(&args, &env, &name).map_err(AppError::Failed)?;
                            let client = target.worker_client().map_err(AppError::Failed)?;
                            let config = self.take_node_config(&parsed.types)?;
                            let mut settings = parsed.apply(config);
                            // For display, so a version that is too long for the list of workers is cut.
                            let version: String = self.version.iter().flat_map(|v| v.chars()).take(100).collect();
                            settings.worker.app_version = (!version.trim().is_empty()).then_some(version);
                            let source = Arc::new(client.clone());
                            let api_of: node::ApiOf =
                                Box::new(move |worker| Arc::new(cicada_client::HttpActorApi::new(client, worker)));
                            node::http_worker(self.into_parts(), settings, source, api_of, stop).await
                        }
                    }
                }
            }
        }
    }

    /// Puts the turn log before the host's observers, so that a span one of these sets wins, unless it is turned off.
    fn add_turn_log(&mut self, flag: Option<bool>, env: &Env) -> Result<(), AppError> {
        if settings::turn_log(flag, env, self.quiet_turns).map_err(AppError::usage)? {
            self.observers.insert(0, Arc::new(TurnLog));
        }
        Ok(())
    }

    /// Checks the selected store before applying the host's config.
    fn store_settings(&mut self, parsed: ParsedSettings, built: &[settings::Backend]) -> Result<Settings, AppError> {
        settings::check_built_in(&parsed.store, built).map_err(|e| AppError::Failed(anyhow::anyhow!(e)))?;
        let config = self.take_node_config(&parsed.types)?;
        Ok(parsed.apply(config))
    }

    /// Takes the host's config, calling its hook once for the selected types when given.
    fn take_node_config(&mut self, types: &[&'static str]) -> Result<Option<NodeConfig>, AppError> {
        match self.node_config.take() {
            Some(NodeConfigSource::Fixed(config)) => Ok(Some(config)),
            Some(NodeConfigSource::ForTypes(f)) => f(types).map(Some).map_err(AppError::Failed),
            None => Ok(None),
        }
    }

    /// Refuses two tasks with one name, a projection with a source that no [`Self::host`] names and that is not
    /// external, and directives of [`Self::log_default`] that do not parse.
    fn check_node_settings(&self) -> Result<(), AppError> {
        for (at, task) in self.tasks.iter().enumerate() {
            if self.tasks[..at].iter().any(|t| t.name == task.name) {
                return Err(AppError::usage(format!("two tasks named {}", task.name)));
            }
        }
        for projection in &self.projections {
            if let Some(source) = projection.sources.iter().find(|s| !self.types.iter().any(|t| t.name == s.as_str())) {
                return Err(AppError::usage(format!(
                    "projection {}: its source {source} is a type that no App::host names",
                    projection.name
                )));
            }
        }
        match &self.log_default {
            Some(directives) => logging::check_host_directives(directives).map_err(AppError::usage),
            None => Ok(()),
        }
    }

    fn into_parts(self) -> Parts {
        Parts {
            types: self.types,
            projections: self.projections,
            observers: self.observers,
            routes: self.routes,
            http: self.http,
            on_start: self.on_start,
            tasks: self.tasks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_store_feature_skips_the_node_config_hook() {
        let mut app = App::new().node_config_for(|_| panic!("the store is unavailable in this build"));
        let env = Env::from([("CICADA_STORE".into(), "sqlite:actors.db".into())]);
        let parsed = settings::parse(Kind::Serve, &settings::NodeArgs::default(), None, &env, &["counter"]).unwrap();
        let error = app.store_settings(parsed, &[settings::Backend::Postgres]).unwrap_err();
        assert_eq!(error.exit_code(), 1);
        assert!(error.to_string().contains("this binary was built without SQLite"), "{error}");
    }

    /// app, Scenarios: A host command exits with its own code. Through a context. Deeper in the chain. Code zero.
    #[test]
    fn run_prints_no_error_line_for_a_host_command_s_exit_only() {
        assert_eq!(error_line(&host_failure(Exit(3).into())), None);
        assert_eq!(host_failure(Exit(3).into()).exit_code(), 3);
        assert_eq!(error_line(&host_failure(Exit(0).into())), None);
        assert_eq!(host_failure(Exit(0).into()).exit_code(), 0);
        let wrapped = host_failure(anyhow::Error::from(Exit(3)).context("the run failed"));
        assert_eq!(error_line(&wrapped).as_deref(), Some("error: the run failed: exit code 3"));
        assert_eq!(wrapped.exit_code(), 1);
        let ordinary = AppError::Failed(Exit(4).into());
        assert_eq!(error_line(&ordinary).as_deref(), Some("error: exit code 4"), "not from a host command");
        assert_eq!(ordinary.exit_code(), 1);
        assert_eq!(error_line(&AppError::Usage("bad".into())).as_deref(), Some("error: bad"));
    }

    /// A server's answer may repeat stored text: the error line shows its control characters escaped, and keeps its
    /// line breaks.
    #[test]
    fn the_error_line_escapes_control_characters_and_keeps_its_lines() {
        let error = AppError::Failed(anyhow::anyhow!("message m\u{1b}[2J not found\r\n\n  tip"));
        assert_eq!(error_line(&error).as_deref(), Some("error: message m\\u{1b}[2J not found\\r\n\n  tip"));
    }
}

/// True when `args` (the name of the program first) name `dev`, `serve` or `worker`, read as the command line reads
/// them: false for `--context serve get actors`, for `serve --help`, for a host command of [`App::command`] and for a
/// command line that cannot be used. A host asks it before it builds what only a node needs, such as an exporter of
/// telemetry.
pub fn node_command(args: &[OsString]) -> bool {
    matches!(command::parse(args, true, Extras::default()), Ok(Parsed::Dev(_) | Parsed::Serve(_) | Parsed::Worker(_)))
}

/// What a node command runs on, from [`node_store`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeStore {
    /// A SQLite file, as always for `dev`: the command is the only node.
    Sqlite,
    /// PostgreSQL, which other nodes can share.
    Postgres,
    /// No store: a `worker` that runs through the HTTP API of a server.
    Server,
}

/// What `dev`, `serve` or `worker` of `args` (the name of the program first) and the variables `env` runs on, read as
/// [`App`] reads them; `None` for any other command, and for a command line or a store that cannot be used, which `App`
/// refuses with a reason. A host asks it before it builds what depends on it, such as a folder that a worker on
/// another machine cannot share.
///
/// ```
/// use cicada_app::{Env, NodeStore, node_store};
///
/// let args = |line: &str| line.split(' ').map(Into::into).collect::<Vec<_>>();
/// let env = Env::from([("CICADA_STORE".into(), "postgres://db/app".into())]);
/// assert_eq!(node_store(&args("myapp serve"), &env), Some(NodeStore::Postgres));
/// assert_eq!(node_store(&args("myapp worker --server http://node:8080"), &env), Some(NodeStore::Server));
/// assert_eq!(node_store(&args("myapp dev"), &env), Some(NodeStore::Sqlite));
/// assert_eq!(node_store(&args("myapp get actors"), &env), None);
/// ```
pub fn node_store(args: &[OsString], env: &Env) -> Option<NodeStore> {
    let flag = match command::parse(args, true, Extras::default()) {
        Ok(Parsed::Dev(_)) => return Some(NodeStore::Sqlite),
        Ok(Parsed::Serve(args)) => args.node.store,
        Ok(Parsed::Worker(args)) => match settings::worker_mode(&args, env).ok()? {
            WorkerMode::Http => return Some(NodeStore::Server),
            WorkerMode::Store => args.node.store,
        },
        _ => return None,
    };
    let store = flag.as_deref().or_else(|| settings::variable(env, "CICADA_STORE"))?;
    Some(match settings::StoreSpec::parse(store).ok()?.backend() {
        settings::Backend::Sqlite => NodeStore::Sqlite,
        settings::Backend::Postgres => NodeStore::Postgres,
    })
}

/// The types that `serve` or `worker` of `args` (the name of the program first) and the variables `env` names, as
/// written: from `--types`, else from `CICADA_TYPES`. `None` when neither does, and for any other command. A host asks
/// it to say why a name is not one of its types.
///
/// ```
/// use cicada_app::{Env, node_types};
///
/// let args = |line: &str| line.split(' ').map(Into::into).collect::<Vec<_>>();
/// let env = Env::from([("CICADA_TYPES".into(), "order".into())]);
/// assert_eq!(node_types(&args("myapp serve --types order,invoice"), &env).as_deref(), Some("order,invoice"));
/// assert_eq!(node_types(&args("myapp worker"), &env).as_deref(), Some("order"));
/// assert_eq!(node_types(&args("myapp dev"), &env), None);
/// ```
pub fn node_types(args: &[OsString], env: &Env) -> Option<String> {
    let types = match command::parse(args, true, Extras::default()).ok()? {
        Parsed::Serve(args) => args.node.types,
        Parsed::Worker(args) => args.node.types,
        _ => return None,
    };
    types.or_else(|| settings::variable(env, "CICADA_TYPES").map(str::to_owned))
}

/// Why a command did not succeed.
#[derive(Debug)]
pub enum AppError {
    /// The command line cannot be used: exit code 2. In the usage errors of `run_with`, the password of an address the
    /// message quotes is hidden (`scheme://user:***@host`), also one with a raw `'`, and each of adjacent addresses
    /// separately. It leaves alone a password with a raw `/`, `#`, `?`, `"`, `` ` `` or a space, an authority without
    /// `@`, an address without `//` (`postgres:u:pw@h`) and the libpq form (`host=h password=…`).
    Usage(String),
    /// The command failed: exit code 1, or the code of an [`Exit`] that a host command of [`App::command`] returned.
    Failed(anyhow::Error),
}

impl AppError {
    /// A command line that cannot be used, quoting what the user gave: a flag, a variable or an argument that may be an
    /// address with a password, which is hidden.
    fn usage(message: String) -> Self {
        Self::Usage(command::hide_passwords(&message))
    }

    /// 2 for [`Self::Usage`]; for [`Self::Failed`], the code of an [`Exit`] that a host command returned, else 1.
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) => 2,
            Self::Failed(error) => error.downcast_ref::<HostExit>().map_or(1, |exit| exit.0),
        }
    }
}

/// The error of a host command of [`App::command`] that ends the binary with its code and prints nothing:
/// `return Err(Exit(1).into())` or `Err(Exit(1))?`, after the command has written its outcome to standard output, for
/// example. [`App::run`] and [`App::run_async`] return the code as their exit code without an `error:` line, and
/// [`App::run_with`] gives `Err(AppError::Failed(_))` whose [`AppError::exit_code`] is the code. A code of 0 is allowed;
/// 2 means a usage error elsewhere, but is the host's choice.
///
/// It counts only as the outermost error itself, for host commands only. Under `.context(…)`, in the `source()` of an
/// error of the host's, wrapped by `anyhow::Error::msg` or boxed, it is an ordinary error: `error: …` with every
/// message, exit code 1. An `Exit` from a start hook, the function of [`App::tokens_with`] or of
/// [`App::node_config_for`] is an ordinary error too (`error: exit code 4`, exit code 1), and one from a task of
/// [`App::task`] is handled as any other error of a task. Built-in commands never give one.
///
/// ```no_run
/// #[derive(clap::Args)]
/// struct LaunchArgs {}
///
/// fn main() -> std::process::ExitCode {
///     cicada_app::App::new()
///         .command("launch", "Run a task file", |_: LaunchArgs, _ctx| async move {
///             println!("the run failed");
///             Err(cicada_app::Exit(1).into())
///         })
///         .run()
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exit(pub u8);

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exit code {}", self.0)
    }
}

impl std::error::Error for Exit {}

/// The marker of a host command's [`Exit`] in [`AppError::Failed`]: only the host command path of `run_with` makes it.
#[derive(Debug)]
struct HostExit(u8);

impl fmt::Display for HostExit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "exit code {}", self.0)
    }
}

impl std::error::Error for HostExit {}

/// The failure of a host command: its [`Exit`] as a [`HostExit`] when that is the outermost error itself, which
/// `anyhow::Error::downcast_ref` would also find under a context; any other error as it is.
fn host_failure(error: anyhow::Error) -> AppError {
    match error.chain().next().and_then(|outer| outer.downcast_ref::<Exit>()) {
        Some(&Exit(code)) => AppError::Failed(HostExit(code).into()),
        None => AppError::Failed(error),
    }
}

impl fmt::Display for AppError {
    /// The message, with each cause of a failure that it does not already hold.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => f.write_str(message),
            Self::Failed(error) => f.write_str(&operator::error_text(error)),
        }
    }
}

impl std::error::Error for AppError {}

/// `error` of `serve`; one that says what `serve` needs, a store or auth, also names `dev` of the binary `name`.
fn or_dev(error: AppError, name: &str) -> AppError {
    match error {
        AppError::Usage(text) if text.starts_with(settings::SERVE_NEEDS) => {
            AppError::Usage(format!("{text}; on your own machine, `{name} dev` needs neither a store nor auth"))
        }
        error => error,
    }
}

/// The variables of the process, without those whose name or value is not UTF-8.
fn process_env() -> Env {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// The exit code of `result`; an error is printed to standard error first, unless it is a host command's [`Exit`].
fn exit_code(result: Result<(), AppError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if let Some(line) = error_line(&e) {
                eprintln!("{line}");
            }
            ExitCode::from(e.exit_code())
        }
    }
}

/// What [`App::run`] prints to standard error for `error`: nothing for a host command's [`Exit`], else `error: …`,
/// with the control characters of the text escaped but for its line breaks and tabs: it may repeat stored text.
fn error_line(error: &AppError) -> Option<String> {
    match error {
        AppError::Failed(failure) if failure.downcast_ref::<HostExit>().is_some() => None,
        _ => Some(format!("error: {}", output::escaped_lines(&error.to_string()))),
    }
}

/// Completes on SIGTERM (`docker stop`, Kubernetes) or SIGINT (Ctrl-C). The handlers are installed at once, so that
/// neither signal ends the process from here on; a second signal changes nothing.
fn shutdown_signal() -> impl Future<Output = ()> + Send + 'static {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let watch = |kind: SignalKind, name: &'static str| {
            let installed = signal(kind);
            async move {
                match installed {
                    Ok(mut signal) => {
                        signal.recv().await;
                        tracing::info!("{name} received; stopping");
                    }
                    Err(e) => {
                        tracing::warn!("Cannot watch {name}: {e}");
                        std::future::pending::<()>().await;
                    }
                }
            }
        };
        let terminate = watch(SignalKind::terminate(), "SIGTERM");
        let interrupt = watch(SignalKind::interrupt(), "SIGINT");
        async move {
            tokio::select! {
                () = terminate => {}
                () = interrupt => {}
            }
        }
    }
    #[cfg(not(unix))]
    async {
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!("Ctrl-C received; stopping");
        } else {
            std::future::pending::<()>().await;
        }
    }
}
