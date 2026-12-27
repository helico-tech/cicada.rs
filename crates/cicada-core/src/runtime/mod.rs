//! The node runtime: the dispatch loop, turn execution and the in-process operations behind the HTTP API.

mod actor_api;
mod completion;
pub(crate) mod effects;
pub(crate) mod executor;
pub mod limits;
pub(crate) mod resolver;
mod results;
mod source;
mod system;
#[doc(hidden)]
pub mod wait;
mod worker;

pub use actor_api::{ActorApi, ActorApiError, ActorCalls, SendReceipt};
pub use completion::{CompleteTurnResult, StateReport, TurnCompletion, TurnEffects, TurnFailure, TurnReport, TurnSend};
pub use resolver::RegisteredType;
pub use results::{
    ActorSnapshot, BulkResult, BulkSelection, CreateActorResult, FailureSelection, LeaseTurnsResult, MailboxEntry,
    NodeHealth, NodeInfo, NodeSettings, OpError, RegisterContractResult, RenewTurnResult, ReplaceActorStateResult,
    RetryResult, SendResult, TurnLease, WatchResult, WorkerAbout, WorkerDetail, WorkerInfo,
};
pub use source::{SourceError, SourceTypes, TurnSource};
#[doc(hidden)]
pub use system::connections_needed;
#[cfg(feature = "testing")]
pub(crate) use system::register_for_start;
#[cfg(test)]
pub(crate) use system::take_pool_warnings;
pub use system::{
    ActorSystem, ActorSystemBuilder, BULK_LIMIT, BULK_TIME, MAX_LEASE_BATCH, MAX_LEASE_TYPES, MAX_REFUSAL_DETAIL,
    NodeConfig, NodeState, StartError, StartProblem,
};
pub use worker::{Worker, WorkerBuilder, WorkerConfig, WorkerError};
