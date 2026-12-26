//! Runtime tests on the in-memory store that need the store trait: they inject faults through `Faulty`, write to the
//! store directly (as a node that does not host a type would) or read it underneath the node.

pub(crate) mod common;

mod actor_type;
mod after_handler;
pub(crate) mod bulk_retry;
mod changes;
mod claim_limit;
mod dispatch_loop;
mod failure_cause;
mod labels;
mod lease;
mod lease_robustness;
mod message_retry;
mod observer;
mod operations;
mod operator;
mod overrun;
mod placement;
mod projection_changes;
mod projection_types;
mod projections;
mod remote_claim_limit;
mod remote_completion;
mod remote_lease;
mod remote_worker;
mod shutdown_and_isolation;
mod startup;
mod turn_outcomes;
mod turn_structure;
mod type_versions;
mod typed_effects;
mod unhandled;
mod value_depth;
mod waits;
mod worker_parity;
mod workers;
