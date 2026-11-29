//! The headers a ready-made actor keeps of a request it answers in a later turn: the permit pool, the placement pool
//! and the job graph store them with the request and set them, with its correlation id, on their own step message, so
//! that [`CopyHeaders`](cicada::observer::CopyHeaders) carries them on to the answer, whatever message's turn sends it.

use std::collections::BTreeMap;

use cicada::prelude::*;
use cicada::runtime::limits::{
    MAX_CORRELATION_ID_LENGTH, MAX_HEADER_NAME_LENGTH, MAX_HEADER_VALUE_LENGTH, MAX_HEADERS,
};

use crate::supervisor::retry_policy;

/// The most UTF-8 bytes of the names and values of the headers kept of one request.
pub(crate) const MAX_KEPT_BYTES: usize = 1_024;

/// Names of trace context that belong to the turn that sends, matched in any case: the telemetry sets them on the step
/// message, so the answer's trace continues from the turn that caused it.
const TRACE_NAMES: [&str; 3] = ["traceparent", "tracestate", "baggage"];
/// The prefix of the telemetry's timer links, matched in any case.
const LINK_PREFIX: &str = "cicada-link-";

/// True for a header of trace context, which is never kept.
fn is_trace(name: &str) -> bool {
    TRACE_NAMES.iter().any(|t| name.eq_ignore_ascii_case(t))
        || name.get(..LINK_PREFIX.len()).is_some_and(|p| p.eq_ignore_ascii_case(LINK_PREFIX))
}

/// The headers of a request to keep: all but trace context, taken in name order while the bytes of the kept names and
/// values stay within [`MAX_KEPT_BYTES`]. One that does not fit is skipped with a `warn` line that names it, never its
/// value, and the next is tried.
pub(crate) fn kept(headers: &BTreeMap<String, String>, actor: &ActorAddress) -> BTreeMap<String, String> {
    let mut kept = BTreeMap::new();
    let mut bytes = 0;
    for (name, value) in headers.iter().filter(|(name, _)| !is_trace(name)) {
        let size = name.len() + value.len();
        if bytes + size > MAX_KEPT_BYTES {
            tracing::warn!(
                actor = %actor,
                header = %name,
                "the header is not kept with the request: the kept headers would pass {MAX_KEPT_BYTES} bytes"
            );
            continue;
        }
        bytes += size;
        kept.insert(name.clone(), value.clone());
    }
    kept
}

/// Checks stored headers and a stored correlation id: no trace context, the bound of [`kept`], and the limits of a
/// message's headers and correlation id. Names the first problem.
pub(crate) fn check(headers: &BTreeMap<String, String>, correlation_id: Option<&str>) -> Result<(), String> {
    if headers.len() > MAX_HEADERS {
        return Err(format!("at most {MAX_HEADERS} headers are kept, had {}", headers.len()));
    }
    let mut bytes = 0;
    for (name, value) in headers {
        if is_trace(name) {
            return Err(format!("the trace header '{name}' is not kept"));
        }
        field("a kept header name", name, MAX_HEADER_NAME_LENGTH)?;
        field(&format!("the kept header '{name}'"), value, MAX_HEADER_VALUE_LENGTH)?;
        bytes += name.len() + value.len();
    }
    if bytes > MAX_KEPT_BYTES {
        return Err(format!("the kept headers hold at most {MAX_KEPT_BYTES} bytes, had {bytes}"));
    }
    correlation_id.map_or(Ok(()), |c| field("a kept correlationId", c, MAX_CORRELATION_ID_LENGTH))
}

fn field(what: &str, value: &str, max: usize) -> Result<(), String> {
    let length = value.chars().count();
    if length > max || value.contains('\0') {
        return Err(format!("{what} must be at most {max} characters without NUL, had {length}"));
    }
    Ok(())
}

