//! What the routes and the transcript can read from a run without looking up its container (ADR 0149).

use cicada::ActorAddress;
use cicada::address::{AddressError, TypeName};
use cicada_actors::{FlowState, FlowStatus};
use serde_json::Value;

use super::{SETUP, START, Setup};

/// The readers need neither the spec nor a full `RunEnd`.
pub(crate) type RunState = FlowState<Value, Value>;

/// A view of one read of the run. A stop after the run ends need not decode even its setup.
pub(crate) struct RunFacts<'a>(&'a RunState);

impl<'a> RunFacts<'a> {
    pub(crate) fn new(state: &'a RunState) -> Self {
        Self(state)
    }

    pub(crate) fn is_running(&self) -> bool {
        self.0.status == FlowStatus::Running
    }

    /// A cancelling run is neither running nor ended.
    pub(crate) fn is_ended(&self) -> bool {
        matches!(self.0.status, FlowStatus::Done | FlowStatus::Cancelled | FlowStatus::Failed)
    }

    /// The run saves its container key before it asks for a permit or a place.
    pub(crate) fn setup(&self) -> Result<Option<Setup>, serde_json::Error> {
        self.0.result::<Setup>(SETUP).transpose()
    }

    /// The run asked for its agent container. The agent need not have started.
    pub(crate) fn requested(&self) -> bool {
        self.0.journal.iter().any(|entry| entry.id() == START)
    }

    pub(crate) fn not_started(&self) -> bool {
        self.output("outcome").and_then(Value::as_str) == Some("notStarted")
    }

    pub(crate) fn last_seq(&self) -> Option<u64> {
        self.output("lastSeq").and_then(Value::as_u64)
    }

    fn output(&self, name: &str) -> Option<&Value> {
        self.0.output.as_ref()?.get(name)
    }
}

impl Setup {
    /// The actor of the agent container, under the host's type name.
    pub(crate) fn container_address(&self, containers: &str) -> Result<ActorAddress, AddressError> {
        ActorAddress::of(&TypeName::parse(containers)?, &self.container)
    }

    /// The agent container's name in the runtime and its key in the output store.
    pub(crate) fn container_name(&self, prefix: &str) -> String {
        format!("{prefix}{}", self.container)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn before_setup_there_is_no_container() {
        let state = RunState::new(Value::Null);
        let facts = RunFacts::new(&state);
        assert!(facts.is_running());
        assert!(!facts.is_ended());
        assert!(facts.setup().unwrap().is_none());
        assert!(!facts.requested());
        assert!(!facts.not_started());
        assert_eq!(facts.last_seq(), None);
    }

    #[test]
    fn setup_names_the_container_before_the_request() {
        let state: RunState = serde_json::from_value(json!({
            "input": null,
            "journal": [
                {"kind": "step", "id": "setup", "result": {"container": "abc"}},
                {"kind": "send", "id": "door", "to": "test.door/abc", "message": "m1", "reply": true}
            ]
        }))
        .unwrap();
        let facts = RunFacts::new(&state);
        let setup = facts.setup().unwrap().unwrap();
        assert_eq!(setup.container_address("test.agent").unwrap().as_str(), "test.agent/abc");
        assert_eq!(setup.container_name("agent-"), "agent-abc");
        assert!(!facts.requested());
    }

    fn after_request(output: Value) -> RunState {
        serde_json::from_value(json!({
            "input": null, "status": "done", "output": output,
            "journal": [
                {"kind": "step", "id": "setup", "result": {"container": "abc"}},
                {"kind": "send", "id": "start", "to": "test.agent/abc", "message": "m1", "reply": true}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn a_request_can_end_without_an_agent_starting() {
        let state = after_request(json!({"outcome": "notStarted"}));
        let facts = RunFacts::new(&state);
        assert!(facts.is_ended());
        assert!(!facts.is_running());
        assert!(facts.requested());
        assert!(facts.not_started());
        assert_eq!(facts.last_seq(), None);
    }

    #[test]
    fn the_last_sequence_comes_from_the_output() {
        let state = after_request(json!({"outcome": "completed", "lastSeq": 42}));
        let facts = RunFacts::new(&state);
        assert!(!facts.not_started());
        assert_eq!(facts.last_seq(), Some(42));
    }
}
