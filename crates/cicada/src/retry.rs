//! Retry of a failed handler run: the policy a message's sender attached, or else that of the actor's type.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::time::{MAX_DELAY, format_duration, serde_duration};

/// A retry policy or backoff out of its bounds; it prints why, e.g. "retry maxAttempts must be in 1..100, was 0".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RetryError(String);

/// How the runtime retries one message. An actor type names its policy with [`Actor::retry`](crate::Actor::retry). A
/// **sender** can attach another one to a message, next to the delivery time ([`SendOptions::retry`]): it is stored with
/// the message and wins over the type's. Without either nothing is retried: a failed handler run ends the message
/// `failed`.
///
/// [`SendOptions::retry`]: crate::SendOptions::retry
///
/// When a handler run of a message with a policy, its own or its type's, fails (the handler returns an error, panics or
/// exceeds the type's maximum turn), the failure is not permanent and attempts are left (`failures + 1 <
/// max_attempts`), the dispatcher puts the *same* message back into the mailbox, due after [`Backoff::delay`] of the
/// number of failures so far: same id, `failures` + 1, `lastError` set, no outcome in between. Otherwise the message
/// ends `failed` with the handler's error.
///
/// JSON (HTTP and storage):
/// `{"maxAttempts": 4, "backoff": {"kind": "exponential", "initial": "PT1S", "factor": 2.0, "max": "PT1M"}}` or
/// `{"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S"}}`.
///
/// There is no jitter: delays are deterministic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "RawRetryPolicy")]
pub struct RetryPolicy {
    /// Handler runs of the message, including the first, in `1..=`[`Self::MAX_ATTEMPTS`]; 1 means no retry.
    max_attempts: u32,
    /// The delay before each retry.
    backoff: Backoff,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawRetryPolicy {
    max_attempts: i64,
    backoff: Backoff,
}

impl TryFrom<RawRetryPolicy> for RetryPolicy {
    type Error = RetryError;

    fn try_from(raw: RawRetryPolicy) -> Result<Self, RetryError> {
        if !(1..=Self::MAX_ATTEMPTS as i64).contains(&raw.max_attempts) {
            return Err(RetryError(format!(
                "retry maxAttempts must be in 1..{}, was {}",
                Self::MAX_ATTEMPTS,
                raw.max_attempts
            )));
        }
        Ok(Self { max_attempts: raw.max_attempts as u32, backoff: raw.backoff })
    }
}

impl RetryPolicy {
    /// The largest accepted `max_attempts`.
    pub const MAX_ATTEMPTS: u32 = 100;

    /// A policy of `max_attempts` handler runs with `backoff`; fails when `max_attempts` is outside
    /// `1..=`[`Self::MAX_ATTEMPTS`].
    pub fn new(max_attempts: u32, backoff: Backoff) -> Result<Self, RetryError> {
        RetryPolicy::try_from(RawRetryPolicy { max_attempts: max_attempts as i64, backoff })
    }

    /// Up to `attempts` runs, the first included, with the same `delay` before each retry.
    ///
    /// It never fails: a value out of range becomes the nearest allowed one. Attempts are 1 to
    /// [`Self::MAX_ATTEMPTS`]; a delay of zero is one millisecond, and one over [`MAX_DELAY`] is [`MAX_DELAY`].
    /// [`Self::new`] refuses such values instead.
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    ///
    /// let policy = RetryPolicy::fixed(3, Duration::from_secs(5));
    /// assert_eq!(policy, RetryPolicy::new(3, Backoff::fixed(Duration::from_secs(5))?)?);
    /// assert_eq!(RetryPolicy::fixed(0, Duration::from_secs(5)).max_attempts(), 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn fixed(attempts: u32, delay: Duration) -> Self {
        Self::within(attempts, Backoff::Fixed { delay: allowed(delay) })
    }

