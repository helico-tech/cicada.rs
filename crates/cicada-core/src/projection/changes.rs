//! The hints of a projection (ADR 0102): [`ProjectionChanges`], sent by the node's own runner after the rows that
//! reads serve changed.

use std::fmt;
use std::pin::Pin;
use std::sync::Mutex;
use std::task::{Context, Poll};

use futures::stream::{BoxStream, Stream, StreamExt};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::address::ActorAddress;

/// The hints a hub holds for its readers before a slow one lags and gets a [`ProjectionChange::Resync`].
const CAPACITY: usize = 1024;

/// A hint of [`DeclaredProjection::changes`](super::DeclaredProjection::changes).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProjectionChange {
    /// The rows of `source` in the version reads serve changed: read them again. A deleted source has none left.
    #[non_exhaustive]
    Changed {
        /// The source actor.
        source: ActorAddress,
    },
    /// The version reads serve, or whether it is complete, may have changed, or hints may have been missed: read the
    /// rows again.
    Resync,
}

impl ProjectionChange {
    /// A [`Self::Changed`] of `source`.
    pub(crate) fn changed(source: ActorAddress) -> Self {
        ProjectionChange::Changed { source }
    }
}

/// The hints of one declared projection on a node: open while its runner runs, or while `TestActors` drives it.
#[derive(Default)]
pub(crate) struct Hub {
    sender: Mutex<Option<broadcast::Sender<ProjectionChange>>>,
}

impl Hub {
    fn sender(&self) -> std::sync::MutexGuard<'_, Option<broadcast::Sender<ProjectionChange>>> {
        self.sender.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Opens it, unless it is open.
    pub(crate) fn open(&self) {
        self.sender().get_or_insert_with(|| broadcast::channel(CAPACITY).0);
    }

    /// Closes it: every stream ends after the hints it holds, and a new one ends at once.
    pub(crate) fn close(&self) {
        self.sender().take();
    }

    /// Sends `change` to every reader; nothing while it is closed.
    pub(crate) fn send(&self, change: ProjectionChange) {
        if let Some(sender) = self.sender().as_ref() {
            // No reader is no fault.
            let _ = sender.send(change);
        }
    }

    /// A stream of its hints: first [`ProjectionChange::Resync`], or no item at all while it is closed.
    pub(crate) fn subscribe(&self) -> ProjectionChanges {
        let Some(rx) = self.sender().as_ref().map(broadcast::Sender::subscribe) else {
            return ProjectionChanges { inner: futures::stream::empty().boxed() };
        };
        let first = futures::stream::once(async { ProjectionChange::Resync });
        let rest = futures::stream::unfold(rx, |mut rx| async move {
            match rx.recv().await {
                Ok(change) => Some((change, rx)),
                Err(RecvError::Lagged(_)) => Some((ProjectionChange::Resync, rx)),
                Err(RecvError::Closed) => None,
            }
        });
        ProjectionChanges { inner: first.chain(rest).fuse().boxed() }
    }
}

/// The stream of [`ProjectionChange`] hints of
/// [`DeclaredProjection::changes`](super::DeclaredProjection::changes). It owns what it needs, is `Send` and `Unpin`,
/// has no error items, and ends when the projection's runner or the node stops.
pub struct ProjectionChanges {
    inner: BoxStream<'static, ProjectionChange>,
}

impl fmt::Debug for ProjectionChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectionChanges").finish_non_exhaustive()
    }
}

impl Stream for ProjectionChanges {
    type Item = ProjectionChange;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<ProjectionChange>> {
        self.inner.poll_next_unpin(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(key: &str) -> ActorAddress {
        ActorAddress::parse(&format!("counter/{key}")).unwrap()
    }

    #[tokio::test]
    async fn a_closed_hub_gives_an_empty_stream_and_an_open_one_resync_first_until_it_closes() {
        let hub = Hub::default();
        assert_eq!(hub.subscribe().collect::<Vec<_>>().await, []);
        hub.open();
        let stream = hub.subscribe();
        hub.send(ProjectionChange::changed(address("a")));
        hub.send(ProjectionChange::Resync);
        hub.close();
        hub.send(ProjectionChange::changed(address("b")));
        assert_eq!(
            stream.collect::<Vec<_>>().await,
            [ProjectionChange::Resync, ProjectionChange::changed(address("a")), ProjectionChange::Resync]
        );
    }

    #[tokio::test]
    async fn a_reader_that_lags_gets_a_resync() {
        let hub = Hub::default();
        hub.open();
        let mut stream = hub.subscribe();
        assert_eq!(stream.next().await, Some(ProjectionChange::Resync));
        for n in 0..=CAPACITY {
            hub.send(ProjectionChange::changed(address(&n.to_string())));
        }
        assert_eq!(stream.next().await, Some(ProjectionChange::Resync));
        assert_eq!(stream.next().await, Some(ProjectionChange::changed(address("1"))));
    }
}
