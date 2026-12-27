//! What the routes of this crate, those of flow runs in `cicada-actors` (ADR 0122) and those of container jobs in
//! `cicada-containers` (ADR 0132) share, so that all read their requests, answer their problems and describe themselves
//! alike; and the limit of a token to types (ADR 0146), which `cicada-app` and `cicada-server` read from its line.
//! Public for these crates only, and no part of the API.

pub use crate::changes::sse;
pub use crate::handlers::{Outcome, create, deliver, no_such_instance, rows_failed, run, unprocessable};
pub use crate::limits::TypeLimit;
pub use crate::lists::{listed, matching, paged};
pub use crate::problem::{ApiError, ApiProblem, json};
pub use crate::request::{Params, address, body, instance};
pub use crate::routes::{ProblemJson, described, empty_document, event_stream_response, secure};
