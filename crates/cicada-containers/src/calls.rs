//! A container run in one call: from a flow, [`ContainerSteps`], and from host code, [`Containers`] (ADR 0116).

use std::fmt;
use std::future::Future;
use std::time::Duration;

use cicada::prelude::*;
use cicada::runtime::{ActorApiError, ActorCalls};
use cicada_actors::{Step, Target};
use tokio::time::Instant;

use crate::{Container, ContainerEnd, ContainerMsg, ContainerState, GenericJob, Goal, Run};

/// The longest id of [`ContainerSteps::container`]: 100 characters less its longest suffix, `:cancel`.
const MAX_ID: usize = 93;
/// The most characters of the run's key, and of the step's id, in a container's key: with the random part at most 130
/// of the 200 a name may have, which leaves 70 for the prefix.
const KEY_PART: usize = 60;
/// The first pause between two reads of [`Containers::run`].
const FIRST_PAUSE: Duration = Duration::from_millis(50);
/// The longest pause between two reads of [`Containers::run`].
const LONGEST_PAUSE: Duration = Duration::from_secs(1);
/// How long reads that fail with `Unavailable` are tried again.
const PATIENCE: Duration = Duration::from_secs(60);

/// Runs containers as steps of a flow: import it, and a [`Step`] has [`container`](Self::container).
pub trait ContainerSteps {
    /// Runs a container for this run of the flow, waits for its end and returns it. A node must host
    /// [`ContainerActor::generic`](crate::ContainerActor::generic) and the flow.
    ///
    /// **Every end is `Ok`**: a program that exits with 1, an image that is not found or not allowed and a timeout are
    /// ends to branch on. Ask [`success`](ContainerEnd::success), or pass everything but success on with
    /// [`into_success`](ContainerEnd::into_success) and `?`. An end that is dropped unread is a warning of the
    /// compiler:
    ///
    /// ```compile_fail
    /// #![deny(unused_must_use)]
    /// # use cicada::prelude::*;
    /// # use cicada_containers::{ContainerSteps, Run};
    /// # async fn test(step: &mut cicada_actors::Step) -> HandlerResult {
    /// step.container("test", Run::image("alpine:3")).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// The container runs once, also when a node stops meanwhile: the next node goes on watching it. It is removed at
    /// its end, as [`remove_on_end`](crate::ContainerSettings::remove_on_end) says.
    ///
    /// When the run is cancelled, or fails, while the container works, it ends only once the container is stopped, and
    /// the container is then removed ([`Target::on_cancel`]): the flow's own `on_cancel` has nothing to do for it. When
    /// Docker does not answer, the actor gives up after [`max_errors`](crate::ContainerSettings::max_errors) errors:
    /// the run then ends while the container may still run, and the actor keeps trying to remove it. A run that is
    /// deleted runs no cleanup and leaves its container to the [`OrphanWatch`](crate::OrphanWatch).
    ///
    /// It saves the request `id`, which creates the container's actor as a child of the run, and the wait `{id}:wait`;
    /// a cleanup adds `{id}:cancel` and its own `{id}:wait`. All are stored in journals and never change. The actor is
    /// `cicada.container/<run key>-<id>-<random>`, and the container's name is the settings' prefix and that key. An
    /// `id` over 93 characters is a permanent error, and nothing is started.
    ///
    /// ```
    /// use cicada::prelude::*;
    /// use cicada_actors::{Flow, Step};
    /// use cicada_containers::{ContainerSteps, Run};
    ///
    /// struct Hello;
    ///
    /// impl Flow for Hello {
    ///     const TYPE: &'static str = "hello";
    ///     type Input = String;
    ///     type Output = String;
    ///
    ///     async fn run(&self, step: &mut Step, name: String) -> Result<String, HandlerError> {
    ///         let end = step.container("echo", Run::image("alpine:3").cmd(["echo", &name])).await?;
    ///         Ok(end.into_success()?.logs)
    ///     }
    /// }
    /// ```
    fn container(&mut self, id: &str, run: Run) -> impl Future<Output = Result<ContainerEnd, HandlerError>> + Send;
}

impl ContainerSteps for Step {
    async fn container(&mut self, id: &str, run: Run) -> Result<ContainerEnd, HandlerError> {
        if id.len() > MAX_ID {
            return Err(HandlerError::permanent(format!(
                "the id of a container step is at most {MAX_ID} characters, was {}",
                id.len()
            )));
        }
        // Random, so that a run that was deleted and started again under its key does not adopt the container of its
        // former life. Replay ignores it: the journal holds the address.
        let job = Container::<GenericJob>::named(container_key(&self.address().name(), id));
        let initial = ContainerState::new(run);
        let target = Target::child(&job, &initial).on_cancel(ContainerMsg::Remove);
        let request = self.request(id, target, |reply| ContainerMsg::StartWithReply { reply }).await?;
        self.wait(&format!("{id}:wait"), &request).await
    }
}

