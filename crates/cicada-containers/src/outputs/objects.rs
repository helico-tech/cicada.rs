//! [`ObjectOutputStore`]: an [`OutputStore`] on a host's object store (feature `objects`, ADR 0095).

use std::collections::{BTreeMap, HashMap};
use std::error::Error as StdError;
use std::fmt;
use std::io;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt, stream};
use object_store::path::Path;
use object_store::{Error, GetOptions, ObjectMeta, ObjectStore, ObjectStoreExt, PutMode, PutPayload};
use serde::{Deserialize, Serialize};

use super::{
    LogEnd, OpenFile, OutputError, OutputErrorKind, OutputStore, StoredFile, StoredLine, check_container_name,
    clean_output_path, hex, is_safe_name, stored_name,
};
use crate::{CopyFile, LogCursor, LogLine, LogPage};

/// The folder under the prefix that holds one folder per container.
const CONTAINERS: &str = "containers";
/// How many empty parts in a row a file may have; a connection can give one now and then.
const MAX_EMPTY_PARTS: u32 = 100;
/// The folder under the prefix that holds the objects of [`ObjectOutputStore::check_create_only`] (ADR 0096).
const PROBES: &str = "probes";
/// The object that names a container's current generation.
const GEN: &str = "gen";
const LOG: &str = "log";
const FILES: &str = "files";
/// How many pages a block of the log holds.
const BLOCK_PAGES: u64 = 1000;
/// How many tries a call makes before it fails with `Unavailable`.
const TRIES: u32 = 3;
/// The first range `files` reads of a file's header; each next range is twice as long.
const HEADER_READ: u64 = 4096;
/// How many headers `files` reads at once.
const HEADER_READS: usize = 16;
/// How many containers' log ends a value remembers; a new one past it drops the one used longest ago.
const REMEMBERED: usize = 1024;

/// An [`OutputStore`] on a host's object store (Apache Arrow's `object_store`, re-exported by this crate), under a
/// prefix, so the nodes that share the object store share container outputs (feature `objects`, ADR 0095). It passes
/// `check_output_store` on `object_store`'s `InMemory` and `LocalFileSystem`. Clones, and other values on the same
/// object store and prefix, also on other nodes, share their outputs, and the guard of
/// [`append_logs`](OutputStore::append_logs) holds between them.
///
/// The host builds and configures the object store, so this store holds no credential. It writes with
/// `PutMode::Create` (create only if absent) and `PutMode::Overwrite`, and needs no object attributes. A backend that
/// refuses `Create`, such as `HttpStore` or S3 with conditional writes disabled, fails every append, and every first
/// write of a container, with [`Other`](OutputErrorKind::Other). A backend that ignores the condition and overwrites
/// would lose lines without an error: call [`check_create_only`](Self::check_create_only) once at start. It also needs
/// read-after-write and lists that show every completed write, as `InMemory`, `LocalFileSystem`, S3, Azure and GCS
/// give. The features `objects-aws` and `objects-azure` turn on object_store's S3 and Azure Blob backends; the store
/// passes `check_output_store` on RustFS and Azurite in the E2E suite. On `LocalFileSystem`, turn on
/// `with_fsync(true)`, so a write is on disk when the call returns, and `with_automatic_cleanup(true)`, so `remove`
/// leaves no empty folders.
///
/// **Layout.** Stable: later versions keep reading it. Every key is lowercase ASCII, without `#`; `C` is
/// `<prefix>/containers/<safe name>`, with the safe name of [`FolderOutputStore`](crate::FolderOutputStore), and
/// numbers have 20 digits:
///
/// ```text
/// C/gen                                      the current generation: 32 hex digits; absent = nothing stored
/// C/<gen>/log/<block>.<first>/<seq>.<first>  a page, created only if absent: {"call":"…","next":"…",
///                                            "bytes":<u64>,"cut":true,"lines":[…]}
/// C/<gen>/files/<sha256 of cleaned path>     a file: {"path":"<cleaned path>","mode":<u32>}, a newline, the contents
/// <prefix>/probes/<32 hex digits>            the object of check_create_only while it runs (ADR 0096)
/// ```
///
/// A page's `seq` counts pages from 0 and `first` is the number of lines before it; its block is `seq / 1000` and the
/// block's `first` that of its first page. The page before fixes both, so writers after one cursor write one key, and
/// `Create` lets one win: the others get [`Conflict`](OutputErrorKind::Conflict). `bytes` is the length of the lines'
/// texts up to and with the page (absent, it counts as 0), and `cut` is there when the log is cut after it. `call` is
/// the id of the `append_logs` call, so a write the object store retried after it had landed counts as stored. `remove`
/// deletes `C/gen` first, which makes the container fresh in one write, then the old generation's objects; the next
/// write starts a generation with a new random id. A call that finds the generation changed under it, an object gone
/// that a listing named, or a file replaced between the reads of its header, runs again, and fails with
/// [`Unavailable`](OutputErrorKind::Unavailable) after 3 tries.
///
/// **Remembered ends.** A value and its clones remember in memory, for up to 1024 containers (a new one past that drops
/// the one used longest ago), the end of each log that a call learned after reading `C/gen`: the generation, the
/// cursor, the line and byte counts, whether it is cut, and the next page's key. A new value, as after a restart of the
/// node, remembers nothing, so give one value to the log archiver and the container actors of a node. An `append_logs`
/// whose `after` is the remembered cursor of the generation it reads creates the next page without listing; a `log_end`
/// gives the remembered end while a `head` of the next page finds nothing, and lists otherwise. Both rest on two facts
/// of the layout: the remembered page exists while its generation is current, as ids never return and `remove` never
/// deletes a current generation's objects; and every page key follows an existing page, so the next key is free only
/// while the remembered page is the last. A stale end thus gives `Conflict` and stores nothing, never a lost or
/// repeated line, and `log_end` is as exact as a listing. A collision with another call's page, a restart, an error
/// other than a `Conflict` found by a listing, and a generation that is gone or another drop the entry, and so do
/// `remove` and `expire` of the container; a `Conflict` found by a listing keeps the end the listing learned.
///
/// **Requests.** `log_end` 4 (1 for nothing stored), 2 with a remembered end, 5 when another value appended after it;
/// `append_logs` 6 (5 for the first), 3 with a remembered end, and 1 more for a write the object store retried after
/// it landed; `read_logs` 3 and one per page it reads and 1 list per block of 1000 pages crossed, `put_file` 2 (3 for
/// the first write), `files` 2 and one per file (more for a header over 4 KiB: each next read is twice as long),
/// `read_file` and `open_file` 2, `remove` 3 and the deletes (2 for nothing stored). A list costs one request per 1000
/// keys. With a remembered end an idle container followed by the [`LogArchiver`](crate::LogArchiver) costs 2 requests
/// per round and no list, and a round that stores a page 5; a round of a new value that stores a page costs 7, as its
/// `log_end` remembers the end. The first round of a new container costs 9, as its log starts with an empty page.
///
/// **Expiry.** With [`with_retention_days`](Self::with_retention_days), [`expire`](Self::expire) removes the
/// containers whose newest object, as the object store lists it, is that many days old, as
/// [`FolderOutputStore::expire`](crate::FolderOutputStore::expire) does for folders. It takes no lock, so a write that
/// overlaps a removal can be lost, on any node: choose days longer than the longest quiet run. A lifecycle rule by age
/// on the bucket is no substitute, as it also deletes old pages of a long, live log.
///
/// **Errors.** A refused `Create` (`NotImplemented` or `NotSupported`) is `Other`, its message naming create-only
/// writes. A failure whose cause holds an I/O error of a transient kind (a timeout, an interruption, a busy or full
/// disk, a lost connection) is `Unavailable`, and so, with `objects-aws` or `objects-azure`, is one whose cause holds
/// an `object_store::client::HttpError` of kind `Connect`, `Request`, `Timeout` or `Interrupted`. Every other error,
/// a 401 or 403 and an HTTP status left after object_store's own retries included, and any the store cannot tell, is
/// `Other`. Messages name the container and the cause, never a key or a host path; the full error goes to `tracing` at
/// debug level.
///
/// ```
/// use std::sync::Arc;
///
/// use cicada_containers::object_store::memory::InMemory;
/// use cicada_containers::{CopyFile, ObjectOutputStore, OutputStore, check_output_store};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let store = ObjectOutputStore::new(Arc::new(InMemory::new()), "outputs");
/// store.put_file("Job", &CopyFile::new("/out/report.txt", "done")).await?;
/// assert_eq!(store.read_file("Job", "/out/report.txt").await?.unwrap().contents, b"done");
///
/// check_output_store(&store).await; // the rules of the trait hold
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct ObjectOutputStore {
    store: Arc<dyn ObjectStore>,
    prefix: Path,
    /// The log ends this value and its clones remember.
    ends: Arc<Mutex<Ends>>,
    retention: Option<NonZeroU32>,
}

