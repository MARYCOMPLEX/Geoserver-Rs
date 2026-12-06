//! ISO 8601 instant, interval, and repeating period parsing (`KRN-10`).
//!
//! Used by WMS `TIME`, WCS `SUBSET=time(...)`, and OGC API `datetime` query parameters
//! per ISO 8601 and OGC 06-042 Annex C / OGC API Features Part 1 §7.15.3.

use crate::error::{GsError, GsResult};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// Parsed ISO 8601 duration (`P[n]Y[n]M[n]DT[n]H[n]M[n]S`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IsoDuration {
    pub years: u32,
    pub months: u32,
    pub days: u32,
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
}

impl IsoDuration {
    /// Parse an ISO 8601 duration string such as `P1D`, `PT15M`, `P1Y2M3DT4H5M6S`.
    pub fn parse(raw: &str) -> GsResult<Self> {
        let s = raw.trim();
        let rest = s.strip_prefix('P').ok_or_else(|| {
            GsError::invalid_param("period", format!("invalid ISO duration '{raw}'"))
        })?;
        if rest.is_empty() {
            return Err(GsError::invalid_param(
                "period",
                format!("empty ISO duration '{raw}'"),
            ));
        }

        let mut out = Self::default();
        let mut in_time = false;
        let mut num_buf = String::new();
        let mut parsed_any = false;

        for ch in rest.chars() {
            if ch == 'T' {
                if !num_buf.is_empty() {
                    return Err(GsError::invalid_param(
                        "period",
                        format!("dangling number before 'T' in '{raw}'"),
                    ));
                }
                in_time = true;
                continue;
            }
            if ch.is_ascii_digit() {
                num_buf.push(ch);
                continue;
            }
            let val: u32 = num_buf.parse().map_err(|_| {
                GsError::invalid_param("period", format!("invalid number in ISO duration '{raw}'"))
            })?;
            num_buf.clear();
            parsed_any = true;
            match (in_time, ch) {
                (false, 'Y') => out.years = val,
                (false, 'M') => out.months = val,
                (false, 'W') => out.days = out.days.saturating_add(val.saturating_mul(7)),
                (false, 'D') => out.days = out.days.saturating_add(val),
                (true, 'H') => out.hours = val,
                (true, 'M') => out.minutes = val,
                (true, 'S') => out.seconds = val,
                _ => {
                    return Err(GsError::invalid_param(
                        "period",
                        format!("unexpected unit '{ch}' in ISO duration '{raw}'"),
                    ));
                }
            }
        }
        if !num_buf.is_empty() || !parsed_any {
            return Err(GsError::invalid_param(
                "period",
                format!("incomplete ISO duration '{raw}'"),
            ));
        }
        Ok(out)
    }

    /// Approximate duration in seconds for fast interval arithmetic (using 30-day months, 365-day years).
    #[must_use]
    pub const fn approx_seconds(&self) -> u64 {
        (self.years as u64) * 365 * 86_400
            + (self.months as u64) * 30 * 86_400
            + (self.days as u64) * 86_400
            + (self.hours as u64) * 3_600
            + (self.minutes as u64) * 60
            + (self.seconds as u64)
    }
}

/// Parsed OGC temporal specification: instant, open/closed interval, or periodic interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Iso8601Temporal {
    Instant(DateTime<Utc>),
    Interval {
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
    },
    Periodic {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        period: IsoDuration,
    },
}

/// Parse an ISO 8601 timestamp or date-only string (`YYYY-MM-DD`, `YYYY-MM`, `YYYY`) into UTC.
pub fn parse_iso8601_instant(raw: &str) -> GsResult<DateTime<Utc>> {
    let s = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let dt = d.and_hms_opt(0, 0, 0).expect("midnight valid");
        return Ok(Utc.from_utc_datetime(&dt));
    }
    if s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        let y: i32 = s
            .parse()
            .map_err(|_| GsError::invalid_param("datetime", s))?;
        if let Some(d) = NaiveDate::from_ymd_opt(y, 1, 1) {
            return Ok(Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap()));
        }
    }
    Err(GsError::invalid_param(
        "datetime",
        format!("cannot parse ISO 8601 instant '{raw}'"),
    ))
}

impl Iso8601Temporal {
    /// Parse an OGC `datetime` / WMS `TIME` token (`instant`, `start/end`, `../end`, `start/..`, `start/end/P1D`).
    pub fn parse(raw: &str) -> GsResult<Self> {
        let s = raw.trim();
        let parts: Vec<&str> = s.split('/').collect();
        match parts.as_slice() {
            [single] => Ok(Self::Instant(parse_iso8601_instant(single)?)),
            [start_s, end_s] => {
                let start = if *start_s == ".." || start_s.is_empty() {
                    None
                } else {
                    Some(parse_iso8601_instant(start_s)?)
                };
                let end = if *end_s == ".." || end_s.is_empty() {
                    None
                } else {
                    Some(parse_iso8601_instant(end_s)?)
                };
                if start.is_none() && end.is_none() {
                    return Err(GsError::invalid_param(
                        "datetime",
                        "open interval '../..' must bound at least one endpoint",
                    ));
                }
                if let (Some(a), Some(b)) = (start, end) {
                    if a > b {
                        return Err(GsError::invalid_param(
                            "datetime",
                            format!("interval start {a} is after end {b}"),
                        ));
                    }
                }
                Ok(Self::Interval { start, end })
            }
            [start_s, end_s, period_s] => {
                let start = parse_iso8601_instant(start_s)?;
                let end = parse_iso8601_instant(end_s)?;
                if start > end {
                    return Err(GsError::invalid_param(
                        "datetime",
                        format!("periodic interval start {start} is after end {end}"),
                    ));
                }
                let period = IsoDuration::parse(period_s)?;
                Ok(Self::Periodic { start, end, period })
            }
            _ => Err(GsError::invalid_param(
                "datetime",
                format!("invalid ISO 8601 temporal expression '{raw}'"),
            )),
        }
    }

    /// Check whether a UTC instant falls inside this temporal expression.
    #[must_use]
    pub fn contains(&self, instant: DateTime<Utc>) -> bool {
        match self {
            Self::Instant(t) => *t == instant,
            Self::Interval { start, end } => {
                start.is_none_or(|s| instant >= s) && end.is_none_or(|e| instant <= e)
            }
            Self::Periodic { start, end, .. } => instant >= *start && instant <= *end,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_instants_intervals_and_periods() {
        let inst = Iso8601Temporal::parse("2026-06-01T12:00:00Z").unwrap();
        assert!(matches!(inst, Iso8601Temporal::Instant(_)));

        let open = Iso8601Temporal::parse("2026-01-01/..").unwrap();
        assert!(open.contains(parse_iso8601_instant("2026-05-01").unwrap()));
        assert!(!open.contains(parse_iso8601_instant("2025-12-31").unwrap()));

        let periodic = Iso8601Temporal::parse("2026-01-01/2026-12-31/P1M").unwrap();
        assert!(matches!(
            periodic,
            Iso8601Temporal::Periodic {
                period: IsoDuration { months: 1, .. },
                ..
            }
        ));
    }
}