/// The options of an actor's own step message for a request: the crate's shared retry policy, and the request's kept
/// headers and correlation id.
pub(crate) fn step_options(headers: &BTreeMap<String, String>, correlation_id: Option<&str>) -> SendOptions {
    let mut options = SendOptions::new().retry(retry_policy());
    options.headers = headers.clone();
    options.correlation_id = correlation_id.map(str::to_owned);
    options
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())).collect()
    }

    fn actor() -> ActorAddress {
        ActorAddress::parse("cicada.permits/builds").unwrap()
    }

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn trace_context_is_left_out_in_any_case() {
        let headers = map(&[
            ("work-id", "jira:ABC-1"),
            ("traceparent", "00-1-2-01"),
            ("TraceState", "k=v"),
            ("baggage", "a=b"),
            ("cicada-link-traceparent", "00-3-4-01"),
            ("Cicada-Link-Tracestate", "k=v"),
            ("tenant", "acme"),
        ]);
        assert_eq!(kept(&headers, &actor()), map(&[("tenant", "acme"), ("work-id", "jira:ABC-1")]));
    }

    #[test]
    fn a_header_past_the_bound_is_skipped_with_its_name_logged_and_a_smaller_later_one_is_kept() {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
        let _logging = tracing::subscriber::set_default(subscriber);

        let big = "v".repeat(MAX_KEPT_BYTES);
        let fill = "f".repeat(MAX_KEPT_BYTES - "a".len() - "z-last".len() - 1);
        let headers = map(&[("a", &fill), ("b-big", &big), ("z-last", "1")]);
        let kept = kept(&headers, &actor());
        assert_eq!(kept, map(&[("a", &fill), ("z-last", "1")]), "exactly 1,024 bytes fit");
        let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(logged.contains("WARN") && logged.contains("b-big") && logged.contains("cicada.permits/builds"));
        assert!(!logged.contains(&big), "never the value: {logged}");
        assert!(!logged.contains("z-last"), "only the skipped header: {logged}");
    }

    #[test]
    fn the_check_refuses_trace_context_the_bound_and_the_limits_of_a_message() {
        assert!(check(&map(&[("work-id", "w")]), Some("c-1")).is_ok());
        assert!(check(&map(&[("a", &"v".repeat(MAX_KEPT_BYTES - 1))]), None).is_ok(), "exactly the bound");
        let many: BTreeMap<String, String> = (0..=MAX_HEADERS).map(|i| (format!("h{i}"), String::new())).collect();
        let long_correlation = "c".repeat(MAX_CORRELATION_ID_LENGTH + 1);
        for (headers, correlation_id, why) in [
            (map(&[("traceparent", "x")]), None, "trace header"),
            (map(&[("Cicada-Link-Baggage", "x")]), None, "trace header"),
            (map(&[("a", &"v".repeat(MAX_KEPT_BYTES))]), None, "at most 1024 bytes"),
            (many, None, "at most 64 headers"),
            (map(&[("a\0b", "x")]), None, "a kept header name"),
            (map(&[(&"n".repeat(MAX_HEADER_NAME_LENGTH + 1), "x")]), None, "a kept header name"),
            (map(&[("a", "x\0")]), None, "the kept header 'a'"),
            (map(&[]), Some(long_correlation.as_str()), "correlationId"),
            (map(&[]), Some("c\0"), "correlationId"),
        ] {
            let checked = check(&headers, correlation_id);
            assert!(checked.as_ref().is_err_and(|e| e.contains(why)), "{checked:?} for {why}");
        }
    }

    #[test]
    fn the_step_options_carry_the_headers_the_correlation_id_and_the_shared_retry() {
        let options = step_options(&map(&[("work-id", "w")]), Some("c-1"));
        assert_eq!(options.headers, map(&[("work-id", "w")]));
        assert_eq!(options.correlation_id.as_deref(), Some("c-1"));
        assert_eq!(options.retry, Some(retry_policy()));
        assert_eq!(step_options(&BTreeMap::new(), None).correlation_id, None);
    }
}