impl ObjectOutputStore {
    /// A store on `store` under `prefix`, such as `"outputs"` or `Path::default()` for the root; without a retention,
    /// and remembering no log's end. It touches nothing until a call.
    pub fn new(store: Arc<dyn ObjectStore>, prefix: impl Into<Path>) -> Self {
        Self { store, prefix: prefix.into(), ends: Arc::default(), retention: None }
    }

    /// The store with a retention of `days`, for [`expire`](Self::expire).
    pub fn with_retention_days(self, days: NonZeroU32) -> Self {
        Self { retention: Some(days), ..self }
    }

    /// Removes, as [`remove`](OutputStore::remove) does, each container under `<prefix>/containers/` with a name the
    /// store makes whose last write, the newest `last_modified` of its objects as the object store lists them, is at
    /// least the retention's days old, and gives how many it removed. Without a retention it gives 0 and makes no
    /// request. It reads no object: one list of `<prefix>/containers/` (a request per 1000 objects) finds the old
    /// containers, and each is listed again just before its removal, which skips it, uncounted, when it was written
    /// meanwhile or is empty, as when another node removed it. Each removal costs that list, 3 requests and the
    /// deletes. Objects elsewhere, and keys under `containers/` that the store does not make, stay. It tries every
    /// container, then fails with the first error, which names the container by its safe name.
    ///
    /// It is for outputs the container actor's `output_retention` never removes: those of an actor that was deleted
    /// or is gone. Call it from an `App::task`, such as hourly. The times are the object store's, against this node's
    /// clock; one in the future keeps the container. There is no lock: a write that lands after the second list and
    /// before the removal is lost, and so are the outputs of a running container that stays quiet for the days, so
    /// choose days longer than the longest quiet run. An append on any node that overlaps the removal fails with
    /// `Conflict` and writes nothing; the log archiver then stores a running container's log again from its start.
    /// Every node that runs it lists the prefix, so run it on one node, or at a longer period; several at once are
    /// safe, and their counts may then include a container another removed.
    pub async fn expire(&self) -> Result<u64, OutputError> {
        self.expire_except(|_| false).await
    }

