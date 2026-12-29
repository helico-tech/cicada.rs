//! Where the server keeps the logs and the files of containers, from `CICADA_OUTPUTS` and `CICADA_OUTPUTS_KEEP_DAYS`
//! (ADR 0142): the store, its check at the start, the removal of what is old, and the copy of running logs.

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::io::{self, ErrorKind, Write as _};
use std::num::NonZeroU32;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use cicada::ActorSystem;
use cicada::api::containers::ContainerJobStatus;
use cicada::projection::{ProjectedRow, Projection, RowsError, RowsQuery};
use cicada::store::MessageId;
use cicada_actors::FlowRuns;
use cicada_agents::Runs as _;
use cicada_app::{Env, NodeStore};
use cicada_containers::object_store::ClientConfigKey;
use cicada_containers::object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use cicada_containers::object_store::path::Path;
use cicada_containers::{
    ContainerJob as _, ContainerJobs, ContainerRuntime, FolderOutputStore, GenericJob, Label, LogArchiver,
    ObjectOutputStore, OutputError, OutputErrorKind, OutputStore, PREFIX_LABEL, stored_name, stored_prefix,
};
use url::Url;

use crate::agents::{self, AGENT_TYPES, StockRuns};
use crate::guard::{Guarded, caught, guarded};
use crate::settings::value;

const OUTPUTS: &str = "CICADA_OUTPUTS";
const KEEP_DAYS: &str = "CICADA_OUTPUTS_KEEP_DAYS";
/// The folder of `images/server/Dockerfile`, which counts when `CICADA_OUTPUTS` is unset. A variable of its own, as a
/// worker over HTTP uses a folder of the user and not this one, and so that Compose can pass a blank `CICADA_OUTPUTS`.
const IMAGE_OUTPUTS: &str = "CICADA_IMAGE_OUTPUTS";

/// How many days are kept unless `CICADA_OUTPUTS_KEEP_DAYS` says otherwise.
const DEFAULT_DAYS: NonZeroU32 = NonZeroU32::new(30).unwrap();
/// How often what is old is removed.
const EXPIRE_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long what is old is removed before the start goes on; the task does the rest. The process does not hear a stop
/// yet.
const FIRST_EXPIRE: Duration = Duration::from_secs(5);
/// How long the check at the start may take: the client of S3 itself tries for minutes.
const CHECK_LIMIT: Duration = Duration::from_secs(30);
/// How long to wait before Docker is asked again, until it answered once.
const DOCKER_RETRY: Duration = Duration::from_secs(10);
/// How long to wait for the lists of the jobs and the runs to be made, and to be readable again after an error.
const LIST_RETRY: Duration = Duration::from_secs(1);
const DOWN_RETRY: Duration = Duration::from_secs(60);

/// What `CICADA_OUTPUTS` comes to for one command.
#[derive(Debug, Default)]
pub(crate) struct Outputs {
    /// The store; `None` when nothing is kept.
    pub kept: Option<Kept>,
    /// Where what is old is removed: also a folder that takes nothing new, as only that frees a full volume.
    pub expiring: Option<Kept>,
    /// What to warn about at the start.
    pub warning: Option<String>,
    /// How many containers' outputs [`prepare`](Self::prepare) removed, for the log, which is not set up by then.
    pub removed: u64,
    /// Whether something here cannot do without a place.
    needed: bool,
}

impl Outputs {
    /// Reads the variables for a node command that runs `on` this store. An error names a variable.
    ///
    /// **Only a node removes what is old.** A worker over HTTP writes to the same place, and does not know which jobs
    /// still run. With `agents`, agent runs, there must be a place.
    pub(crate) fn from_env(env: &Env, on: Option<NodeStore>, agents: bool) -> Result<Self, String> {
        let days = value(env, KEEP_DAYS).map(str::parse).transpose();
        let days = days.map_err(|_| format!("{KEEP_DAYS}: not a number of days, 1 or more"))?.unwrap_or(DEFAULT_DAYS);
        let set = value(env, OUTPUTS);
        let at = set.or_else(|| value(env, IMAGE_OUTPUTS)).filter(|at| !at.eq_ignore_ascii_case("none"));
        let Some(at) = at else { return Ok(Self::default()) };
        let kept = Kept { by_image: set.is_none(), ..Kept::new(at, days, env)? };
        let warning = match (&kept.store, on) {
            // The folder of the image is of one container, so no server could read it.
            (Store::Folder(_), Some(NodeStore::Server)) if set.is_none() => return Ok(Self::default()),
            (_, Some(NodeStore::Server)) => {
                let kept = Some(Kept { shared: true, ..kept });
                return Ok(Self { kept, needed: agents, ..Self::default() });
            }
            (Store::Folder(_), Some(NodeStore::Postgres)) => Some(format!(
                "The logs and files of containers are in a folder of this node ({kept}). If other nodes share the \
                 PostgreSQL store, they cannot show them: give every node one s3:// address in {OUTPUTS}"
            )),
            _ => None,
        };
        Ok(Self { expiring: Some(kept.clone()), kept: Some(kept), warning, removed: 0, needed: agents })
    }

