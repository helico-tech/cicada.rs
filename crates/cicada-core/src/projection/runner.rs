//! The runner of a projection on a node (ADR 0102): the scan, the hints and the failing actors.
//!
//! One [`Runner`] per declared projection and started node works on its own version, one actor at a time: a scan at
//! start, after every `Resync` and every 60 seconds, after a store error's back-off, and after a try outside a scan
//! fixed the last failing actor; between its pages and while idle, the hints already received, each address once. A
//! failing actor keeps its old rows and is tried again after a back-off, in memory, in [`Work`], which `TestActors`
//! drives without a runner.
//!
//! Its sources are the types it names and the registered ones it takes by their contract, which each scan reads first.
//! A hint of an actor of a type that was not registered then starts a scan: a type is registered before any actor of it
//! exists, so that scan sees it. An actor of a type that is no source any more keeps its rows, and its hints are still
//! looked at, only to find that it is gone or made again: then its rows went, and readers are told.
//!
//! [`Work`] also sends the projection's own hints to its [`Hub`]: `changed` after a write of the version reads serve,
//! after an actor with rows found gone, and for a failing actor a scan no longer finds behind; `resync` when a scan, or
//! its own completion, finds the version reads serve or its completeness changed, and at the end of the scan that
//! follows a store error or a `Resync` of the actor feed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeDelta;
use futures::{FutureExt, StreamExt};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

use super::{
    Declared, FailingActor, Hub, ProjectionChange, ProjectionState, ProjectionStatus, STATUS_FAILING, SourceActor,
};
use crate::actor::panic_message;
use crate::address::{ActorAddress, TypeName};
use crate::change::{ActorChange, ActorChanges};
use crate::contract::Contract;
use crate::store::projection::{CompleteResult, Life, ProjectionRow, ReplaceResult};
use crate::store::{Backend, PageCursor, Store, StoreError, TypeDef};
use crate::task::AbortOnDrop;
use crate::time::{self, Timestamp};

/// The actors of one page of a scan.
const PAGE: usize = 100;
/// How often a runner scans when nothing else asks for it.
const SCAN_EVERY: Duration = Duration::from_secs(60);
/// The longest call of `rows`.
const ROWS_TIMEOUT: Duration = Duration::from_secs(60);
/// The first wait after a failure; it doubles with each next one.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);
/// The longest wait after a failure.
const MAX_BACKOFF: Duration = Duration::from_secs(5 * 60);
/// The most actors whose last rows a node remembers, to send no hint when they stay the same.
const MAX_SEEN: usize = 10_000;

/// The wait after the `tries`-th failure in a row: 1 second, doubling to 5 minutes.
fn backoff(tries: u32) -> Duration {
    let doublings = tries.saturating_sub(1).min(16);
    FIRST_BACKOFF.saturating_mul(1 << doublings).min(MAX_BACKOFF)
}

/// Why a runner's work ended early.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A higher version is complete: the runner stops.
    Superseded,
    /// The store failed in a way that is not one actor's.
    Store(StoreError),
    /// The node stops.
    Cancelled,
}

/// An actor whose last try failed.
struct Failure {
    error: String,
    tries: u32,
    /// When it may be tried again.
    next: Instant,
    /// The number of the last scan started when it last failed.
    scan: u64,
}

/// The registered types as the last scan found them.
struct Types {
    /// Every registered type; none before the first scan.
    known: HashSet<TypeName>,
    /// Those whose actors are sources: the named ones, registered or not, and the taken ones.
    sources: BTreeSet<TypeName>,
    /// Those whose actors may have rows: every type that was a source at a scan of this node, also when it is none now
    /// or is removed, and the others with rows in the store at a scan.
    with_rows: HashSet<TypeName>,
    /// The contract of each type that was last logged as no source, by its hash.
    logged: HashMap<TypeName, String>,
}

/// The rows of an actor as this node last found them in the store: after its own write, or equal to its own result.
struct Seen {
    life: Life,
    /// The version of the actor they were made from.
    version: i64,
    /// Their hash; `None` when this node does not know them, as with an actor whose type is no source any more.
    rows: Option<u64>,
}

