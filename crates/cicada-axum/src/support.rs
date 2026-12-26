//! What the routes of this crate and those of flow runs in `cicada-actors` (ADR 0122) share, so that both read their
//! requests, answer their problems and describe themselves alike. Public for that crate only, and no part of the API.

pub use crate::handlers::{Outcome, create, deliver, no_such_instance, rows_failed, run, unprocessable};
pub use crate::problem::{ApiError, ApiProblem, json};
pub use crate::request::{Params, address, body, instance};
pub use crate::routes::{ProblemJson, described, empty_document, secure};
