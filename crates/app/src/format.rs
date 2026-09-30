//! Display formatting. Pure functions, unit-tested, no Slint.

use clipforge_core::Ticks;

/// `1.2 MB` style, decimal units like Finder and Explorer show them.
#[must_use]
pub(crate) fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    #[allow(clippy::cast_precision_loss)]
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// `m:ss` or `h:mm:ss`, rounded to whole seconds.
#[must_use]
pub(crate) fn duration(t: Ticks) -> String {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let total = t.as_seconds_f64().round().max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// `2024-05-01 10:00` in UTC. Locale-aware formatting is a later step.
#[must_use]
/// A time for an editable field, to the hundredth of a second: `1:02.50`.
#[must_use]
pub(crate) fn time_field(t: Ticks) -> String {
    let cs = (t.as_seconds_f64() * 100.0).round().max(0.0) as i64;
    format!("{}:{:02}.{:02}", cs / 6000, cs / 100 % 60, cs % 100)
}

/// What a user typed into a time field: seconds (`12.5`, `12,5`) or
/// minutes and seconds (`1:02.5`). `None` for anything else or a negative
/// time.
#[must_use]
pub(crate) fn parse_time(text: &str) -> Option<Ticks> {
    let text = text.trim().replace(',', ".");
    let (minutes, seconds, colon) = match text.split_once(':') {
        Some((m, s)) => (m.trim().parse::<u32>().ok()?, s.trim(), true),
        None => (0, text.as_str(), false),
    };
    let seconds: f64 = seconds.parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 || (colon && seconds >= 60.0) {
        return None;
    }
    Some(Ticks::from_seconds_f64(f64::from(minutes) * 60.0 + seconds))
}

pub(crate) fn date_time_utc(unix_ms: i64) -> String {
    let secs = unix_ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        (rem / 60) % 60
    )
}

/// `2024-05-01` in UTC.
#[must_use]
pub(crate) fn date_utc(unix_ms: i64) -> String {
    let (y, m, d, _, _) = civil_utc(unix_ms);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Year, month, day, hour, minute of a UTC time.
#[must_use]
pub(crate) fn civil_utc(unix_ms: i64) -> (i64, u32, u32, u32, u32) {
    let secs = unix_ms.div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (y, m, d, (rem / 3600) as u32, ((rem / 60) % 60) as u32)
}

/// Unix milliseconds of a UTC date and time (inverse of [`civil_utc`]).
#[must_use]
pub(crate) fn unix_ms_utc(y: i64, m: u32, d: u32, hour: u32, minute: u32) -> i64 {
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60) * 1000
}

/// Howard Hinnant's civil_from_days.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `4032 × 3024`.
#[must_use]
pub(crate) fn dimensions(w: u32, h: u32) -> String {
    format!("{w} × {h}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_use_decimal_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1_000), "1.0 kB");
        assert_eq!(bytes(1_536_000), "1.5 MB");
        assert_eq!(bytes(250_000_000), "250 MB");
        assert_eq!(bytes(4_700_000_000), "4.7 GB");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(Ticks::ZERO), "0:00");
        assert_eq!(duration(Ticks::from_millis(59_600)), "1:00");
        assert_eq!(duration(Ticks::from_seconds(754)), "12:34");
        assert_eq!(duration(Ticks::from_seconds(3_725)), "1:02:05");
    }

    #[test]
    fn dates() {
        assert_eq!(date_time_utc(0), "1970-01-01 00:00");
        assert_eq!(date_time_utc(1_714_557_600_000), "2024-05-01 10:00");
        assert_eq!(date_time_utc(1_709_209_815_500), "2024-02-29 12:30");
        assert_eq!(date_time_utc(-1_000), "1969-12-31 23:59");
        assert_eq!(dimensions(4032, 3024), "4032 × 3024");
    }

    #[test]
    fn civil_dates_round_trip() {
        for ms in [0i64, 1_714_557_600_000, 951_782_400_000, -86_400_000] {
            let (y, m, d, h, min) = civil_utc(ms);
            assert_eq!(unix_ms_utc(y, m, d, h, min), ms - ms.rem_euclid(60_000));
        }
        assert_eq!(unix_ms_utc(2024, 5, 1, 10, 0), 1_714_557_600_000);
        assert_eq!(date_utc(1_714_557_600_000), "2024-05-01");
    }

    #[test]
    fn time_fields_round_trip_and_accept_both_decimal_marks() {
        assert_eq!(time_field(Ticks::from_millis(62_500)), "1:02.50");
        assert_eq!(time_field(Ticks::ZERO), "0:00.00");
        let ms = |v| Some(Ticks::from_millis(v));
        assert_eq!(parse_time("1:02.50"), ms(62_500));
        assert_eq!(parse_time(" 12,5 "), ms(12_500));
        assert_eq!(parse_time("3"), ms(3_000));
        assert_eq!(
            parse_time("0:75"),
            None,
            "seconds after a colon stay below 60"
        );
        assert_eq!(parse_time("-1"), None);
        assert_eq!(parse_time("abc"), None);
        assert_eq!(
            parse_time(&time_field(Ticks::from_millis(4_250))),
            ms(4_250)
        );
    }
}
