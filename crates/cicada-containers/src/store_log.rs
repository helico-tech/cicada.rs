//! Storing a container's log in an [`OutputStore`] up to a cap, page by page: what the
//! [`LogArchiver`](crate::LogArchiver) and the container actor at a container's end share.

use crate::{
    ContainerError, ContainerRuntime, LogCursor, LogEnd, LogLine, LogPage, OutputError, OutputErrorKind, OutputStore,
};

/// An amount of log: lines, and bytes of their texts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LogAmount {
    pub(crate) lines: u64,
    pub(crate) bytes: u64,
}

impl LogAmount {
    fn plus(self, lines: u64, bytes: u64) -> Self {
        Self { lines: self.lines.saturating_add(lines), bytes: self.bytes.saturating_add(bytes) }
    }
}

/// The most of one container's log a writer stores, and that the actor reads for it from the container's end on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LogCap {
    pub(crate) lines: u64,
    pub(crate) bytes: u64,
}

impl LogCap {
    /// The default of the container actor's settings and of the archiver's: 100,000 lines and 64 MiB.
    pub(crate) const DEFAULT: Self = Self { lines: 100_000, bytes: 64 * 1024 * 1024 };

    /// How many of `lines` fit after `used`.
    fn fitting(self, mut used: LogAmount, lines: &[LogLine]) -> usize {
        let fits = |line: &&LogLine| {
            used = used.plus(1, line.text.len() as u64);
            used.lines <= self.lines && used.bytes <= self.bytes
        };
        lines.iter().take_while(fits).count()
    }
}

/// The tries of a copy at its cap to mark a log that another writer moves on.
const MARK_TRIES: usize = 3;

/// The log of the container `name`, on its way from its stored end into the store.
pub(crate) struct LogCopy<'a> {
    runtime: &'a dyn ContainerRuntime,
    store: &'a dyn OutputStore,
    name: &'a str,
    page_lines: u32,
    cap: LogCap,
    end: LogEnd,
    /// Whether `end` was counted here since the store gave it. A store may keep fewer lines than it was given.
    counted: bool,
    /// What this collection has read, whether the store kept it or not; none for a writer without a bound on it.
    read: Option<&'a mut LogAmount>,
}

/// How far one page brought a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Copied {
    /// There may be more to read.
    More,
    /// Everything there is now is stored.
    Drained,
    /// The cap is reached and there is more: this copy stores nothing more. The stored log is marked as cut, unless
    /// another writer moved it on at each try of [`LogCopy::mark_cut`].
    Cut,
}

/// Why a copy failed.
pub(crate) enum CopyError {
    Runtime(ContainerError),
    Store(OutputError),
}

impl<'a> LogCopy<'a> {
    /// A copy that goes on from the stored end of the log, in pages of `page_lines` lines.
    pub(crate) async fn open(
        runtime: &'a dyn ContainerRuntime,
        store: &'a dyn OutputStore,
        name: &'a str,
        page_lines: u32,
        cap: LogCap,
    ) -> Result<Self, OutputError> {
        let end = store.log_end(name).await?;
        Ok(Self { runtime, store, name, page_lines, cap, end, counted: false, read: None })
    }

    /// This copy bounded also by what it reads: it goes on from `read` and counts there every line the runtime gives,
    /// and past the cap it cuts the log. A store may drop lines, so what it holds bounds no copy.
    pub(crate) fn bounded(mut self, read: &'a mut LogAmount) -> Self {
        self.read = Some(read);
        self
    }

    /// Reads the stored end again, such as after another writer moved it.
    pub(crate) async fn reload(&mut self) -> Result<(), OutputError> {
        self.end = self.store.log_end(self.name).await?;
        self.counted = false;
        Ok(())
    }