impl Seen {
    /// Whether the rows cannot have been others since, when a write of `now` found them unchanged in the store, last
    /// handled at the version `before`. Another node may have written in between: a version this node did not see can
    /// have had other rows, which a reader got on that node's word or by itself. There is none when `before` is the
    /// version seen here; and none but `now` itself, whose rows are the same, when that is the next version.
    fn holds_until(&self, now: &Seen, before: i64) -> bool {
        let same = self.rows.is_some() && self.rows == now.rows;
        self.life == now.life && same && (before <= self.version || now.version <= self.version + 1)
    }
}

fn hash_of(rows: &[ProjectionRow]) -> u64 {
    let mut hasher = DefaultHasher::new();
    rows.hash(&mut hasher);
    hasher.finish()
}

#[derive(Default)]
struct WorkState {
    failing: BTreeMap<ActorAddress, Failure>,
    behind: u64,
    last_scan: Option<Instant>,
    stopped: bool,
    /// The number of the last scan started; 0 before the first.
    scans: u64,
    /// Set when a try outside a scan fixed the last failing actor: a scan may complete the version now.
    rescan: bool,
    /// The version reads serve and whether it is complete, as the last scan or completion found it.
    served: Option<(u32, bool)>,
    /// Set by a store error and a `Resync` of the actor feed: the next scan ends with a `resync`.
    resync: bool,
    /// What each actor had when it was last done, at most [`MAX_SEEN`]: a cache, without which a hint is sent.
    seen: HashMap<ActorAddress, Seen>,
}

impl WorkState {
    /// Notes what the actor at `address` has now.
    fn remember(&mut self, address: &ActorAddress, now: Seen) {
        if self.seen.len() >= MAX_SEEN && !self.seen.contains_key(address) {
            self.seen.clear();
        }
        self.seen.insert(address.clone(), now);
    }
}

/// A declared projection on a node: what its runner and `TestActors` share, and what its status reads.
pub(crate) struct Work {
    declared: Arc<dyn Declared>,
    store: Store,
    /// The types it names.
    named: BTreeSet<TypeName>,
    types: Mutex<Types>,
    state: Mutex<WorkState>,
    hub: Arc<Hub>,
}

impl Work {
    /// The work of `declared`, whose sources were checked, on `store`, with its hints sent to `hub`.
    pub(crate) fn new(declared: Arc<dyn Declared>, store: Store, hub: Arc<Hub>) -> Self {
        let named: BTreeSet<TypeName> = declared.sources().iter().filter_map(|s| TypeName::parse(s).ok()).collect();
        let types = Mutex::new(Types {
            known: HashSet::new(),
            sources: named.clone(),
            with_rows: named.iter().cloned().collect(),
            logged: HashMap::new(),
        });
        Self { declared, store, named, types, state: Mutex::default(), hub }
    }

    fn types(&self) -> std::sync::MutexGuard<'_, Types> {
        self.types.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Finds its sources among the types registered now, and forgets the failures of actors that are none any more.
    async fn find_types(&self) -> Result<(), StoreError> {
        let registered = self.store.list_types().await?;
        let mut sources = self.named.clone();
        sources.extend(registered.iter().filter(|def| self.takes(def)).map(|def| def.name.clone()));
        let known: HashSet<TypeName> = registered.into_iter().map(|def| def.name).collect();
        // A type refused before this node started, or that only other nodes take, can have rows too.
        let others: BTreeSet<TypeName> = {
            let types = self.types();
            known.iter().filter(|t| !sources.contains(*t) && !types.with_rows.contains(*t)).cloned().collect()
        };
        let handled =
            if others.is_empty() { others } else { self.store.projection_types(self.name(), &others).await? };
        self.state().failing.retain(|address, _| sources.contains(address.type_name()));
        let mut types = self.types();
        types.with_rows.extend(sources.iter().cloned().chain(handled));
        types.known = known;
        types.sources = sources;
        Ok(())
    }

    /// Whether it takes the type `def` by its contract; not when it panics, or when the contract does not decode, which
    /// is logged once for each contract.
    fn takes(&self, def: &TypeDef) -> bool {
        let taken = Contract::of(def).map_err(|e| e.to_string()).and_then(|contract| {
            catch_unwind(AssertUnwindSafe(|| self.declared.takes(&contract)))
                .map_err(|e| format!("takes panicked: {}", panic_message(&*e)))
        });
        taken.unwrap_or_else(|error| {
            let before = self.types().logged.insert(def.name.clone(), def.contract_hash.clone());
            if before.as_ref() != Some(&def.contract_hash) {
                tracing::warn!("Projection {}: the type {} is no source of it: {error}", self.name(), def.name);
            }
            false
        })
    }