    /// Up to `attempts` runs, the first included; the delay is `first` before the first retry and doubles before each
    /// next one, up to `max`.
    ///
    /// It never fails: a value out of range becomes the nearest allowed one, as for [`Self::fixed`], and a `max`
    /// shorter than `first` is `first`. For another factor than 2, use [`Self::new`] with [`Backoff::exponential`].
    ///
    /// ```
    /// use std::time::Duration;
    /// use cicada::prelude::*;
    ///
    /// // After 1, 2, 4 and 5 seconds.
    /// let policy = RetryPolicy::exponential(5, Duration::from_secs(1), Duration::from_secs(5));
    /// assert_eq!(policy.backoff().delay(4), Duration::from_secs(5));
    /// ```
    pub fn exponential(attempts: u32, first: Duration, max: Duration) -> Self {
        let initial = allowed(first);
        Self::within(
            attempts,
            Backoff::Exponential { initial, factor: default_factor(), max: allowed(max).max(initial) },
        )
    }

    /// One run and no retry.
    pub fn none() -> Self {
        Self::fixed(1, Duration::from_secs(1))
    }

    /// A policy with a valid `backoff`, and `attempts` moved into the allowed range.
    fn within(attempts: u32, backoff: Backoff) -> Self {
        Self { max_attempts: attempts.clamp(1, Self::MAX_ATTEMPTS), backoff }
    }

    /// Handler runs of the message, including the first.
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// The delay before each retry.
    pub fn backoff(&self) -> &Backoff {
        &self.backoff
    }

    /// Whether a message whose handler has now failed `failures` times in total (including the run that just failed)
    /// gets another attempt.
    pub fn retries_after(&self, failures: u32) -> bool {
        failures < self.max_attempts
    }

    /// Decodes a policy read back from storage or from a node, tolerantly: JSON that is not a valid policy (a backoff
    /// kind written by a newer version, a damaged row) is logged as a warning and read as *no policy*. `source` names
    /// the value in the warning.
    pub fn from_stored(json: &serde_json::Value, source: &str) -> Option<Self> {
        if json.is_null() {
            return None;
        }
        match serde_json::from_value(json.clone()) {
            Ok(policy) => Some(policy),
            Err(e) => {
                tracing::warn!("Ignoring the retry policy of {source}, which cannot be decoded: {e}");
                None
            }
        }
    }

    /// [`Self::from_stored`] of JSON text; text that is not JSON at all reads as no policy too.
    pub fn from_stored_text(text: &str, source: &str) -> Option<Self> {
        match serde_json::from_str::<serde_json::Value>(text) {
            Ok(json) => Self::from_stored(&json, source),
            Err(e) => {
                tracing::warn!("Ignoring the retry policy of {source}, which is not JSON: {e}");
                None
            }
        }
    }

    /// The policy's JSON, as stored and served.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("a retry policy always serializes")
    }
}