    /// As [`expire`](Self::expire), but leaves each container for which `spared` is true, whatever its age, as
    /// [`FolderOutputStore::expire_except`](crate::FolderOutputStore::expire_except) does.
    pub async fn expire_except(&self, spared: impl Fn(&str) -> bool + Send) -> Result<u64, OutputError> {
        let Some(days) = self.retention else { return Ok(0) };
        let max_age = Duration::from_secs(u64::from(days.get()) * 24 * 60 * 60);
        let containers = self.prefix.clone().join(CONTAINERS);
        let listed = self.store.list(Some(&containers)).try_collect::<Vec<ObjectMeta>>().await;
        let listed = listed.map_err(|e| expire_failed("listing the containers", e))?;
        // The newest time of each container folder whose name the store makes; an object right under `containers/`
        // is not one.
        let mut newest: BTreeMap<String, SystemTime> = BTreeMap::new();
        for meta in listed {
            let Some(mut parts) = meta.location.prefix_match(&containers) else { continue };
            let Some(name) = parts.next() else { continue };
            if parts.next().is_none() || !is_safe_name(name.as_ref()) {
                continue;
            }
            let time = SystemTime::from(meta.last_modified);
            newest.entry(name.as_ref().to_owned()).and_modify(|last| *last = time.max(*last)).or_insert(time);
        }
        let mut removed = 0;
        let mut first_error = None;
        for (name, last) in newest {
            if spared(&name) || !is_old(last, max_age) {
                continue;
            }
            let c = Keys { name: &name, root: containers.clone().join(name.as_str()) };
            match self.expire_container(&c, max_age).await {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(error) => {
                    first_error
                        .get_or_insert_with(|| OutputError::new(error.kind, format!("expire: {}", error.message)));
                }
            }
        }
        first_error.map_or(Ok(removed), Err)
    }

    /// Lists the old container `c` again and removes it when it is still old; whether it did.
    async fn expire_container(&self, c: &Keys<'_>, max_age: Duration) -> Result<bool, OutputError> {
        let listed = self.store.list(Some(&c.root)).try_collect::<Vec<ObjectMeta>>().await;
        let listed = listed.map_err(|e| c.failed("listing the container", Call::List, e))?;
        let Some(last) = listed.iter().map(|meta| SystemTime::from(meta.last_modified)).max() else { return Ok(false) };
        if !is_old(last, max_age) {
            return Ok(false);
        }
        self.remove_container(c).await?;
        Ok(true)
    }

    /// The log ends this value remembers.
    fn ends(&self) -> MutexGuard<'_, Ends> {
        self.ends.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The remembered end of `c`'s log in generation `id`; an entry of another generation goes.
    fn remembered(&self, c: &Keys<'_>, id: &str) -> Option<End> {
        self.ends().get(c.root.as_ref(), id)
    }

    fn remember(&self, c: &Keys<'_>, id: &str, end: End) {
        self.ends().put(c.root.as_ref(), id, end);
    }

    fn forget(&self, c: &Keys<'_>) {
        self.ends().forget(c.root.as_ref());
    }

    /// Forgets `c`'s log end after a failed try, but not after a `Conflict` that a listing found: that end is true.
    fn forget_after<T>(&self, c: &Keys<'_>, step: &Step<T>) {
        match step {
            Err(Fail::Restart) => self.forget(c),
            Err(Fail::Stop(error)) if error.kind != OutputErrorKind::Conflict => self.forget(c),
            _ => {}
        }
    }