    /// Tries with `probe` whether this node can write to a folder. When it cannot, what is old is removed, for
    /// [`FIRST_EXPIRE`] at most, and it is tried again, as only that frees a full volume. Else the task removes it, once
    /// the server has started: a start that is refused for another setting should remove nothing. No store is open yet to
    /// say which jobs still run, so what the agent runs left stays: the containers whose names start with `runs`.
    ///
    /// A folder of the user that takes nothing is an error. That of the image is a warning, and nothing is kept: the user
    /// did not choose it, so it must not stop a server that may run no containers at all. With agent runs, which need a
    /// place, it is an error too.
    pub(crate) fn prepare(
        mut self,
        runs: &str,
        probe: impl Fn(&FolderOutputStore) -> io::Result<()>,
    ) -> Result<Self, String> {
        let Some(Kept { at, days, by_image, shared, store: Store::Folder(store) }) = &self.kept else {
            return Ok(self);
        };
        if probe(store).is_ok() {
            return Ok(self);
        }
        if self.expiring.is_some() {
            let runs = stored_prefix(runs);
            let expire = store.expire_except(move |name| name.starts_with(&runs));
            // An error comes back in the task, which logs it.
            self.removed = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .map_err(|e| e.to_string())?
                .block_on(async { tokio::time::timeout(FIRST_EXPIRE, expire).await })
                .map_or(0, Result::unwrap_or_default);
        }
        let Err(why) = probe(store) else { return Ok(self) };
        let (who, none) = (if *shared { "worker" } else { "server" }, or_none(self.needed));
        let help = match why.kind() {
            ErrorKind::PermissionDenied => format!("Make the folder writable for the user of this {who}"),
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "Free some room there".to_owned(),
            _ => "Look at the folder".to_owned(),
        };
        let removal = match (shared, self.needed) {
            (true, _) => "The node removes what is old there".to_owned(),
            (false, false) => format!("What is older than {days} days is removed by itself"),
            // No list says yet which runs still go on.
            (false, true) => format!(
                "What is older than {days} days is removed by itself, but not that of agent runs before the server has \
                 started"
            ),
        };
        let help = format!("{help}, or set {OUTPUTS} to another place{none}. {removal}");
        if !by_image || self.needed {
            return Err(format!("{OUTPUTS}: this {who} cannot write to {at}: {why}. {help}"));
        }
        self.warning = Some(format!(
            "No logs and files of containers are kept: this server cannot write to {at}: {why}. {help}. The \
             folder is tried again at the next start"
        ));
        self.kept = None;
        Ok(self)
    }

    /// [`Kept::check`] of the place, if there is one.
    pub(crate) async fn check(&self) -> anyhow::Result<()> {
        match &self.kept {
            Some(kept) => kept.check(self.needed).await,
            None => Ok(()),
        }
    }
}

/// The end of a sentence that says to set `CICADA_OUTPUTS` to another place: none is no way out when one is `needed`.
fn or_none(needed: bool) -> &'static str {
    if needed { "" } else { " or to none" }
}

/// Writes to `store` as a container's outputs are written, and removes that again.
pub(crate) fn probe(store: &FolderOutputStore) -> io::Result<()> {
    let folder = store.folder(&format!("check-{}", MessageId::random())).map_err(io::Error::other)?;
    let written = std::fs::create_dir_all(&folder).and_then(|()| {
        let mut file = std::fs::File::create(folder.join("probe"))?;
        file.write_all(&[0; 4096])?;
        file.sync_all()
    });
    match std::fs::remove_dir_all(&folder) {
        Err(e) if written.is_ok() => Err(e),
        _ => written,
    }
}

/// Where the outputs are kept, and for how long.
#[derive(Debug, Clone)]
pub(crate) struct Kept {
    /// The whole path of the folder, or the address as it was given.
    at: String,
    days: NonZeroU32,
    /// Whether this is the folder of the image, which the user did not name.
    by_image: bool,
    /// Whether a worker over HTTP writes here for its node, which reads it and removes what is old.
    shared: bool,
    store: Store,
}

#[derive(Debug, Clone)]
enum Store {
    Folder(FolderOutputStore),
    Objects(ObjectOutputStore),
}

impl fmt::Display for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.shared {
            true => write!(f, "{}, which must be the same place in {OUTPUTS} of the node", self.at),
            false => write!(f, "{}, for {} days", self.at, self.days),
        }
    }
}

impl Kept {
    /// The store at `at`: a folder, or `s3://bucket/prefix`, which is reached with the `AWS_` variables of `env`.
    fn new(at: &str, days: NonZeroU32, env: &Env) -> Result<Self, String> {
        let is_s3 = at.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("s3:"));
        let (at, store) = match at.strip_prefix("s3://") {
            Some(address) => (at.to_owned(), Store::Objects(objects(address, env)?.with_retention_days(days))),
            // Not shown, as an address can hold a password.
            None if is_s3 || at.contains("://") => {
                return Err(format!("{OUTPUTS}: takes a folder, s3://bucket/prefix or none"));
            }
            None => {
                let folder = std::path::absolute(at).map_err(|e| format!("{OUTPUTS}: {e}"))?;
                (folder.display().to_string(), Store::Folder(FolderOutputStore::new(folder).with_retention_days(days)))
            }
        };
        Ok(Self { at, days, by_image: false, shared: false, store })
    }

    /// The store for the container job, its routes and the archiver.
    pub(crate) fn store(&self) -> Arc<dyn OutputStore> {
        match &self.store {
            Store::Folder(store) => Arc::new(store.clone()),
            Store::Objects(store) => Arc::new(Guarded(store.clone())),
        }
    }

    /// Checks that a bucket can be used: it takes an object and does not overwrite it, on which the stored logs rest.
    /// [`Outputs::prepare`] has tried a folder. The error does not offer to keep nothing when a place is `needed`.
    async fn check(&self, needed: bool) -> anyhow::Result<()> {
        let Store::Objects(store) = &self.store else { return Ok(()) };
        tokio::time::timeout(CHECK_LIMIT, guarded(store.check_create_only()))
            .await
            .unwrap_or_else(|_| Err(OutputError::new(OutputErrorKind::Unavailable, "no answer")))
            .with_context(|| {
                format!(
                    "{OUTPUTS}: {} cannot be used; check the bucket and the AWS_ variables, or set {OUTPUTS} to \
                     another place{}",
                    self.at,
                    or_none(needed)
                )
            })
    }

    /// Removes what is older than the days to keep, now and then each hour. It never ends.
    ///
    /// It leaves what the jobs and the agent runs of `node` that still go on have stored, however long ago; `prefix` is
    /// the start of the names of the server's containers. When it cannot read which these are, it removes nothing and
    /// looks again a minute later.
    pub(crate) async fn expire(self, node: ActorSystem, prefix: String) {
        loop {
            let running = match Running::read(&node, &prefix).await {
                Ok(Some(running)) => running,
                // The list is still being made, as at the first start.
                Ok(None) => {
                    tokio::time::sleep(LIST_RETRY).await;
                    continue;
                }
                Err(e) => {
                    tracing::warn!("No old logs and files of containers are removed until this can be read: {e}");
                    tokio::time::sleep(DOWN_RETRY).await;
                    continue;
                }
            };
            let spared = move |name: &str| running.has(name);
            let removed = match &self.store {
                Store::Folder(store) => store.expire_except(spared).await,
                Store::Objects(store) => guarded(store.expire_except(spared)).await,
            };
            match removed {
                Ok(removed) => self.log_removed(removed),
                Err(e) => tracing::warn!("Old logs and files of containers were not all removed: {e}"),
            }
            tokio::time::sleep(EXPIRE_EVERY).await;
        }
    }

    /// Logs that the outputs of `removed` containers are gone, unless there were none.
    pub(crate) fn log_removed(&self, removed: u64) {
        if removed > 0 {
            tracing::info!(removed, days = self.days, "Removed old logs and files of containers");
        }
    }
}

