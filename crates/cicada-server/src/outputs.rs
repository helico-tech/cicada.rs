//! Where the server keeps the logs and the files of containers, from `CICADA_OUTPUTS` and `CICADA_OUTPUTS_KEEP_DAYS`
//! (ADR 0142): the store, its check at the start, the removal of what is old, and the copy of running logs.

use std::fmt;
use std::future::Future;
use std::io::{self, ErrorKind, Write as _};
use std::num::NonZeroU32;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use cicada::store::MessageId;
use cicada_app::{Env, NodeStore};
use cicada_containers::object_store::ClientConfigKey;
use cicada_containers::object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
use cicada_containers::object_store::path::Path;
use cicada_containers::{
    ArchiveSettings, ContainerRuntime, FolderOutputStore, Label, LogArchiver, ObjectOutputStore, OutputError,
    OutputErrorKind, OutputStore, PREFIX_LABEL,
};
use url::Url;

use crate::guard::{Guarded, caught, guarded};
use crate::settings::value;

const OUTPUTS: &str = "CICADA_OUTPUTS";
const KEEP_DAYS: &str = "CICADA_OUTPUTS_KEEP_DAYS";
/// The folder of `images/server/Dockerfile`, which counts when `CICADA_OUTPUTS` is unset. A variable of its own, as a
/// worker over HTTP warns about a folder of the user and not about this one, and so that Compose can pass a blank
/// `CICADA_OUTPUTS`.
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
}

impl Outputs {
    /// Reads the variables for a node command that runs `on` this store. An error names a variable.
    pub(crate) fn from_env(env: &Env, on: Option<NodeStore>) -> Result<Self, String> {
        let days = value(env, KEEP_DAYS).map(str::parse).transpose();
        let days = days.map_err(|_| format!("{KEEP_DAYS}: not a number of days, 1 or more"))?.unwrap_or(DEFAULT_DAYS);
        let set = value(env, OUTPUTS);
        let at = set.or_else(|| value(env, IMAGE_OUTPUTS)).filter(|at| !at.eq_ignore_ascii_case("none"));
        let Some(at) = at else { return Ok(Self::default()) };
        let kept = Kept { by_image: set.is_none(), ..Kept::new(at, days, env)? };
        let warning = match (&kept.store, on) {
            (Store::Folder(_), Some(NodeStore::Server)) => {
                let warning = set.map(|_| {
                    format!(
                        "{OUTPUTS} is a folder, which a worker over HTTP does not use, as no server can read it: no \
                         logs and files of containers are kept. Give the worker and the server one s3:// address"
                    )
                });
                return Ok(Self { warning, ..Self::default() });
            }
            (Store::Folder(_), Some(NodeStore::Postgres)) => Some(format!(
                "The logs and files of containers are in a folder of this node ({kept}). If other nodes share the \
                 PostgreSQL store, they cannot show them: give every node one s3:// address in {OUTPUTS}"
            )),
            _ => None,
        };
        Ok(Self { expiring: Some(kept.clone()), kept: Some(kept), warning, removed: 0 })
    }

    /// Tries with `probe` whether this node can write to a folder. When it cannot, what is old is removed, for
    /// [`FIRST_EXPIRE`] at most, and it is tried again, as only that frees a full volume. Else the task removes it, once
    /// the server has started: a start that is refused for another setting should remove nothing.
    ///
    /// A folder of the user that takes nothing is an error. That of the image is a warning, and nothing is kept: the user
    /// did not choose it, so it must not stop a server that may run no containers at all.
    pub(crate) fn prepare(mut self, probe: impl Fn(&FolderOutputStore) -> io::Result<()>) -> Result<Self, String> {
        let Some(Kept { at, days, by_image, store: Store::Folder(store) }) = &self.kept else { return Ok(self) };
        if probe(store).is_ok() {
            return Ok(self);
        }
        // An error comes back in the task, which logs it.
        self.removed = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|e| e.to_string())?
            .block_on(async { tokio::time::timeout(FIRST_EXPIRE, store.expire()).await })
            .map_or(0, Result::unwrap_or_default);
        let Err(why) = probe(store) else { return Ok(self) };
        let help = match why.kind() {
            ErrorKind::PermissionDenied => "Make the folder writable for the user of this server",
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "Free some room there",
            _ => "Look at the folder",
        };
        let help = format!(
            "{help}, or set {OUTPUTS} to another place or to none. What is older than {days} days is removed by itself"
        );
        if !by_image {
            return Err(format!("{OUTPUTS}: this server cannot write to {at}: {why}. {help}"));
        }
        self.warning = Some(format!(
            "No logs and files of containers are kept: this server cannot write to {at}: {why}. {help}. The \
             folder is tried again at the next start"
        ));
        self.kept = None;
        Ok(self)
    }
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
    store: Store,
}