/// `<run>-<id>-<8 random hex digits>`, with only characters a container's name may have.
fn container_key(run: &str, id: &str) -> String {
    let clean = |text: &str| -> String {
        let allowed = |c: char| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '-' };
        text.chars().take(KEY_PART).map(allowed).collect()
    };
    format!("{}-{}-{}", clean(run), clean(id), &MessageId::random().as_str()[..8])
}

/// Runs containers from host code: from a node, `Containers::new(&system)`, over HTTP, `Containers::new(&client)`, or
/// in a hook of an `App`, `Containers::new(&*api)`. A node must host
/// [`ContainerActor::generic`](crate::ContainerActor::generic).
///
/// ```no_run
/// # use cicada::runtime::ActorCalls;
/// use cicada_containers::{Containers, Run};
///
/// # async fn hello(system: &dyn ActorCalls) -> Result<(), Box<dyn std::error::Error>> {
/// let containers = Containers::new(system);
/// let end = containers.run(Run::image("alpine:3").cmd(["echo", "hello"])).await?;
/// assert!(end.success());
/// assert_eq!(end.logs, "hello\n");
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy)]
pub struct Containers<'a> {
    api: &'a dyn ActorCalls,
}

impl<'a> Containers<'a> {
    /// The containers of the node or client `api`.
    pub fn new(api: &'a dyn ActorCalls) -> Self {
        Self { api }
    }

    /// Runs a container, waits for its end and returns it. As in a flow, every end is `Ok`: ask
    /// [`success`](ContainerEnd::success).
    ///
    /// Each call runs a new container; [`run_as`](Self::run_as) is safe to repeat. The container's actor does the work,
    /// so a node that stops, a dropped call and an error of the wait leave the container running to its end: give a run
    /// that may hang a [`timeout`](Run::timeout). The actor stays in the store with its end until you delete it.
    ///
    /// The wait reads the actor's state at once, then after 50 ms, and then with pauses that double up to 1 s. Reads
    /// that fail with [`ActorApiError::Unavailable`] are tried again for a minute; any other error is returned at once.
    pub async fn run(self, run: Run) -> Result<ContainerEnd, ActorApiError> {
        self.run_as(format!("run-{}", MessageId::random()), run).await
    }

    /// Runs the container `key`, or finds the one that an earlier call started, and returns its end: host code that was
    /// cut off calls it again with the same key, and the container runs once. The first call decides what runs; the
    /// `run` of a later one is ignored.
    ///
    /// A key holds only `A-Za-z0-9_.-` and, with the settings' prefix, at most 200 characters; with another one the
    /// container ends `failed` as `notStarted`. The actor `cicada.container/<key>` stays with its end, which is what
    /// makes a repeat safe: once you delete it, the key runs a new container.
    pub async fn run_as(self, key: impl Into<String>, run: Run) -> Result<ContainerEnd, ActorApiError> {
        let job = Container::<GenericJob>::named(key);
        let address = job.address().map_err(|e| ActorApiError::Invalid(e.to_string()))?;
        let mut initial = ContainerState::new(run);
        initial.goal = Some(Goal::Run);
        self.api.create(&job, &initial).await?;
        // Arms the first poll, as the state has its goal already: an end without a target needs no `Start`.
        self.api.send(&job, ContainerMsg::Check).await?;
        let mut pause = FIRST_PAUSE;
        let mut failing: Option<Instant> = None;
        loop {
            match self.api.read_state(&address).await {
                Ok(Some(state)) => {
                    failing = None;
                    let state: ContainerState<Run> = serde_json::from_value(state)
                        .map_err(|e| ActorApiError::Fatal(format!("the state of {address} cannot be read: {e}")))?;
                    if let Some(end) = state.end {
                        return Ok(end);
                    }
                }
                Ok(None) => return Err(ActorApiError::NoSuchInstance(format!("{address} was deleted"))),
                Err(ActorApiError::Unavailable(_)) if failing.get_or_insert_with(Instant::now).elapsed() < PATIENCE => {
                }
                Err(e) => return Err(e),
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }
}

impl fmt::Debug for Containers<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Containers").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_key_is_part_of_a_name_and_random() {
        let key = container_key("a b/é%20", "scan:1~x");
        assert!(key.starts_with("a-b---20-scan-1-x-"), "{key}");
        assert_ne!(key, container_key("a b/é%20", "scan:1~x"));
        assert_eq!(container_key(&"r".repeat(300), &"s".repeat(93)).len(), 130);
    }
}
