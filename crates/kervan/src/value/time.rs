use chrono::{DateTime, Datelike, DurationRound, NaiveDate, NaiveTime, SecondsFormat, TimeDelta, Timelike, Utc};

/// The current time in UTC, truncated to microseconds (the precision both Postgres and the
/// SQLite text format keep), so both backends store and return exactly the same value.
pub fn now() -> DateTime<Utc> {
    let now = Utc::now();
    now.duration_trunc(TimeDelta::microseconds(1))
        .unwrap_or(now)
}

/// Fixed-width UTC form: `2026-01-02T03:04:05.000000Z`. Used for JSON output on every backend
/// and for SQLite storage (fixed width keeps text comparison equal to time comparison).
pub fn format_timestamp(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Parses RFC 3339 (any offset) into UTC.
pub fn parse_timestamp(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// `2026-01-02`. Four-digit year, so text order is date order (SQLite stores this text).
pub fn format_date(day: &NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", day.year(), day.month(), day.day())
}

/// Exactly `YYYY-MM-DD`, a real day, years 1000 to 9999 (MySQL's supported `DATE` range, so every
/// backend accepts the same days).
pub fn parse_date(text: &str) -> Option<NaiveDate> {
    let b = text.as_bytes();
    let shape = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if !shape {
        return None;
    }
    let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    (1000..=9999).contains(&day.year()).then_some(day)
}

/// `14:30:00.000000`: always this width, so text order is time order (SQLite stores this text).
pub fn format_time(at: &NaiveTime) -> String {
    format!("{:02}:{:02}:{:02}.{:06}", at.hour(), at.minute(), at.second(), at.nanosecond() / 1_000)
}

/// `HH:MM`, `HH:MM:SS` or `HH:MM:SS.f` with 1 to 6 fraction digits, `00:00` to
/// `23:59:59.999999`. No leap second (`:60`), no time zone, no more than microseconds (every
/// backend keeps microseconds; more would be rounded differently by each).
pub fn parse_time(text: &str) -> Option<NaiveTime> {
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (text, None),
    };
    let two = |s: &str| {
        (s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
    };
    let mut parts = clock.split(':');
    let hour = two(parts.next()?)?;
    let minute = two(parts.next()?)?;
    let second = match parts.next() {
        Some(s) => two(s)?,
        None if fraction.is_none() => 0,
        None => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    let micros = match fraction {
        None => 0,
        Some(f) if (1..=6).contains(&f.len()) && f.bytes().all(|c| c.is_ascii_digit()) => {
            f.parse::<u32>().ok()? * 10u32.pow(6 - u32::try_from(f.len()).ok()?)
        }
        Some(_) => return None,
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    NaiveTime::from_hms_micro_opt(hour, minute, second, micros)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_width_utc() {
        let at = parse_timestamp("2026-01-02T03:04:05+03:00").unwrap_or_default();
        assert_eq!(format_timestamp(&at), "2026-01-02T00:04:05.000000Z");
        assert_eq!(format_timestamp(&now()).len(), 27);
    }

    #[test]
    fn dates() {
        let day = parse_date("2026-01-02");
        assert_eq!(day.map(|d| format_date(&d)).as_deref(), Some("2026-01-02"));
        assert!(parse_date("1000-01-01").is_some());
        assert!(parse_date("9999-12-31").is_some());
        for bad in
            ["0999-12-31", "2026-02-30", "2026-1-2", "20260102", "2026-01-02T00:00:00Z", "+2026-01-02", " 2026-01-02"]
        {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn times() {
        let t = |s: &str| parse_time(s).map(|t| format_time(&t));
        assert_eq!(t("14:30").as_deref(), Some("14:30:00.000000"));
        assert_eq!(t("14:30:05").as_deref(), Some("14:30:05.000000"));
        assert_eq!(t("14:30:05.5").as_deref(), Some("14:30:05.500000"));
        assert_eq!(t("23:59:59.999999").as_deref(), Some("23:59:59.999999"));
        assert_eq!(t("00:00").as_deref(), Some("00:00:00.000000"));
        for bad in [
            "24:00",
            "23:60",
            "23:59:60",
            "1:30",
            "14:30.5",
            "14:30:05.1234567",
            "14:30:05Z",
            "14:30:05+03:00",
            "14:30:05.",
            "-01:00",
            "838:59:59",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }
}
