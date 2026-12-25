//! Store time: microsecond instants, bounds on delivery times, and the wire formats of instants and durations.
//!
//! Every instant a store hands out has microsecond precision (the precision of every backend). Delivery times are
//! bounded by [`MAX_INSTANT`], so every backend stores them without overflow. Instants travel as ISO-8601 strings in
//! UTC (`2026-01-01T00:00:00Z`, fractions in groups of three digits); durations are written as ISO-8601 durations
//! (`PT5S`) and read in the forms of [`serde_duration`].

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

/// An instant in UTC with nanosecond resolution; stores hand out microsecond instants.
pub type Timestamp = DateTime<Utc>;

/// Default outcome retention (and dedup window): 7 days.
pub const DEFAULT_RETENTION: Duration = Duration::from_secs(7 * 24 * 3600);

/// The latest instant a store accepts as a delivery time: `9999-12-31T23:59:59.999999Z`.
pub const MAX_INSTANT: Timestamp = match DateTime::from_timestamp(253_402_300_799, 999_999_000) {
    Some(t) => t,
    None => panic!("MAX_INSTANT is representable"),
};

/// The longest accepted delivery delay, about 1000 years. Longer delays are refused rather than silently overflowing;
/// "never" is not a delivery time.
pub const MAX_DELAY: Duration = Duration::from_secs(365_000 * 24 * 3600);

/// A time value outside what the store supports.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct TimeError(pub String);

/// Truncates `instant` to whole microseconds (towards the past), the precision every backend can store exactly.
pub fn truncate(instant: Timestamp) -> Timestamp {
    from_micros(to_micros(instant))
}

/// Rounds `instant` up to whole microseconds, so that a requested delivery time is never moved earlier.
pub fn ceil(instant: Timestamp) -> Timestamp {
    let truncated = truncate(instant);
    if truncated == instant { instant } else { from_micros(to_micros(truncated) + 1) }
}

/// Microseconds since the epoch (floored); the integer representation used by SQL backends.
pub fn to_micros(instant: Timestamp) -> i64 {
    instant.timestamp_micros()
}

/// Inverse of [`to_micros`]. Saturates at the bounds jiff can represent.
pub fn from_micros(micros: i64) -> Timestamp {
    DateTime::from_timestamp_micros(micros).unwrap_or(if micros < 0 {
        DateTime::<Utc>::MIN_UTC
    } else {
        DateTime::<Utc>::MAX_UTC
    })
}

/// `instant + duration`, failing beyond what can be represented.
pub fn add(instant: Timestamp, duration: Duration) -> Result<Timestamp, TimeError> {
    TimeDelta::from_std(duration).ok().and_then(|d| instant.checked_add_signed(d)).ok_or_else(|| {
        TimeError(format!("{} + {} is out of range", format_instant(instant), format_duration(duration)))
    })
}

/// `instant - duration`, saturating at the earliest representable instant.
pub fn sub(instant: Timestamp, duration: Duration) -> Timestamp {
    TimeDelta::from_std(duration).ok().and_then(|d| instant.checked_sub_signed(d)).unwrap_or(DateTime::<Utc>::MIN_UTC)
}

/// The time from `earlier` to `later`, zero when `later` is not after `earlier`.
pub fn between(earlier: Timestamp, later: Timestamp) -> Duration {
    (later - earlier).to_std().unwrap_or(Duration::ZERO)
}

/// Formats an instant the way the HTTP contract writes it: ISO-8601 in UTC, with the fraction in groups of three
/// digits (milli-, micro- or nanoseconds) and no fraction for whole seconds.
pub fn format_instant(instant: Timestamp) -> String {
    let nanos = instant.timestamp_subsec_nanos() % 1_000_000_000;
    let base = instant.format("%Y-%m-%dT%H:%M:%S").to_string();
    if nanos == 0 {
        return format!("{base}Z");
    }
    let (value, width) = if nanos.is_multiple_of(1_000_000) {
        (nanos / 1_000_000, 3)
    } else if nanos.is_multiple_of(1_000) {
        (nanos / 1_000, 6)
    } else {
        (nanos, 9)
    };
    format!("{base}.{value:0width$}Z")
}

