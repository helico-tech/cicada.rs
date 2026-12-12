//! A test projection over the counters of the runtime tests: one row per counter with its total, built under a
//! [`Control`] that makes `rows` slow, fail, panic or give a key twice for chosen counters, and records each call.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::ActorSystem;
use crate::HandlerError;
use crate::projection::{Projection, Rows, SourceActor};
use crate::tests::runtime::common::CounterState;

/// A counter's row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TotalRow {
    pub counter: String,
    pub total: i64,
    pub parity: String,
    /// The version of [`Totals`] that wrote it.
    pub version: u32,
}

/// What `rows` does, per counter key, and what it saw.
#[derive(Default)]
pub struct Behaviour {
    pub fail: HashSet<String>,
    pub panic: HashSet<String>,
    pub duplicate: HashSet<String>,
    pub delay: HashMap<String, Duration>,
    pub default_delay: Duration,
    /// Each call: the counter key, the actor version and when it started.
    pub calls: Vec<(String, i64, Instant)>,
    pub running: usize,
    /// Calls dropped before their delay ended.
    pub dropped: usize,
}

#[derive(Clone, Default)]
pub struct Control(pub Arc<Mutex<Behaviour>>);

impl Control {
    pub fn with<T>(&self, f: impl FnOnce(&mut Behaviour) -> T) -> T {
        f(&mut self.0.lock().unwrap())
    }

    pub fn calls_of(&self, key: &str) -> Vec<i64> {
        self.with(|b| b.calls.iter().filter(|(k, _, _)| k == key).map(|(_, v, _)| *v).collect())
    }
}

/// Counts a call while it runs, and a drop before its delay ended.
struct Running {
    control: Control,
    finished: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.control.with(|b| {
            b.running -= 1;
            if !self.finished {
                b.dropped += 1;
            }
        });
    }
}

/// `totals` of version `V`: one row per counter, key `total`, ordered by the total, filtered by its parity.
pub struct Totals<const V: u32 = 1>(pub Control);

impl<const V: u32> Projection for Totals<V> {
    const NAME: &'static str = "totals";
    const VERSION: u32 = V;
    const FILTERS: &'static [&'static str] = &["parity"];
    type Row = TotalRow;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    async fn rows(&self, actor: &SourceActor) -> Result<Rows<TotalRow>, HandlerError> {
        let key = actor.address.key().to_owned();
        let (delay, fail, panic, duplicate) = self.0.with(|b| {
            b.calls.push((key.clone(), actor.version, Instant::now()));
            b.running += 1;
            let delay = b.delay.get(&key).copied().unwrap_or(b.default_delay);
            (delay, b.fail.contains(&key), b.panic.contains(&key), b.duplicate.contains(&key))
        });
        let mut running = Running { control: self.0.clone(), finished: false };
        tokio::time::sleep(delay).await;
        running.finished = true;
        if panic {
            panic!("boom in {key}");
        }
        if fail {
            return Err(HandlerError::msg(format!("no rows for {key}")));
        }
        let state: CounterState = serde_json::from_value(actor.state.clone())?;
        let total = i64::from(state.total);
        let parity = if total % 2 == 0 { "even" } else { "odd" }.to_owned();
        let row = TotalRow { counter: key, total, parity, version: V };
        let rows = Rows::new().row("total", total, row.clone());
        Ok(if duplicate { rows.row("total", 0, row) } else { rows })
    }
}

/// A row of `totals` with a field no stored row has.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StrictRow {
    pub counter: String,
    pub missing: String,
}

/// `totals` read as [`StrictRow`].
pub struct Strict;

impl Projection for Strict {
    const NAME: &'static str = "totals";
    const VERSION: u32 = 1;
    const FILTERS: &'static [&'static str] = &["parity"];
    type Row = StrictRow;

    fn sources(&self) -> &[&str] {
        &["counter"]
    }

    async fn rows(&self, _: &SourceActor) -> Result<Rows<StrictRow>, HandlerError> {
        Ok(Rows::new())
    }
}

/// Every row of `totals` as `system` reads it: counter key to `(total, version of the writer)`.
pub async fn totals(system: &ActorSystem) -> BTreeMap<String, (i64, u32)> {
    let mut out = BTreeMap::new();
    let mut cursor = None;
    loop {
        let mut query = system.rows::<Totals>().limit(1000);
        if let Some(cursor) = cursor.take() {
            query = query.after(cursor);
        }
        let page = query.page().await.expect("a page of totals");
        out.extend(page.items.into_iter().map(|item| (item.row.counter, (item.row.total, item.row.version))));
        match page.next {
            Some(next) => cursor = Some(next),
            None => return out,
        }
    }
}
