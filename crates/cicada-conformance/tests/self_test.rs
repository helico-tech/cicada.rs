//! The self-test: the Rust `Worker` over `ActorClient`, with a client like `cicada worker`'s (no redirects, a time limit
//! per call), hosts the conformance app of `fixtures/worker.json` and runs its start-up steps; the referee runs it
//! through every scenario at once, and every rule passes or is not applicable.
//!
//! A Rust actor's contract is derived from its types, and its message schemas carry `$schema` and `title`, so its hash
//! is not the fixture's. [`FixtureHash`] registers and leases the type with the fixture's contract and hash in its place;
//! every other call goes through `ActorClient` unchanged.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use cicada::address::TypeName;
use cicada::contract::Contract;
use cicada::runtime::{
    ActorApi, CompleteTurnResult, LeaseTurnsResult, NodeState, RegisterContractResult, RegisteredType, RenewTurnResult,
    SourceError, TurnReport, TurnSource, Worker, WorkerConfig,
};
use cicada::store::{MessageId, NodeId, TypeDef};
use cicada::{Actor, ActorAddress, ActorRef, CreateOptions, HandlerError, HandlerResult, SendOptions, Turn};
use cicada_client::{ActorClient, HttpActorApi};
use cicada_conformance::{Launcher, Verdict, WorkerEnv, run};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// ---- the conformance app ----

/// `conformance.probe/{key}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProbeRef(String);

impl ActorRef for ProbeRef {
    const TYPE: &'static str = "conformance.probe";
    type Message = ProbeMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum ProbeMsg {
    Ping {},
    Sleep { ms: u64, probe: String },
    Fail { reason: String },
    Send { to: String, count: u32 },
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct ProbeState {
    pings: u64,
}

/// What each message does, as `fixtures/worker.json` says.
struct Probe {
    http: reqwest::Client,
}

impl Actor for Probe {
    type Ref = ProbeRef;
    type State = ProbeState;

    async fn handle(&self, turn: &mut Turn<Self>, message: ProbeMsg) -> HandlerResult {
        match message {
            ProbeMsg::Ping {} => turn.state_mut().pings += 1,
            ProbeMsg::Sleep { ms, probe } => {
                self.http.post(format!("{probe}/start")).send().await.map_err(HandlerError::new)?;
                tokio::time::sleep(Duration::from_millis(ms)).await;
                self.http.post(format!("{probe}/end")).send().await.map_err(HandlerError::new)?;
            }
            ProbeMsg::Fail { reason } => return Err(HandlerError::msg(reason)),
            ProbeMsg::Send { to, count } => {
                let to = ActorAddress::parse(&to).map_err(HandlerError::new)?;
                for _ in 0..count {
                    turn.send_raw(&to, "Ping", json!({}), SendOptions::default()).await?;
                }
            }
        }
        Ok(())
    }
}

// ---- the contract of the fixture in place of the derived one ----

fn fixture() -> (Contract, String) {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/worker.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let contract = serde_json::from_str(file["app"]["contract"].as_str().unwrap()).unwrap();
    (Contract::from_json(&contract).unwrap(), file["app"]["hash"].as_str().unwrap().to_owned())
}

/// `ActorClient` with the fixture's contract and hash for `conformance.probe` in registration and leasing.
struct FixtureHash {
    client: ActorClient,
    contract: Contract,
    hash: String,
}

#[async_trait]
impl TurnSource for FixtureHash {
    async fn register_contract(&self, contract: &Contract) -> Result<RegisterContractResult, SourceError> {
        if contract.type_name() != self.contract.type_name() {
            return self.client.register_contract(contract).await;
        }
        match self.client.register_contract(&self.contract).await? {
            RegisterContractResult::Registered(stored) if stored.definition.contract_hash == self.hash => {
                let ours = RegisteredType { definition: contract.to_type_def(), contract: Arc::new(contract.clone()) };
                Ok(RegisterContractResult::Registered(ours))
            }
            other => Ok(other),
        }
    }

    async fn list_types(&self) -> Result<Vec<TypeDef>, SourceError> {
        self.client.list_types().await
    }

    async fn lease_turns(
        &self,
        owner: &NodeId,
        types: &BTreeMap<TypeName, String>,
        limit: usize,
    ) -> Result<LeaseTurnsResult, SourceError> {
        let mut types = types.clone();
        if let Some(hash) = types.get_mut(self.contract.type_name()) {
            hash.clone_from(&self.hash);
        }
        self.client.lease_turns(owner, &types, limit).await
    }

    async fn renew_turn(&self, actor: &ActorAddress, epoch: i64) -> Result<RenewTurnResult, SourceError> {
        self.client.renew_turn(actor, epoch).await
    }

    async fn release_turn(&self, actor: &ActorAddress, epoch: i64) -> Result<(), SourceError> {
        self.client.release_turn(actor, epoch).await
    }

    async fn complete_turn(
        &self,
        actor: &ActorAddress,
        epoch: i64,
        message_id: &MessageId,
        report: TurnReport,
    ) -> Result<CompleteTurnResult, SourceError> {
        self.client.complete_turn(actor, epoch, message_id, report).await
    }
}

// ---- the worker in-process ----

/// Starts the Rust worker in this process, as `cicada worker --server` does with the three variables.
struct InProcess;

struct Running {
    worker: Option<Worker>,
    start_up: tokio::task::JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.start_up.abort();
        if let Some(worker) = self.worker.take() {
            tokio::spawn(async move { worker.stop_with_grace(Duration::ZERO).await });
        }
    }
}

#[async_trait]
impl Launcher for InProcess {
    type Worker = Running;