/// The delay before each retry of a [`RetryPolicy`]: [`Backoff::Exponential`] or [`Backoff::Fixed`]. Build one with
/// [`Backoff::exponential`] or [`Backoff::fixed`], which validate it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", try_from = "RawBackoff")]
pub enum Backoff {
    /// `initial * factor^(retry - 1)`, capped at `max`: with factor 2, 1 s, 2 s, 4 s, ….
    Exponential {
        /// The first delay; positive.
        #[serde(with = "serde_duration")]
        initial: Duration,
        /// Growth per retry; finite and at least 1.
        factor: f64,
        /// The longest delay; at least `initial` and at most [`MAX_DELAY`].
        #[serde(with = "serde_duration")]
        max: Duration,
    },
    /// The same delay before every retry.
    Fixed {
        /// Positive, at most [`MAX_DELAY`].
        #[serde(with = "serde_duration")]
        delay: Duration,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum RawBackoff {
    Exponential {
        #[serde(deserialize_with = "serde_duration::deserialize")]
        initial: Duration,
        #[serde(default = "default_factor")]
        factor: f64,
        #[serde(deserialize_with = "serde_duration::deserialize")]
        max: Duration,
    },
    Fixed {
        #[serde(deserialize_with = "serde_duration::deserialize")]
        delay: Duration,
    },
}

fn default_factor() -> f64 {
    2.0
}

impl TryFrom<RawBackoff> for Backoff {
    type Error = RetryError;

    fn try_from(raw: RawBackoff) -> Result<Self, RetryError> {
        match raw {
            RawBackoff::Exponential { initial, factor, max } => Backoff::exponential(initial, factor, max),
            RawBackoff::Fixed { delay } => Backoff::fixed(delay),
        }
    }
}

fn check_delay(name: &str, value: Duration) -> Result<(), RetryError> {
    if value.is_zero() {
        return Err(RetryError(format!("backoff {name} must be a positive duration, was {}", format_duration(value))));
    }
    if value > MAX_DELAY {
        return Err(RetryError(format!(
            "backoff {name} must not exceed {}, was {}",
            format_duration(MAX_DELAY),
            format_duration(value)
        )));
    }
    Ok(())
}

/// The nearest delay a [`Backoff`] allows.
fn allowed(delay: Duration) -> Duration {
    if delay.is_zero() { Duration::from_millis(1) } else { delay.min(MAX_DELAY) }
}

impl Backoff {
    /// An exponential backoff; fails when a bound is violated.
    pub fn exponential(initial: Duration, factor: f64, max: Duration) -> Result<Self, RetryError> {
        check_delay("initial", initial)?;
        check_delay("max", max)?;
        if !(factor.is_finite() && factor >= 1.0) {
            return Err(RetryError(format!("backoff factor must be a finite number >= 1, was {factor}")));
        }
        if max < initial {
            return Err(RetryError(format!(
                "backoff max ({}) must not be shorter than initial ({})",
                format_duration(max),
                format_duration(initial)
            )));
        }
        Ok(Backoff::Exponential { initial, factor, max })
    }

    /// A fixed backoff; fails when `delay` is zero or longer than [`MAX_DELAY`].
    pub fn fixed(delay: Duration) -> Result<Self, RetryError> {
        check_delay("delay", delay)?;
        Ok(Backoff::Fixed { delay })
    }

    /// The delay before retry number `retry`: 1 for the first retry (after the first run failed), and so on; it
    /// equals the message's `failures` once the failure is recorded. Never longer than [`MAX_DELAY`].
    pub fn delay(&self, retry: u32) -> Duration {
        let retry = retry.max(1);
        match self {
            Backoff::Fixed { delay } => *delay,
            Backoff::Exponential { initial, factor, max } => {
                let raw = initial.as_secs_f64() * factor.powi((retry - 1).min(i32::MAX as u32) as i32);
                if !raw.is_finite() || raw >= max.as_secs_f64() { *max } else { Duration::from_secs_f64(raw).min(*max) }
            }
        }
        .min(MAX_DELAY)
    }
}

/// The JSON Schema of a duration field: an ISO-8601 or short-form string, or whole milliseconds, as
/// [`serde_duration`] reads it.
pub(crate) fn duration_schema() -> serde_json::Value {
    serde_json::json!({ "anyOf": [{ "type": "string" }, { "type": "integer" }] })
}

/// [`duration_schema`] of an optional field.
pub(crate) fn optional_duration_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "anyOf": [{ "type": "string" }, { "type": "integer" }, { "type": "null" }] })
}

impl schemars::JsonSchema for RetryPolicy {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "RetryPolicy".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let backoff = generator.subschema_for::<Backoff>();
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "maxAttempts": { "type": "integer", "minimum": 1, "maximum": RetryPolicy::MAX_ATTEMPTS },
                "backoff": backoff,
            },
            "required": ["maxAttempts", "backoff"],
        })
    }
}

