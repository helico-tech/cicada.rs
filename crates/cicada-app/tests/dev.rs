//! `dev` through `App::run_with`: a node for one developer, in an empty folder. `dev` keeps its store in the current
//! folder, which the whole process shares, so each test holds [`Folder`] for as long as it starts nodes there. The
//! nodes listen on a free port; that the default is `127.0.0.1:8080` is checked on the parsed settings in
//! `src/settings.rs`, as a test that binds it fails where something else runs there.

mod common;

use std::path::PathBuf;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::IntoResponse;
use axum::routing::get;
use cicada::OutcomesQuery;
use cicada::actor::contract_of;
use cicada::contract::Contract;
use cicada::prelude::*;
use cicada_app::{App, Env};
use cicada_client::ActorClient;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};
use tracing_subscriber::prelude::*;

use crate::common::{Counter, CounterActor, CounterMsg, CounterState, Out, Running, args, eventually, no_config, run};

const DEV: &[&str] = &["myapp", "dev", "--listen", "127.0.0.1:0"];

/// An empty folder that is the current one while this lives, in one test at a time.
struct Folder {
    dir: tempfile::TempDir,
    _one: MutexGuard<'static, ()>,
}

impl Folder {
    async fn new() -> Self {
        static ONE: Mutex<()> = Mutex::const_new(());
        let one = ONE.lock().await;
        let dir = tempfile::tempdir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        Self { dir, _one: one }
    }

    fn store(&self) -> PathBuf {
        self.dir.path().join(".cicada/dev.db")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The folder goes away: the process must not stay in it.
        std::env::set_current_dir(std::env::temp_dir()).unwrap();
    }
}

/// The log of this thread while the guard lives, at the default level of `App::run`.
fn capture() -> (Out, tracing::subscriber::DefaultGuard) {
    let log = Out::default();
    let writer = log.clone();
    let lines = tracing_subscriber::fmt::layer().with_ansi(false).with_writer(move || writer.clone());
    let filter = cicada_app::log_filter("info,sqlx=warn").unwrap();
    (log, tracing_subscriber::registry().with(lines.with_filter(filter)).set_default())
}

fn counter_app() -> App {
    App::new().host(CounterActor)
}

fn counter(name: &str) -> Counter {
    Counter { name: name.to_owned() }
}

/// Sends `add` to `counter/a` and waits until its handler ended.
async fn send(client: &ActorClient, add: i64) {
    let sent = client.send(&counter("a"), CounterMsg::Add { amount: add }).await.unwrap();
    eventually("the turn ended", || async {
        let ended = client.outcomes(&OutcomesQuery::new().prefix("counter/a")).await.unwrap();
        ended.items.iter().any(|outcome| outcome.id == sent.id)
    })
    .await;
}

async fn state(client: &ActorClient) -> Option<Value> {
    client.get_actor(&counter("a").address().unwrap()).await.unwrap().map(|actor| actor.state)
}

/// type `counter` at the version of [`CounterActor`], with a field that its states do not have.
struct ChangedCounter;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
struct ChangedState {
    count: i64,
    unit: String,
}

impl Actor for ChangedCounter {
    type Ref = Counter;
    type State = ChangedState;

    async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult {
        Ok(())
    }
}

/// In an empty folder `dev` starts without a setting, says what it runs with, and keeps its actors in the folder.
#[tokio::test]
async fn dev_starts_in_an_empty_folder_and_keeps_its_store() {
    let folder = Folder::new().await;
    let (node, base) = Running::serve(counter_app(), &no_config(), DEV).await;
    assert_eq!(reqwest::get(format!("{base}/health")).await.unwrap().status(), StatusCode::OK);
    // The current folder as the process sees it: a symlink of the temp folder is resolved.
    let store = std::env::current_dir().unwrap().join(".cicada/dev.db");
    assert_eq!(
        node.out.text(),
        format!(
            "Listening on {base}\nStore: {}\nTypes: counter\nDev mode, not for production: no tokens, and a changed \
             contract replaces the stored one\n",
            store.display()
        )
    );
    assert!(folder.store().is_file());
    let ignored = std::fs::read_to_string(folder.dir.path().join(".cicada/.gitignore")).unwrap();
    assert_eq!(ignored, "*\n");

    let client = ActorClient::new(&base);
    client.create(&counter("a"), &CounterState { count: 1 }).await.unwrap();
    send(&client, 2).await;
    node.stop().await.unwrap();

    std::fs::write(folder.dir.path().join(".cicada/.gitignore"), "mine\n").unwrap();
    let (node, base) = Running::serve(counter_app(), &no_config(), DEV).await;
    assert_eq!(state(&ActorClient::new(&base)).await, Some(json!({"count": 3})), "the store stays");
    node.stop().await.unwrap();
    let kept = std::fs::read_to_string(folder.dir.path().join(".cicada/.gitignore")).unwrap();
    assert_eq!(kept, "mine\n", "a folder that is there is left alone");
}