    /// Checks that the object store keeps create-only writes, on which the guard of
    /// [`append_logs`](OutputStore::append_logs) rests (ADR 0096): an S3-compatible store that ignores `If-None-Match`
    /// answers `Ok` to every writer, so two nodes after one cursor would both store a page and lines would be lost
    /// without an error. Call it once at start and stop on an error; the store never calls it on its own.
    ///
    /// It creates `<prefix>/probes/<32 hex digits>` with `PutMode::Create`, creates it again, and deletes it: 3
    /// requests, touching no container. It succeeds only when the second create fails with `AlreadyExists`. A second
    /// create that succeeds, and a refused `Create`, are [`Other`](OutputErrorKind::Other), naming create-only writes;
    /// other errors map as the store's calls do. After a first create that succeeded it deletes the probe whatever the
    /// second gave, and returns the first error. It proves only that the condition is honoured once, not that racing
    /// writers get one winner or that reads see every completed write: those rest on the backend's documents. A crash
    /// between the creates and the delete, or a first create that timed out after it landed, leaves one small object
    /// under `probes/`, which nothing reads.
    pub async fn check_create_only(&self) -> Result<(), OutputError> {
        let key = self.prefix.clone().join(PROBES).join(new_id());
        let probe = || PutPayload::from_static(b"cicada create-only check");
        let created = self.store.put_opts(&key, probe(), PutMode::Create.into()).await;
        created.map_err(|e| probe_failed("creating a probe", Call::Create, e))?;
        let again = match self.store.put_opts(&key, probe(), PutMode::Create.into()).await {
            Err(Error::AlreadyExists { .. }) => Ok(()),
            Ok(_) => Err(OutputError::new(
                OutputErrorKind::Other,
                format!("{CHECK}: the object store overwrote an object on a create-only write (PutMode::Create)"),
            )),
            Err(error) => Err(probe_failed("creating the probe again", Call::Create, error)),
        };
        let deleted = match self.store.delete(&key).await {
            Ok(()) | Err(Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(probe_failed("deleting the probe", Call::Delete, error)),
        };
        again.and(deleted)
    }

    /// The keys of `container`, or `Invalid` for a name outside [`check_container_name`].
    fn container<'a>(&self, container: &'a str) -> Result<Keys<'a>, OutputError> {
        check_container_name(container)?;
        let root = self.prefix.clone().join(CONTAINERS).join(stored_name(container));
        Ok(Keys { name: container, root })
    }

    /// The current generation's id, `None` when nothing is stored.
    async fn read_gen(&self, c: &Keys<'_>) -> Result<Option<String>, OutputError> {
        let what = "reading the generation";
        let got = match self.store.get(&c.gen_key()).await {
            Ok(got) => got,
            Err(Error::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(c.failed(what, Call::Get, error)),
        };
        let bytes = got.bytes().await.map_err(|e| c.failed(what, Call::Get, e))?;
        match std::str::from_utf8(&bytes) {
            Ok(id) if is_id(id) => Ok(Some(id.to_owned())),
            _ => Err(c.damaged("the generation is not 32 hex digits")),
        }
    }

    /// Starts a generation with a new id; the winner's id when another writer started one first.
    async fn create_gen(&self, c: &Keys<'_>) -> Step<String> {
        let id = new_id();
        match self.store.put_opts(&c.gen_key(), PutPayload::from(id.clone()), PutMode::Create.into()).await {
            Ok(_) => Ok(id),
            Err(Error::AlreadyExists { .. }) => self.read_gen(c).await?.ok_or(Fail::Restart),
            Err(error) => Err(c.failed("starting a generation", Call::Create, error).into()),
        }
    }

    /// The current generation, started when nothing is stored.
    async fn gen_or_create(&self, c: &Keys<'_>) -> Step<String> {
        match self.read_gen(c).await? {
            Some(id) => Ok(id),
            None => self.create_gen(c).await,
        }
    }

    /// The blocks of generation `id`'s log as `(block, first)`, in block order.
    async fn blocks(&self, c: &Keys<'_>, id: &str) -> Result<Vec<(u64, u64)>, OutputError> {
        let listed = self.store.list_with_delimiter(Some(&c.log(id))).await;
        let listed = listed.map_err(|e| c.failed("listing the log", Call::List, e))?;
        let mut blocks: Vec<(u64, u64)> =
            listed.common_prefixes.iter().filter_map(|prefix| parse_part(prefix.filename()?)).collect();
        blocks.sort_unstable();
        Ok(blocks)
    }

    /// The pages of a block, in page order; an empty folder, or a staged file on disk, gives none.
    async fn pages(&self, c: &Keys<'_>, id: &str, block: (u64, u64)) -> Result<Vec<PageAt>, OutputError> {
        let listed = self.store.list_with_delimiter(Some(&c.block(id, block))).await;
        let listed = listed.map_err(|e| c.failed("listing the log", Call::List, e))?;
        let mut pages: Vec<PageAt> = (listed.objects.iter())
            .filter_map(|meta| parse_part(meta.location.filename()?))
            .filter(|(seq, _)| seq / BLOCK_PAGES == block.0)
            .map(|(seq, first)| PageAt { seq, first, block_first: block.1 })
            .collect();
        pages.sort_unstable_by_key(|page| page.seq);
        Ok(pages)
    }

    /// The page at `at`; a restart when it is gone, as a `remove` deletes it.
    async fn read_page(&self, c: &Keys<'_>, id: &str, at: PageAt) -> Step<PageIn> {
        let what = "reading a log page";
        let got = match self.store.get(&c.page(id, at)).await {
            Ok(got) => got,
            Err(Error::NotFound { .. }) => return Err(Fail::Restart),
            Err(error) => return Err(c.failed(what, Call::Get, error).into()),
        };
        let bytes = got.bytes().await.map_err(|e| c.failed(what, Call::Get, e))?;
        serde_json::from_slice(&bytes).map_err(|e| c.damaged(format!("a log page is not a page: {e}")).into())
    }

    /// The end of generation `id`'s log: the last page of the last block that has one.
    async fn find_end(&self, c: &Keys<'_>, id: &str) -> Step<End> {
        let mut blocks = self.blocks(c, id).await?;
        while let Some(block) = blocks.pop() {
            let Some(&last) = self.pages(c, id, block).await?.last() else { continue };
            let page = self.read_page(c, id, last).await?;
            let lines = page.lines.len() as u64;
            let mut end = LogEnd::new(Some(page.next), last.first + lines, page.bytes);
            end.cut = page.cut;
            return Ok(End { end, next: last.after(lines) });
        }
        Ok(End { end: LogEnd::default(), next: PageAt::FIRST })
    }

    async fn log_end_once(&self, c: &Keys<'_>) -> Step<LogEnd> {
        let step = self.log_end_try(c).await;
        self.forget_after(c, &step);
        step
    }

    async fn log_end_try(&self, c: &Keys<'_>) -> Step<LogEnd> {
        let Some(id) = self.read_gen(c).await? else {
            self.forget(c);
            return Ok(LogEnd::default());
        };
        // A remembered end is still the end while its next page is absent: see the type's Remembered ends.
        if let Some(end) = self.remembered(c, &id) {
            match self.store.head(&c.page(&id, end.next)).await {
                Err(Error::NotFound { .. }) => return Ok(end.end),
                Ok(_) => {} // another value appended
                Err(error) => return Err(c.failed("reading a log page", Call::Get, error).into()),
            }
        }
        let end = self.find_end(c, &id).await?;
        self.remember(c, &id, end);
        Ok(end.end)
    }

    /// One try of `append_logs`: the steps of ADR 0095, without the listing when the remembered end applies.
    async fn append_once(&self, c: &Keys<'_>, after: Option<LogCursor>, call: &str, page: &LogPage) -> Step<u64> {
        let step = self.append_try(c, after, call, page).await;
        self.forget_after(c, &step);
        step
    }

    async fn append_try(&self, c: &Keys<'_>, after: Option<LogCursor>, call: &str, page: &LogPage) -> Step<u64> {
        let id = match self.read_gen(c).await? {
            Some(id) => id,
            None => {
                self.forget(c);
                if after.is_some() {
                    return Err(c.conflict(None, after).into());
                }
                self.create_gen(c).await?
            }
        };
        // The remembered end of this generation at `after` gives the next page's key; a listing gives it otherwise.
        let end = match self.remembered(c, &id) {
            Some(end) if end.end.cursor == after => end,
            _ => {
                let end = self.find_end(c, &id).await?;
                self.remember(c, &id, end);
                if end.end.cursor != after {
                    return Err(c.conflict(end.end.cursor, after).into());
                }
                end
            }
        };
        let lines = page.lines.len() as u64;
        let mut stored = LogEnd::new(Some(page.next), end.end.lines + lines, end.end.bytes + page.text_bytes());
        stored.cut = page.cut;
        let object = PageOut { call, next: &page.next, bytes: stored.bytes, cut: page.cut, lines: &page.lines };
        let object = serde_json::to_vec(&object).map_err(|e| c.other(format!("a page is not JSON: {e}")))?;
        let options = PutMode::Create.into();
        match self.store.put_opts(&c.page(&id, end.next), PutPayload::from(object), options).await {
            Ok(_) => {}
            Err(Error::AlreadyExists { .. }) => {
                if self.read_page(c, &id, end.next).await?.call != call {
                    self.forget(c);
                    let message =
                        format!("logs of {}: another append stored the page after {} first", c.name, show(after));
                    return Err(OutputError::new(OutputErrorKind::Conflict, message).into());
                }
            }
            Err(error) => return Err(c.failed("writing a log page", Call::Create, error).into()),
        }
        if self.read_gen(c).await?.as_deref() != Some(id.as_str()) {
            return Err(Fail::Restart);
        }
        self.remember(c, &id, End { end: stored, next: end.next.after(lines) });
        Ok(stored.lines)
    }

    /// One try of `read_logs`, from the block of `from` on, up to the first gap.
    async fn read_logs_once(&self, c: &Keys<'_>, from: u64, limit: u32) -> Step<Vec<StoredLine>> {
        let Some(id) = self.read_gen(c).await? else { return Ok(Vec::new()) };
        let blocks = self.blocks(c, &id).await?;
        let Some(start) = blocks.iter().rposition(|(_, first)| *first <= from) else { return Ok(Vec::new()) };
        let mut lines = Vec::new();
        // The page that must come next; `None` before the first page read.
        let mut expected: Option<PageAt> = None;
        for &block in &blocks[start..] {
            if expected.is_some_and(|next| (next.block(), next.block_first) != block) {
                break; // a gap
            }
            let pages = self.pages(c, &id, block).await?;
            let begin = match expected {
                Some(_) => 0,
                None => match pages.iter().rposition(|page| page.first <= from) {
                    Some(begin) => begin,
                    None => break,
                },
            };
            for &at in &pages[begin..] {
                if expected.is_some_and(|next| next != at) {
                    return Ok(lines); // a gap: a `remove` is deleting pages
                }
                let page = self.read_page(c, &id, at).await?;
                expected = Some(at.after(page.lines.len() as u64));
                for (number, line) in (at.first..).zip(page.lines) {
                    if number >= from {
                        lines.push(StoredLine::new(number, line));
                        if lines.len() == limit as usize {
                            return Ok(lines);
                        }
                    }
                }
            }
        }
        Ok(lines)
    }

    async fn put_file_once(&self, c: &Keys<'_>, path: &str, object: &[u8]) -> Step<()> {
        let id = self.gen_or_create(c).await?;
        let written = self.store.put(&c.file(&id, path), PutPayload::from(object.to_vec())).await;
        written.map_err(|e| c.failed(&format!("writing {path}"), Call::Overwrite, e))?;
        Ok(())
    }

    async fn files_once(&self, c: &Keys<'_>) -> Step<Vec<StoredFile>> {
        let Some(id) = self.read_gen(c).await? else { return Ok(Vec::new()) };
        let listed = self.store.list(Some(&c.files(&id))).try_collect::<Vec<ObjectMeta>>().await;
        let listed = listed.map_err(|e| c.failed("listing the files", Call::List, e))?;
        let headers = stream::iter(listed).map(|meta| self.read_header(c, meta)).buffer_unordered(HEADER_READS);
        let mut files: Vec<StoredFile> = headers.try_collect().await?;
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// The path, size and mode of a listed file, from ranges of its header that stop at the object's size. The later
    /// ranges must come from the version of the first: a `put_file` in between restarts the call.
    async fn read_header(&self, c: &Keys<'_>, meta: ObjectMeta) -> Step<StoredFile> {
        let what = "reading a file's header";
        let mut size = meta.size;
        let mut bytes = Vec::new();
        let mut length = HEADER_READ;
        let mut e_tag: Option<String> = None;
        loop {
            let start = bytes.len() as u64;
            if start >= size {
                return Err(c.damaged("a file has no header line").into());
            }
            let range = start..start.saturating_add(length).min(size);
            let options = GetOptions::new().with_range(Some(range)).with_if_match(e_tag.clone());
            let got = match self.store.get_opts(&meta.location, options).await {
                Ok(got) => got,
                Err(Error::NotFound { .. } | Error::Precondition { .. }) => return Err(Fail::Restart),
                Err(error) => return Err(c.failed(what, Call::Get, error).into()),
            };
            size = got.meta.size;
            if e_tag.is_none() {
                e_tag = got.meta.e_tag.clone();
            }
            let chunk = got.bytes().await.map_err(|e| c.failed(what, Call::Get, e))?;
            if chunk.is_empty() {
                return Err(c.damaged("a file has no header line").into());
            }
            bytes.extend_from_slice(&chunk);
            if let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') {
                let header = c.header(&bytes[..newline], meta.location.filename())?;
                return Ok(StoredFile::new(header.path, size.saturating_sub(newline as u64 + 1), header.mode));
            }
            length = length.saturating_mul(2);
        }
    }

    async fn read_file_once(&self, c: &Keys<'_>, path: String) -> Result<Option<CopyFile>, OutputError> {
        let Some(id) = self.read_gen(c).await? else { return Ok(None) };
        let what = format!("reading {path}");
        let key = c.file(&id, &path);
        let got = match self.store.get(&key).await {
            Ok(got) => got,
            Err(Error::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(c.failed(&what, Call::Get, error)),
        };
        let bytes = got.bytes().await.map_err(|e| c.failed(&what, Call::Get, e))?;
        let Some(newline) = bytes.iter().position(|byte| *byte == b'\n') else {
            return Err(c.damaged("a file has no header line"));
        };
        let header = c.header(&bytes[..newline], key.filename())?;
        Ok(Some(CopyFile { path: header.path, contents: bytes[newline + 1..].to_vec(), mode: header.mode }))
    }

    /// The file at the cleaned `path`: its header is read here, and the contents after it as they are asked for.
    async fn open_file_at(&self, c: &Keys<'_>, path: &str) -> Result<Option<OpenFile>, OutputError> {
        let Some(id) = self.read_gen(c).await? else { return Ok(None) };
        let what = format!("reading {path}");
        let key = c.file(&id, path);
        let got = match self.store.get(&key).await {
            Ok(got) => got,
            Err(Error::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(c.failed(&what, Call::Get, error)),
        };
        let size = got.meta.size;
        let mut parts = got.into_stream();
        let mut read = Vec::new();
        let newline = loop {
            let Some(part) = parts.next().await else { return Err(c.damaged("a file has no header line")) };
            let searched = read.len();
            read.extend_from_slice(&part.map_err(|e| c.failed(&what, Call::Get, e))?);
            if let Some(at) = read[searched..].iter().position(|byte| *byte == b'\n') {
                break searched + at;
            }
        };
        let header = c.header(&read[..newline], key.filename())?;
        let first = read.split_off(newline + 1);
        let name = c.name.to_owned();
        // `object_store` gives empty parts without end for a file on a local disk that got shorter while it is read.
        let mut empty = 0;
        let rest = parts.map(move |part| {
            let part = part.map_err(|e| failed_call(&name, &what, Call::Get, e))?;
            empty = if part.is_empty() { empty + 1 } else { 0 };
            if empty > MAX_EMPTY_PARTS {
                let why = format!("outputs of {name}: {what}: the file is shorter than it was");
                return Err(OutputError::new(OutputErrorKind::Other, why));
            }
            Ok(part.into())
        });
        let contents = stream::iter((!first.is_empty()).then_some(Ok(first))).chain(rest);
        Ok(Some(OpenFile::new(header.path, size.saturating_sub(newline as u64 + 1), header.mode, contents)))
    }
}

/// Runs a try of a call up to [`TRIES`] times while it asks for a restart, then fails with `Unavailable`.
macro_rules! tries {
    ($c:expr, $try:expr) => {{
        let mut result = Err($c.no_more_tries());
        for _ in 0..TRIES {
            match $try.await {
                Err(Fail::Restart) => continue,
                done => {
                    result = done.map_err(Fail::into_error);
                    break;
                }
            }
        }
        result
    }};
}

#[async_trait]
impl OutputStore for ObjectOutputStore {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        let c = self.container(container)?;
        tries!(c, self.log_end_once(&c))
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        let c = self.container(container)?;
        let call = new_id();
        tries!(c, self.append_once(&c, after.copied(), &call, page))
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        let c = self.container(container)?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        tries!(c, self.read_logs_once(&c, from, limit))
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        let c = self.container(container)?;
        let path = clean_output_path(&file.path)?;
        let header = Header { path: path.clone(), mode: file.mode };
        let mut object = serde_json::to_vec(&header).map_err(|e| c.other(format!("a header is not JSON: {e}")))?;
        object.push(b'\n');
        object.extend_from_slice(&file.contents);
        tries!(c, self.put_file_once(&c, &path, &object))
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        let c = self.container(container)?;
        tries!(c, self.files_once(&c))
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        let c = self.container(container)?;
        let path = clean_output_path(path)?;
        self.read_file_once(&c, path).await
    }

    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        let c = self.container(container)?;
        self.open_file_at(&c, &clean_output_path(path)?).await
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        let c = self.container(container)?;
        self.remove_container(&c).await
    }
}

