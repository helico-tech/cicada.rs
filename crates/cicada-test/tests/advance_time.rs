//! `advance_time_by` over many turns, and the limit that catches an actor sending to itself without delay.

use std::time::Duration;

use cicada::prelude::*;
use cicada_test::TestActors;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ticker {
    id: String,
}

impl ActorRef for Ticker {
    const TYPE: &'static str = "ticker";
    type Message = TickerMsg;
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type")]
enum TickerMsg {
    /// Counts a tick and sends the next one in ten seconds.
    Tick,
    /// Sends itself again without a delay.
    Spin,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
struct TickerState {
    ticks: u64,
}

struct TickerActor;

impl Actor for TickerActor {
    type Ref = Ticker;
    type State = TickerState;

    async fn handle(&self, turn: &mut Turn<Self>, message: TickerMsg) -> HandlerResult {
        match message {
            TickerMsg::Tick => {
                turn.state_mut().ticks += 1;
                turn.send_self_with(TickerMsg::Tick, SendOptions::new().delay(Duration::from_secs(10)))?;
            }
            TickerMsg::Spin => {
                turn.send_self(TickerMsg::Spin)?;
            }
        }
        Ok(())
    }
}

async fn harness() -> (TestActors, Ticker) {
    let test = TestActors::builder().with(|n| n.host(TickerActor)).build().await.unwrap();
    let ticker = Ticker { id: "t".into() };
    test.create(&ticker, &TickerState::default()).await;
    (test, ticker)
}

#[tokio::test(start_paused = true)]
async fn two_days_of_a_ten_second_timer() {
    let (test, ticker) = harness().await;
    test.send(&ticker, TickerMsg::Tick).await;
    let turns = test.advance_time_by(Duration::from_secs(2 * 24 * 3600)).await;
    assert_eq!(turns, 17_281, "one at once, then one every ten seconds");
    assert_eq!(test.state::<_, TickerState>(&ticker).await.ticks, 17_281);
}

#[tokio::test(start_paused = true)]
#[should_panic(expected = "Not idle after 10000 turns; an actor may be sending to itself without delay")]
async fn an_actor_that_starts_sending_to_itself_without_delay_on_the_way_panics() {
    let (test, ticker) = harness().await;
    test.send(&ticker, TickerMsg::Tick).await;
    test.send_with(&ticker, TickerMsg::Spin, SendOptions::new().delay(Duration::from_secs(3600))).await;
    test.advance_time_by(Duration::from_secs(2 * 3600)).await;
}