#[derive(Debug, Clone)]
enum Store {
    Folder(FolderOutputStore),
    Objects(ObjectOutputStore),
}

impl fmt::Display for Kept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}, for {} days", self.at, self.days)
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
        Ok(Self { at, days, by_image: false, store })
    }

    /// The store for the container job, its routes and the archiver.
    pub(crate) fn store(&self) -> Arc<dyn OutputStore> {
        match &self.store {
            Store::Folder(store) => Arc::new(store.clone()),
            Store::Objects(store) => Arc::new(Guarded(store.clone())),
        }
    }

    /// Checks that a bucket can be used: it takes an object and does not overwrite it, on which the stored logs rest.
    /// [`Outputs::prepare`] has tried a folder.
    pub(crate) async fn check(&self) -> anyhow::Result<()> {
        let Store::Objects(store) = &self.store else { return Ok(()) };
        tokio::time::timeout(CHECK_LIMIT, guarded(store.check_create_only()))
            .await
            .unwrap_or_else(|_| Err(OutputError::new(OutputErrorKind::Unavailable, "no answer")))
            .with_context(|| {
                format!(
                    "{OUTPUTS}: {} cannot be used; check the bucket and the AWS_ variables, or set {OUTPUTS}=none",
                    self.at
                )
            })
    }

    /// Removes what is older than the days to keep, now and then each hour. It never ends.
    pub(crate) async fn expire(self) {
        loop {
            let removed = match &self.store {
                Store::Folder(store) => store.expire().await,
                Store::Objects(store) => guarded(store.expire()).await,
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

/// Copies the logs of the running containers with the name `prefix` into `store` until `stop`. A server without Docker
/// is not wrong, so until Docker answered once this says so one time and no more.
pub(crate) async fn archive(
    docker: Arc<dyn ContainerRuntime>,
    store: Arc<dyn OutputStore>,
    prefix: &str,
    stop: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    let archiver = LogArchiver::new(Arc::clone(&docker), store, prefix, ArchiveSettings::new())?;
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
    use cicada_containers::{ContainerSpec, FakeRuntime, MemoryOutputStore, Method};

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    /// Where the outputs are kept with `pairs` on `on`, and the warning.
    fn read(pairs: &[(&str, &str)], on: NodeStore) -> (Option<String>, Option<String>) {
        let outputs = Outputs::from_env(&env(pairs), Some(on)).unwrap();
        (outputs.kept.map(|kept| kept.to_string()), outputs.warning)
    }

    fn refused(pairs: &[(&str, &str)]) -> String {
        Outputs::from_env(&env(pairs), Some(NodeStore::Sqlite)).unwrap_err()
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
        let Store::Objects(store) = Outputs::from_env(&env(&aws), None).unwrap().kept.unwrap().store else {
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
            let long_ago = std::time::SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
            std::fs::File::open(&old).unwrap().set_modified(long_ago).unwrap();
            let outputs = Outputs::from_env(&env(&[(variable, at)]), Some(NodeStore::Sqlite)).unwrap();
            let tried = std::cell::Cell::new(0);
            let prepared = outputs.prepare(|_| {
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
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
        std::fs::File::open(&old).unwrap().set_modified(long_ago).unwrap();
        let prepared = Outputs::from_env(&env(&[(OUTPUTS, at)]), None).unwrap().prepare(probe).unwrap();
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

    /// No server reads a folder of a worker, so it is not used; only who set it is told.
    #[test]
    fn a_worker_over_http_uses_no_folder_and_warns_about_one_that_the_user_set() {
        assert_eq!(read(&[IMAGE], NodeStore::Server), (None, None));
        let (at, warning) = read(&[(OUTPUTS, "/data/outputs"), IMAGE], NodeStore::Server);
        assert!(at.is_none() && warning.unwrap().contains("a worker over HTTP does not use"));
        let shared = read(&[(OUTPUTS, "s3://logs"), IMAGE], NodeStore::Server);
        assert_eq!(shared, (Some("s3://logs, for 30 days".to_owned()), None));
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
            archive(Arc::new(fake.clone()), Arc::new(store.clone()), "ci-", stop).await.unwrap();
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