/// The variables of `serve` do not reach `dev`: not a store, not an address, not a blocked start.
#[tokio::test]
async fn dev_reads_no_variable_of_serve() {
    let folder = Folder::new().await;
    let mut env: Env = no_config();
    for (name, value) in [
        ("CICADA_STORE", "postgres://nobody:secret@127.0.0.1:1/production"),
        ("CICADA_LISTEN", "0.0.0.0:1"),
        ("CICADA_TYPES", "none"),
        ("CICADA_TOKENS_FILE", "/etc/tokens"),
        ("CICADA_NO_AUTH", "false"),
        ("CICADA_CONCURRENCY", "many"),
    ] {
        env.insert(name.to_owned(), value.to_owned());
    }
    let (node, _) = Running::serve(counter_app(), &env, DEV).await;
    assert!(folder.store().is_file() && node.out.text().contains("Types: counter"), "{}", node.out.text());
    node.stop().await.unwrap();
}

/// A state type that changed at the same version starts with a warning that names the type; a state that no longer
/// fits fails its turn, in the log. `serve` on the same store refuses the change with the text it always had.
#[tokio::test]
async fn a_changed_contract_is_replaced_by_dev_and_refused_by_serve() {
    let folder = Folder::new().await;
    let (node, base) = Running::serve(counter_app(), &no_config(), DEV).await;
    ActorClient::new(&base).create(&counter("a"), &CounterState { count: 1 }).await.unwrap();
    node.stop().await.unwrap();

    let store = folder.store().display().to_string();
    let serve = ["myapp", "serve", "--store", &store, "--listen", "127.0.0.1:0", "--no-auth"];
    let error = run(App::new().host(ChangedCounter), &no_config(), &serve).await.unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains(
            "Type counter is registered with a different contract at the same version: raise VERSION, or give the type \
             a new name"
        ),
        "{text}"
    );

    let (log, _logging) = capture();
    let (node, base) = Running::serve(App::new().host(ChangedCounter), &no_config(), DEV).await;
    let warned: Vec<String> = log.text().lines().filter(|l| l.contains("WARN")).map(str::to_owned).collect();
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(
        warned[0].contains("Type counter: the contract changed at version 1 and replaces the registered one"),
        "{warned:?}"
    );
    send(&ActorClient::new(&base), 1).await;
    node.stop().await.unwrap();
    let text = log.text();
    let failed: Vec<&str> = text.lines().filter(|l| l.contains("cicada::turns") && l.contains("counter/a")).collect();
    assert!(failed.len() == 1 && failed[0].contains("unit"), "the turn log names the actor and the field: {text}");
}

/// `--reset` starts on an empty store, also over the files of a node that was killed, and touches no other file. An
/// address in use stops the start before the reset.
#[tokio::test]
async fn dev_with_reset_starts_on_an_empty_store() {
    let folder = Folder::new().await;
    let (node, base) = Running::serve(counter_app(), &no_config(), DEV).await;
    ActorClient::new(&base).create(&counter("a"), &CounterState { count: 1 }).await.unwrap();

    let taken = base.trim_start_matches("http://");
    let second = run(counter_app(), &no_config(), &["myapp", "dev", "--listen", taken, "--reset"]).await.unwrap_err();
    assert_eq!(second.exit_code(), 1);
    let text = second.to_string();
    assert!(text.contains(&format!("cannot listen on {taken}")), "{text}");
    assert!(text.contains("`dev --listen 127.0.0.1:0` takes a free port"), "{text}");
    assert!(state(&ActorClient::new(&base)).await.is_some(), "the running node keeps its store");
    node.stop().await.unwrap();

    let beside = folder.dir.path().join(".cicada/notes.txt");
    std::fs::write(&beside, "mine").unwrap();
    for left in ["dev.db-wal", "dev.db-shm"] {
        std::fs::write(folder.dir.path().join(".cicada").join(left), "left by a killed node").unwrap();
    }
    let reset = [DEV, &["--reset"]].concat();
    let (node, base) = Running::serve(counter_app(), &no_config(), &reset).await;
    assert_eq!(state(&ActorClient::new(&base)).await, None);
    node.stop().await.unwrap();
    assert_eq!(std::fs::read_to_string(beside).unwrap(), "mine");

    std::fs::remove_dir_all(folder.dir.path().join(".cicada")).unwrap();
    let (node, _) = Running::serve(counter_app(), &no_config(), &reset).await;
    node.stop().await.unwrap();
}