    /// Reads the next page and stores it, after [`mark_start`](Self::mark_start) when nothing is stored yet. Of a page
    /// that goes past the cap it stores the lines that fit and marks the log as cut. A bounded copy past the cap in what
    /// it read reads nothing: it only marks the log.
    pub(crate) async fn page(&mut self) -> Result<Copied, CopyError> {
        if self.end.cut {
            return Ok(Copied::Cut);
        }
        if self.end.cursor.is_none() {
            self.mark_start().await.map_err(CopyError::Store)?;
        }
        if self.is_read_out() {
            return self.mark_cut().await;
        }
        let mut page = self.read(self.page_lines).await?;
        // An empty page leaves the cursor where it was: nothing to write.
        if page.lines.is_empty() {
            return Ok(Copied::Drained);
        }
        let drained = page.lines.len() < self.page_lines as usize;
        let given = LogAmount { lines: page.lines.len() as u64, bytes: page.text_bytes() };
        let mut fitting = self.cap.fitting(self.stored(), &page.lines);
        if fitting < page.lines.len() && self.counted {
            let after = self.end.cursor;
            self.reload().await.map_err(CopyError::Store)?;
            if self.end.cut || self.end.cursor != after {
                self.count(given);
                return Ok(Copied::More);
            }
            fitting = self.cap.fitting(self.stored(), &page.lines);
        }
        if let Some(read) = &self.read {
            fitting = fitting.min(self.cap.fitting(**read, &page.lines));
        }
        if fitting < page.lines.len() {
            // Read again, so the cursor is the one after the last stored line.
            page = match u32::try_from(fitting).unwrap_or(self.page_lines) {
                0 => LogPage::new(Vec::new(), self.end.cursor.unwrap_or(LogCursor::START)),
                fitting => self.read(fitting).await?,
            };
            page.cut = true;
        }
        let stored = self.store.append_logs(self.name, self.end.cursor.as_ref(), &page).await;
        // Another writer's page counts too: it moved the log on. A page the store failed to take is read again.
        if stored.as_ref().map_or_else(|e| e.kind == OutputErrorKind::Conflict, |_| true) {
            self.count(given);
        }
        if stored.is_err() && self.is_read_out() {
            self.reload().await.map_err(CopyError::Store)?;
            return self.mark_cut().await;
        }
        let bytes = self.end.bytes.saturating_add(page.text_bytes());
        self.end = LogEnd::new(Some(page.next), stored.map_err(CopyError::Store)?, bytes);
        self.end.cut = page.cut;
        self.counted = true;
        if page.cut {
            self.warn_cut();
            return Ok(Copied::Cut);
        }
        Ok(if drained { Copied::Drained } else { Copied::More })
    }

    /// Starts the stored log with a page without lines at a cursor of this copy's own, before the first read. A job
    /// that makes the container again empties the store under its name first, and an append of the old container's lines
    /// can still be on its way then. After no cursor it would put them into the log of the new container; after this
    /// mark it gets a `Conflict`, as the mark is gone. The mark itself may land that late too: the read after it gives
    /// the lines of the new container then.
    async fn mark_start(&mut self) -> Result<(), OutputError> {
        let mark = LogPage::new(Vec::new(), LogCursor::new_start());
        self.store.append_logs(self.name, None, &mark).await?;
        self.end.cursor = Some(mark.next);
        Ok(())
    }

    /// Marks the stored log as cut where it ends, without a read of the container's log. Another writer may move the
    /// end on before each mark: after [`MARK_TRIES`] this copy leaves the rest of the log, and its mark, to that one.
    async fn mark_cut(&mut self) -> Result<Copied, CopyError> {
        for _ in 0..MARK_TRIES {
            if self.end.cut {
                return Ok(Copied::Cut);
            }
            let mut mark = LogPage::new(Vec::new(), self.end.cursor.unwrap_or(LogCursor::START));
            mark.cut = true;
            match self.store.append_logs(self.name, self.end.cursor.as_ref(), &mark).await {
                Ok(_) => {
                    self.end.cut = true;
                    self.warn_cut();
                }
                Err(e) if e.kind == OutputErrorKind::Conflict => self.reload().await.map_err(CopyError::Store)?,
                Err(e) => return Err(CopyError::Store(e)),
            }
        }
        if !self.end.cut {
            let message =
                "the container's log is read up to its cap; the rest is left to the other writer of its store";
            tracing::warn!(container = self.name, "{message}");
        }
        Ok(Copied::Cut)
    }

    fn warn_cut(&self) {
        let message = "the stored log is cut at its cap: the rest of the container's log is not stored";
        tracing::warn!(container = self.name, lines = self.end.lines, bytes = self.end.bytes, "{message}");
    }

    /// Whether what this copy read is past the cap, so there is more than it may store.
    fn is_read_out(&self) -> bool {
        self.read.as_ref().is_some_and(|read| read.lines > self.cap.lines || read.bytes > self.cap.bytes)
    }

    /// What the store holds, as far as this copy knows.
    fn stored(&self) -> LogAmount {
        LogAmount { lines: self.end.lines, bytes: self.end.bytes }
    }

    fn count(&mut self, given: LogAmount) {
        if let Some(read) = &mut self.read {
            **read = read.plus(given.lines, given.bytes);
        }
    }

    async fn read(&self, max_lines: u32) -> Result<LogPage, CopyError> {
        self.runtime.logs_since(self.name, self.end.read_from(), max_lines).await.map_err(CopyError::Runtime)
    }
}