/// Parses an ISO-8601 instant with an offset (`2026-01-01T00:00:00Z`, `2026-01-01T01:00:00+01:00`).
pub fn parse_instant(text: &str) -> Result<Timestamp, TimeError> {
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| TimeError(format!("'{text}' is not an ISO-8601 instant")))
}

/// Formats a duration as ISO-8601 the way the HTTP contract writes it: hours, minutes and seconds only (`PT48H`,
/// `PT1M30S`, `PT0.500S`), `PT0S` for zero.
pub fn format_duration(duration: Duration) -> String {
    if duration.is_zero() {
        return "PT0S".to_owned();
    }
    let total = duration.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    let nanos = duration.subsec_nanos();
    let mut out = String::from("PT");
    if hours > 0 {
        out.push_str(&format!("{hours}H"));
    }
    if minutes > 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if seconds > 0 || nanos > 0 {
        out.push_str(&seconds.to_string());
        if nanos > 0 {
            let digits = format!("{nanos:09}");
            let trimmed = digits.trim_end_matches('0');
            let width = trimmed.len().div_ceil(3) * 3;
            out.push('.');
            out.push_str(&digits[..width]);
        }
        out.push('S');
    }
    out
}

/// The text forms of a duration, for an error.
const DURATION_FORMS: &str = "ISO-8601 such as PT5S, or a whole number and one unit such as 500ms, 30s, 5m, 2h or 7d";

/// Parses a duration: ISO-8601 (`PT5S`, `PT1H30M`, `PT0.5S`, `P1DT2H`; a day is 24 hours), or the short form of a whole
/// number and one unit (`500ms`, `30s`, `5m`, `2h`, `7d`). A negative duration is refused.
pub fn parse_duration(text: &str) -> Result<Duration, TimeError> {
    let body = text.trim();
    if body.starts_with('-') {
        return Err(TimeError(format!("A duration must not be negative, was '{text}': expected {DURATION_FORMS}")));
    }
    iso_duration(body)
        .or_else(|| short_duration(body))
        .ok_or_else(|| TimeError(format!("'{text}' is not a duration: expected {DURATION_FORMS}")))
}

/// Reads an ISO-8601 duration that is not negative: the one form a node writes.
pub(crate) fn iso_duration(text: &str) -> Option<Duration> {
    let nanos = parse_iso(text.strip_prefix(['P', 'p'])?).filter(|n| *n >= 0)?;
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    Some(Duration::new(secs, (nanos % 1_000_000_000) as u32))
}

fn short_duration(text: &str) -> Option<Duration> {
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
    let number: u64 = number.parse().ok()?;
    let seconds = match unit {
        "ms" => return Some(Duration::from_millis(number)),
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => return None,
    };
    number.checked_mul(seconds).map(Duration::from_secs)
}

const NANOS_PER: [(char, i128); 4] =
    [('D', 86_400_000_000_000), ('H', 3_600_000_000_000), ('M', 60_000_000_000), ('S', 1_000_000_000)];