/// The check of ADR 0112 holds: what a web page sends is refused, on the API and on the host's routes.
#[tokio::test]
async fn dev_refuses_web_pages() {
    let _folder = Folder::new().await;
    let app = counter_app().http(|api, _| api.route("/dashboard", get(|| async { "page" })));
    let (node, base) = Running::serve(app, &no_config(), DEV).await;
    let http = reqwest::Client::new();
    for path in ["/actors", "/dashboard"] {
        let url = format!("{base}{path}");
        assert_eq!(http.get(&url).send().await.unwrap().status(), StatusCode::OK, "{path}");
        for (name, value) in [("origin", "https://evil.example"), ("host", "evil.example:8080")] {
            let status = http.get(&url).header(name, value).send().await.unwrap().status();
            assert_eq!(status, StatusCode::FORBIDDEN, "{path} {name}");
        }
    }
    node.stop().await.unwrap();
}

/// `dev` checks no tokens of the host and does not ask for them; a layer of the host's own is left out by the host.
#[tokio::test]
async fn dev_needs_no_tokens_of_the_host() {
    let _folder = Folder::new().await;
    let app = counter_app().tokens_with(|| panic!("dev reads no secret store")).host_auth().http_with(|api, _, ctx| {
        assert!(!ctx.token_check);
        if ctx.dev {
            return api;
        }
        api.layer(middleware::from_fn(|_: Request, _: Next| async { StatusCode::UNAUTHORIZED.into_response() }))
    });
    let (node, base) = Running::serve(app, &no_config(), DEV).await;
    assert_eq!(reqwest::get(format!("{base}/actors")).await.unwrap().status(), StatusCode::OK);
    node.stop().await.unwrap();
}

/// A worker over HTTP, as a developer of TypeScript runs one, registers a type that the node does not host and runs
/// its turns.
#[tokio::test]
async fn a_worker_over_http_runs_turns_of_a_dev_node() {
    let _folder = Folder::new().await;
    let (node, base) = Running::serve(App::new().host(common::RegistryActor), &no_config(), DEV).await;
    let worker = Running::spawn(counter_app(), &no_config(), &["myapp", "worker", "--server", &base]);
    let client = ActorClient::new(&base);
    eventually("the worker registered its type", || async {
        client.types().await.unwrap().iter().any(|t| t.name.as_str() == "counter")
    })
    .await;
    client.create(&counter("a"), &CounterState { count: 1 }).await.unwrap();
    send(&client, 2).await;
    assert_eq!(state(&client).await, Some(json!({"count": 3})));
    worker.stop().await.unwrap();
    node.stop().await.unwrap();
}