impl schemars::JsonSchema for Backoff {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Backoff".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let duration = duration_schema();
        schemars::json_schema!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "const": "exponential" },
                        "initial": duration,
                        "factor": { "type": "number", "minimum": 1, "default": 2.0 },
                        "max": duration,
                    },
                    "required": ["kind", "initial", "max"],
                },
                {
                    "type": "object",
                    "properties": { "kind": { "type": "string", "const": "fixed" }, "delay": duration },
                    "required": ["kind", "delay"],
                },
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_round_trip() {
        let policy =
            RetryPolicy::new(4, Backoff::exponential(Duration::from_secs(1), 2.0, Duration::from_secs(60)).unwrap())
                .unwrap();
        let json = policy.to_json();
        assert_eq!(
            json,
            json!({"maxAttempts": 4, "backoff": {"kind": "exponential", "initial": "PT1S", "factor": 2.0, "max": "PT1M"}})
        );
        assert_eq!(serde_json::from_value::<RetryPolicy>(json).unwrap(), policy);
        let fixed: RetryPolicy =
            serde_json::from_value(json!({"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S"}})).unwrap();
        assert_eq!(fixed.backoff().delay(1), Duration::from_secs(5));
        // An unknown key is refused.
        for bad in [
            json!({"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S", "jitter": true}}),
            json!({"maxAttempts": 3, "backoff": {"kind": "fixed", "delay": "PT5S"}, "jitter": true}),
        ] {
            assert!(serde_json::from_value::<RetryPolicy>(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn validates() {
        for bad in [
            json!({"maxAttempts": 0, "backoff": {"kind": "fixed", "delay": "PT1S"}}),
            json!({"maxAttempts": 101, "backoff": {"kind": "fixed", "delay": "PT1S"}}),
            json!({"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "PT0S"}}),
            json!({"maxAttempts": 2, "backoff": {"kind": "fixed", "delay": "-PT1S"}}),
            json!({"maxAttempts": 2, "backoff": {"kind": "exponential", "initial": "PT2S", "max": "PT1S"}}),
            json!({"maxAttempts": 2, "backoff": {"kind": "exponential", "initial": "PT1S", "factor": 0.5, "max": "PT1S"}}),
            json!({"maxAttempts": 2, "backoff": {"kind": "linear", "delay": "PT1S"}}),
        ] {
            assert!(serde_json::from_value::<RetryPolicy>(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_policy_without_attempts_is_a_retry_error() {
        let fixed = Backoff::fixed(Duration::from_secs(1)).unwrap();
        let e: RetryError = RetryPolicy::new(0, fixed).unwrap_err();
        assert_eq!(e.to_string(), "retry maxAttempts must be in 1..100, was 0");
        let e: RetryError = Backoff::fixed(Duration::ZERO).unwrap_err();
        assert_eq!(e.to_string(), "backoff delay must be a positive duration, was PT0S");
        let anyhow: anyhow::Error = Backoff::exponential(Duration::from_secs(2), 2.0, Duration::from_secs(1))
            .map_err(anyhow::Error::from)
            .unwrap_err();
        assert_eq!(anyhow.to_string(), "backoff max (PT1S) must not be shorter than initial (PT2S)");
    }

    #[test]
    fn an_error_read_from_json_holds_the_text() {
        let e = serde_json::from_value::<RetryPolicy>(
            json!({"maxAttempts": 0, "backoff": {"kind": "fixed", "delay": "PT1S"}}),
        )
        .unwrap_err();
        assert!(e.to_string().contains("retry maxAttempts must be in 1..100, was 0"), "{e}");
    }

    #[test]
    fn policies_have_schemas() {
        #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
        struct Request {
            retry: Option<RetryPolicy>,
        }
        let schema = crate::schema::root_schema::<Request>();
        assert_eq!(schema["$defs"]["RetryPolicy"]["properties"]["maxAttempts"]["maximum"], 100);
        assert_eq!(schema["$defs"]["Backoff"]["oneOf"][1]["properties"]["kind"]["const"], "fixed");
    }

    #[test]
    fn exponential_delays() {
        let b = Backoff::exponential(Duration::from_secs(1), 2.0, Duration::from_secs(5)).unwrap();
        let delays: Vec<u64> = (1..=5).map(|r| b.delay(r).as_secs()).collect();
        assert_eq!(delays, vec![1, 2, 4, 5, 5]);
        assert_eq!(b.delay(10_000), Duration::from_secs(5));
    }

    #[test]
    fn stored_policies_are_tolerant() {
        assert!(RetryPolicy::from_stored(&json!({"maxAttempts": 2, "backoff": {"kind": "linear"}}), "t").is_none());
        assert!(RetryPolicy::from_stored_text("not json", "t").is_none());
        assert!(RetryPolicy::from_stored(&serde_json::Value::Null, "t").is_none());
    }
}