    fn is_source(&self, address: &ActorAddress) -> bool {
        self.types().sources.contains(address.type_name())
    }

    pub(crate) fn name(&self) -> &'static str {
        self.declared.name()
    }

    fn version(&self) -> u32 {
        self.declared.version()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, WorkState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True once a higher complete version stopped it.
    #[cfg(feature = "testing")]
    pub(crate) fn stopped(&self) -> bool {
        self.state().stopped
    }

    /// Stops it, and logs that once: its hints end with a `resync`, as reads serve the higher version now.
    pub(crate) fn stop(&self) {
        let mut state = self.state();
        if !state.stopped {
            state.stopped = true;
            drop(state);
            tracing::warn!(
                "Projection {} version {} stops: a higher version is complete, so a newer node owns it now",
                self.name(),
                self.version()
            );
            self.hub.send(ProjectionChange::Resync);
            self.hub.close();
        }
    }

    /// True while its own version is the one reads serve, as last found.
    fn serving(&self) -> bool {
        self.state().served.is_some_and(|(version, _)| version == self.version())
    }

    /// Notes the version reads serve and whether it is complete; true when that differs from the last note.
    fn note(&self, served: (u32, bool)) -> bool {
        self.state().served.replace(served) != Some(served)
    }

    /// Asks the next scan to end with a `resync`.
    fn resync_after_scan(&self) {
        self.state().resync = true;
    }

    fn changed(&self, address: &ActorAddress) {
        self.hub.send(ProjectionChange::changed(address.clone()));
    }

    /// Notes what the actor at `address` has now; true when a reader of this node may have seen other rows. `unchanged`
    /// is the version last handled before, when the store had these rows already.
    fn see(&self, address: &ActorAddress, now: Seen, unchanged: Option<i64>) -> bool {
        let mut state = self.state();
        let same = unchanged.is_some_and(|before| state.seen.get(address).is_some_and(|s| s.holds_until(&now, before)));
        state.remember(address, now);
        !same
    }

    /// Notes that the actor at `address` is gone, and tells the readers: its delete took its rows from every version,
    /// the one reads serve too.
    fn gone(&self, address: &ActorAddress) {
        self.clear(address);
        self.state().seen.remove(address);
        self.changed(address);
    }

    /// Looks at the actor at `address`, whose type was a source and is none now: it keeps its rows until it is deleted.
    /// Its readers are told when it is gone, and when it may have been made again, as its delete took its rows then too.
    async fn no_source(&self, address: &ActorAddress) -> Result<(), Halt> {
        match self.store.projection_source(address).await {
            Ok(Some((record, life))) => {
                let same = self.state().seen.get(address).is_some_and(|seen| seen.life == life);
                if !same {
                    self.state().remember(address, Seen { life, version: record.version, rows: None });
                    self.changed(address);
                }
            }
            Ok(None) => self.gone(address),
            // It is there, but its life is not known.
            Err(StoreError::Corrupt(_)) => self.changed(address),
            Err(e) => return Err(Halt::Store(e)),
        }
        Ok(())
    }

    fn clear(&self, address: &ActorAddress) {
        let mut state = self.state();
        if state.failing.remove(address).is_some() && state.failing.is_empty() {
            state.rescan = true;
        }
    }

    /// True once since a try fixed the last failing actor.
    fn take_rescan(&self) -> bool {
        std::mem::take(&mut self.state().rescan)
    }

    fn fail(&self, address: &ActorAddress, error: String) {
        let now = Instant::now();
        let mut state = self.state();
        let tries = state.failing.get(address).map_or(1, |f| f.tries.saturating_add(1));
        let delay = backoff(tries);
        tracing::warn!(
            "Projection {} version {}: the rows of {address} failed; trying again in {delay:?}: {error}",
            self.name(),
            self.version()
        );
        let scan = state.scans;
        state.failing.insert(address.clone(), Failure { error, tries, next: now + delay, scan });
    }

    /// True while `address` waits out its back-off.
    fn waiting(&self, address: &ActorAddress) -> bool {
        self.state().failing.get(address).is_some_and(|f| f.next > Instant::now())
    }

    /// The failing actors whose back-off is over.
    fn due(&self) -> Vec<ActorAddress> {
        let now = Instant::now();
        self.state().failing.iter().filter(|(_, f)| f.next <= now).map(|(a, _)| a.clone()).collect()
    }

    /// The earliest next try of a failing actor.
    fn next_retry(&self) -> Option<Instant> {
        self.state().failing.values().map(|f| f.next).min()
    }

    /// Does `address`: reads it, calls `rows` and replaces its rows. True when rows were written.
    async fn actor(&self, address: &ActorAddress, cancel: &CancellationToken) -> Result<bool, Halt> {
        let (record, life) = match self.store.projection_source(address).await {
            Ok(Some(source)) => source,
            Ok(None) => {
                self.gone(address);
                return Ok(false);
            }
            Err(e @ StoreError::Corrupt(_)) => {
                self.fail(address, e.to_string());
                return Ok(false);
            }
            Err(e) => return Err(Halt::Store(e)),
        };
        let version = record.version;
        let rows = match self.call(SourceActor::from(record), cancel).await? {
            Ok(rows) => rows,
            Err(error) => {
                self.fail(address, error);
                return Ok(false);
            }
        };
        let now = Seen { life, version, rows: Some(hash_of(&rows)) };
        match self.store.replace_rows(self.name(), self.version(), address, life, version, rows).await {
            Ok(result @ (ReplaceResult::Replaced | ReplaceResult::Unchanged { .. })) => {
                self.clear(address);
                let unchanged = match result {
                    ReplaceResult::Unchanged { before } => Some(before),
                    _ => None,
                };
                if self.see(address, now, unchanged) && self.serving() {
                    self.changed(address);
                }
                Ok(unchanged.is_none())
            }
            Ok(ReplaceResult::Gone) => {
                self.gone(address);
                Ok(false)
            }
            // A newer result of its life is written, or a new life that its hint or the next scan does.
            Ok(ReplaceResult::Stale) => {
                self.clear(address);
                Ok(false)
            }
            Ok(ReplaceResult::Superseded) => Err(Halt::Superseded),
            Err(e @ (StoreError::Invalid(_) | StoreError::Corrupt(_))) => {
                self.fail(address, e.to_string());
                Ok(false)
            }
            Err(e) => Err(Halt::Store(e)),
        }
    }

    /// Calls `rows` on `actor` in a task of its own, for at most [`ROWS_TIMEOUT`]: its rows, or why there are none,
    /// a panic included. A stop aborts the call.
    async fn call(
        &self,
        actor: SourceActor,
        cancel: &CancellationToken,
    ) -> Result<Result<Vec<ProjectionRow>, String>, Halt> {
        let mut task = AbortOnDrop(tokio::spawn(self.declared.clone().rows(actor)));
        let joined = tokio::select! {
            biased;
            () = cancel.cancelled() => None,
            joined = timeout(ROWS_TIMEOUT, &mut task.0) => Some(joined),
        };
        Ok(match joined {
            None => {
                task.0.abort();
                let _ = (&mut task.0).await;
                return Err(Halt::Cancelled);
            }
            Some(Err(_)) => Err(format!("rows took more than {ROWS_TIMEOUT:?}")),
            Some(Ok(Ok(rows))) => rows,
            Some(Ok(Err(e))) if e.is_panic() => Err(format!("rows panicked: {}", panic_message(&*e.into_panic()))),
            Some(Ok(Err(e))) => Err(format!("rows did not end: {e}")),
        })
    }

    /// The status, read with the store's versions and time.
    pub(crate) async fn status(&self) -> Result<ProjectionStatus, StoreError> {
        let versions = self.store.projection_versions(self.name()).await?;
        let now = self.store.now().await?;
        let served_version = versions.iter().filter(|v| v.complete).map(|v| v.version).max();
        let here = Instant::now();
        // An instant of tokio's clock in store time, about.
        let at = |instant: Instant| -> Timestamp {
            let shifted = if instant >= here {
                TimeDelta::from_std(instant - here).ok().and_then(|d| now.checked_add_signed(d))
            } else {
                TimeDelta::from_std(here - instant).ok().and_then(|d| now.checked_sub_signed(d))
            };
            time::truncate(shifted.unwrap_or(now))
        };
        let state = self.state();
        let version = self.version();
        let projection_state = if state.stopped || served_version.is_some_and(|served| served > version) {
            ProjectionState::Stopped
        } else if served_version == Some(version) {
            ProjectionState::Complete
        } else {
            ProjectionState::Building
        };
        Ok(ProjectionStatus {
            name: self.name().to_owned(),
            version,
            served_version,
            state: projection_state,
            behind: state.behind,
            failing: state.failing.len() as u64,
            failing_actors: state
                .failing
                .iter()
                .take(STATUS_FAILING)
                .map(|(address, f)| FailingActor {
                    address: address.clone(),
                    error: f.error.clone(),
                    next_try: at(f.next),
                })
                .collect(),
            last_scan_at: state.last_scan.map(at),
            sources: self.types().sources.iter().map(|name| name.to_string()).collect(),
        })
    }
}

