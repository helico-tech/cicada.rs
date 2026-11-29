//! `CopyHeaders`: the named headers of a turn's message go on to every send of the turn, timers included (spec
//! `turn-observer`).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cicada::observer::CopyHeaders;
use cicada::prelude::*;
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Hop {
    id: String,
}

impl ActorRef for Hop {
    const TYPE: &'static str = "hop";
    type Message = HopMsg;
}

fn hop(id: &str) -> Hop {
    Hop { id: id.into() }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum HopMsg {
    /// Sends `Seen` to `b`, the same with its own `work-id`, and a `Later` timer to itself.
    Start,
    /// A timer: sends `Seen` to `b`.
    Later,
    /// Records the headers it arrived with.
    Seen { tag: String },
}

type Seen = Arc<Mutex<BTreeMap<String, BTreeMap<String, String>>>>;

struct HopActor {
    seen: Seen,
}

fn seen(tag: &str) -> HopMsg {
    HopMsg::Seen { tag: tag.into() }
}

impl Actor for HopActor {
    type Ref = Hop;
    type State = cicada::NoState;

    async fn handle(&self, turn: &mut Turn<Self>, message: HopMsg) -> HandlerResult {
        match message {
            HopMsg::Start => {
                turn.send(&hop("b"), seen("send"))?;
                turn.send_with(&hop("b"), seen("own"), SendOptions::new().header("work-id", "other"))?;
                turn.send_self_with(HopMsg::Later, SendOptions::new().delay(Duration::from_secs(60)))?;
            }
            HopMsg::Later => {
                turn.send(&hop("b"), seen("after-timer"))?;
            }
            HopMsg::Seen { tag } => {
                self.seen.lock().unwrap().insert(tag, turn.message().headers.clone());
            }
        }
        Ok(())
    }
}

async fn harness(copy: CopyHeaders) -> (TestActors, Seen) {
    let seen = Seen::default();
    let actor = HopActor { seen: seen.clone() };
    let test = TestActors::builder().with(move |node| node.host(actor).observe(copy)).build().await.unwrap();
    test.create(&hop("a"), &cicada::NoState {}).await;
    test.create(&hop("b"), &cicada::NoState {}).await;
    (test, seen)
}

fn work_id(seen: &Seen, tag: &str) -> Option<String> {
    seen.lock().unwrap()[tag].get("work-id").cloned()
}

/// Scenario: A work id through a timer. Scenario: A send that sets the header.
#[tokio::test(start_paused = true)]
async fn a_copied_header_reaches_a_send_and_a_timer_and_a_send_keeps_its_own_value() {
    let (test, seen) = harness(CopyHeaders::new(["work-id", "absent"]).unwrap()).await;
    let options = SendOptions::new().header("work-id", "jira:ABC-123").header("other", "x");
    test.send_with(&hop("a"), HopMsg::Start, options).await;
    test.run_until_idle().await;
    let timer = test.pending(&hop("a")).await;
    assert_eq!(timer.len(), 1, "{timer:?}");
    assert_eq!(timer[0].headers.get("work-id").map(String::as_str), Some("jira:ABC-123"));
    test.advance_time_by(Duration::from_secs(60)).await;
    test.run_until_idle().await;
    assert_eq!(work_id(&seen, "send").as_deref(), Some("jira:ABC-123"));
    assert_eq!(work_id(&seen, "after-timer").as_deref(), Some("jira:ABC-123"));
    assert_eq!(work_id(&seen, "own").as_deref(), Some("other"));
    // Only the named headers are copied, and a name the message lacks adds nothing.
    let headers = seen.lock().unwrap()["send"].clone();
    assert_eq!(headers.keys().collect::<Vec<_>>(), ["work-id"]);
}

#[tokio::test(start_paused = true)]
async fn a_message_without_the_header_adds_nothing() {
    let (test, seen) = harness(CopyHeaders::new(["work-id"]).unwrap()).await;
    test.send(&hop("a"), HopMsg::Start).await;
    test.run_until_idle().await;
    assert_eq!(work_id(&seen, "send"), None);
    assert_eq!(work_id(&seen, "own").as_deref(), Some("other"));
    assert!(test.pending(&hop("a")).await[0].headers.is_empty());
}

#[test]
fn a_name_the_header_limits_refuse_is_an_error_that_names_it() {
    let error = CopyHeaders::new(["work-id", "bad\0name"]).unwrap_err().to_string();
    assert!(error.contains("bad\\0name") && error.contains("NUL"), "{error}");
    let long = "h".repeat(201);
    assert!(CopyHeaders::new([long]).unwrap_err().to_string().contains("too long"));
    assert!(CopyHeaders::new(Vec::<String>::new()).is_ok());
}
