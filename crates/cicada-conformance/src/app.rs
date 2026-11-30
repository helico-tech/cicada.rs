//! The conformance app of `fixtures/worker.json` in Rust: the actor type `conformance.probe` and its start-up steps, as
//! the binary `cicada-conformance-app` hosts them. Its derived contract is the fixture's `app.contract`.

use std::sync::Arc;
use std::time::Duration;

use cicada::{Actor, ActorAddress, ActorApi, ActorRef, HandlerError, HandlerResult, SendOptions, Turn};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// `conformance.probe/{key}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeRef(pub String);

impl ActorRef for ProbeRef {
    const TYPE: &'static str = "conformance.probe";
    type Message = ProbeMsg;
}

// The messages of `conformance.probe`; plain comments, as a doc comment would be a `description` in the contract.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
pub enum ProbeMsg {
    // Adds 1 to `pings`.
    Ping {},
    // POSTs to `probe + "/start"`, sleeps `ms` milliseconds, then POSTs to `probe + "/end"`.
    Sleep {
        // How long to sleep.
        #[schemars(range(max = 600_000))]
        ms: u64,
        // The base URL of the referee's probe.
        probe: String,
    },
    // Fails the handler with `reason`.
    Fail {
        // The handler error.
        reason: String,
    },
    // Sends `count` messages `Ping` to `to`.
    Send {
        // The address to send to.
        to: String,
        // How many to send.
        #[schemars(range(min = 1, max = 10))]
        count: u32,
    },
}

// The state of `conformance.probe`; plain comments, as a doc comment would be a `description` in the contract.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProbeState {
    // The `Ping`s handled.
    pub pings: u64,
}

/// The actor: what each message does, as `fixtures/worker.json` says.
#[derive(Debug, Default)]
pub struct Probe {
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

/// The start-up steps of `fixtures/worker.json`, in order: create `conformance.probe/a` with `{"pings":0}`, then send
/// it a `Ping`.
pub async fn start(api: Arc<dyn ActorApi>) -> anyhow::Result<()> {
    let a = ProbeRef("a".into());
    api.create(&a, &ProbeState { pings: 0 }).await?;
    api.send(&a, ProbeMsg::Ping {}).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use cicada::contract::Contract;
    use serde_json::Value;

    use super::*;

    /// worker-conformance (referee-in-gate): the fixture's contract is the one the Rust actor derives, text and hash.
    #[test]
    fn the_fixture_holds_the_contract_the_actor_derives() {
        let file: Value = serde_json::from_str(include_str!("../../../fixtures/worker.json")).unwrap();
        let text = file["app"]["contract"].as_str().unwrap();
        let derived = cicada::actor::contract_of::<Probe>().unwrap();
        let fixture = Contract::from_json(&serde_json::from_str(text).unwrap()).unwrap();
        assert_eq!(text, serde_json::to_string(&derived.to_json()).unwrap(), "the contract text");
        assert_eq!(fixture.hash(), derived.hash());
        assert_eq!(file["app"]["hash"].as_str(), Some(derived.hash()), "the hash");
    }
}