/// Runs one projection's [`Work`]: the scans, and the hints when it has a change feed.
pub(crate) struct Runner {
    work: Arc<Work>,
    hints: Option<ActorChanges>,
    /// The addresses to do next, each once, in the order received.
    pending: Vec<ActorAddress>,
    queued: HashSet<ActorAddress>,
    scan_due: bool,
}

impl Runner {
    /// A runner of `work`, with the hints of `hints` when given.
    pub(crate) fn new(work: Arc<Work>, hints: Option<ActorChanges>) -> Self {
        Self { work, hints, pending: Vec::new(), queued: HashSet::new(), scan_due: true }
    }

    /// Runs until `cancel` or until a higher version is complete, then closes the hints.
    pub(crate) async fn run(self, cancel: CancellationToken) {
        let work = self.work.clone();
        self.work(cancel).await;
        work.hub.close();
    }

    async fn work(mut self, cancel: CancellationToken) {
        let work = self.work.clone();
        // Before it, nothing is done: the back-off after a store error.
        let mut ready_at = Instant::now();
        let mut periodic = Instant::now() + SCAN_EVERY;
        let mut store_failures = 0u32;
        loop {
            if cancel.is_cancelled() {
                return;
            }
            self.receive();
            if work.take_rescan() {
                self.scan_due = true;
            }
            let now = Instant::now();
            if now >= periodic {
                self.scan_due = true;
                periodic = now + SCAN_EVERY;
            }
            let result = if now < ready_at {
                self.wait(&cancel, ready_at).await
            } else {
                for address in work.due() {
                    self.push(address);
                }
                // A due scan goes first, so hints that keep coming cannot hold it off: it does them between pages.
                if self.scan_due {
                    self.scan_due = false;
                    let scanned = self.scan(&cancel).await;
                    if scanned.is_ok() {
                        store_failures = 0;
                        periodic = Instant::now() + SCAN_EVERY;
                    }
                    scanned.map(|_| ())
                } else if !self.pending.is_empty() {
                    self.do_pending(&cancel).await
                } else {
                    let wake = work.next_retry().map_or(periodic, |retry| retry.min(periodic));
                    self.wait(&cancel, wake).await
                }
            };
            match result {
                Ok(()) => {}
                Err(Halt::Store(e)) => {
                    store_failures = store_failures.saturating_add(1);
                    let delay = backoff(store_failures);
                    tracing::warn!(
                        "Projection {} version {}: the store failed; scanning again in {delay:?}: {e}",
                        work.name(),
                        work.version()
                    );
                    self.scan_due = true;
                    work.resync_after_scan();
                    ready_at = Instant::now() + delay;
                }
                Err(Halt::Superseded) => {
                    work.stop();
                    return;
                }
                Err(Halt::Cancelled) => return,
            }
        }
    }

