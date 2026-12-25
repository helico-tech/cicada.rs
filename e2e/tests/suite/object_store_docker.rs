//! `ObjectOutputStore` of `cicada-containers` on RustFS (S3) and Azurite (Azure Blob) in Docker: the conformance check
//! under two prefixes, eight racing stores after one cursor, the create-only check, `remove`, a wrong secret and a file
//! header over 4 KiB. Both emulators run from images pinned by tag and digest, on ports Docker picks, with credentials
//! the class makes up for the run. Their containers are named `cicada-rs-e2e-obj-*` and carry `CONTAINER_LABEL`; the
//! hooks remove them, and the suite's teardown removes them after a panic or Ctrl-C.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::{Arc, OnceLock};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cicada_containers::object_store::aws::{AmazonS3, AmazonS3Builder};
use cicada_containers::object_store::azure::MicrosoftAzureBuilder;
use cicada_containers::object_store::path::Path;
use cicada_containers::object_store::signer::Signer;
use cicada_containers::object_store::{ObjectMeta, ObjectStore, RetryConfig};
use cicada_containers::{
    CopyFile, LogCursor, LogEnd, LogLine, LogPage, LogStream, ObjectOutputStore, OutputErrorKind, OutputStore,
    StoredFile, check_output_store,
};
use cicada_e2e::cluster::eventually;
use cicada_e2e::docker::docker;
use cicada_e2e::{CONTAINER_LABEL, Class, step};
use futures::TryStreamExt;
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Method;
use sha2::Sha256;

use crate::secs;

/// RustFS 1.0.4, which answers a second `If-None-Match: *` write with 412 as S3 does; the class creates its bucket.
const RUSTFS_IMAGE: &str =
    "rustfs/rustfs:1.0.4@sha256:ed9210d6411d77ffceb70d94b964a3cb7d225983368bc25bebe01e995293dcc2";
const AZURITE_IMAGE: &str = concat!(
    "mcr.microsoft.com/azure-storage/azurite:3.38.0",
    "@sha256:c26024d62bf4a5b88a40968afd217234c00e1fc9a4790dc6105d1ca7979f6eec",
);
const RUSTFS: &str = "cicada-rs-e2e-obj-rustfs";
const AZURITE: &str = "cicada-rs-e2e-obj-azurite";
/// The S3 bucket and the Azure blob container.
const BUCKET: &str = "outputs";
const RUSTFS_ACCESS_KEY: &str = "cicada-e2e";
/// The Azurite account; `AZURITE_ACCOUNTS` also turns off its well-known default account.
const ACCOUNT: &str = "cicadae2e";
/// The service version of the container create.
const AZURE_VERSION: &str = "2021-08-06";

pub fn class() -> Class {
    Class {
        before_all: Some(step!(start_emulators).1),
        after_all: Some(step!(remove_emulators).1),
        ..Class::new(
            "ObjectStoreDockerTest",
            vec![
                step!(rustfs_passes_the_check_twice_under_two_prefixes),
                step!(rustfs_eight_appends_after_one_cursor_store_one_page),
                step!(rustfs_check_create_only_passes_and_leaves_no_probe),
                step!(rustfs_remove_leaves_a_fresh_container),
                step!(rustfs_a_wrong_secret_is_other),
                step!(rustfs_lists_a_file_whose_header_is_over_4_kib),
                step!(azurite_passes_the_check_twice_under_two_prefixes),
                step!(azurite_eight_appends_after_one_cursor_store_one_page),
                step!(azurite_check_create_only_passes_and_leaves_no_probe),
                step!(azurite_remove_leaves_a_fresh_container),
                step!(azurite_a_wrong_secret_is_other),
                step!(azurite_lists_a_file_whose_header_is_over_4_kib),
            ],
        )
    }
}

/// The running emulators and the credentials of this run.
struct Emulators {
    rustfs_port: u16,
    rustfs_secret: String,
    azurite_port: u16,
    /// The account key, base64.
    azurite_key: String,
}

static EMULATORS: OnceLock<Emulators> = OnceLock::new();

fn emulators() -> &'static Emulators {
    EMULATORS.get().expect("the emulators started before the class")
}

/// 16 random bytes; each `RandomState` is seeded apart.
fn random_bytes() -> [u8; 16] {
    let (a, b) = (RandomState::new().hash_one(1u8), RandomState::new().hash_one(2u8));
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&a.to_le_bytes());
    bytes[8..].copy_from_slice(&b.to_le_bytes());
    bytes
}