/// The containers whose outputs somebody still writes or reads: of each job that has not ended, and of each agent run
/// that has not.
#[derive(Debug)]
struct Running {
    /// Their stored names.
    names: BTreeSet<String>,
    /// The start of the stored names of the agent runs' containers, when one of a run that goes on is not known: a run
    /// stores its record before it asks for its container, and a job has no name until its first step is done.
    runs: Option<String>,
}

impl Running {
    /// Those in the lists of `node`; `None` while a list is not whole.
    async fn read(node: &ActorSystem, prefix: &str) -> Result<Option<Self>, RowsError> {
        let statuses = ContainerJobStatus::ALL.into_iter().filter(|status| !status.is_ended());
        let jobs = node.rows::<ContainerJobs>().filter_any("status", statuses.map(ContainerJobStatus::name));
        let runs = node.rows::<FlowRuns>().filter("type", StockRuns::TYPE).filter("phase", "active");
        let (Some(mut jobs), Some(runs)) = (all(jobs).await?, all(runs).await?) else { return Ok(None) };
        let mut unknown = false;
        for run in runs {
            let Some(of_the_run) = all(node.rows::<ContainerJobs>().parent(&run.source)).await? else {
                return Ok(None);
            };
            unknown |= !of_the_run.iter().any(|job| job.source.type_name().as_str() == StockRuns::CONTAINER_TYPE);
            jobs.extend(of_the_run);
        }
        let mut names = BTreeSet::new();
        for job in jobs {
            match (&job.row.name, job.source.type_name().as_str()) {
                (Some(name), _) => _ = names.insert(stored_name(name)),
                (None, GenericJob::TYPE) => _ = names.insert(stored_name(&format!("{prefix}{}", job.source.key()))),
                (None, name) => unknown |= AGENT_TYPES.contains(&name),
            }
        }
        Ok(Some(Self { names, runs: unknown.then(|| stored_prefix(&agents::prefix(prefix))) }))
    }

    /// Whether the container with the stored name `name` is one of them, or may be.
    fn has(&self, name: &str) -> bool {
        self.names.contains(name) || self.runs.as_ref().is_some_and(|runs| name.starts_with(runs))
    }
}

/// Every row of `query`; `None` while the list is not whole.
async fn all<P: Projection>(query: RowsQuery<P>) -> Result<Option<Vec<ProjectedRow<P::Row>>>, RowsError> {
    let mut query = query.limit(1_000);
    let mut rows = Vec::new();
    loop {
        let page = query.page().await?;
        if !page.complete {
            return Ok(None);
        }
        rows.extend(page.items);
        let Some(next) = page.next else { return Ok(Some(rows)) };
        query = query.after(next);
    }
}

