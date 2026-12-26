//! Ready-made actors on Cicada's public API (ADR 0018, ADR 0028), each under a fixed type name, a schedule helper, and
//! durable flows under a type name the host chooses (ADR 0031).
//!
//! | Item | Type name | What |
//! | --- | --- | --- |
//! | [`SupervisorActor`] | `cicada.supervisor` | Starts its children, watches them, and restarts one that is at fault |
//! | [`DeadLettersActor`] | `cicada.dead-letters` | Keeps failed messages, told by a watch; redrives or discards one |
//! | [`TopicActor`] | `cicada.topic` | Sends each published message to its subscribers, each in a turn of its own |
//! | [`SchedulerActor`] | `cicada.scheduler` | Sends a stored message to a target on each slot of a [`Schedule`] |
//! | [`RateLimiterActor`] | `cicada.rate-limiter` | Sends each submitted message to its target at the next free slot of a rate |
//! | [`DebouncerActor`] | `cicada.debouncer` | Keeps the latest submission of a burst and sends it once the burst is quiet |
//! | [`BatcherActor`] | `cicada.batcher` | Collects items and sends them to its target as one batch on count or time |
//! | [`PermitsActor`] | `cicada.permits` | Lets at most its capacity of requests hold a permit, queues the rest in FIFO order, fences each grant |
//! | [`JobGraphActor`] | `cicada.job-graph` | Runs a graph of jobs given as data: starts each once its needs succeeded, up to a limit, takes a result per attempt, reports the end |
//! | [`PlacementActor`] | `cicada.placement` | Keeps the places nodes offer, with their labels, grants work a place on a node with its needs, marks a node silent, with one notice, when its offers stop, drains a node and tells the holders of a silent node declared gone |
//! | [`HeartbeatWatchActor`] | `cicada.heartbeat-watch` | Sends a stored alarm once when no `Beat` came within the allowed silence |
//! | [`NodeDownMonitorActor`] | `cicada.node-down` | Publishes one `NodeDown` to a topic for each node row it sees silent for two minutes |
//! | [`EventActor`] | `cicada.event` | Creates and starts one run of each subscribed flow for each publication, in one commit |
//! | [`FlowActor`] | chosen by the [`Flow`] | Runs a multi-step job written as async code, one step or durable sleep per turn, replaying saved results |
//! | [`FlowRuns`] | | A projection, `cicada.flow-runs`: one row per run of every flow, with its status, failure, start, end and open wait |
//! | `flow_routes` | | Behind the feature `http`: the routes that start, read, signal, cancel and retry a flow run over HTTP, and that list and count the runs of every flow |
//! | [`ReplyRoute`] | | A reply field for requests from flows and actors |
//! | [`StoredMessage`] | | A message an actor keeps to send later: a type name and a JSON payload, built from a typed ref |
//! | [`Schedule`] | | When a recurring job runs next |
//!
//! A message an actor of this crate keeps is a [`StoredMessage`]: the actor knows where it goes, so it holds no
//! address. Its typed helper checks the message against the family of a ref when the code is compiled.
//!
//! **A target that is gone.** Where these docs say that a target, holder or caller that is gone rejects a commit or
//! fails a message, its type has no [`create_on_send`](cicada::Actor::create_on_send). With it the message creates the
//! actor again, and nothing fails.

pub mod batcher;
pub mod dead_letters;
pub mod debouncer;
mod error;
pub mod event;
pub mod flow;
pub mod flow_runs;
mod headers;
pub mod heartbeat_watch;
pub mod job_graph;
pub mod node_down;
pub mod permits;
pub mod placement;
pub mod rate_limiter;
mod reply;
mod schedule;
pub mod scheduler;
mod stored;
pub mod supervisor;
pub mod topic;

pub use batcher::{Batcher, BatcherActor, BatcherMsg, BatcherState, InvalidBatch};
pub use dead_letters::{
    CapacityError, DeadLetter, DeadLetters, DeadLettersActor, DeadLettersMsg, DeadLettersState, LetterPayload,
};
pub use debouncer::{DebouncedMessage, Debouncer, DebouncerActor, DebouncerMsg, DebouncerState, InvalidDebounce};
pub use error::EncodeError;
pub use event::{Event, EventActor, EventMsg, EventState};
#[cfg(feature = "http")]
pub use flow::flow_routes;
pub use flow::{
    Cleanup, CreateKind, Flow, FlowActor, FlowHandle, FlowMsg, FlowOutcome, FlowReply, FlowRun, FlowSignal, FlowState,
    FlowStatus, JournalEntry, MainReply, ReplyTo, Request, Step, StepFailure, StepOptions, Target, WaitMode,
    WaitOutcome, Waited,
};
pub use flow_runs::{FlowRunPhase, FlowRunRow, FlowRunStatus, FlowRuns};
pub use heartbeat_watch::{
    HeartbeatStatus, HeartbeatWatch, HeartbeatWatchActor, HeartbeatWatchMsg, HeartbeatWatchState, InvalidHeartbeat,
};
pub use job_graph::{
    AttemptOutcome, InvalidJobGraph, Job, JobAttempt, JobCancel, JobEntry, JobGraph, JobGraphActor, JobGraphEnd,
    JobGraphMsg, JobGraphState, JobGraphStatus, JobOutcome, JobReport, JobStart, JobStatus,
};
pub use node_down::{
    InvalidNodeDown, NodeDown, NodeDownMonitor, NodeDownMonitorActor, NodeDownMonitorMsg, NodeDownMonitorState,
    NodeDownWatermark, NodeReadError, NodeReadProblem, NodeSnapshot, NodeSnapshotSource,
};
pub use permits::{
    InvalidPermits, PermitHolder, PermitNotice, PermitNoticeKind, Permits, PermitsActor, PermitsMsg, PermitsState,
    WaitingRequest,
};
pub use placement::{
    Capacity, IdentityErrorKind, InvalidIdentity, InvalidPlacement, MemberSettings, NodeIdentity, Placement,
    PlacementActor, PlacementAlerts, PlacementAnswer, PlacementAnswerKind, PlacementAsk, PlacementConflict,
    PlacementContest, PlacementFull, PlacementHolder, PlacementMember, PlacementMsg, PlacementNode,
    PlacementNodeStatus, PlacementNotice, PlacementNoticeKind, PlacementRefusal, PlacementState,
};
pub use rate_limiter::{InvalidRate, RateLimiter, RateLimiterActor, RateLimiterMsg, RateLimiterState};
pub use reply::ReplyRoute;
pub use schedule::{Schedule, ScheduleError};
pub use scheduler::{SLOT_HEADER, Scheduler, SchedulerActor, SchedulerMsg, SchedulerState};
pub use stored::StoredMessage;
pub use supervisor::{Child, ChildEntry, Supervisor, SupervisorActor, SupervisorMsg, SupervisorState};
pub use topic::{SubscriberRetry, Topic, TopicActor, TopicMsg, TopicState};
