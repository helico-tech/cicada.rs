//! The scenarios and their judges.

mod faults;
mod normal;

use crate::scenario::Scenario;

/// Every scenario, in report order.
pub(crate) fn all() -> Vec<Scenario> {
    let mut all = normal::scenarios();
    all.extend(faults::scenarios());
    all
}