fn random_hex() -> String {
    random_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// `docker rm -f -v` of both emulators; a missing one is fine.
async fn remove_emulators() {
    for name in [RUSTFS, AZURITE] {
        docker(&["rm", "-f", "-v", name], secs(60), false).await.unwrap();
    }
}

/// Runs `image` as `name` with the suite's label, `port` published on a local port Docker picks, `env` and `args`;
/// gives that port.
async fn run(name: &str, image: &str, port: u16, env: &[(&str, String)], args: &[&str]) -> u16 {
    let label = format!("{}={}", CONTAINER_LABEL.0, CONTAINER_LABEL.1);
    let publish = format!("127.0.0.1::{port}");
    let env: Vec<String> = env.iter().map(|(key, value)| format!("{key}={value}")).collect();
    let mut command = vec!["run", "-d", "--name", name, "--label", &label, "-p", &publish];
    for pair in &env {
        command.extend(["-e", pair]);
    }
    command.push(image);
    command.extend(args);
    docker(&command, secs(120), true).await.unwrap();
    let published = docker(&["port", name, &format!("{port}/tcp")], secs(30), true).await.unwrap();
    let first = published.text.lines().next().unwrap_or_default();
    first.rsplit(':').next().and_then(|p| p.trim().parse().ok()).unwrap_or_else(|| panic!("a port: {first}"))
}

async fn start_emulators() {
    remove_emulators().await;
    let rustfs_secret = random_hex();
    let azurite_key = STANDARD.encode([random_bytes(), random_bytes()].concat());
    let rustfs_env =
        [("RUSTFS_ACCESS_KEY", RUSTFS_ACCESS_KEY.to_owned()), ("RUSTFS_SECRET_KEY", rustfs_secret.clone())];
    let rustfs_port = run(RUSTFS, RUSTFS_IMAGE, 9000, &rustfs_env, &[]).await;
    let azurite_env = [("AZURITE_ACCOUNTS", format!("{ACCOUNT}:{azurite_key}"))];
    let azurite_args = ["azurite-blob", "--blobHost", "0.0.0.0", "--skipApiVersionCheck"];
    let azurite_port = run(AZURITE, AZURITE_IMAGE, 10000, &azurite_env, &azurite_args).await;
    let emulators = Emulators { rustfs_port, rustfs_secret, azurite_port, azurite_key };
    assert!(EMULATORS.set(emulators).is_ok(), "the emulators start once per run");

    // RustFS is ready when a request on its bucket succeeds.
    eventually("RustFS's bucket", secs(90), async || create_s3_bucket().await).await;
    eventually("Azurite's blob container", secs(90), async || create_azure_container().await).await;
}

/// Creates RustFS's bucket with a `PUT` of the bucket root, signed by object_store's `signed_url`; `Some` once a
/// request on the bucket succeeds.
async fn create_s3_bucket() -> anyhow::Result<Option<()>> {
    let s3 = Backend::Rustfs.s3(Secret::Right, RetryConfig { max_retries: 0, ..RetryConfig::default() });
    let url = s3.signed_url(Method::PUT, &Path::from(""), secs(60)).await?;
    let response = reqwest::Client::new().put(url).header("Content-Length", "0").send().await?;
    // 200 once created; 409 `BucketAlreadyOwnedByYou` when an earlier try created it.
    if !matches!(response.status().as_u16(), 200 | 409) {
        anyhow::bail!("bucket create: {}: {}", response.status(), response.text().await.unwrap_or_default());
    }
    Ok(s3.list_with_delimiter(None).await.is_ok().then_some(()))
}

/// Creates Azurite's blob container with one request signed with Shared Key, which object_store cannot send;
/// `Some` once it is there (201, or 409 when it already was).
async fn create_azure_container() -> anyhow::Result<Option<()>> {
    let Emulators { azurite_port, azurite_key, .. } = emulators();
    let date = chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
    let path = format!("/{ACCOUNT}/{BUCKET}");
    // The verb, eleven empty standard headers (a Content-Length of 0 is signed as empty), the x-ms headers, and the
    // resource: the account, then the path, which on Azurite starts with the account again.
    let to_sign = format!(
        "PUT{}x-ms-date:{date}\nx-ms-version:{AZURE_VERSION}\n/{ACCOUNT}{path}\nrestype:container",
        "\n".repeat(12)
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(&STANDARD.decode(azurite_key)?)?;
    mac.update(to_sign.as_bytes());
    let signature = STANDARD.encode(mac.finalize().into_bytes());
    let response = reqwest::Client::new()
        .put(format!("http://127.0.0.1:{azurite_port}{path}?restype=container"))
        .header("x-ms-date", date)
        .header("x-ms-version", AZURE_VERSION)
        .header("Content-Length", "0")
        .header("Authorization", format!("SharedKey {ACCOUNT}:{signature}"))
        .send()
        .await?;
    match response.status().as_u16() {
        201 | 409 => Ok(Some(())),
        status => anyhow::bail!("container create: {status}: {}", response.text().await.unwrap_or_default()),
    }
}

#[derive(Clone, Copy, Debug)]
enum Backend {
    Rustfs,
    Azurite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Secret {
    Right,
    Wrong,
}

impl Backend {
    /// A new object store with its own client.
    fn object_store(self, secret: Secret, retry: RetryConfig) -> Arc<dyn ObjectStore> {
        let emulators = emulators();
        match self {
            Self::Rustfs => Arc::new(self.s3(secret, retry)),
            Self::Azurite => {
                let key = if secret == Secret::Right {
                    emulators.azurite_key.clone()
                } else {
                    STANDARD.encode([random_bytes(), random_bytes()].concat())
                };
                let azure = MicrosoftAzureBuilder::new()
                    .with_account(ACCOUNT)
                    .with_access_key(key)
                    .with_container_name(BUCKET)
                    .with_endpoint(format!("http://127.0.0.1:{}/{ACCOUNT}", emulators.azurite_port))
                    .with_allow_http(true)
                    .with_retry(retry);
                Arc::new(azure.build().unwrap())
            }
        }
    }

    /// A new S3 client of RustFS.
    fn s3(self, secret: Secret, retry: RetryConfig) -> AmazonS3 {
        let emulators = emulators();
        let secret = if secret == Secret::Right { emulators.rustfs_secret.clone() } else { random_hex() };
        AmazonS3Builder::new()
            .with_endpoint(format!("http://127.0.0.1:{}", emulators.rustfs_port))
            .with_bucket_name(BUCKET)
            .with_region("us-east-1")
            .with_access_key_id(RUSTFS_ACCESS_KEY)
            .with_secret_access_key(secret)
            .with_allow_http(true)
            .with_retry(retry)
            .build()
            .unwrap()
    }

    /// A new object store with its own client and the right secret, retrying for at most 30 s.
    fn store(self) -> Arc<dyn ObjectStore> {
        self.object_store(
            Secret::Right,
            RetryConfig { max_retries: 3, retry_timeout: secs(30), ..RetryConfig::default() },
        )
    }

    /// An output store under `prefix`, on a new object store.
    fn outputs(self, prefix: &str) -> ObjectOutputStore {
        ObjectOutputStore::new(self.store(), prefix)
    }

    /// The keys under `prefix`.
    async fn keys(self, prefix: &str) -> Vec<Path> {
        let listed: Vec<ObjectMeta> = self.store().list(Some(&Path::from(prefix))).try_collect().await.unwrap();
        listed.into_iter().map(|meta| meta.location).collect()
    }
}

fn cursor(text: &str) -> LogCursor {
    text.parse().unwrap()
}

fn page(texts: &[&str], next: &str) -> LogPage {
    let time = cicada::time::from_micros(1_764_000_000_000_000);
    LogPage::new(texts.iter().map(|text| LogLine::new(time, LogStream::Out, *text)).collect(), cursor(next))
}

async fn texts(store: &ObjectOutputStore, container: &str) -> Vec<String> {
    store.read_logs(container, 0, 100).await.unwrap().into_iter().map(|stored| stored.line.text).collect()
}

async fn passes_the_check_twice_under_two_prefixes(backend: Backend) {
    for prefix in ["check-a", "check-b"] {
        check_output_store(&backend.outputs(prefix)).await;
    }
}

async fn eight_appends_after_one_cursor_store_one_page(backend: Backend) {
    let first = backend.outputs("race");
    first.remove("job").await.unwrap();
    first.append_logs("job", None, &page(&["start"], "1:1")).await.unwrap();
    let barrier = Arc::new(tokio::sync::Barrier::new(8));
    let racers: Vec<_> = (0..8)
        .map(|i| {
            let (store, barrier) = (backend.outputs("race"), Arc::clone(&barrier)); // eight stores, as on eight nodes
            tokio::spawn(async move {
                barrier.wait().await;
                store.append_logs("job", Some(&cursor("1:1")), &page(&[&format!("racer {i}")], "2:1")).await
            })
        })
        .collect();
    let mut winners = Vec::new();
    for (i, racer) in racers.into_iter().enumerate() {
        match racer.await.unwrap() {
            Ok(lines) => {
                assert_eq!(lines, 2);
                winners.push(i);
            }
            Err(error) => assert_eq!(error.kind, OutputErrorKind::Conflict, "{error}"),
        }
    }
    let [winner] = winners[..] else { panic!("one append wins, not {winners:?}") };
    assert_eq!(first.log_end("job").await.unwrap(), LogEnd::new(Some(cursor("2:1")), 2, 12));
    assert_eq!(texts(&first, "job").await, ["start".to_owned(), format!("racer {winner}")], "every line once");
}

async fn check_create_only_passes_and_leaves_no_probe(backend: Backend) {
    backend.outputs("probe").check_create_only().await.unwrap();
    assert_eq!(backend.keys("probe/probes").await, Vec::<Path>::new());
}

async fn remove_leaves_a_fresh_container(backend: Backend) {
    let store = backend.outputs("remove");
    store.append_logs("job", None, &page(&["one", "two"], "1:2")).await.unwrap();
    store.append_logs("job", Some(&cursor("1:2")), &page(&["three"], "2:1")).await.unwrap();
    store.put_file("job", &CopyFile::new("/out/a.txt", "a")).await.unwrap();
    store.put_file("job", &CopyFile::new("/out/b/c.txt", "c")).await.unwrap();
    store.remove("job").await.unwrap();
    assert_eq!(store.log_end("job").await.unwrap(), LogEnd::default());
    assert_eq!(store.files("job").await.unwrap(), []);
    assert_eq!(backend.keys("remove/containers").await, Vec::<Path>::new(), "every object is deleted");
    assert_eq!(store.append_logs("job", None, &page(&["again"], "1:1")).await.unwrap(), 1, "a fresh container");
    store.remove("job").await.unwrap();
}

async fn a_wrong_secret_is_other(backend: Backend) {
    let object_store = backend.object_store(Secret::Wrong, RetryConfig::default());
    let error = ObjectOutputStore::new(object_store, "wrong").log_end("job").await.unwrap_err();
    assert_eq!(error.kind, OutputErrorKind::Other, "a 403: {error}");
    assert!(error.message.ends_with("reading the generation: permission denied"), "a 403: {error}");
}

/// A header over 4 KiB takes a second ranged read with `If-Match` on the first read's version, which the backend must
/// honour.
async fn lists_a_file_whose_header_is_over_4_kib(backend: Backend) {
    let store = backend.outputs("header");
    let long = format!("/{}", "a".repeat(5000));
    let mut file = CopyFile::new(long.clone(), "contents");
    file.mode = 0o600;
    store.put_file("job", &file).await.unwrap();
    assert_eq!(store.files("job").await.unwrap(), [StoredFile::new(long.clone(), 8, 0o600)]);
    assert_eq!(store.read_file("job", &long).await.unwrap().unwrap().contents, b"contents");
    store.remove("job").await.unwrap();
}

async fn rustfs_passes_the_check_twice_under_two_prefixes() {
    passes_the_check_twice_under_two_prefixes(Backend::Rustfs).await;
}

async fn rustfs_eight_appends_after_one_cursor_store_one_page() {
    eight_appends_after_one_cursor_store_one_page(Backend::Rustfs).await;
}

async fn rustfs_check_create_only_passes_and_leaves_no_probe() {
    check_create_only_passes_and_leaves_no_probe(Backend::Rustfs).await;
}

async fn rustfs_remove_leaves_a_fresh_container() {
    remove_leaves_a_fresh_container(Backend::Rustfs).await;
}

async fn rustfs_a_wrong_secret_is_other() {
    a_wrong_secret_is_other(Backend::Rustfs).await;
}

async fn rustfs_lists_a_file_whose_header_is_over_4_kib() {
    lists_a_file_whose_header_is_over_4_kib(Backend::Rustfs).await;
}

async fn azurite_passes_the_check_twice_under_two_prefixes() {
    passes_the_check_twice_under_two_prefixes(Backend::Azurite).await;
}

async fn azurite_eight_appends_after_one_cursor_store_one_page() {
    eight_appends_after_one_cursor_store_one_page(Backend::Azurite).await;
}

async fn azurite_check_create_only_passes_and_leaves_no_probe() {
    check_create_only_passes_and_leaves_no_probe(Backend::Azurite).await;
}

async fn azurite_remove_leaves_a_fresh_container() {
    remove_leaves_a_fresh_container(Backend::Azurite).await;
}

async fn azurite_a_wrong_secret_is_other() {
    a_wrong_secret_is_other(Backend::Azurite).await;
}

async fn azurite_lists_a_file_whose_header_is_over_4_kib() {
    lists_a_file_whose_header_is_over_4_kib(Backend::Azurite).await;
}