/// The store in the bucket and under the prefix of `address`, `bucket/prefix`, with the settings of `env` that start
/// with `AWS_`. A blank one counts as unset. An error names a variable and does not show its value, which can be a key.
///
/// The client of S3 panics on an address or a header that cannot be, so the usual ones are checked here, to name the
/// variable. What is left is [`caught`].
fn objects(address: &str, env: &Env) -> Result<ObjectOutputStore, String> {
    let (bucket, prefix) = address.split_once('/').unwrap_or((address, ""));
    if bucket.is_empty() || !bucket.chars().all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c)) {
        return Err(format!(
            "{OUTPUTS}: an address is s3://bucket or s3://bucket/prefix; a key belongs in the AWS_ variables"
        ));
    }
    let prefix = Path::parse(prefix).map_err(|e| format!("{OUTPUTS}: {e}"))?;
    let mut settings = Vec::new();
    for name in env.keys().filter(|name| name.starts_with("AWS_")) {
        // Such as AWS_PROFILE, which only the tools of AWS know.
        let Ok(key) = name.to_ascii_lowercase().parse::<AmazonS3ConfigKey>() else { continue };
        if let Some(set) = value(env, name) {
            settings.push((name, key, checked(&key, set).map_err(|why| format!("{name}: {why}"))?));
        }
    }
    let find = |wanted| settings.iter().find(|(_, key, _)| *key == wanted);
    let http = find(AmazonS3ConfigKey::Client(ClientConfigKey::AllowHttp))
        .is_some_and(|(_, _, set)| ["1", "true", "on", "yes", "y"].contains(&set.to_ascii_lowercase().as_str()));
    match find(AmazonS3ConfigKey::S3Endpoint).or_else(|| find(AmazonS3ConfigKey::Endpoint)) {
        Some((name, _, at)) if at.starts_with("http:") && !http => {
            return Err(format!(
                "{name}: an http:// address has no TLS; set AWS_ALLOW_HTTP=true to use it all the same"
            ));
        }
        _ => {}
    }
    for (one, other, missing) in [
        (AmazonS3ConfigKey::AccessKeyId, AmazonS3ConfigKey::SecretAccessKey, "AWS_SECRET_ACCESS_KEY"),
        (AmazonS3ConfigKey::SecretAccessKey, AmazonS3ConfigKey::AccessKeyId, "AWS_ACCESS_KEY_ID"),
    ] {
        if let (Some((name, ..)), None) = (find(one), find(other)) {
            return Err(format!("{missing}: not set, and {name} is"));
        }
    }
    let with = |s3: AmazonS3Builder, (_, key, set): &(&String, AmazonS3ConfigKey, String)| s3.with_config(*key, set);
    let build = |s3: AmazonS3Builder| caught(|| s3.with_bucket_name(bucket).build().ok()).flatten();
    let s3 = build(settings.iter().fold(AmazonS3Builder::new(), with)).ok_or_else(|| {
        // Its error can quote a value, so the variable is looked for: the one that also fails alone.
        let alone = || AmazonS3Builder::new().with_access_key_id("a").with_secret_access_key("b");
        let wrong = settings.iter().find(|set| build(with(alone(), set)).is_none());
        wrong.map_or_else(
            || "the AWS_ variables: S3 cannot be reached with these together".to_owned(),
            |(name, ..)| format!("{name}: not a value that it can have"),
        )
    })?;
    Ok(ObjectOutputStore::new(Arc::new(s3), prefix))
}

/// The value `set` of the setting `key` as the client of S3 can take it, or why it cannot, without the value.
fn checked(key: &AmazonS3ConfigKey, set: &str) -> Result<String, &'static str> {
    use AmazonS3ConfigKey as Key;
    match key {
        // The client puts a path behind these.
        Key::Endpoint | Key::S3Endpoint | Key::StsEndpoint | Key::MetadataEndpoint => {
            let at = web(set)?;
            if at.contains('?') {
                return Err("takes an address without a query, the part from the ? on");
            }
            if matches!(key, Key::StsEndpoint) && !at.starts_with("https:") {
                return Err("takes an https:// address");
            }
            return Ok(at.trim_end_matches('/').to_owned());
        }
        Key::ContainerCredentialsFullUri => return web(set),
        Key::ContainerCredentialsRelativeUri if set.starts_with('/') => {
            const HOST: &str = "http://localhost";
            return Ok(web(&format!("{HOST}{set}"))?[HOST.len()..].to_owned());
        }
        Key::ContainerCredentialsRelativeUri => return Err("takes a path that starts with /"),
        // It is a part of the host's name.
        Key::Region | Key::DefaultRegion if !set.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) => {
            return Err("takes the name of a region, such as eu-west-1");
        }
        // The name of a file, or a file itself.
        Key::WebIdentityTokenFile
        | Key::ContainerAuthorizationTokenFile
        | Key::Client(ClientConfigKey::ProxyCaCertificate) => {}
        _ if !set.chars().all(|c| matches!(c, ' '..='~')) => {
            return Err("has a line break or another character that cannot be sent");
        }
        _ => {}
    }
    Ok(set.to_owned())
}

/// The address `set` of a web server, written as the client of S3 can read it.
fn web(set: &str) -> Result<String, &'static str> {
    let url = Url::parse(set).ok().filter(|url| {
        let host = url.host_str().unwrap_or_default();
        ["http", "https"].contains(&url.scheme())
            && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_[]:".contains(c))
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
    });
    let url =
        url.ok_or("takes an address such as https://s3.example or http://minio:9000, without a user or password")?;
    Ok(url.into())
}