    async fn start(&self, env: &WorkerEnv) -> Result<Running, String> {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut token = reqwest::header::HeaderValue::try_from(format!("Bearer {}", env.token)).unwrap();
        token.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, token);
        // As `cicada worker`'s client: the token, a time limit of 10 s on every call (its turn timeout), no redirects
        // and no retries.
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let client = ActorClient::with_client(&env.server, http);
        let (contract, hash) = fixture();
        let source = FixtureHash { client: client.clone(), contract, hash };
        let config = WorkerConfig { worker_id: NodeId::new(env.node_id.clone()).unwrap(), ..WorkerConfig::default() };
        let worker = Worker::builder(source).host(Probe { http: reqwest::Client::new() }).config(config).build();
        let api = HttpActorApi::new(client, &worker);
        let started = worker.start().await;
        // The start-up steps of fixtures/worker.json.
        let start_up = tokio::spawn(async move {
            let a = ActorAddress::parse("conformance.probe/a").unwrap();
            if api.create_actor_with(&a, json!({ "pings": 0 }), CreateOptions::default()).await.is_ok() {
                let _ = api.send_message(&a, "Ping", json!({}), SendOptions::default()).await;
            }
        });
        // A worker that does not start ends, as the process does.
        let worker = match started {
            Ok(()) => Some(worker),
            Err(_) => None,
        };
        Ok(Running { worker, start_up })
    }

    fn stop(&self, running: &mut Running) {
        if let Some(worker) = running.worker.clone() {
            tokio::spawn(async move { worker.stop().await });
        }
    }

    fn ended(&self, running: &mut Running) -> bool {
        running.worker.as_ref().is_none_or(|w| w.state() == NodeState::Stopped)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_rust_worker_passes_every_scenario() {
    let report = run(InProcess, None).await.unwrap();
    let json = serde_json::to_string_pretty(&report).unwrap();
    assert!(report.calls > 0);
    for rule in &report.rules {
        assert_ne!(rule.verdict, Verdict::Fail, "{}\n{json}", report.summary());
        assert!(!rule.scenarios.is_empty(), "{} is judged by some scenario", rule.id);
    }
    assert_eq!(report.exit_status(), 0);
}