fn parse_iso(body: &str) -> Option<i128> {
    let (date, time) = match body.find(['T', 't']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let mut total: i128 = 0;
    let mut any = false;
    if !date.is_empty() {
        let (n, rest) = number_then_unit(date)?;
        if !rest.eq_ignore_ascii_case("D") {
            return None;
        }
        total = total.checked_add(scale(n, NANOS_PER[0].1)?)?;
        any = true;
    }
    if let Some(mut time) = time {
        if time.is_empty() {
            return None;
        }
        let mut last = 0;
        while !time.is_empty() {
            let (n, rest) = number_then_unit(time)?;
            let unit = rest.chars().next()?.to_ascii_uppercase();
            let index = NANOS_PER.iter().position(|(u, _)| *u == unit).filter(|i| *i >= 1)?;
            if index <= last && last != 0 {
                return None;
            }
            last = index;
            total = total.checked_add(scale(n, NANOS_PER[index].1)?)?;
            time = &rest[1..];
            any = true;
        }
    }
    any.then_some(total)
}

/// A decimal number (`12`, `1.5`, `-3`) followed by the rest of the text.
fn number_then_unit(text: &str) -> Option<(&str, &str)> {
    let end = text
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+'))))
        .map(|(i, _)| i)?;
    if end == 0 {
        return None;
    }
    Some((&text[..end], &text[end..]))
}

/// `number` (decimal text) times `factor` nanoseconds, rounded towards zero.
fn scale(number: &str, factor: i128) -> Option<i128> {
    let (negative, digits) = match number.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, number.strip_prefix('+').unwrap_or(number)),
    };
    let (whole, fraction) = match digits.split_once('.') {
        Some((w, f)) => (w, f),
        None => (digits, ""),
    };
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    let whole: i128 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let mut value = whole.checked_mul(factor)?;
    if !fraction.is_empty() {
        if !fraction.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut divisor: i128 = 1;
        let mut numerator: i128 = 0;
        for c in fraction.chars().take(18) {
            numerator = numerator * 10 + c.to_digit(10)? as i128;
            divisor *= 10;
        }
        value = value.checked_add(numerator.checked_mul(factor)? / divisor)?;
    }
    Some(if negative { -value } else { value })
}

/// Serde for an instant as its ISO-8601 string (see [`format_instant`]).
pub mod serde_instant {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::{Timestamp, format_instant, parse_instant};

    /// Serializes as ISO-8601.
    pub fn serialize<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_instant(*value))
    }

    /// Deserializes from ISO-8601.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(deserializer)?;
        parse_instant(&text).map_err(serde::de::Error::custom)
    }

    /// The same for `Option<Timestamp>`.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};

        use super::super::{Timestamp, format_instant, parse_instant};

        /// Serializes as ISO-8601 or null.
        pub fn serialize<S: Serializer>(value: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
            match value {
                Some(t) => serializer.serialize_str(&format_instant(*t)),
                None => serializer.serialize_none(),
            }
        }

        /// Deserializes from ISO-8601 or null.
        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Timestamp>, D::Error> {
            match Option::<String>::deserialize(deserializer)? {
                Some(text) => parse_instant(&text).map(Some).map_err(serde::de::Error::custom),
                None => Ok(None),
            }
        }
    }
}

/// Serde for a duration: written as its ISO-8601 string ([`format_duration`]), read from that, from the short form
/// (`"30s"`, see [`parse_duration`]) or from a whole number of milliseconds.
pub mod serde_duration {
    use std::time::Duration;

    use serde::de::{Error, Visitor};
    use serde::{Deserialize, Deserializer, Serializer};

    use super::{DURATION_FORMS, format_duration, parse_duration};

    /// A duration in any of its forms.
    struct AnyForm(Duration);