    /// Waits for a hint, for `wake` or for `cancel`.
    async fn wait(&mut self, cancel: &CancellationToken, wake: Instant) -> Result<(), Halt> {
        let woken = {
            let hint = async {
                match self.hints.as_mut() {
                    Some(hints) => hints.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Halt::Cancelled),
                change = hint => Some(change),
                () = sleep_until(wake) => None,
            }
        };
        match woken {
            Some(Some(change)) => self.take(change),
            // The store was closed: scans go on until the node stops.
            Some(None) => self.hints = None,
            None => {}
        }
        Ok(())
    }

    /// Takes the hints already received.
    fn receive(&mut self) {
        while let Some(hints) = self.hints.as_mut() {
            match hints.next().now_or_never() {
                Some(Some(change)) => self.take(change),
                Some(None) => self.hints = None,
                None => return,
            }
        }
    }

    fn take(&mut self, change: ActorChange) {
        match change {
            ActorChange::Changed { address } => {
                let types = self.work.types();
                let name = address.type_name();
                let unknown = !types.sources.contains(name) && !types.known.contains(name);
                let with_rows = types.with_rows.contains(name);
                drop(types);
                if unknown {
                    self.scan_due = true;
                }
                if with_rows {
                    self.push(address);
                }
            }
            ActorChange::Resync => {
                self.scan_due = true;
                self.work.resync_after_scan();
            }
        }
    }

