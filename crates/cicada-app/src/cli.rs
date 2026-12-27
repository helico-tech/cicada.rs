//! The operator commands: kubectl-style, verb first. [`crate::command`] adds `dev`, `serve` and `worker` for a binary
//! that hosts types.

use std::collections::BTreeMap;
use std::path::PathBuf;

use cicada::address::TypeName;
use cicada::api::containers::ContainerJobStatus;
use cicada::api::flows::FlowRunStatus;
use cicada::runtime::BULK_LIMIT;
use cicada::runtime::limits::{MAX_LABEL_VALUE_LENGTH, MAX_LABELS};
use cicada::store::{MessageId, NodeId, OutcomeStatus};
use cicada::time::{Timestamp, parse_duration, parse_instant};
use cicada::{ActorAddress, WatchTarget};
use clap::builder::NonEmptyStringValueParser;
use clap::error::ErrorKind;
use clap::{ArgGroup, Args, Parser, Subcommand};

use crate::output::Format;

/// Talk to a Cicada node over its HTTP API.
#[derive(Debug, Parser)]
#[command(name = "cicada", version, propagate_version = true)]
pub struct Cli {
    /// The context of the config file to use.
    #[arg(long, global = true, help_heading = "Global options")]
    pub context: Option<String>,
    /// Base URL of the API; wins over CICADA_SERVER and the context. Without any of them the operator commands use
    /// http://127.0.0.1:8080, and send it no CICADA_TOKEN.
    #[arg(long, global = true, help_heading = "Global options")]
    pub server: Option<String>,
    /// Bearer token; wins over CICADA_TOKEN and the context.
    #[arg(long, global = true, help_heading = "Global options")]
    pub token: Option<String>,
    /// Output format (`describe` defaults to yaml).
    #[arg(short, long, global = true, value_enum, help_heading = "Global options")]
    pub output: Option<Format>,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// The commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// List or show resources.
    #[command(subcommand)]
    Get(Get),
    /// Show one resource in full.
    #[command(subcommand)]
    Describe(Describe),
    /// Create an actor or a watch.
    #[command(subcommand)]
    Create(Create),
    /// Delete an actor, many actors, a type registration, a projection or a watch.
    #[command(subcommand)]
    Delete(Delete),
    /// Send a message to an actor.
    Send(SendArgs),
    /// Start a flow run; one that exists goes on as it is, and the input is not used.
    ///
    /// This and the other commands of flow runs need a server with the flow routes: its app calls
    /// `App::routes(cicada::actors::flow_routes)`.
    Run {
        /// The run, `type/key`: the flow's type name and a key of your choice.
        #[arg(value_parser = address)]
        run: ActorAddress,
        /// The input as JSON, which must match the flow's contract.
        #[arg(long, value_parser = json, default_value = "null")]
        input: serde_json::Value,
        /// Give the run the label `name=value`, split at the first `=`; repeat it for more, at most 16 and each name
        /// once. `get runs --label` finds it by them. The labels are fixed: a run that exists keeps its own.
        #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
        labels: Vec<(String, String)>,
        /// How long to wait for the end.
        #[command(flatten)]
        wait: RunWait,
    },
    /// Send a flow run a signal.
    #[command(subcommand)]
    Signal(Signal),
    /// Print the log of a container job: every line so far, or the last ones, and with `-f` each new one.
    ///
    /// The server reads the log from the running container, from its output store, or from the tail kept in the job's
    /// end. Lines go to standard output as the container wrote them, stdout and stderr together, `-o wide` puts the
    /// time and the stream before each, and `-o json` gives one object per line. On a terminal control characters are
    /// escaped, but for tabs and colours. What can be missing is told on standard error.
    Logs {
        /// The job, `type/key`, such as `cicada.container/build-42`.
        #[arg(value_parser = address)]
        job: ActorAddress,
        /// Print each new line until the job has ended. A lost connection is opened again after the last line.
        #[arg(short, long)]
        follow: bool,
        /// Start this many lines before the end, 1 to 1000.
        #[arg(long, value_name = "LINES", value_parser = clap::value_parser!(u32).range(1..=1000))]
        tail: Option<u32>,
    },
    /// Save a stored file of a container job, such as a report or the patch of an agent. `get files` lists them.
    ///
    /// The file appears under its name only when it is whole. It never replaces one that is there without `--force`,
    /// and does not get the permissions that it had in the container. Ctrl-C leaves nothing of it behind.
    Download {
        /// The job, `type/key`, such as `ci.build/main`.
        #[arg(value_parser = address)]
        job: ActorAddress,
        /// The path of the file in the container, such as `/out/report.html`.
        path: String,
        /// Save it here: a file, or a folder that exists, which keeps the name. `-` writes the contents to standard
        /// output. Without this it goes into the current folder under its own name.
        #[arg(long, value_name = "FILE")]
        to: Option<PathBuf>,
        /// Replace a file that is there.
        #[arg(long)]
        force: bool,
    },
    /// Cancel a message, messages, a running turn, or a flow run.
    #[command(subcommand)]
    Cancel(Cancel),
    /// Send failed or cancelled messages again, or run a failed flow run again.
    #[command(subcommand)]
    Retry(Retry),
    /// Mark failures as seen that nobody will retry, so that they leave the open failures. Nothing is deleted.
    #[command(subcommand)]
    Dismiss(Dismiss),
    /// Make a pending message due now.
    DeliverNow {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// Pause an actor's mailbox, those of many actors, or a whole type: messages queue up, no turn starts.
    Pause(Paused),
    /// Resume a paused actor, many paused actors, or a paused type.
    Resume(Paused),
    /// Replace the state of an actor, to repair it.
    #[command(subcommand)]
    Replace(Replace),
    /// Give outcome `purged` to every pending message of an actor.
    Purge {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// Count actors, running turns, pending messages and failures under a prefix, per type and in total.
    ///
    /// The last row, of type `*`, is the total. PAUSED counts paused actors, DUE the pending messages whose delivery
    /// time has come, and OPEN the failures that were neither retried nor dismissed. A type that is no longer
    /// registered has a row while it has failures.
    Stats {
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
    },
    /// Whether the node runs and its store answers.
    Health,
    /// Read and change the config file.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Browse and act in a terminal UI.
    #[cfg(feature = "tui")]
    Tui,
}

/// The `--wait` of the commands of flow runs.
#[derive(Debug, Clone, Copy, Args)]
pub struct RunWait {
    /// Wait until the run has ended and print its output, for at most this long, e.g. 5m or PT5M; 30s without a value.
    /// Exits 1 when the run fails, is cancelled or has not ended in time.
    #[arg(
        long,
        value_name = "DURATION",
        value_parser = crate::settings::duration,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "30s"
    )]
    pub wait: Option<std::time::Duration>,
}