/// A worker over HTTP with a changed contract starts against `dev`, which warns, and runs turns with it. The worker with
/// the old contract stops and says why.
#[tokio::test]
async fn a_changed_contract_of_a_worker_is_replaced_by_dev() {
    let _folder = Folder::new().await;
    let (log, _logging) = capture();
    let (node, base) = Running::serve(App::new().host(common::RegistryActor), &no_config(), DEV).await;
    let line = ["myapp", "worker", "--server", &base];
    let old = Running::spawn(counter_app(), &no_config(), &line);
    let client = ActorClient::new(&base);
    let counter_type = cicada::TypeName::parse("counter").unwrap();
    let registered = async |contract: Contract| {
        eventually("the worker registered its type", || async {
            client.get_type(&counter_type).await.unwrap().is_some_and(|t| t.hash == contract.hash())
        })
        .await;
    };
    registered(contract_of::<CounterActor>().unwrap()).await;

    let worker = Running::spawn(App::new().host(ChangedCounter), &no_config(), &line);
    registered(contract_of::<ChangedCounter>().unwrap()).await;
    client.create_actor(&counter("a").address().unwrap(), json!({"count": 1, "unit": "m"})).await.unwrap();
    send(&client, 2).await;
    let ended = client.outcomes(&OutcomesQuery::new().prefix("counter/a")).await.unwrap();
    assert_eq!(ended.items[0].error, None, "the new handler read the new state");
    let text = log.text();
    let warned = "Type counter: the contract changed at version 1 and replaces the registered one";
    assert_eq!(text.lines().filter(|l| l.contains("WARN") && l.contains(warned)).count(), 1, "{text}");

    let error = old.ended().await.unwrap_err().to_string();
    assert!(
        error.contains("the contract was replaced after this worker started. Start it again with the current code"),
        "{error}"
    );
    worker.stop().await.unwrap();
    node.stop().await.unwrap();
}

/// type `note`, at a raised version.
struct RaisedNote;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Note {
    id: String,
}

impl ActorRef for Note {
    const TYPE: &'static str = "note";
    type Message = CounterMsg;
}

impl Actor for RaisedNote {
    type Ref = Note;
    type State = NoState;
    const VERSION: u32 = 2;

    async fn handle(&self, _: &mut Turn<Self>, _: CounterMsg) -> HandlerResult {
        Ok(())
    }
}

/// Against `serve` the same worker is refused with the text it always had, and its other type, which may replace the
/// registered one, stays as it was.
#[tokio::test]
async fn a_changed_contract_of_a_worker_is_refused_by_serve() {
    let folder = Folder::new().await;
    let store = folder.dir.path().join("serve.db").display().to_string();
    let serve = ["myapp", "serve", "--store", &store, "--listen", "127.0.0.1:0", "--no-auth"];
    let (node, base) = Running::serve(App::new().host(common::RegistryActor), &no_config(), &serve).await;
    let client = ActorClient::new(&base);
    client.register_type(&contract_of::<CounterActor>().unwrap()).await.unwrap();
    let note = Contract::new(cicada::TypeName::parse("note").unwrap(), json!({}), Default::default());
    client.register_type(&note).await.unwrap();
    let before = client.types().await.unwrap();

    let app = App::new().host(RaisedNote).host(ChangedCounter);
    let error = run(app, &no_config(), &["myapp", "worker", "--server", &base]).await.unwrap_err();
    let text = error.to_string();
    assert!(
        text.contains(
            "Type counter is registered with a different contract at the same version: raise VERSION, or give the type \
             a new name"
        ),
        "{text}"
    );
    assert_eq!(client.types().await.unwrap(), before, "no type is replaced");
    node.stop().await.unwrap();
}

/// `dev` is a command of a binary that hosts types; without a command such a binary names it.
#[tokio::test]
async fn a_binary_with_types_names_dev() {
    let error = run(counter_app(), &no_config(), &["myapp"]).await.unwrap_err();
    assert_eq!(error.exit_code(), 2);
    let text = error.to_string();
    assert!(text.starts_with("a command is missing; `myapp dev` starts a node on this machine\n\n"), "{text}");
    assert!(cicada_app::node_command(&args(&["myapp", "dev", "--reset"])));

    let plain = run(App::new(), &no_config(), &["cicada"]).await.unwrap_err().to_string();
    assert!(plain.starts_with("a command is missing\n\n"), "{plain}");
    let plain = run(App::new(), &no_config(), &["cicada", "dev"]).await.unwrap_err();
    assert!(plain.exit_code() == 2 && plain.to_string().contains("unrecognized subcommand 'dev'"), "{plain}");

    for line in [&["myapp", "serve", "--no-auth"][..], &["myapp", "serve", "--store", "never.db"]] {
        let text = run(counter_app(), &no_config(), line).await.unwrap_err().to_string();
        assert!(text.contains("on your own machine, `myapp dev` needs neither a store nor auth"), "{line:?}: {text}");
    }
}