    fn push(&mut self, address: ActorAddress) {
        if self.queued.insert(address.clone()) {
            self.pending.push(address);
        }
    }

    /// Does the addresses taken so far, each once, a failing one too, whatever its back-off.
    async fn do_pending(&mut self, cancel: &CancellationToken) -> Result<(), Halt> {
        let batch = std::mem::take(&mut self.pending);
        self.queued.clear();
        for address in &batch {
            if self.work.is_source(address) {
                self.work.actor(address, cancel).await?;
            } else {
                self.work.no_source(address).await?;
            }
        }
        Ok(())
    }

    /// One scan of the version: finds the source types, then does every actor it is behind on, in pages, with the hints
    /// received so far between them; then completes the version when no actor is failing. True when it wrote rows or
    /// completed the version.
    pub(crate) async fn scan(&mut self, cancel: &CancellationToken) -> Result<bool, Halt> {
        let work = self.work.clone();
        let (name, version) = (work.name(), work.version());
        let (number, mut resync) = {
            let mut state = work.state();
            state.scans += 1;
            (state.scans, std::mem::take(&mut state.resync))
        };
        let versions = work.store.projection_versions(name).await.map_err(Halt::Store)?;
        if versions.iter().any(|v| v.complete && v.version > version) {
            return Err(Halt::Superseded);
        }
        let complete = versions.iter().any(|v| v.complete && v.version == version);
        // Reads serve the highest complete version, or this one while none is complete.
        let served = versions.iter().filter(|v| v.complete).map(|v| v.version).max();
        if work.note(served.map_or((version, false), |served| (served, true))) {
            work.hub.send(ProjectionChange::Resync);
        }
        work.find_types().await.map_err(Halt::Store)?;
        let sources = work.types().sources.clone();
        let mut cursor: Option<PageCursor> = None;
        let mut found = HashSet::new();
        let mut wrote = false;
        loop {
            let page =
                work.store.projection_lag(name, version, &sources, cursor.as_ref(), PAGE).await.map_err(Halt::Store)?;
            for behind in page.items {
                if !work.waiting(&behind.address) {
                    wrote |= work.actor(&behind.address, cancel).await?;
                }
                found.insert(behind.address);
            }
            self.receive();
            self.do_pending(cancel).await?;
            match page.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        let (failing, written) = {
            let mut state = work.state();
            // An actor no longer behind has its rows, unless it failed during this scan, after its page: another node
            // wrote them.
            let mut written = Vec::new();
            state.failing.retain(|address, f| {
                let keep = found.contains(address) || f.scan >= number;
                if !keep {
                    written.push(address.clone());
                }
                keep
            });
            // This scan completes the version itself when it can.
            state.rescan = false;
            state.behind = found.len() as u64;
            state.last_scan = Some(Instant::now());
            (state.failing.len(), written)
        };
        if work.serving() {
            for address in &written {
                work.changed(address);
            }
        }
        if !complete && failing == 0 {
            match work.store.complete_projection(name, version).await.map_err(Halt::Store)? {
                CompleteResult::Completed => {
                    tracing::info!("Projection {name} version {version} is complete");
                    resync |= work.note((version, true));
                    wrote = true;
                }
                CompleteResult::Superseded => return Err(Halt::Superseded),
            }
        }
        if resync {
            work.hub.send(ProjectionChange::Resync);
        }
        Ok(wrote)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backoff_doubles_from_1_second_to_5_minutes() {
        let waits: Vec<u64> = (1..=11).map(|tries| backoff(tries).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
        assert_eq!(backoff(u32::MAX), MAX_BACKOFF);
        assert_eq!(backoff(0), FIRST_BACKOFF);
    }
}