/// `signal` targets.
#[derive(Debug, Subcommand)]
pub enum Signal {
    /// Send a flow run a signal, which it keeps until it waits for one of that name.
    Run {
        /// The run, `type/key`.
        #[arg(value_parser = address)]
        run: ActorAddress,
        /// The name that the flow waits for.
        name: String,
        /// The value as JSON.
        #[arg(long, value_parser = json, default_value = "null")]
        value: serde_json::Value,
    },
}

/// Paging of a listing.
#[derive(Debug, Clone, Copy, Args)]
pub struct Page {
    /// Items per page (1..1000).
    #[arg(long, default_value_t = 100)]
    pub limit: usize,
    /// Follow the cursor to the last page.
    #[arg(long)]
    pub all: bool,
}

/// `get` resources.
#[derive(Debug, Subcommand)]
pub enum Get {
    /// Actor addresses under a prefix.
    Actors {
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Only actors with the label `name=value`, split at the first `=`; repeat it for more, all of which must
        /// match, at most 16 and each name once. Needs a server of 0.34.0 or later: an older one ignores the filter,
        /// and the command fails rather than list every actor.
        #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
        labels: Vec<(String, String)>,
        /// Only paused actors, or with `--paused=false` only those that are not. A server that does not know the filter
        /// ignores it, and the command fails rather than list every actor.
        #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "true")]
        paused: Option<bool>,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// One actor.
    Actor {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// One flow run: its status, its steps, and why it does not go on when it is stuck. `get runs` lists runs.
    ///
    /// The step that runs now is not among the steps: it is listed once it ended. A stuck run will not go on by itself,
    /// as the message of its next turn is gone; `retry run` moves it on.
    Run {
        /// The run, `type/key`.
        #[arg(value_parser = address)]
        run: ActorAddress,
        /// How long to wait for the end.
        #[command(flatten)]
        wait: RunWait,
    },
    /// The runs of every flow, newest first by their start.
    ///
    /// Each filter narrows the list, and a run must match all of them. While the server still builds the list, after an
    /// upgrade or its first start, a line on standard error says that runs may be missing.
    Runs {
        /// Only runs of this flow type; repeat it for more: a run of any of them.
        #[arg(long = "type", value_name = "TYPE", value_parser = type_name)]
        types: Vec<TypeName>,
        /// Only runs of this status: running, cancelling, done, cancelled or failed; repeat it for more.
        #[arg(long = "status", value_name = "STATUS", value_parser = run_status)]
        statuses: Vec<FlowRunStatus>,
        /// Only stuck runs: those that have not ended and will not go on by themselves. `retry run` moves one on.
        #[arg(long, conflicts_with_all = ["ended_since", "ended_until"])]
        stuck: bool,
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Only runs with the label `name=value`, split at the first `=`; repeat it for more, all of which must match,
        /// at most 16 and each name once.
        #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
        labels: Vec<(String, String)>,
        /// Only runs that a turn of this actor created as children, `type/key`.
        #[arg(long, value_parser = address)]
        parent: Option<ActorAddress>,
        /// Only runs that started from this instant on (ISO-8601).
        #[arg(long, value_parser = instant)]
        started_since: Option<Timestamp>,
        /// Only runs that started before this instant (ISO-8601).
        #[arg(long, value_parser = instant)]
        started_until: Option<Timestamp>,
        /// Only runs that ended from this instant on (ISO-8601), also those that started long before it.
        #[arg(long, value_parser = instant)]
        ended_since: Option<Timestamp>,
        /// Only runs that ended before this instant (ISO-8601).
        #[arg(long, value_parser = instant)]
        ended_until: Option<Timestamp>,
        /// The oldest first, instead of the newest.
        #[arg(long)]
        asc: bool,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// One container job: its status, its end and where the server reads its log. `get containers` lists jobs.
    ///
    /// It does not show the job's request, as its environment can hold tokens; `get actor` has it. The reason of the
    /// end can quote a part of it, such as the image.
    Container {
        /// The job, `type/key`, such as `cicada.container/build-42`.
        #[arg(value_parser = address)]
        job: ActorAddress,
    },
    /// The container jobs of every type, newest first by their creation.
    ///
    /// Each filter narrows the list, and a job must match all of them. While the server still builds the list, after an
    /// upgrade or its first start, a line on standard error says that jobs may be missing.
    Containers {
        /// Only jobs of this type; repeat it for more: a job of any of them.
        #[arg(long = "type", value_name = "TYPE", value_parser = type_name)]
        types: Vec<TypeName>,
        /// Only jobs of this status: new, starting, running, collecting, succeeded, failed, timedOut or stopped; repeat
        /// it for more.
        #[arg(long = "status", value_name = "STATUS", value_parser = container_status)]
        statuses: Vec<ContainerJobStatus>,
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Only jobs with the label `name=value`, split at the first `=`; repeat it for more, all of which must match,
        /// at most 16 and each name once.
        #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
        labels: Vec<(String, String)>,
        /// Only jobs that were created from this instant on (ISO-8601).
        #[arg(long, value_parser = instant)]
        created_since: Option<Timestamp>,
        /// Only jobs that were created before this instant (ISO-8601).
        #[arg(long, value_parser = instant)]
        created_until: Option<Timestamp>,
        /// The oldest first, instead of the newest.
        #[arg(long)]
        asc: bool,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// The files that a container job left in the server's output store, by path. `download` saves one.
    ///
    /// They are stored when the container ends, and stay when the job's actor is gone. MODE is in octal, as in `chmod`.
    /// A line on standard error says why the list is empty or can still grow.
    Files {
        /// The job, `type/key`, such as `ci.build/main`.
        #[arg(value_parser = address)]
        job: ActorAddress,
    },
    /// The direct children of one actor, in address order: the actors its turns created as children.
    Children {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// One actor and every actor under it, as a tree.
    ///
    /// A line per actor, children in address order, each with the labels whose value differs from its parent's (the
    /// first line: all its labels). `-o json` and `-o yaml` give one nested object with every label of each actor.
    Tree {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
        /// The most actors to read, in all; the walk stops there and its last line says so.
        #[arg(long, default_value_t = 500, value_parser = clap::value_parser!(u32).range(1..))]
        max: u32,
        /// Start at the top: follow the actor's parents up first (at most 64), read its branch before its siblings,
        /// and mark it with ◀ (`given: true` in JSON).
        #[arg(long)]
        root: bool,
    },
    /// The pending messages of one actor, in delivery order.
    Mailbox {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// The pending messages of every actor under a prefix.
    Messages {
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Only messages of this type.
        #[arg(long = "type", value_name = "TYPE")]
        message_type: Option<String>,
        /// Only messages with this correlation id.
        #[arg(long)]
        correlation_id: Option<String>,
        /// Only the next message of each actor, when it is due while no turn runs and the actor is not paused, the
        /// longest overdue first.
        #[arg(long)]
        overdue: bool,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// One message: pending, running or finished.
    Message {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// The messages sent by the turn that handled a message.
    Caused {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// Finished messages.
    Outcomes {
        /// Only this status: done, failed, cancelled or purged.
        #[arg(long, value_parser = outcome_status)]
        status: Option<OutcomeStatus>,
        /// Only those of this actor, `type/key`. A prefix also takes longer addresses: `order/71` for `order/7`.
        #[arg(long, value_parser = address, conflicts_with = "prefix")]
        address: Option<ActorAddress>,
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Only outcomes from this instant on (ISO-8601).
        #[arg(long, value_parser = instant)]
        since: Option<Timestamp>,
        /// Only outcomes from before this instant (ISO-8601).
        #[arg(long, value_parser = instant)]
        until: Option<Timestamp>,
        /// `false` for only those that were neither retried nor dismissed, `true` for only the others. The open
        /// failures are `--status failed --handled false`.
        #[arg(long, value_name = "BOOL")]
        handled: Option<bool>,
        /// Only messages of this type.
        #[arg(long = "type", value_name = "TYPE")]
        message_type: Option<String>,
        /// Only those with this text in their error, upper and lower case told apart.
        #[arg(long, value_name = "TEXT")]
        error_contains: Option<String>,
        /// Only messages whose turn ran on the node or worker with this id. One that failed at the claim limit names
        /// none.
        #[arg(long, value_parser = node_id)]
        node: Option<NodeId>,
        /// Only messages with this correlation id.
        #[arg(long)]
        correlation_id: Option<String>,
        /// The newest first, instead of the oldest.
        #[arg(long)]
        desc: bool,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// The turns running now.
    Turns {
        /// Only turns of the node or worker with this id.
        #[arg(long, value_parser = node_id)]
        node: Option<NodeId>,
        /// Address prefix.
        #[arg(long, default_value = "")]
        prefix: String,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// The turn running now on one actor.
    Turn {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// Every node.
    Nodes,
    /// One node.
    Node {
        /// The node id.
        #[arg(value_parser = node_id)]
        id: NodeId,
    },
    /// Every worker over HTTP, also one that finds no work.
    ///
    /// A worker is listed from its first request for work until a day after its last one. Its status is `alive`,
    /// `suspect` 30 seconds after its last request and `dead` after 2 minutes; one that runs a turn is `alive`.
    /// What a worker says about itself is its label and its host name; `-o wide` adds its runtime, its versions and its
    /// concurrency.
    Workers,
    /// One worker over HTTP with its running turns.
    Worker {
        /// The worker id.
        #[arg(value_parser = node_id)]
        id: NodeId,
    },
    /// Every registered type.
    Types,
    /// One registered type.
    Type {
        /// The type name.
        #[arg(value_parser = type_name)]
        name: TypeName,
    },
    /// The projections the server declares, with their state on that server.
    ///
    /// When the store also holds projections that the server does not declare, a line on standard error says how many.
    Projections {
        /// The projections that are stored and that this server does not declare, with their versions and when each was
        /// first stored. `delete projection` removes one; first check that no other node declares it.
        #[arg(long)]
        undeclared: bool,
    },
    /// The rows of one projection, in its order: `ord`, then source and key.
    ///
    /// A row is printed as one line of JSON; `-o json` gives the items with their rows. A page of a version that is
    /// still being built adds a line on standard error. With `--all`, a newer version completing between two pages
    /// fails the command: run it again.
    Rows {
        /// The projection's name.
        #[arg(value_parser = projection_name)]
        name: String,
        /// Only rows whose field is the value, `FIELD=VALUE` split at the first `=`; repeat it for more, all of which
        /// must match, each field once. The field must be one of the projection's filters.
        #[arg(long = "filter", value_name = "FIELD=VALUE", value_parser = pair)]
        filters: Vec<(String, String)>,
        /// The rows in the reverse order.
        #[arg(long)]
        desc: bool,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
    /// The stored watches, in the order of target and watcher.
    Watches {
        /// Only the watches of this watcher, `type/key`.
        #[arg(long, value_parser = address)]
        watcher: Option<ActorAddress>,
        /// Only the watches stored with exactly this target: an address, a type prefix or `*`.
        #[arg(long, value_parser = watch_target)]
        target: Option<WatchTarget>,
        /// Paging.
        #[command(flatten)]
        page: Page,
    },
}

/// The pair that names a watch.
#[derive(Debug, Args)]
pub struct WatchArgs {
    /// What is watched: an address `type/key`, a type prefix (`billing` matches `billing.invoices`), or `*`.
    #[arg(long, value_parser = watch_target)]
    pub target: WatchTarget,
    /// The actor that is told, `type/key`.
    #[arg(long, value_parser = address)]
    pub watcher: ActorAddress,
}

/// `describe` resources.
#[derive(Debug, Subcommand)]
pub enum Describe {
    /// One actor with its state.
    Actor {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// One message with its envelope.
    Message {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// One node with its running turns.
    Node {
        /// The node id.
        #[arg(value_parser = node_id)]
        id: NodeId,
    },
    /// One type with its JSON Schemas.
    Type {
        /// The type name.
        #[arg(value_parser = type_name)]
        name: TypeName,
    },
}

/// `create` resources.
#[derive(Debug, Subcommand)]
pub enum Create {
    /// Create an actor; an existing one is left untouched.
    Actor {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
        /// Initial state as JSON; `'{}'` for a type that keeps no data.
        #[arg(long, value_parser = json)]
        state: serde_json::Value,
        /// Pin the actor to the node or worker with this id: only it runs the actor's turns, and its messages wait
        /// while no executor with that id polls the type. An existing actor keeps its own pin.
        #[arg(long, value_name = "ID", value_parser = pin)]
        pinned_to: Option<NodeId>,
        /// Give the actor the label `name=value`, split at the first `=`; repeat it for more, at most 16 and each name
        /// once. A name matches `[a-z][a-z0-9._-]*`, at most 100 characters; a value has 1 to 100 characters and no
        /// control character. The labels are fixed: an existing actor keeps its own.
        #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
        labels: Vec<(String, String)>,
    },
    /// Set a watch: the watcher is told when a message to the target fails, and when a watched actor goes away. The
    /// watcher must exist and declare the messages Failed and Stopped; setting a watch again changes nothing.
    Watch(WatchArgs),
}

/// `delete` resources.
#[derive(Debug, Subcommand)]
pub enum Delete {
    /// Delete an actor and every descendant (its children, theirs, and so on), and purge their mailboxes.
    Actor {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// Delete many actors, each with every descendant, and purge their mailboxes: at most 1000 per call and for at most 5
    /// seconds.
    ///
    /// It says how many it takes and asks first; a yes deletes those. An actor that was created since stays, unless it
    /// is below one of them or was created again under the address of one. `--yes` skips the question. Descendants go
    /// too when they do not pass the filter, and the question does not count those. Run it again as long as it says
    /// that more remain. `get actors` with the same filter lists them. To empty a type before `delete type NAME`, take
    /// the prefix `NAME/`.
    Actors {
        /// Which ones.
        #[command(flatten)]
        which: Actors,
        /// Delete them without a question. Needed where no terminal can answer, as in a script.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Remove a type's registration; refused while actors of the type exist, which `delete actors` removes.
    Type {
        /// The type name.
        #[arg(value_parser = type_name)]
        name: TypeName,
    },
    /// Remove every stored version of a projection, with its rows; refused while the server declares it.
    ///
    /// Another node that still declares the projection builds it again within a minute: remove it once every node runs
    /// without it.
    Projection {
        /// The projection's name.
        #[arg(value_parser = projection_name)]
        name: String,
    },
    /// Remove a watch.
    Watch(WatchArgs),
}

/// `send` arguments.
#[derive(Debug, Args)]
pub struct SendArgs {
    /// The target actor, `type/key`.
    #[arg(value_parser = address)]
    pub actor: ActorAddress,
    /// The message type name.
    #[arg(long = "type")]
    pub message_type: String,
    /// The payload as JSON.
    #[arg(long, value_parser = json, default_value = "{}")]
    pub payload: serde_json::Value,
    /// The message id (dedup key); a fresh one when absent.
    #[arg(long, value_parser = message_id)]
    pub id: Option<MessageId>,
    /// Due after this duration, e.g. 5s or PT5S.
    #[arg(long, value_parser = duration, conflicts_with = "at")]
    pub delay: Option<std::time::Duration>,
    /// Due at this ISO-8601 instant.
    #[arg(long, value_parser = instant)]
    pub at: Option<Timestamp>,
    /// Correlation id, passed through.
    #[arg(long)]
    pub correlation_id: Option<String>,
    /// A header `name=value`, passed through; repeatable.
    #[arg(long = "header", value_parser = pair)]
    pub headers: Vec<(String, String)>,
    /// Create the actor with this state as JSON when it does not exist, `{}` without a value, also when its type has
    /// `create_on_send`. An existing actor is left untouched.
    #[arg(
        long,
        value_name = "STATE",
        value_parser = json,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "{}"
    )]
    pub create: Option<serde_json::Value>,
    /// Wait until the message is handled and print its outcome, for at most this long, e.g. 5s or PT5S; 30s without a
    /// value. Exits 1 when the message does not end done, or not in time.
    #[arg(
        long,
        value_name = "DURATION",
        value_parser = crate::settings::duration,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "30s"
    )]
    pub wait: Option<std::time::Duration>,
}

/// Which messages a bulk action takes: ids, or a filter.
#[derive(Debug, Args)]
#[group(required = true, multiple = true)]
pub struct Selection {
    /// A message id; repeatable, at most 1000.
    #[arg(long = "id", value_parser = message_id, conflicts_with_all = ["prefix", "message_type"])]
    pub ids: Vec<MessageId>,
    /// Messages of actors under this address prefix.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Messages of this type, under `--prefix`.
    #[arg(long = "type", requires = "prefix")]
    pub message_type: Option<String>,
}

/// Which failed messages a bulk action takes: ids, or a filter over the open failures.
#[derive(Debug, Args)]
#[group(required = true, multiple = true)]
pub struct Failures {
    /// A message id; repeatable, at most 1000.
    #[arg(
        long = "id",
        value_parser = message_id,
        conflicts_with_all = ["address", "prefix", "message_type", "error_contains", "since", "until"]
    )]
    pub ids: Vec<MessageId>,
    /// Only those of this actor, `type/key`. A prefix also takes longer addresses: `order/71` for `order/7`.
    #[arg(long, value_parser = address, conflicts_with = "prefix")]
    pub address: Option<ActorAddress>,
    /// Address prefix.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Only messages of this type.
    #[arg(long = "type", value_name = "TYPE")]
    pub message_type: Option<String>,
    /// Only those with this text in their error, upper and lower case told apart.
    #[arg(long, value_name = "TEXT")]
    pub error_contains: Option<String>,
    /// Only messages that failed at this instant or later (ISO-8601).
    #[arg(long, value_parser = instant)]
    pub since: Option<Timestamp>,
    /// Only messages that failed before this instant (ISO-8601).
    #[arg(long, value_parser = instant)]
    pub until: Option<Timestamp>,
}

/// Which actors `pause actors`, `resume actors` and `delete actors` take: addresses, or a filter.
#[derive(Debug, Args)]
#[group(skip)]
#[command(group(ArgGroup::new("which").args(["actors", "prefix", "labels"]).required(true).multiple(true)))]
pub struct Actors {
    /// An actor, `type/key`; repeatable, at most 1000. One that does not exist is skipped.
    #[arg(long = "actor", value_name = "ACTOR", value_parser = address, conflicts_with_all = ["prefix", "labels"])]
    pub actors: Vec<ActorAddress>,
    /// Address prefix: `order/` is one type, and `order/7` is also `order/71`. An empty one is refused.
    #[arg(long, value_parser = NonEmptyStringValueParser::new())]
    pub prefix: Option<String>,
    /// Only actors with the label `name=value`, split at the first `=`; repeat it for more, all of which must match, at
    /// most 16 and each name once.
    #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
    pub labels: Vec<(String, String)>,
}

/// Which flow runs `cancel runs` takes: addresses, or a filter.
#[derive(Debug, Args)]
#[group(skip)]
#[command(group(ArgGroup::new("which").args(["runs", "prefix", "labels"]).required(true).multiple(true)))]
pub struct CancelRuns {
    /// A run, `type/key`; repeatable, at most 1000.
    #[arg(long = "run", value_name = "RUN", value_parser = address, conflicts_with_all = ["prefix", "labels", "stuck"])]
    pub runs: Vec<ActorAddress>,
    /// Address prefix: `flows.onboarding/` is one flow, and an empty one is every run.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Only runs with the label `name=value`, split at the first `=`; repeat it for more, all of which must match, at
    /// most 16 and each name once.
    #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
    pub labels: Vec<(String, String)>,
    /// Only stuck runs. It needs one of the other filters.
    #[arg(long)]
    pub stuck: bool,
}

/// Which flow runs `retry runs` takes: addresses, or a filter.
#[derive(Debug, Args)]
#[group(skip)]
#[command(group(
    ArgGroup::new("which")
        .args(["runs", "prefix", "labels", "ended_since", "ended_until"])
        .required(true)
        .multiple(true)
))]
pub struct RetryRuns {
    /// A run, `type/key`, failed or stuck; repeatable, at most 1000.
    #[arg(
        long = "run",
        value_name = "RUN",
        value_parser = address,
        conflicts_with_all = ["prefix", "labels", "ended_since", "ended_until", "stuck"]
    )]
    pub runs: Vec<ActorAddress>,
    /// Address prefix: `flows.onboarding/` is one flow, and an empty one is every run.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Only runs with the label `name=value`, split at the first `=`; repeat it for more, all of which must match, at
    /// most 16 and each name once.
    #[arg(long = "label", value_name = "NAME=VALUE", value_parser = label)]
    pub labels: Vec<(String, String)>,
    /// Only runs that failed from this instant on (ISO-8601), such as the start of an incident.
    #[arg(long, value_parser = instant, conflicts_with = "stuck")]
    pub ended_since: Option<Timestamp>,
    /// Only runs that failed before this instant (ISO-8601), such as the time of your list: a run that fails again
    /// after it is then left out.
    #[arg(long, value_parser = instant, conflicts_with = "stuck")]
    pub ended_until: Option<Timestamp>,
    /// The stuck runs, instead of the failed ones. It needs one of the other filters.
    #[arg(long)]
    pub stuck: bool,
}

/// `dismiss` targets.
#[derive(Debug, Subcommand)]
pub enum Dismiss {
    /// Dismiss one failed message.
    Message {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// Dismiss failed messages by ids or by filter, at most 1000 per call.
    ///
    /// A filter takes the open failures: `get outcomes --status failed --handled false` with the same filter lists
    /// them. A dismissed message can still be retried by its id.
    Messages(Failures),
}

/// `pause` and `resume` targets: an actor, `actors` with a filter, or `type NAME`. An address holds a `/`, so they cannot
/// be mixed up.
#[derive(Debug, Args)]
#[command(subcommand_negates_reqs = true)]
pub struct Paused {
    /// The actor, `type/key`.
    #[arg(value_parser = address, required = true)]
    actor: Option<ActorAddress>,
    /// Many actors, or the whole type.
    #[command(subcommand)]
    many: Option<Many>,
}

/// Many actors, or a type, in place of one actor.
#[derive(Debug, Subcommand)]
enum Many {
    /// Many actors, by address or by filter, at most 1000 per call: those that exist now.
    ///
    /// Run it again as long as it says that more remain. `get actors` with the same filter, and `--paused` or
    /// `--paused=false`, lists them. For every actor of a type use `type NAME`.
    Actors(Actors),
    /// A whole type: every actor of it, also one that is created later.
    ///
    /// `get types` shows which types are paused. An actor that was paused by itself stays paused until it is resumed by
    /// itself.
    Type {
        /// The type name.
        #[arg(value_parser = type_name)]
        name: TypeName,
    },
}

/// What a `pause` or a `resume` is about.
pub enum PauseTarget {
    /// One actor.
    Actor(ActorAddress),
    /// Many actors.
    Actors(Actors),
    /// Every actor of a type.
    Type(TypeName),
}

impl Paused {
    /// The target of the command line.
    pub fn target(self) -> PauseTarget {
        match (self.many, self.actor) {
            (Some(Many::Actors(which)), _) => PauseTarget::Actors(which),
            (Some(Many::Type { name }), _) => PauseTarget::Type(name),
            (None, Some(actor)) => PauseTarget::Actor(actor),
            (None, None) => unreachable!("clap requires one of them"),
        }
    }
}

/// `replace` targets.
#[derive(Debug, Subcommand)]
pub enum Replace {
    /// Replace the state of an actor with that in a file, to repair one that its type no longer decodes.
    ///
    /// Its messages, children, labels and pause stay. Pause the actor and wait until `get turn` finds none: a replace
    /// is refused while a turn runs, and when the actor has another version than you expect. The state must match the
    /// schema of the type. The schema does not know what a state means: a changed journal of a flow can match and still
    /// break the run.
    State {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
        /// The file with the whole new state as JSON: the `state` of `get actor ACTOR -o json`, changed.
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
        /// The `version` of the actor when you read its state.
        #[arg(long, value_name = "VERSION")]
        expected_version: i64,
    },
}

/// `cancel` targets.
#[derive(Debug, Subcommand)]
pub enum Cancel {
    /// Cancel a pending message.
    Message {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// Cancel messages by ids or by filter, at most 1000 per call.
    Messages(Selection),
    /// Ask the owning node to stop the turn running on an actor.
    Turn {
        /// The actor, `type/key`.
        #[arg(value_parser = address)]
        actor: ActorAddress,
    },
    /// Ask a flow run to stop: it runs its cleanup and is then cancelled. A run that has ended keeps its end.
    Run {
        /// The run, `type/key`.
        #[arg(value_parser = address)]
        run: ActorAddress,
    },
    /// Ask flow runs to stop, by address or by filter, at most 1000 per call.
    ///
    /// `get runs --status running` with the same filter lists them. Runs that have ended or are being cancelled are
    /// skipped, and running the command again does not ask a run twice.
    Runs(CancelRuns),
}

/// `retry` targets.
#[derive(Debug, Subcommand)]
pub enum Retry {
    /// Send a failed or cancelled message again, as a new message.
    ///
    /// A target that no longer exists is an error, or is created first when its type has `create_on_send`.
    Message {
        /// The message id.
        #[arg(value_parser = message_id)]
        id: MessageId,
    },
    /// Retry messages by ids or by filter, at most 1000 per call.
    ///
    /// A filter takes the open failures, those that were neither retried nor dismissed: `get outcomes --status failed
    /// --handled false` with the same filter lists them. A target that no longer exists skips its message, or is
    /// created first when its type has `create_on_send`.
    Messages(Failures),
    /// Run a failed flow run again from where it failed, or move a stuck one on; `get runs --stuck` finds those.
    Run {
        /// The run, `type/key`.
        #[arg(value_parser = address)]
        run: ActorAddress,
        /// How long to wait for the end.
        #[command(flatten)]
        wait: RunWait,
    },
    /// Run failed flow runs again from where each failed, or move stuck ones on, by address or by filter, at most 1000
    /// per call.
    ///
    /// `get runs --status failed`, or `get runs --stuck`, with the same filter lists them. Runs that cannot be retried
    /// are skipped, and running the command again does not retry a run twice. A run that fails again is a failed run
    /// again: give `--ended-until` when you repeat the command until no more remain.
    Runs(RetryRuns),
}

/// `config` commands. `use-context` and `set-context` rewrite the whole file, so comments in it are not kept.
#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// List the contexts; `*` marks the current one.
    GetContexts,
    /// Print the current context.
    CurrentContext,
    /// Make a context the current one. Rewrites the whole file: comments in it are not kept.
    UseContext {
        /// The context name.
        name: String,
    },
    /// Add or replace a context, with the global `--server` (required) and `--token`. Rewrites the whole file:
    /// comments in it are not kept.
    SetContext {
        /// The context name.
        name: String,
        /// A header `name=value`; repeatable.
        #[arg(long = "header", value_parser = pair)]
        headers: Vec<(String, String)>,
    },
}

fn address(text: &str) -> Result<ActorAddress, String> {
    ActorAddress::parse(text).map_err(|e| e.to_string())
}

fn message_id(text: &str) -> Result<MessageId, String> {
    MessageId::new(text).map_err(|e| e.to_string())
}

fn node_id(text: &str) -> Result<NodeId, String> {
    NodeId::new(text).map_err(|e| e.to_string())
}

/// A pin: a node id of at most 200 characters, without NUL.
fn pin(text: &str) -> Result<NodeId, String> {
    if text.chars().count() > 200 {
        return Err("a pin is at most 200 characters long".to_owned());
    }
    if text.contains('\0') {
        return Err("a pin must not contain a NUL character".to_owned());
    }
    node_id(text)
}

/// One `--label` of `create actor` or `get actors`: `name=value`, split at the first `=`, with the bounds of a label
/// (ADR 0098). [`Cli::check`] then checks them together.
fn label(text: &str) -> Result<(String, String), String> {
    let Some((name, value)) = text.split_once('=') else {
        return Err("a label is name=value".to_owned());
    };
    if TypeName::parse(name).is_err() {
        return Err(format!("a label name matches [a-z][a-z0-9._-]*, at most {} characters", TypeName::MAX_LENGTH));
    }
    let length = value.chars().count();
    if length == 0 || length > MAX_LABEL_VALUE_LENGTH {
        return Err(format!("a label value has 1 to {MAX_LABEL_VALUE_LENGTH} characters"));
    }
    if value.chars().any(char::is_control) {
        return Err("a label value must not contain a control character".to_owned());
    }
    Ok((name.to_owned(), value.to_owned()))
}

/// The `--label`s of one command together: at most [`MAX_LABELS`], each name once.
fn labels(pairs: &[(String, String)]) -> Result<BTreeMap<String, String>, String> {
    if pairs.len() > MAX_LABELS {
        return Err(format!("at most {MAX_LABELS} labels are allowed, got {}", pairs.len()));
    }
    let mut labels = BTreeMap::new();
    for (name, value) in pairs {
        if labels.insert(name.clone(), value.clone()).is_some() {
            return Err(format!("the label '{name}' is given twice"));
        }
    }
    Ok(labels)
}

/// Why a `pause` of an actor and of many, or of a type, is refused.
const ONE_TARGET: &str = "give one of an actor, `actors` with a filter, and `type NAME`";

impl Cli {
    /// Checks what clap cannot see one value at a time: the `--label`s of one command together, at most 16 and each
    /// name once, and that a pause has one target. Its error is a usage error, as one of clap is, with the usage of the
    /// subcommand in `command`, the command line that parsed `self`, so that it names the binary as it was called.
    pub(crate) fn check(&self, command: &clap::Command) -> Result<(), clap::Error> {
        let refused = |path: &[&str], kind, message: String| {
            let sub = path.iter().try_fold(command, |c, name| c.find_subcommand(name));
            let mut sub = sub.cloned().unwrap_or_else(|| command.clone());
            sub.error(kind, message)
        };
        let many = match &self.command {
            Command::Delete(Delete::Actors { which, .. }) => Some((which, "delete")),
            Command::Pause(Paused { many: Some(Many::Actors(which)), .. }) => Some((which, "pause")),
            Command::Resume(Paused { many: Some(Many::Actors(which)), .. }) => Some((which, "resume")),
            _ => None,
        };
        if let Some((Actors { actors, .. }, verb)) = many.filter(|(which, _)| which.actors.len() > BULK_LIMIT) {
            let why = format!("--actor: at most {BULK_LIMIT} per call, got {}", actors.len());
            return Err(refused(&[verb, "actors"], ErrorKind::TooManyValues, why));
        }
        let (pairs, path): (_, &[&str]) = match &self.command {
            Command::Create(Create::Actor { labels, .. }) => (labels, &["create", "actor"]),
            Command::Run { labels, .. } => (labels, &["run"]),
            Command::Get(Get::Actors { labels, .. }) => (labels, &["get", "actors"]),
            Command::Get(Get::Runs { labels, .. }) => (labels, &["get", "runs"]),
            Command::Get(Get::Containers { labels, .. }) => (labels, &["get", "containers"]),
            Command::Cancel(Cancel::Runs(runs)) => (&runs.labels, &["cancel", "runs"]),
            Command::Retry(Retry::Runs(runs)) => (&runs.labels, &["retry", "runs"]),
            Command::Delete(Delete::Actors { which, .. }) => (&which.labels, &["delete", "actors"]),
            // Not `args_conflicts_with_subcommands`, which also refuses a global flag before `type`.
            Command::Pause(Paused { actor: Some(_), many: Some(_) }) => {
                return Err(refused(&["pause"], ErrorKind::ArgumentConflict, ONE_TARGET.to_owned()));
            }
            Command::Resume(Paused { actor: Some(_), many: Some(_) }) => {
                return Err(refused(&["resume"], ErrorKind::ArgumentConflict, ONE_TARGET.to_owned()));
            }
            Command::Pause(Paused { many: Some(Many::Actors(which)), .. }) => (&which.labels, &["pause", "actors"]),
            Command::Resume(Paused { many: Some(Many::Actors(which)), .. }) => (&which.labels, &["resume", "actors"]),
            _ => return Ok(()),
        };
        labels(pairs).map(drop).map_err(|e| refused(path, ErrorKind::ValueValidation, format!("--label: {e}")))
    }

    /// The labels of `pairs`, which [`Self::check`] accepted, as a map.
    pub(crate) fn labels(pairs: Vec<(String, String)>) -> BTreeMap<String, String> {
        pairs.into_iter().collect()
    }
}

fn type_name(text: &str) -> Result<TypeName, String> {
    TypeName::parse(text).map_err(|e| e.to_string())
}

fn projection_name(text: &str) -> Result<String, String> {
    cicada::projection::check_name(text).map(|()| text.to_owned())
}

fn watch_target(text: &str) -> Result<WatchTarget, String> {
    WatchTarget::parse(text).map_err(|e| e.to_string())
}

fn outcome_status(text: &str) -> Result<OutcomeStatus, String> {
    OutcomeStatus::from_wire_name(text).ok_or_else(|| "expected done, failed, cancelled or purged".to_owned())
}

fn run_status(text: &str) -> Result<FlowRunStatus, String> {
    let expected = "expected running, cancelling, done, cancelled or failed";
    FlowRunStatus::from_name(text).ok_or_else(|| expected.to_owned())
}

fn container_status(text: &str) -> Result<ContainerJobStatus, String> {
    let expected = "expected new, starting, running, collecting, succeeded, failed, timedOut or stopped";
    ContainerJobStatus::from_name(text).ok_or_else(|| expected.to_owned())
}

fn instant(text: &str) -> Result<Timestamp, String> {
    parse_instant(text).map_err(|e| e.to_string())
}

fn duration(text: &str) -> Result<std::time::Duration, String> {
    parse_duration(text).map_err(|e| e.to_string())
}

fn json(text: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))
}

fn pair(text: &str) -> Result<(String, String), String> {
    text.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())).ok_or_else(|| "expected name=value".to_owned())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_tree_is_consistent() {
        Cli::command().debug_assert();
    }

    /// `--label` repeats, splits at the first `=`, and a label without `=` or with a bad name or value is a usage error.
    #[test]
    fn labels_of_a_create_repeat_and_split_at_the_first_equals_sign() {
        let parse = |labels: &[&str]| {
            let mut args = vec!["cicada", "create", "actor", "a/b", "--state", "{}"];
            args.extend(labels.iter().flat_map(|l| ["--label", l]));
            Cli::try_parse_from(args).map(|cli| match cli.command {
                Command::Create(Create::Actor { labels, .. }) => labels,
                other => panic!("{other:?}"),
            })
        };
        let pair = |n: &str, v: &str| (n.to_owned(), v.to_owned());
        assert_eq!(parse(&[]).unwrap(), []);
        assert_eq!(
            parse(&["repo=monorepo", "query=a=b"]).unwrap(),
            [pair("repo", "monorepo"), pair("query", "a=b")],
            "repeated, split at the first ="
        );
        for bad in ["repo", "=x", "Repo=x", "9=x", "repo=", "repo=a\u{7}b"] {
            let error = parse(&[bad]).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation, "{bad:?}");
            assert_eq!(error.exit_code(), 2, "{bad:?}");
            assert!(error.to_string().contains("--label"), "{error}");
        }
    }

    /// Parses `args` as the binary does: clap, then [`Cli::check`].
    fn parsed(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(args).and_then(|cli| cli.check(&Cli::command()).map(|()| cli))
    }

    /// `get actors --label` repeats and splits at the first `=`, as `create actor --label` does; a bad one is a usage
    /// error.
    #[test]
    fn labels_of_a_listing_repeat_and_split_at_the_first_equals_sign() {
        let parse = |labels: &[&str]| {
            let mut args = vec!["cicada", "get", "actors", "--prefix", "runs."];
            args.extend(labels.iter().flat_map(|l| ["--label", l]));
            parsed(&args).map(|cli| match cli.command {
                Command::Get(Get::Actors { prefix, labels, .. }) => (prefix, labels),
                other => panic!("{other:?}"),
            })
        };
        let pair = |n: &str, v: &str| (n.to_owned(), v.to_owned());
        assert_eq!(parse(&[]).unwrap(), ("runs.".to_owned(), vec![]));
        assert_eq!(
            parse(&["repo=monorepo", "expr=a=b"]).unwrap().1,
            [pair("repo", "monorepo"), pair("expr", "a=b")],
            "repeated, split at the first ="
        );
        let long = format!("repo={}", "x".repeat(MAX_LABEL_VALUE_LENGTH + 1));
        for bad in ["repo", "=x", "Repo=x", "9=x", "repo=", "repo=a\u{7}b", long.as_str()] {
            let error = parse(&[bad]).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation, "{bad:?}");
            assert_eq!(error.exit_code(), 2, "{bad:?}");
            assert!(error.to_string().contains("--label"), "{error}");
        }
        let at_most = format!("repo={}", "x".repeat(MAX_LABEL_VALUE_LENGTH));
        assert!(parse(&[at_most.as_str()]).is_ok(), "a value of {MAX_LABEL_VALUE_LENGTH} characters");
    }

    /// Each command refuses a label name given twice and more than 16 labels, with exit code 2.
    #[test]
    fn a_label_name_given_twice_or_too_many_labels_are_usage_errors_for_each_command() {
        let many: Vec<String> = (0..=MAX_LABELS).map(|i| format!("l{i}=v")).collect();
        let create = &["cicada", "create", "actor", "a/b", "--state", "{}"][..];
        let labelled = [
            ["get", "actors"],
            ["get", "runs"],
            ["get", "containers"],
            ["cancel", "runs"],
            ["retry", "runs"],
            ["pause", "actors"],
            ["resume", "actors"],
            ["delete", "actors"],
        ];
        let labelled = labelled.map(|[verb, what]| ["cicada", verb, what]);
        for command in [create].into_iter().chain(labelled.iter().map(|command| &command[..])) {
            let with = |labels: &[&str]| {
                let mut args = command.to_vec();
                args.extend(labels.iter().flat_map(|l| ["--label", l]));
                parsed(&args)
            };
            for labels in
                [vec!["repo=a", "repo=b"], vec!["repo=a", "repo=a"], many.iter().map(String::as_str).collect()]
            {
                let error = with(&labels).unwrap_err();
                assert_eq!(error.exit_code(), 2, "{command:?} {labels:?}");
                assert!(error.to_string().contains("--label"), "{error}");
            }
            assert!(with(&many[..MAX_LABELS].iter().map(String::as_str).collect::<Vec<_>>()).is_ok(), "16 labels");
            assert!(with(&["repo=a", "kind=b"]).is_ok(), "{command:?}");
        }
        let error = parsed(&["cicada", "get", "actors", "--label", "repo=a", "--label", "repo=b"]).unwrap_err();
        assert!(error.to_string().contains("the label 'repo' is given twice"), "{error}");
    }

    #[test]
    fn a_bulk_action_needs_ids_or_a_filter_not_both() {
        assert!(Cli::try_parse_from(["cicada", "cancel", "messages"]).is_err());
        assert!(Cli::try_parse_from(["cicada", "cancel", "messages", "--id", "a", "--prefix", "x/"]).is_err());
        assert!(Cli::try_parse_from(["cicada", "cancel", "messages", "--prefix", "x/", "--type", "T"]).is_ok());
    }

    #[test]
    fn a_bulk_cancel_by_type_needs_a_prefix() {
        assert!(Cli::try_parse_from(["cicada", "cancel", "messages", "--type", "T"]).is_err());
        assert!(Cli::try_parse_from(["cicada", "cancel", "messages", "--prefix", "x/"]).is_ok());
    }

    /// Each filter of `get outcomes` that these take does alone, as there: the listing is the dry run.
    #[test]
    fn a_bulk_retry_or_dismissal_takes_ids_or_any_filter_not_both() {
        let filters = [
            ["--address", "x/a"],
            ["--prefix", "x/"],
            ["--type", "T"],
            ["--error-contains", "refused"],
            ["--since", "2026-01-01T00:00:00Z"],
            ["--until", "2026-01-01T00:00:00Z"],
        ];
        for verb in ["retry", "dismiss"] {
            let parsed = |args: &[&str]| Cli::try_parse_from([&["cicada", verb, "messages"], args].concat()).is_ok();
            assert!(!parsed(&[]), "{verb}");
            assert!(parsed(&["--id", "a", "--id", "b"]), "{verb}");
            for filter in filters {
                assert!(parsed(&filter), "{verb} {filter:?}");
                assert!(!parsed(&[&["--id", "a"][..], &filter].concat()), "{verb} {filter:?} with an id");
                assert!(Cli::try_parse_from([&["cicada", "get", "outcomes"][..], &filter].concat()).is_ok());
            }
            assert!(parsed(&[&filters[1][..], &filters[2], &filters[3], &filters[5]].concat()), "{verb}: several");
            assert!(!parsed(&["--address", "x/a", "--prefix", "x/"]), "{verb}: one actor or a prefix");
        }
    }

    /// Addresses, or a filter that says which: an empty prefix, as of a variable that is not set, is a usage error.
    #[test]
    fn many_actors_are_taken_by_address_or_by_a_filter_that_is_not_empty() {
        for verb in ["pause", "resume", "delete"] {
            let taken = |args: &[&str]| parsed(&[&["cicada", verb, "actors"], args].concat()).is_ok();
            let filters = [["--prefix", "order/"], ["--label", "team=core"]];
            for filter in filters {
                assert!(taken(&filter) && !taken(&[&filter[..], &["--actor", "a/b"]].concat()), "{verb} {filter:?}");
                assert!(parsed(&[&["cicada", "get", "actors"], &filter[..]].concat()).is_ok(), "the dry run");
            }
            assert!(taken(&filters.concat()) && taken(&["--actor", "a/b", "--actor", "a/c"]), "{verb}");
            for empty in [&[][..], &["--prefix", ""], &["--prefix="], &["--actor", ""], &["--label", ""], &["--yes"]] {
                assert!(!taken(empty), "{verb} {empty:?}");
            }
            assert!(!taken(&["--prefix", "", "--label", "team=core"]), "{verb}");
            assert_eq!(taken(&["--prefix", "order/", "--yes"]), verb == "delete");
        }
        assert!(parsed(&["cicada", "pause", "a/b", "actors", "--prefix", "a/"]).is_err(), "one actor or many");
        // More than one call takes is refused before `delete actors` asks.
        let many: Vec<String> = (0..=BULK_LIMIT).map(|i| format!("--actor=a/{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        for verb in ["pause", "resume", "delete"] {
            assert!(parsed(&[&["cicada", verb, "actors"], &many[1..]].concat()).is_ok());
            let refused = parsed(&[&["cicada", verb, "actors"], &many[..]].concat()).unwrap_err().to_string();
            assert!(refused.contains("--actor: at most 1000 per call, got 1001"), "{refused}");
        }
    }

    /// Each filter of `get runs` that these take does alone, as there, but for `--stuck`.
    #[test]
    fn many_runs_are_taken_by_address_or_by_a_filter_that_says_which() {
        let filters = [
            ["--prefix", ""],
            ["--label", "team=core"],
            ["--ended-since", "2026-01-01T00:00:00Z"],
            ["--ended-until", "2026-01-01T00:00:00Z"],
        ];
        for (verb, filters) in [("cancel", &filters[..2]), ("retry", &filters[..])] {
            let parsed = |args: &[&str]| Cli::try_parse_from([&["cicada", verb, "runs"], args].concat()).is_ok();
            let run = ["--run", "a/b"];
            assert!(!parsed(&[]) && !parsed(&["--stuck"]), "{verb}: every run by accident");
            assert!(parsed(&[run, ["--run", "a/c"]].concat()) && !parsed(&["--run", "a"]), "{verb}");
            assert!(!parsed(&["--run", "a/b", "--stuck"]), "{verb}");
            for filter in filters {
                assert!(parsed(filter) && !parsed(&[run, *filter].concat()), "{verb} {filter:?}");
                let stuck = parsed(&[&filter[..], &["--stuck"]].concat());
                assert_eq!(stuck, !filter[0].starts_with("--ended"), "{verb} {filter:?} --stuck");
                let listed = Cli::try_parse_from([&["cicada", "get", "runs", "--stuck"][..], filter].concat());
                assert_eq!(listed.is_ok(), stuck, "get runs {filter:?} --stuck");
                assert!(Cli::try_parse_from([&["cicada", "get", "runs"][..], filter].concat()).is_ok());
            }
            assert!(parsed(&filters.concat()), "{verb}: all together");
        }
        assert!(Cli::try_parse_from(["cicada", "cancel", "runs", "--ended-since", "2026-01-01T00:00:00Z"]).is_err());
    }

    #[test]
    fn the_commands_that_rewrite_the_config_file_say_that_comments_are_lost() {
        let mut cli = Cli::command();
        let config = cli.find_subcommand_mut("config").unwrap();
        for name in ["use-context", "set-context"] {
            let help = config.find_subcommand_mut(name).unwrap().render_long_help().to_string();
            assert!(help.contains("comments in it are not kept"), "{name}: {help}");
        }
    }

    #[test]
    fn the_help_of_delete_actor_says_that_the_descendants_go_too() {
        let mut cli = Cli::command();
        let delete = cli.find_subcommand_mut("delete").unwrap();
        let help = delete.find_subcommand_mut("actor").unwrap().render_long_help().to_string();
        assert!(help.contains("every descendant"), "{help}");
    }

    #[test]
    fn wait_and_create_take_a_value_only_after_an_equals_sign() {
        let parse = |args: &[&str]| {
            let args = ["cicada", "send"].iter().chain(args).chain(&["--type", "T"]);
            Cli::try_parse_from(args).map(|cli| match cli.command {
                Command::Send(args) => (args.wait, args.create),
                other => panic!("{other:?}"),
            })
        };
        let seconds = std::time::Duration::from_secs;
        assert_eq!(parse(&["a/b"]).unwrap(), (None, None));
        assert_eq!(parse(&["--wait", "--create", "a/b"]).unwrap(), (Some(seconds(30)), Some(serde_json::json!({}))));
        let given = parse(&["a/b", "--wait=PT5S", r#"--create={"total":0}"#]).unwrap();
        assert_eq!(given, (Some(seconds(5)), Some(serde_json::json!({"total": 0}))));
        for bad in ["--wait=soon", "--create={"] {
            assert_eq!(parse(&["a/b", bad]).unwrap_err().exit_code(), 2, "{bad}");
        }
    }

    #[test]
    fn a_delay_takes_a_unit_or_iso_8601() {
        for (delay, accepted) in [("5s", true), ("PT5S", true), ("5", false), ("soon", false)] {
            let args = ["cicada", "send", "a/b", "--type", "T", "--delay", delay];
            assert_eq!(Cli::try_parse_from(args).is_ok(), accepted, "{delay}");
        }
    }

    #[test]
    fn delay_and_at_exclude_each_other() {
        let args = ["cicada", "send", "a/b", "--type", "T", "--delay", "PT5S", "--at", "2026-01-01T00:00:00Z"];
        assert!(Cli::try_parse_from(args).is_err());
    }
}