impl ObjectOutputStore {
    /// `remove` of `c`: forgets its log end, deletes `gen`, then the objects of every other generation.
    async fn remove_container(&self, c: &Keys<'_>) -> Result<(), OutputError> {
        self.forget(c);
        match self.store.delete(&c.gen_key()).await {
            Ok(()) | Err(Error::NotFound { .. }) => {}
            Err(error) => return Err(c.failed("deleting the generation", Call::Delete, error)),
        }
        // List first, then read the generation: a listed object of another generation is dead (ADR 0095).
        let listed = self.store.list(Some(&c.root)).map_ok(|meta| meta.location).try_collect::<Vec<Path>>().await;
        let listed = listed.map_err(|e| c.failed("listing the container", Call::List, e))?;
        if listed.is_empty() {
            return Ok(());
        }
        let live = self.read_gen(c).await?.map(|id| c.generation(&id));
        let gen_key = c.gen_key();
        let dead: Vec<Path> = (listed.into_iter())
            .filter(|key| *key != gen_key && live.as_ref().is_none_or(|live| !key.prefix_matches(live)))
            .collect();
        if dead.is_empty() {
            return Ok(());
        }
        let mut deleted = self.store.delete_stream(stream::iter(dead.into_iter().map(Ok)).boxed());
        let mut first_error = None;
        while let Some(result) = deleted.next().await {
            match result {
                Ok(_) | Err(Error::NotFound { .. }) => {}
                Err(error) => {
                    first_error.get_or_insert_with(|| c.failed("deleting old objects", Call::Delete, error));
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

/// The keys of one container, and its errors.
struct Keys<'a> {
    name: &'a str,
    /// `<prefix>/containers/<safe name>`.
    root: Path,
}

impl Keys<'_> {
    fn gen_key(&self) -> Path {
        self.root.clone().join(GEN)
    }

    fn generation(&self, id: &str) -> Path {
        self.root.clone().join(id)
    }

    fn log(&self, id: &str) -> Path {
        self.generation(id).join(LOG)
    }

    fn block(&self, id: &str, (block, first): (u64, u64)) -> Path {
        self.log(id).join(part(block, first))
    }

    fn page(&self, id: &str, at: PageAt) -> Path {
        self.block(id, (at.block(), at.block_first)).join(part(at.seq, at.first))
    }

    fn files(&self, id: &str) -> Path {
        self.generation(id).join(FILES)
    }

    /// The key of the file at the cleaned `path`.
    fn file(&self, id: &str, path: &str) -> Path {
        self.files(id).join(hex(path.as_bytes()))
    }

    /// A file's header, checked against the last part of its key.
    fn header(&self, line: &[u8], key: Option<&str>) -> Result<Header, OutputError> {
        let header: Header =
            serde_json::from_slice(line).map_err(|e| self.damaged(format!("a file's header is not JSON: {e}")))?;
        if key != Some(hex(header.path.as_bytes()).as_str()) {
            return Err(self.damaged(format!("the file {} is under another key", header.path)));
        }
        Ok(header)
    }

    fn conflict(&self, stored: Option<LogCursor>, after: Option<LogCursor>) -> OutputError {
        let message = format!("logs of {}: the stored cursor is {}, not {}", self.name, show(stored), show(after));
        OutputError::new(OutputErrorKind::Conflict, message)
    }

    fn other(&self, what: impl fmt::Display) -> OutputError {
        OutputError::new(OutputErrorKind::Other, format!("outputs of {}: {what}", self.name))
    }

    fn damaged(&self, what: impl fmt::Display) -> OutputError {
        OutputError::new(OutputErrorKind::Other, format!("outputs of {} are damaged: {what}", self.name))
    }

    fn no_more_tries(&self) -> OutputError {
        let message =
            format!("outputs of {}: the container changed under each of {TRIES} tries, as by a `remove`", self.name);
        OutputError::new(OutputErrorKind::Unavailable, message)
    }

    fn failed(&self, what: &str, call: Call, error: Error) -> OutputError {
        failed_call(self.name, what, call, error)
    }
}

/// The error of a failed call to the object store for the container `name`, by its cause (ADR 0095). The message holds
/// no key or host path; the full error goes to `tracing`.
fn failed_call(name: &str, what: &str, call: Call, error: Error) -> OutputError {
    tracing::debug!(container = name, what, error = %error, "a call to the object store failed");
    map_error(&format!("outputs of {name}"), what, call, &error)
}

/// What [`ObjectOutputStore::check_create_only`] calls itself in its errors.
const CHECK: &str = "the create-only check of the object store";

/// The error of the list of [`ObjectOutputStore::expire`], as [`map_error`] gives it.
fn expire_failed(what: &str, error: Error) -> OutputError {
    tracing::debug!(what, error = %error, "a call to the object store failed in expire");
    map_error("expire", what, Call::List, &error)
}

/// Whether `last` is at least `max_age` before now; a time in the future is not.
fn is_old(last: SystemTime, max_age: Duration) -> bool {
    SystemTime::now().duration_since(last).is_ok_and(|age| age >= max_age)
}

/// The log ends a value and its clones remember, by container root (decisions in the type's Remembered ends).
#[derive(Default)]
struct Ends {
    entries: HashMap<String, Remembered>,
    /// The uses so far: an entry's `used` is the count at its last use.
    uses: u64,
}

/// What a value remembers of one container: the end of its log in a generation.
struct Remembered {
    id: String,
    end: End,
    used: u64,
}

impl fmt::Debug for Ends {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ends({} remembered)", self.entries.len())
    }
}

impl Ends {
    /// The remembered end of the container at `root` in generation `id`; an entry of another generation goes.
    fn get(&mut self, root: &str, id: &str) -> Option<End> {
        if self.entries.get(root)?.id != id {
            self.entries.remove(root);
            return None;
        }
        self.uses += 1;
        let entry = self.entries.get_mut(root)?;
        entry.used = self.uses;
        Some(entry.end)
    }

    /// Remembers `end` in generation `id`; a new container in a full memory drops the one used longest ago.
    fn put(&mut self, root: &str, id: &str, end: End) {
        if self.entries.len() >= REMEMBERED && !self.entries.contains_key(root) {
            let oldest = self.entries.iter().min_by_key(|(_, entry)| entry.used).map(|(root, _)| root.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.uses += 1;
        self.entries.insert(root.to_owned(), Remembered { id: id.to_owned(), end, used: self.uses });
    }

    fn forget(&mut self, root: &str) {
        self.entries.remove(root);
    }
}

/// The error of a failed call of [`ObjectOutputStore::check_create_only`], as [`map_error`] gives it.
fn probe_failed(what: &str, call: Call, error: Error) -> OutputError {
    tracing::debug!(what, error = %error, "a call to the object store failed in the create-only check");
    map_error(CHECK, what, call, &error)
}

/// The error of a failed call to the object store, by its cause (ADR 0095), in a message that starts with `subject`
/// and holds no key or host path.
fn map_error(subject: &str, what: &str, call: Call, error: &Error) -> OutputError {
    let (kind, cause) = match error {
        Error::NotImplemented { .. } | Error::NotSupported { .. } => match call {
            Call::Create => {
                (OutputErrorKind::Other, "the object store does not support create-only writes (PutMode::Create)")
            }
            _ => (OutputErrorKind::Other, call.unsupported()),
        },
        Error::Generic { source, .. } => {
            let kinds = io_kinds(source.as_ref());
            let transient = kinds.iter().find(|kind| is_transient(**kind)).map(ToString::to_string);
            #[cfg(any(feature = "objects-aws", feature = "objects-azure"))]
            let transient = transient.or_else(|| transient_http(source.as_ref()).map(str::to_owned));
            match transient {
                Some(kind) => {
                    let message = format!("{subject}: {what}: the object store is unavailable: {kind}");
                    return OutputError::new(OutputErrorKind::Unavailable, message);
                }
                None => {
                    let cause = kinds.first().map_or_else(|| "an error it does not name".to_owned(), |k| k.to_string());
                    let message = format!("{subject}: {what}: the object store failed: {cause}");
                    return OutputError::new(OutputErrorKind::Other, message);
                }
            }
        }
        Error::NotFound { .. } => (OutputErrorKind::Other, "not found"),
        Error::AlreadyExists { .. } => (OutputErrorKind::Other, "already exists"),
        Error::Precondition { .. } => (OutputErrorKind::Other, "a precondition failed"),
        Error::NotModified { .. } => (OutputErrorKind::Other, "not modified"),
        Error::PermissionDenied { .. } => (OutputErrorKind::Other, "permission denied"),
        Error::Unauthenticated { .. } => (OutputErrorKind::Other, "not authenticated"),
        Error::InvalidPath { .. } => (OutputErrorKind::Other, "an invalid path"),
        Error::JoinError { .. } => (OutputErrorKind::Other, "a task failed"),
        Error::UnknownConfigurationKey { .. } => (OutputErrorKind::Other, "an unknown configuration key"),
        _ => (OutputErrorKind::Other, "an error it does not name"),
    };
    OutputError::new(kind, format!("{subject}: {what}: {cause}"))
}

/// The kind of call to the object store that failed.
#[derive(Clone, Copy, Debug)]
enum Call {
    Get,
    Create,
    Overwrite,
    List,
    Delete,
}

impl Call {
    fn unsupported(self) -> &'static str {
        match self {
            Self::Get => "the object store does not support reads",
            Self::Create => "the object store does not support create-only writes (PutMode::Create)",
            Self::Overwrite => "the object store does not support writes (PutMode::Overwrite)",
            Self::List => "the object store does not support lists",
            Self::Delete => "the object store does not support deletes",
        }
    }
}

/// The kinds of the I/O errors in an error's source chain, outermost first.
fn io_kinds(error: &(dyn StdError + 'static)) -> Vec<io::ErrorKind> {
    let mut kinds = Vec::new();
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(io) = error.downcast_ref::<io::Error>() {
            kinds.push(io.kind());
        }
        next = error.source();
    }
    kinds
}

/// What the first `HttpError` in an error's source chain names, when its kind may pass: a failed connection or
/// request, a timeout, an interruption. Its other kinds, and an HTTP status after object_store's retries, may not.
#[cfg(any(feature = "objects-aws", feature = "objects-azure"))]
fn transient_http(error: &(dyn StdError + 'static)) -> Option<&'static str> {
    use object_store::client::{HttpError, HttpErrorKind};
    let mut next = Some(error);
    while let Some(error) = next {
        if let Some(http) = error.downcast_ref::<HttpError>() {
            return match http.kind() {
                HttpErrorKind::Connect => Some("a failed connection"),
                HttpErrorKind::Request => Some("a failed request"),
                HttpErrorKind::Timeout => Some("a timeout"),
                HttpErrorKind::Interrupted => Some("an interrupted request"),
                _ => None,
            };
        }
        next = error.source();
    }
    None
}

/// Whether an I/O error of `kind` may pass: a timeout, an interruption, a busy or full disk, a lost connection.
fn is_transient(kind: io::ErrorKind) -> bool {
    use io::ErrorKind::*;
    matches!(
        kind,
        TimedOut
            | Interrupted
            | WouldBlock
            | ResourceBusy
            | StorageFull
            | QuotaExceeded
            | ConnectionRefused
            | ConnectionReset
            | ConnectionAborted
            | NotConnected
            | BrokenPipe
            | NetworkDown
            | NetworkUnreachable
            | HostUnreachable
    )
}

/// A failed try: an error, or a restart when the container changed under it.
enum Fail {
    Stop(OutputError),
    Restart,
}

impl Fail {
    fn into_error(self) -> OutputError {
        match self {
            Self::Stop(error) => error,
            Self::Restart => unreachable!("a restart is handled by the loop of tries"),
        }
    }
}

impl From<OutputError> for Fail {
    fn from(error: OutputError) -> Self {
        Self::Stop(error)
    }
}

type Step<T> = Result<T, Fail>;

/// Where a page lies: its number, the lines before it, and the lines before its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageAt {
    seq: u64,
    first: u64,
    block_first: u64,
}

impl PageAt {
    const FIRST: Self = Self { seq: 0, first: 0, block_first: 0 };

    fn block(self) -> u64 {
        self.seq / BLOCK_PAGES
    }

    /// The page after this one when this one holds `lines` lines.
    fn after(self, lines: u64) -> Self {
        let (seq, first) = (self.seq + 1, self.first + lines);
        let block_first = if seq % BLOCK_PAGES == 0 { first } else { self.block_first };
        Self { seq, first, block_first }
    }
}

/// The end of a generation's log, and where its next page goes.
#[derive(Clone, Copy, Debug)]
struct End {
    end: LogEnd,
    next: PageAt,
}

/// A log page as it is written.
#[derive(Serialize)]
struct PageOut<'a> {
    call: &'a str,
    next: &'a LogCursor,
    /// The bytes of the log's texts up to and with this page.
    bytes: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    cut: bool,
    lines: &'a [LogLine],
}

/// A log page as it is read; unknown fields are ignored.
#[derive(Deserialize)]
struct PageIn {
    call: String,
    next: LogCursor,
    /// 0 in a page of a version that did not write it.
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    cut: bool,
    lines: Vec<LogLine>,
}

/// The header line of a file object.
#[derive(Serialize, Deserialize)]
struct Header {
    path: String,
    mode: u32,
}

/// `<a>.<b>`, each in 20 digits.
fn part(a: u64, b: u64) -> String {
    format!("{a:020}.{b:020}")
}

/// The numbers of a key part that [`part`] makes; `None` for any other.
fn parse_part(text: &str) -> Option<(u64, u64)> {
    let (a, b) = text.split_once('.')?;
    let number = |t: &str| (t.len() == 20 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().ok()).flatten();
    Some((number(a)?, number(b)?))
}

/// A new random id: 32 lowercase hex digits.
fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Whether `text` is an id that [`new_id`] makes.
fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn show(cursor: Option<LogCursor>) -> String {
    cursor.map_or_else(|| "none".to_owned(), |c| c.to_string())
}

#[cfg(test)]
mod tests;
