//! The scenarios and their judges.

mod normal;

use crate::scenario::Scenario;

/// Every scenario, in report order.
pub(crate) fn all() -> Vec<Scenario> {
    normal::scenarios()
}