/// Runs `archiver`, which copies the logs of the running containers with the name `prefix`, until `stop`. A server
/// without Docker is not wrong, so until Docker answered once this says so one time and no more.
pub(crate) async fn archive(
    docker: Arc<dyn ContainerRuntime>,
    archiver: LogArchiver,
    prefix: &str,
    stop: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let label = Label::new(PREFIX_LABEL, prefix);
    let mut stop = pin!(stop);
    let mut said = false;
    let answered = async {
        while let Err(e) = docker.list(&label).await {
            if !std::mem::replace(&mut said, true) {
                tracing::info!("Docker does not answer, so no log of a running container is kept until it does: {e}");
            }
            tokio::time::sleep(DOCKER_RETRY).await;
        }
    };
    tokio::select! {
        () = &mut stop => return Ok(()),
        () = answered => {}
    }
    archiver.run(stop).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use cicada::prelude::*;
    use cicada_actors::{Flow, FlowActor, FlowRun, Step, Target};
    use cicada_agents::{AgentContainer, AgentRun, AgentRuns, Author, Catalog, RunRequest};
    use cicada_containers::{
        ArchiveSettings, Container, ContainerActor, ContainerMsg, ContainerSettings, ContainerSpec, ContainerState,
        ContainerStatus, FakeRuntime, MemoryOutputStore, Method, Run,
    };
    use cicada_test::TestActors;
    use serde_json::json;

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    /// Where the outputs are kept with `pairs` on `on`, and the warning.
    fn read(pairs: &[(&str, &str)], on: NodeStore) -> (Option<String>, Option<String>) {
        let outputs = Outputs::from_env(&env(pairs), Some(on), false).unwrap();
        (outputs.kept.map(|kept| kept.to_string()), outputs.warning)
    }

    fn refused(pairs: &[(&str, &str)]) -> String {
        Outputs::from_env(&env(pairs), Some(NodeStore::Sqlite), false).unwrap_err()
    }

    const IMAGE: (&str, &str) = (IMAGE_OUTPUTS, "/data/outputs");

    #[test]
    fn the_variable_is_a_folder_an_s3_address_or_none() {
        let at = |pairs: &[(&str, &str)]| {
            let (at, warning) = read(pairs, NodeStore::Sqlite);
            assert_eq!(warning, None, "{pairs:?}");
            at
        };
        assert_eq!(at(&[]), None);
        for none in ["none", "None", "NONE"] {
            assert_eq!(at(&[(OUTPUTS, none), IMAGE]), None);
        }
        assert_eq!(at(&[IMAGE]).as_deref(), Some("/data/outputs, for 30 days"));
        assert_eq!(at(&[(OUTPUTS, " "), IMAGE]).as_deref(), Some("/data/outputs, for 30 days"), "blank is unset");
        let here = std::env::current_dir().unwrap().join("kept");
        let kept = Some(format!("{}, for 7 days", here.display()));
        assert_eq!(at(&[(OUTPUTS, "./kept"), IMAGE, (KEEP_DAYS, "7")]), kept, "the whole path");
        for address in ["s3://logs", "s3://logs/", "s3://acme-logs/cicada/prod"] {
            assert_eq!(at(&[(OUTPUTS, address)]), Some(format!("{address}, for 30 days")));
        }
    }

    #[test]
    fn the_settings_of_s3_are_the_aws_variables() {
        let aws = [
            (OUTPUTS, "s3://logs/cicada"),
            ("AWS_ACCESS_KEY_ID", "key-1"),
            ("AWS_SECRET_ACCESS_KEY", "s3cret"),
            ("AWS_REGION", "eu-west-1"),
            ("AWS_ENDPOINT_URL", "http://minio:9000/"),
            ("AWS_ALLOW_HTTP", "true"),
            ("AWS_SESSION_TOKEN", " "),
            ("AWS_PROFILE", "acme"),
            ("AWS_BUCKET", "another"),
        ];
        let Store::Objects(store) = Outputs::from_env(&env(&aws), None, false).unwrap().kept.unwrap().store else {
            panic!("an object store")
        };
        let store = format!("{store:?}");
        for part in ["http://minio:9000/logs", "eu-west-1", "key-1", "\"cicada\""] {
            assert!(store.contains(part), "{part}: {store}");
        }
        assert!(!store.contains("s3cret"), "{store}");
    }

    /// The client of S3 panics on many of these. No error shows a value, which can be a key in the wrong variable.
    #[test]
    fn an_aws_variable_that_cannot_be_used_is_named_and_not_shown() {
        let endpoints = ["AWS_ENDPOINT_URL", "AWS_ENDPOINT_URL_S3", "AWS_ENDPOINT_URL_STS", "AWS_METADATA_ENDPOINT"];
        let bad = [
            ["s3cret:9000", "s3cret.local", "http://", "http://s3cret :9000", "http://s3cret:99999", "ftp://s3cret"],
            [
                "https://key:s3cret@minio",
                "https://s3cret@minio",
                "http://s3{cret}",
                "https://minio#s3cret",
                "//s3cret",
                "s3cret",
            ],
        ];
        let endpoints = endpoints.iter().flat_map(|name| bad.as_flattened().iter().map(|bad| (*name, *bad)));
        let others = [
            ("AWS_ENDPOINT_URL_STS", "http://s3cret"),
            ("AWS_SESSION_TOKEN", "s3cret\nmore"),
            ("AWS_SESSION_TOKEN", "s3cret\u{e9}"),
            ("AWS_ACCESS_KEY_ID", "s3cret\rmore"),
            ("AWS_REGION", "s3cret west"),
            ("AWS_REGION", "s3cret/west"),
            ("AWS_DEFAULT_REGION", "s3cret\nwest"),
            ("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI", "s3cret"),
            ("AWS_ALLOW_HTTP", "s3cret"),
            ("AWS_SKIP_SIGNATURE", "s3cret"),
            ("AWS_CHECKSUM_ALGORITHM", "s3cret"),
        ];
        for (name, bad) in endpoints.chain(others) {
            let error = refused(&[(OUTPUTS, "s3://logs"), (name, bad)]);
            assert!(error.starts_with(&format!("{name}: ")) && !error.contains("s3cret"), "{name}={bad}: {error}");
        }
        for bad in ["https://minio?X-Amz-Signature=s3cret", "https://minio/a/?s3cret"] {
            let error = refused(&[(OUTPUTS, "s3://logs"), ("AWS_ENDPOINT_URL", bad)]);
            assert_eq!(error, "AWS_ENDPOINT_URL: takes an address without a query, the part from the ? on");
        }
        let error = refused(&[(OUTPUTS, "s3://logs"), ("AWS_ACCESS_KEY_ID", "key-1")]);
        assert_eq!(error, "AWS_SECRET_ACCESS_KEY: not set, and AWS_ACCESS_KEY_ID is");
    }

    /// As the client of S3 reads it: the text as given would make it panic.
    #[test]
    fn an_address_is_passed_on_as_it_was_checked() {
        let relative = |set| checked(&AmazonS3ConfigKey::ContainerCredentialsRelativeUri, set).unwrap();
        assert_eq!(relative("/v2/credentials/1?a=b"), "/v2/credentials/1?a=b");
        assert_eq!(relative("/x y/<z>"), "/x%20y/%3Cz%3E");
        assert_eq!(relative("/x\ny"), "/xy");
        assert_eq!(checked(&AmazonS3ConfigKey::Endpoint, "https://S3.example/").unwrap(), "https://s3.example");
    }

    #[test]
    fn an_endpoint_without_tls_needs_a_yes() {
        let at = [(OUTPUTS, "s3://logs"), ("AWS_ENDPOINT_URL", "http://minio:9000")];
        for no in [None, Some("false")] {
            let error = refused(&[&at[..], &[("AWS_ALLOW_HTTP", no.unwrap_or_default())]].concat());
            assert!(error.starts_with("AWS_ENDPOINT_URL: ") && error.contains("AWS_ALLOW_HTTP=true"), "{error}");
        }
        // The endpoint of S3 alone wins.
        let own = [&at[..], &[("AWS_ENDPOINT_URL_S3", "https://s3.example")]].concat();
        assert_eq!(read(&own, NodeStore::Sqlite).0.as_deref(), Some("s3://logs, for 30 days"));
    }

    /// Only the removal frees a full volume, so it comes before the folder is given up, and goes on after that. A folder
    /// that takes files keeps everything until the server has started.
    #[test]
    fn what_is_old_goes_before_a_folder_that_takes_nothing_is_given_up() {
        let root = tempfile::tempdir().unwrap();
        let at = root.path().to_str().unwrap();
        for (variable, kind, help) in [
            (IMAGE_OUTPUTS, ErrorKind::StorageFull, "Free some room there, or set CICADA_OUTPUTS to another place"),
            (IMAGE_OUTPUTS, ErrorKind::PermissionDenied, "Make the folder writable"),
            (
                IMAGE_OUTPUTS,
                ErrorKind::ReadOnlyFilesystem,
                "Look at the folder, or set CICADA_OUTPUTS to another place",
            ),
            (OUTPUTS, ErrorKind::StorageFull, "Free some room there"),
        ] {
            let old = root.path().join("containers/old-0123456789abcdef");
            std::fs::create_dir_all(&old).unwrap();
            age(&old, 31);
            let outputs = Outputs::from_env(&env(&[(variable, at)]), Some(NodeStore::Sqlite), false).unwrap();
            let tried = std::cell::Cell::new(0);
            let prepared = outputs.prepare("cicada-agent-", |_| {
                tried.set(tried.get() + 1);
                assert_eq!(old.exists(), tried.get() == 1, "removed before the second try");
                Err(kind.into())
            });
            assert_eq!(tried.get(), 2);
            if variable == OUTPUTS {
                let error = prepared.unwrap_err();
                assert!(error.starts_with("CICADA_OUTPUTS: this server cannot write to ") && error.contains(help));
                continue;
            }
            let prepared = prepared.unwrap();
            assert!(prepared.kept.is_none() && prepared.expiring.is_some() && prepared.removed == 1);
            let warning = prepared.warning.unwrap();
            assert!(warning.contains(at) && warning.contains(help), "{warning}");
        }
        let old = root.path().join("containers/old-0123456789abcdef");
        std::fs::create_dir_all(&old).unwrap();
        age(&old, 31);
        let prepared =
            Outputs::from_env(&env(&[(OUTPUTS, at)]), None, false).unwrap().prepare("cicada-agent-", probe).unwrap();
        assert!(prepared.kept.is_some() && prepared.removed == 0 && old.exists());
        assert_eq!(std::fs::read_dir(root.path().join("containers")).unwrap().count(), 1, "the probe left nothing");
    }

    #[test]
    fn a_value_that_cannot_be_used_is_an_error_that_names_the_variable() {
        for bad in [
            "gs://logs",
            "s3:logs",
            "s3:/logs",
            "S3://logs",
            "https://key:s3cret@s3.example",
            "s3://",
            "s3:///x",
            "s3://key:s3cret@logs/x",
        ] {
            let error = refused(&[(OUTPUTS, bad)]);
            assert!(error.starts_with("CICADA_OUTPUTS: ") && !error.contains("s3cret"), "{bad}: {error}");
        }
        for bad in ["0", "-1", "a week", "1.5"] {
            assert!(refused(&[(KEEP_DAYS, bad)]).starts_with("CICADA_OUTPUTS_KEEP_DAYS: "), "{bad}");
        }
    }

    /// The folder of the image is of one container, so no node reads it there. In every other place the node, which
    /// knows what still runs, removes what is old, with and without agent runs on the worker.
    #[test]
    fn a_worker_over_http_uses_the_place_of_the_user_and_removes_nothing_there() {
        assert_eq!(read(&[IMAGE], NodeStore::Server), (None, None));
        for (at, agents) in [("/kept", false), ("/kept", true), ("s3://logs", false), ("s3://logs", true)] {
            let outputs = Outputs::from_env(&env(&[(OUTPUTS, at), IMAGE]), Some(NodeStore::Server), agents).unwrap();
            assert!(outputs.warning.is_none() && outputs.expiring.is_none(), "{at}");
            let same = format!("{at}, which must be the same place in CICADA_OUTPUTS of the node");
            assert_eq!(outputs.kept.unwrap().to_string(), same);
        }
    }

    /// A worker looks for no old folder to remove, also when it cannot write. With a catalog, none is no way out.
    #[test]
    fn a_worker_that_cannot_write_to_the_folder_removes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("containers/old-0123456789abcdef");
        std::fs::create_dir_all(&old).unwrap();
        age(&old, 31);
        let at = env(&[(OUTPUTS, root.path().to_str().unwrap())]);
        for agents in [false, true] {
            let outputs = || Outputs::from_env(&at, Some(NodeStore::Server), agents).unwrap();
            let error = outputs().prepare("cicada-agent-", |_| Err(ErrorKind::PermissionDenied.into())).unwrap_err();
            assert!(error.contains("writable for the user of this worker,") && !error.contains("server"), "{error}");
            let outputs = outputs();
            let error = outputs.prepare("cicada-agent-", |_| Err(ErrorKind::StorageFull.into())).unwrap_err();
            assert!(error.starts_with("CICADA_OUTPUTS: this worker cannot write to "), "{error}");
            assert!(error.ends_with("The node removes what is old there"), "{error}");
            assert_eq!(error.contains("to another place or to none"), !agents, "{error}");
            assert!(old.exists());
        }
        // Agent runs need the folder of the image too, when it is the one there is.
        let image = env(&[(IMAGE_OUTPUTS, root.path().to_str().unwrap())]);
        let outputs = Outputs::from_env(&image, Some(NodeStore::Sqlite), true).unwrap();
        let error = outputs.prepare("cicada-agent-", |_| Err(ErrorKind::PermissionDenied.into())).unwrap_err();
        assert!(error.contains("this server cannot write") && error.contains("to another place. What"), "{error}");
        assert!(error.contains("for the user of this server,") && error.contains("not that of agent runs"), "{error}");
    }

    /// A full volume frees itself before the store is open, so without the list of what still runs.
    #[test]
    fn what_agent_runs_left_stays_until_the_store_says_which_still_run() {
        let root = tempfile::tempdir().unwrap();
        let long = "p".repeat(70);
        let (agent, own) = (format!("{long}-agent-1"), "ci-1".to_owned());
        for (runs, name, stays) in
            [("CI-Agent-", "CI-agent-1", true), (&*format!("{long}-agent-"), &agent, true), ("ci-agent-", &own, false)]
        {
            let store = FolderOutputStore::new(root.path());
            let folder = store.folder(name).unwrap();
            std::fs::create_dir_all(&folder).unwrap();
            age(&folder, 31);
            let outputs =
                Outputs::from_env(&env(&[(IMAGE_OUTPUTS, root.path().to_str().unwrap())]), None, false).unwrap();
            outputs.prepare(runs, |_| Err(ErrorKind::StorageFull.into())).unwrap();
            assert_eq!(folder.exists(), stays, "{name}");
        }
    }

    #[test]
    fn startup_spares_even_unrelated_outputs_with_the_same_stored_prefix() {
        let root = tempfile::tempdir().unwrap();
        let store = FolderOutputStore::new(root.path());
        let base = "Ab".repeat(32);
        let runs = agents::prefix(&base);
        let agent = store.folder(&format!("{runs}1")).unwrap();
        let other = store.folder(&format!("{base}other")).unwrap();
        let outside = store.folder("outside").unwrap();
        assert_ne!(agent, other);
        for folder in [&agent, &other, &outside] {
            std::fs::create_dir_all(folder).unwrap();
            age(folder, 31);
        }
        let outputs = Outputs::from_env(&env(&[(IMAGE_OUTPUTS, root.path().to_str().unwrap())]), None, false).unwrap();
        outputs.prepare(&runs, |_| Err(ErrorKind::StorageFull.into())).unwrap();
        assert!(agent.exists() && other.exists());
        assert!(!outside.exists());
    }

    /// What `dev` hosts and lists on `runtime`, with its outputs in `store` and names that start with `ci-`. Without
    /// `jobs` it hosts no container jobs: their first step is then never done, as with a runner that is off.
    async fn server(runtime: &FakeRuntime, store: &FolderOutputStore, jobs: bool) -> TestActors {
        let limits = json!({"time": "PT1H", "cpuMillis": 1000, "memoryBytes": 1u64 << 30, "outputBytes": 1u64 << 20});
        let images = json!({"scanner": {"reference": "scanner:1"}});
        let config = json!({"images": images, "limits": {"default": limits, "max": limits}});
        let catalog = Catalog::new(serde_json::from_value(config).unwrap()).unwrap();
        let (docker, outputs) = (Arc::new(runtime.clone()), Arc::new(store.clone()));
        let settings = |prefix| ContainerSettings::new(prefix).unwrap();
        let runs = AgentRuns::<StockRuns>::new(Arc::new(catalog), docker, settings("ci-agent-"), outputs);
        let generic = ContainerActor::generic(runtime.clone(), settings("ci-"));
        let builder = TestActors::builder();
        let builder = match jobs {
            true => builder.with(move |node| node.host(generic).host(runs.containers()).host(runs.flow())),
            false => builder
                .register::<ContainerActor<GenericJob>>()
                .register::<ContainerActor<AgentContainer<StockRuns>>>()
                .with(move |node| node.host(runs.flow())),
        };
        builder.with(|node| node.project(ContainerJobs).project(FlowRuns)).build().await.unwrap()
    }

    /// The names under which `store` keeps something.
    fn stored(store: &FolderOutputStore) -> Vec<String> {
        let folder = store.folder("x").unwrap();
        let Ok(entries) = std::fs::read_dir(folder.parent().unwrap()) else { return Vec::new() };
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
    }

    /// What is old may be of a job that waits for a machine that is off, or of a run that is stuck after its container.
    /// The last two cases are the time before the first step of a job is done, in which an image is pulled: the run has
    /// stored its record, and the job has no name.
    #[tokio::test(start_paused = true)]
    async fn what_still_runs_is_never_removed() {
        for jobs in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let (fake, store) = (FakeRuntime::new(), FolderOutputStore::new(root.path()));
            let test = server(&fake, &store, jobs).await;
            let node = test.system();
            for job in ["runs", "done"] {
                let job = Container::<GenericJob>::named(job);
                test.create(&job, &ContainerState::new(Run::image("alpine:3"))).await;
                test.send(&job, ContainerMsg::start(&job, "Check").unwrap()).await;
            }
            let spec = json!({"harness": {"kind": "command", "argv": ["scan"]}, "image": "scanner", "prompt": ""});
            let request = || RunRequest::new(serde_json::from_value(spec.clone()).unwrap(), Author::new("a", ["b"]));
            let run = FlowRun::<AgentRun<StockRuns>>::named("a").start(node, request()).await.unwrap();
            test.run_until_idle().await;
            let [record] = &stored(&store)[..] else { panic!("the record of the run: {:?}", stored(&store)) };

            let running = Running::read(node, "ci-").await.unwrap().unwrap();
            assert!(running.has(record) && running.has(&stored_name("ci-runs")), "{running:?}");
            assert!(!running.has(&stored_name("ci-other")), "{running:?}");
            assert_eq!(running.has(&stored_name("ci-agent-of-an-earlier-run")), !jobs, "{running:?}");
            if jobs {
                fake.exit_with("ci-done", ContainerStatus::Exited { code: 0 });
                test.advance_time_by(Duration::from_secs(60)).await;
                let running = Running::read(node, "ci-").await.unwrap().unwrap();
                assert!(running.has(&stored_name("ci-runs")) && !running.has(&stored_name("ci-done")), "{running:?}");
            }

            run.cancel().await.unwrap();
            test.run_until_idle().await;
            if jobs {
                test.advance_time_by(Duration::from_secs(60)).await;
                let running = Running::read(node, "ci-").await.unwrap().unwrap();
                assert!(!running.has(record) && running.runs.is_none(), "{running:?}");
            }
        }
    }

    /// An agent run that goes on for a hundred days, with the container job `1` in the state of its input, if any.
    struct Held;

    impl Flow for Held {
        const TYPE: &'static str = StockRuns::TYPE;
        type Input = Option<serde_json::Value>;
        type Output = ();

        async fn run(&self, step: &mut Step, state: Self::Input) -> HandlerResult {
            if let Some(state) = state {
                let job = Container::<AgentContainer<StockRuns>>::named("1");
                step.send("job", Target::child(&job, &state), ContainerMsg::Stop).await?;
            }
            step.sleep("held", Duration::from_secs(100 * 24 * 60 * 60)).await
        }
    }

    /// A run that has asked for no container yet, and one that goes on after its container has ended.
    #[tokio::test(start_paused = true)]
    async fn a_run_that_goes_on_keeps_the_files_of_its_container() {
        let end = json!({"outcome": "exited", "code": 0, "reason": "exited with code 0", "logs": ""});
        let ended = json!({"request": {}, "goal": "remove", "phase": "removed", "name": "ci-agent-1", "end": end});
        for (job, others) in [(None, true), (Some(ended), false)] {
            let builder = TestActors::builder().register::<ContainerActor<AgentContainer<StockRuns>>>();
            let host = |node: cicada::runtime::ActorSystemBuilder| {
                node.host(FlowActor::new(Held)).project(ContainerJobs).project(FlowRuns)
            };
            let test = builder.with(host).build().await.unwrap();
            let run = FlowRun::<Held>::named("a").start(test.system(), job).await.unwrap();
            test.run_until_idle().await;
            let running = Running::read(test.system(), "ci-").await.unwrap().unwrap();
            assert!(running.has(&stored_name("ci-agent-1")) && !running.has(&stored_name("ci-1")), "{running:?}");
            assert_eq!(running.has(&stored_name("ci-agent-2")), others, "{running:?}");
            run.cancel().await.unwrap();
            test.run_until_idle().await;
            let running = Running::read(test.system(), "ci-").await.unwrap().unwrap();
            assert!(!running.has(&stored_name("ci-agent-1")), "{running:?}");
        }
    }

    /// Gives the folder `at` a last change `days` ago.
    fn age(at: &std::path::Path, days: u64) {
        let time = std::time::SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        std::fs::File::open(at).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn a_folder_next_to_a_shared_store_is_a_warning() {
        for pairs in [&[IMAGE][..], &[(OUTPUTS, "/kept")]] {
            let (at, warning) = read(pairs, NodeStore::Postgres);
            assert!(at.is_some() && warning.unwrap().contains("share the PostgreSQL store"), "{pairs:?}");
        }
        assert_eq!(read(&[(OUTPUTS, "s3://logs")], NodeStore::Postgres).1, None);
        assert_eq!(read(&[(OUTPUTS, "none"), IMAGE], NodeStore::Postgres), (None, None));
    }

    /// A server that starts before Docker copies the logs once Docker is there.
    #[tokio::test(start_paused = true)]
    async fn the_logs_of_running_containers_are_kept_once_docker_answers() {
        let (fake, store) = (FakeRuntime::new(), MemoryOutputStore::new());
        let mut spec = ContainerSpec::new("ci-1", "alpine:3");
        spec.labels.insert(PREFIX_LABEL.into(), "ci-".into());
        fake.create(&spec).await.unwrap();
        fake.start("ci-1").await.unwrap();
        fake.set_logs("ci-1", "hello\n");
        fake.fail_always(Method::List, cicada_containers::ErrorKind::DaemonUnavailable);
        let kept = async |seconds| {
            let stop = tokio::time::sleep(Duration::from_secs(seconds));
            let docker: Arc<dyn ContainerRuntime> = Arc::new(fake.clone());
            let settings = ArchiveSettings::new();
            let archiver = LogArchiver::new(docker.clone(), Arc::new(store.clone()), "ci-", settings).unwrap();
            archive(docker, archiver, "ci-", stop).await.unwrap();
            store.read_logs("ci-1", 0, 10).await.unwrap().len()
        };
        assert_eq!(kept(60).await, 0);
        let back = async {
            tokio::time::sleep(Duration::from_secs(25)).await;
            fake.clear_failures();
        };
        assert_eq!(tokio::join!(kept(40), back).0, 1);
    }
}