    impl<'de> Deserialize<'de> for AnyForm {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Forms;
            impl Visitor<'_> for Forms {
                type Value = AnyForm;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "a duration: {DURATION_FORMS}, or a whole number of milliseconds")
                }

                fn visit_str<E: Error>(self, text: &str) -> Result<AnyForm, E> {
                    parse_duration(text)
                        .map(AnyForm)
                        .map_err(|e| E::custom(format_args!("{e}, or a whole number of milliseconds")))
                }

                fn visit_u64<E: Error>(self, millis: u64) -> Result<AnyForm, E> {
                    Ok(AnyForm(Duration::from_millis(millis)))
                }

                fn visit_i64<E: Error>(self, millis: i64) -> Result<AnyForm, E> {
                    match u64::try_from(millis) {
                        Ok(millis) => self.visit_u64(millis),
                        Err(_) => Err(E::invalid_value(serde::de::Unexpected::Signed(millis), &self)),
                    }
                }

                // JSON Schema counts `1000.0` as an `integer`, and some clients write every number so. 2^64 is the
                // first float past a `u64`.
                fn visit_f64<E: Error>(self, millis: f64) -> Result<AnyForm, E> {
                    if millis.fract() == 0.0 && (0.0..18_446_744_073_709_551_616.0).contains(&millis) {
                        self.visit_u64(millis as u64)
                    } else {
                        Err(E::invalid_value(serde::de::Unexpected::Float(millis), &self))
                    }
                }
            }
            deserializer.deserialize_any(Forms)
        }
    }

    /// Serializes as ISO-8601.
    pub fn serialize<S: Serializer>(value: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format_duration(*value))
    }

    /// Deserializes from an ISO-8601 string, a short form or a whole number of milliseconds.
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
        AnyForm::deserialize(deserializer).map(|duration| duration.0)
    }

    /// Serde for an optional duration.
    pub mod option {
        use std::time::Duration;

        use serde::{Deserialize, Deserializer, Serializer};

        use super::super::format_duration;
        use super::AnyForm;

        /// Serializes as ISO-8601, or null.
        pub fn serialize<S: Serializer>(value: &Option<Duration>, serializer: S) -> Result<S::Ok, S::Error> {
            match value {
                Some(d) => serializer.serialize_str(&format_duration(*d)),
                None => serializer.serialize_none(),
            }
        }

        /// Deserializes from an ISO-8601 string, a short form or a whole number of milliseconds, or null.
        pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Duration>, D::Error> {
            Ok(Option::<AnyForm>::deserialize(deserializer)?.map(|duration| duration.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_instants_like_the_contract() {
        let t: Timestamp = parse_instant("2026-01-01T00:00:00Z").unwrap();
        assert_eq!(format_instant(t), "2026-01-01T00:00:00Z");
        assert_eq!(format_instant(from_micros(to_micros(t) + 1_000)), "2026-01-01T00:00:00.001Z");
        assert_eq!(format_instant(from_micros(to_micros(t) + 1)), "2026-01-01T00:00:00.000001Z");
        assert_eq!(format_instant(MAX_INSTANT), "9999-12-31T23:59:59.999999Z");
        assert_eq!(parse_instant("2026-01-01T01:00:00+01:00").unwrap(), t);
    }

    #[test]
    fn chrono_serde_writes_the_contract_format() {
        // States may hold plain `Timestamp` fields: chrono's serde form equals `format_instant`.
        for micros in [0, 1_000, 1, 1_767_225_600_000_000, 1_767_225_600_123_456] {
            let t = from_micros(micros);
            assert_eq!(serde_json::to_value(t).unwrap(), serde_json::Value::String(format_instant(t)));
        }
    }

    #[test]
    fn truncates_and_ceils() {
        let t = DateTime::from_timestamp(10, 1_500).unwrap();
        assert_eq!(truncate(t), DateTime::from_timestamp(10, 1_000).unwrap());
        assert_eq!(ceil(t), DateTime::from_timestamp(10, 2_000).unwrap());
        let negative = DateTime::from_timestamp(-1, 999_999_500).unwrap();
        assert!(truncate(negative) <= negative);
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::ZERO), "PT0S");
        assert_eq!(format_duration(Duration::from_secs(1)), "PT1S");
        assert_eq!(format_duration(Duration::from_secs(60)), "PT1M");
        assert_eq!(format_duration(Duration::from_secs(90)), "PT1M30S");
        assert_eq!(format_duration(Duration::from_secs(48 * 3600)), "PT48H");
        assert_eq!(format_duration(Duration::from_millis(500)), "PT0.500S");
        assert_eq!(format_duration(Duration::from_millis(1_500)), "PT1.500S");
        assert_eq!(format_duration(Duration::from_nanos(1_000_000_001)), "PT1.000000001S");
    }

    #[test]
    fn a_duration_whose_parts_sum_out_of_range_is_refused() {
        assert!(parse_duration("PT47000000000000000000000000H2820000000000000000000000000M").is_err());
        assert!(parse_duration("P1960000000000000000000000DT47000000000000000000000000H").is_err());
        // Three parts that would wrap around to a small positive value.
        let (h, m) = (47_000_000_000_000_000_000_000_000_i128, 2_820_000_000_000_000_000_000_000_000_i128);
        let wrapped = (h * 3_600_000_000_000).wrapping_add(m * 60_000_000_000);
        assert!(parse_duration(&format!("PT{h}H{m}M{}S", -wrapped / 1_000_000_000 + 5)).is_err());
    }

    #[test]
    fn parses_durations() {
        let s = |t: &str| parse_duration(t).unwrap();
        assert_eq!(s("PT5S"), Duration::from_secs(5));
        assert_eq!(s("P1D"), Duration::from_secs(86_400));
        assert_eq!(s("P1DT2H"), Duration::from_secs(93_600));
        assert_eq!(s("PT1.5S"), Duration::from_millis(1_500));
        assert_eq!(s("PT0S"), Duration::ZERO);
        for text in ["PT5S", "PT1M30S", "PT48H", "PT0.500S"] {
            assert_eq!(format_duration(s(text)), text);
        }
        // The short form: one whole number and one unit.
        assert_eq!(s("500ms"), Duration::from_millis(500));
        assert_eq!(s("30s"), Duration::from_secs(30));
        assert_eq!(s("5m"), Duration::from_secs(300));
        assert_eq!(s("2h"), Duration::from_secs(7_200));
        assert_eq!(s(" 7d "), Duration::from_secs(7 * 86_400));
        assert_eq!(s("0s"), Duration::ZERO);
        // Never negative, and nothing else.
        for bad in [
            "",
            "P",
            "PT",
            "5",
            "5x",
            "PTS",
            "P1H",
            "PT1S1M",
            "abc",
            "1h 30m",
            "1h30m",
            "1.5h",
            "5 s",
            "+5s",
            "5S",
            "ms",
            "1 week",
            "٣s",
            "-PT1M",
            "PT-5S",
            "-5s",
            "99999999999999999999s",
            "18446744073709551615d",
        ] {
            let error = parse_duration(bad).unwrap_err().to_string();
            assert!(error.contains("PT5S") && error.contains("30s"), "{bad}: {error}");
        }
        for negative in ["-PT1M", "-5s"] {
            assert!(parse_duration(negative).unwrap_err().to_string().contains("negative"));
        }
    }

    #[test]
    fn a_duration_in_json_has_three_forms_and_is_written_in_one() {
        #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
        struct Wait {
            #[serde(with = "serde_duration")]
            time: Duration,
            #[serde(default, with = "serde_duration::option")]
            most: Option<Duration>,
        }
        let read = |time: &str| serde_json::from_str::<Wait>(&format!(r#"{{"time": {time}, "most": {time}}}"#));
        for form in [r#""PT2S""#, r#""2s""#, r#""2000ms""#, "2000", "2000.0", "2e3"] {
            let wait = read(form).unwrap();
            assert_eq!(wait, Wait { time: Duration::from_secs(2), most: Some(Duration::from_secs(2)) }, "{form}");
            assert_eq!(serde_json::to_string(&wait).unwrap(), r#"{"time":"PT2S","most":"PT2S"}"#);
        }
        assert_eq!(serde_json::from_str::<Wait>(r#"{"time": 0, "most": null}"#).unwrap().most, None);
        assert_eq!(read("-0.0").unwrap().time, Duration::ZERO);
        for bad in [
            "-1",
            "-1.0",
            "1.5",
            "1e30",
            "18446744073709551616",
            r#""1 week""#,
            r#""""#,
            r#""1000""#,
            r#""-5s""#,
            "true",
            "[1]",
            "{}",
        ] {
            let error = read(bad).unwrap_err().to_string();
            for form in ["PT5S", "30s", "a whole number of milliseconds"] {
                assert!(error.contains(form), "{bad}: {error}");
            }
        }
    }
}
