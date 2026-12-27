//! Keeps a panic of the client of S3 inside the call that it is in. That client panics on settings, and on contents of
//! the files that they name, which no list here would hold whole. A panic in a task would end the server, and one in a
//! turn would leave a container job without its next look.

#[cfg(not(panic = "unwind"))]
compile_error!("a panic of the client of S3 can only be caught when a panic unwinds");

use std::cell::Cell;
use std::future::{Future, poll_fn};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;

use cicada_containers::{
    CopyFile, LineRule, LogCursor, LogEnd, LogPage, OpenFile, OutputError, OutputErrorKind, OutputStore, StoredFile,
    StoredLine,
};
use futures::StreamExt as _;

thread_local! {
    /// Whether this thread is in [`caught`], where the text of a panic is not printed.
    static CAUGHT: Cell<bool> = const { Cell::new(false) };
}

/// Prints a panic in [`caught`] as its place alone, as its text can hold a key or a token. Every other one is printed
/// as before.
pub(crate) fn hide_caught_panics() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if CAUGHT.get() {
            let place = panic.location().map(ToString::to_string).unwrap_or_default();
            tracing::error!("A panic in the client of the object store, at {place}");
        } else {
            print(panic);
        }
    }));
}

/// What `call` gives; `None` when it panics.
pub(crate) fn caught<T>(call: impl FnOnce() -> T) -> Option<T> {
    let before = CAUGHT.replace(true);
    let result = catch_unwind(AssertUnwindSafe(call));
    CAUGHT.set(before);
    result.ok()
}

/// What `call` gives; an error when it panics.
pub(crate) async fn guarded<T>(call: impl Future<Output = Result<T, OutputError>>) -> Result<T, OutputError> {
    let mut call = pin!(call);
    let result = poll_fn(|cx| match caught(|| call.as_mut().poll(cx)) {
        Some(polled) => polled.map(Some),
        None => std::task::Poll::Ready(None),
    });
    result.await.unwrap_or_else(|| Err(panicked()))
}

/// It may pass, as when a file with a token is written again.
fn panicked() -> OutputError {
    OutputError::new(
        OutputErrorKind::Unavailable,
        "the client of the object store panicked, as on a setting that it cannot use",
    )
}

/// The store `S` with each call [`guarded`].
#[derive(Debug, Clone)]
pub(crate) struct Guarded<S>(pub S);

#[async_trait::async_trait]
impl<S: OutputStore> OutputStore for Guarded<S> {
    async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
        guarded(self.0.log_end(container)).await
    }

    async fn append_logs(
        &self,
        container: &str,
        after: Option<&LogCursor>,
        page: &LogPage,
    ) -> Result<u64, OutputError> {
        guarded(self.0.append_logs(container, after, page)).await
    }

    fn keeps(&self) -> Option<LineRule> {
        self.0.keeps()
    }

    async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
        guarded(self.0.read_logs(container, from, limit)).await
    }

    async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
        guarded(self.0.put_file(container, file)).await
    }

    async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
        guarded(self.0.files(container)).await
    }

    async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
        guarded(self.0.read_file(container, path)).await
    }

    async fn open_file(&self, container: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
        let opened = guarded(self.0.open_file(container, path)).await?;
        Ok(opened.map(|OpenFile { path, size, mode, contents, .. }| {
            // After a panic the contents are not asked again.
            let parts = futures::stream::unfold(Some(contents), async |contents| {
                let mut contents = contents?;
                match guarded(async { contents.next().await.transpose() }).await {
                    Ok(part) => part.map(|part| (Ok(part), Some(contents))),
                    Err(e) => Some((Err(e), None)),
                }
            });
            OpenFile::new(path, size, mode, parts)
        }))
    }

    async fn remove(&self, container: &str) -> Result<(), OutputError> {
        guarded(self.0.remove(container)).await
    }
}

#[cfg(test)]
mod tests {
    use cicada_containers::{MemoryOutputStore, check_output_store};
    use futures::{FutureExt as _, stream};

    use super::*;

    #[tokio::test]
    async fn a_guarded_store_is_the_store() {
        check_output_store(&Guarded(MemoryOutputStore::new())).await;
    }

    /// The memory store, but the contents of each file panic after the first part.
    struct BreaksOff(MemoryOutputStore);

    #[async_trait::async_trait]
    impl OutputStore for BreaksOff {
        async fn log_end(&self, container: &str) -> Result<LogEnd, OutputError> {
            self.0.log_end(container).await
        }
        async fn append_logs(
            &self,
            container: &str,
            after: Option<&LogCursor>,
            page: &LogPage,
        ) -> Result<u64, OutputError> {
            self.0.append_logs(container, after, page).await
        }
        async fn read_logs(&self, container: &str, from: u64, limit: u32) -> Result<Vec<StoredLine>, OutputError> {
            self.0.read_logs(container, from, limit).await
        }
        async fn put_file(&self, container: &str, file: &CopyFile) -> Result<(), OutputError> {
            self.0.put_file(container, file).await
        }
        async fn files(&self, container: &str) -> Result<Vec<StoredFile>, OutputError> {
            self.0.files(container).await
        }
        async fn read_file(&self, container: &str, path: &str) -> Result<Option<CopyFile>, OutputError> {
            self.0.read_file(container, path).await
        }
        async fn open_file(&self, _: &str, path: &str) -> Result<Option<OpenFile>, OutputError> {
            let contents = stream::iter([Ok(b"first".to_vec())]).chain(async { panic!("s3cret") }.into_stream());
            Ok(Some(OpenFile::new(path, 10, 0o644, contents)))
        }
        async fn remove(&self, container: &str) -> Result<(), OutputError> {
            self.0.remove(container).await
        }
    }

    #[tokio::test]
    async fn contents_that_panic_half_way_give_the_first_part_the_error_and_the_end() {
        let store = Guarded(BreaksOff(MemoryOutputStore::new()));
        let mut file = store.open_file("job-1", "/out/a").await.unwrap().unwrap();
        assert_eq!((file.path.as_str(), file.size, file.mode), ("/out/a", 10, 0o644));
        assert_eq!(file.contents.next().await, Some(Ok(b"first".to_vec())));
        assert_eq!(file.contents.next().await, Some(Err(panicked())));
        assert_eq!(file.contents.next().await, None);
    }

    #[tokio::test]
    async fn a_panic_is_an_error_without_its_text() {
        let late = guarded(async {
            tokio::task::yield_now().await;
            panic!("s3cret");
            #[allow(unreachable_code)]
            Ok(())
        });
        let error = late.await.unwrap_err();
        assert!(error.kind == OutputErrorKind::Unavailable && !error.message.contains("s3cret"), "{error}");
        assert!(!CAUGHT.get(), "the next panic of this thread is printed");
        assert_eq!(caught(|| 1), Some(1));
    }
}
