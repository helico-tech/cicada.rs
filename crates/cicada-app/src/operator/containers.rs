//! `get containers` and `get container` (ADR 0132), on the container routes of the server.

use std::io::Write;

use cicada::ActorAddress;
use cicada::api::containers::ContainerSummaryView;
use cicada::api::problem_types;
use cicada_client::{ActorClient, ContainersQuery};

use super::{found, kept_list};
use crate::cli::Page;
use crate::output::{Format, one};

/// What to do about a server without the container routes.
const NO_LIST: &str = "the server has no list of container jobs; its app adds it with `App::routes` on \
                       `cicada::containers::ContainerRoutes` and `App::project(cicada::containers::ContainerJobs)`, \
                       from 0.42.0 on";

/// `get containers`: the jobs that `query` finds, up to the limit of `page`, or all.
pub(super) async fn list(
    client: &ActorClient,
    query: ContainersQuery,
    page: Page,
) -> anyhow::Result<Vec<ContainerSummaryView>> {
    let query = &query;
    kept_list("container jobs", NO_LIST, page, |cursor, limit| async move {
        let query = cursor.into_iter().fold(query.clone().limit(limit), ContainersQuery::after);
        let next = client.list_containers(&query).await?;
        Ok((next.items, next.next, next.complete))
    })
    .await
}

/// `get container`.
pub(super) async fn get(
    client: &ActorClient,
    job: &ActorAddress,
    format: Format,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<()> {
    let view = client.get_container(job).await.map_err(|error| {
        let missing = error.problem().is_some_and(|p| p.status == 404 && p.problem_type != problem_types::NO_SUCH_TYPE);
        let error = anyhow::Error::from(error);
        if missing { error.context(NO_ROUTES) } else { error }
    })?;
    one(out, format, &found(view, || format!("container job {job}"))?)
}

const NO_ROUTES: &str = "the server has no container routes; its app adds them with `App::routes` on \
                         `cicada::containers::ContainerRoutes`";
