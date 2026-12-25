//! Example 13 — the onboarding as a durable flow.
//!
//! The onboarding of [`steps`](crate::steps), against the same [`OnboardingServices`], written as ordinary async code:
//! a [`Flow`] whose steps create the account and send the welcome mail, then sleep a minute, durably, before they
//! provision a workspace. The [`FlowActor`](cicada::actors::FlowActor) runs each run as one actor,
//! `flows.onboarding/<user>`: every execution replays the results its journal holds and executes one new step, whose
//! result commits with the next `Continue`. So a committed step never runs again, and a failed step is retried by the
//! flow's policy (three attempts, five seconds apart), but for the welcome mail, whose own policy tries for about an
//! hour. The sleep saves its wake time in the journal and commits with a
//! `Continue` due then; no handler waits meanwhile, and an early `Continue` replays it and waits for the same time. The
//! run returns the workspace id, which is saved with it once it is done. A step that fails on every attempt ends the
//! run failed with the step's error as its reason (ADR 0080), keeping its saved steps (see `tests/flow_onboarding.rs`).
//! Each call receives the key `flows.onboarding/<user>/<step id>`, the same on every attempt. The flow wire of 0.18.0
//! changed every flow's contract (ADR 0044): the same test file runs this code under a new type name next to a
//! registration of 0.17 that an upgraded binary cannot host.
//!
//! A host registers the flow like any actor type, starts a run and awaits its result:
//!
//! ```no_run
//! # use cicada::ActorSystem;
//! # use std::time::Duration;
//! # use cicada::actors::FlowActor;
//! # use cicada_examples::flow_onboarding::{OnboardingFlow, OnboardingInput, onboarding};
//! # use cicada_examples::steps::OnboardingServices;
//! # async fn run<S: OnboardingServices>(store: cicada::Store, services: S) -> Result<(), Box<dyn std::error::Error>> {
//! let system = ActorSystem::builder(store).host(FlowActor::new(OnboardingFlow { services })).build();
//! system.start().await?;
//! let input = OnboardingInput { email: "bob@example.test".into() };
//! let run = onboarding::<S>("bob").start(&system, input).await?;
//! let outcome = run.result(Duration::from_secs(120)).await?; // `FlowDone` with the workspace id
//! # let _ = outcome;
//! # Ok(()) }
//! ```
//!
//! In a binary of the app layer it is one more type, as in the sample service:
//!
//! ```no_run
//! # use cicada::actors::FlowActor;
//! # use cicada_examples::flow_onboarding::OnboardingFlow;
//! # fn app(services: impl cicada_examples::steps::OnboardingServices) -> cicada::app::App {
//! cicada::app::App::new().host(FlowActor::new(OnboardingFlow { services }))
//! # }
//! ```

use std::time::Duration;

use cicada::actors::{Flow, FlowRun, Step, StepOptions};
use cicada::prelude::*;
use serde::{Deserialize, Serialize};

use crate::steps::OnboardingServices;

const MINUTE: Duration = Duration::from_secs(60);

/// How long a run waits after the welcome mail before it provisions the workspace.
pub const COOL_OFF: Duration = Duration::from_secs(60);

/// The input of an onboarding run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OnboardingInput {
    /// The user's mail address.
    pub email: String,
}

/// The onboarding flow, `flows.onboarding`, calling `services`.
pub struct OnboardingFlow<S> {
    /// The external services.
    pub services: S,
}

/// The onboarding run of `user`, `flows.onboarding/<user>`.
pub fn onboarding<S: OnboardingServices>(user: &str) -> FlowRun<OnboardingFlow<S>> {
    FlowRun::named(user)
}

impl<S: OnboardingServices> Flow for OnboardingFlow<S> {
    const TYPE: &'static str = "flows.onboarding";
    type Input = OnboardingInput;
    /// The provisioned workspace's id.
    type Output = String;

    fn retry() -> RetryPolicy {
        RetryPolicy::fixed(3, Duration::from_secs(5))
    }

    async fn run(&self, step: &mut Step, input: OnboardingInput) -> Result<String, HandlerError> {
        let (services, email) = (&self.services, input.email.as_str());
        let account_id: String =
            step.run("create-account", |key| async move { services.create_account(email, &key).await }).await?;
        // A mail server may be down for a while, and the mail can wait: ten attempts over about an hour.
        let patient = StepOptions::new().retry(RetryPolicy::exponential(10, MINUTE, 10 * MINUTE));
        step.run_with("send-welcome", patient, |key| async move { services.send_welcome(email, &key).await }).await?;
        step.sleep("cool-off", COOL_OFF).await?;
        let account_id = account_id.as_str();
        step.run("provision-workspace", |key| async move { services.provision_workspace(account_id, &key).await }).await
    }
}
