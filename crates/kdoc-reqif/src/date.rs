//! Zero-clock, pure-Rust ISO 8601 / RFC 3339 UTC normalization matching
//! Go `reqif.NormalizeDateUTC` across all 7 accepted layouts.

use crate::ReqIFError;

/// Parses an ISO 8601 / RFC 3339 timestamp and normalizes it to UTC
/// RFC 3339 (trimming trailing fractional-second zeros).
pub fn normalize_date_utc(raw: &str) -> Result<String, ReqIFError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(ReqIFError::InvalidReqIF("empty date value".to_string()));
    }
    let parsed = parse_iso8601(s)
        .ok_or_else(|| ReqIFError::InvalidReqIF(format!("invalid date {raw:?}")))?;
    Ok(format_utc(parsed))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DateTimeUtc {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
    nanos: u32,
}

fn parse_iso8601(s: &str) -> Option<DateTimeUtc> {
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year: i64 = parse_digits(&b[0..4])?;
    let month: u32 = parse_digits(&b[5..7])? as u32;
    let day: u32 = parse_digits(&b[8..10])? as u32;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if b.len() == 10 {
        return Some(DateTimeUtc {
            year,
            month,
            day,
            hour: 0,
            min: 0,
            sec: 0,
            nanos: 0,
        });
    }
    if b.len() < 19 || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let hour = parse_digits(&b[11..13])? as u32;
    let min = parse_digits(&b[14..16])? as u32;
    let sec = parse_digits(&b[17..19])? as u32;
    if hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let mut pos = 19usize;
    let mut nanos = 0u32;
    if pos < b.len() && b[pos] == b'.' {
        pos += 1;
        let frac_start = pos;
        while pos < b.len() && b[pos].is_ascii_digit() {
            pos += 1;
        }
        let frac_len = pos - frac_start;
        if frac_len == 0 || frac_len > 9 {
            return None;
        }
        let mut mul = 100_000_000u32;
        for &d in &b[frac_start..pos] {
            nanos += u32::from(d - b'0') * mul;
            mul /= 10;
        }
    }
    let offset_secs: i64 = if pos == b.len() || (b[pos] == b'Z' && pos + 1 == b.len()) {
        0
    } else if (b[pos] == b'+' || b[pos] == b'-') && pos + 1 < b.len() {
        let sign = if b[pos] == b'+' { 1i64 } else { -1i64 };
        let rest = &b[pos + 1..];
        let (oh, om) = if rest.len() == 5 && rest[2] == b':' {
            (parse_digits(&rest[0..2])?, parse_digits(&rest[3..5])?)
        } else if rest.len() == 4 {
            (parse_digits(&rest[0..2])?, parse_digits(&rest[2..4])?)
        } else {
            return None;
        };
        if oh > 23 || om > 59 {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };

    let epoch_days = days_from_civil(year, month, day);
    let total_secs = epoch_days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec) - offset_secs;
    let utc_days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400) as u32;
    let (uy, um, ud) = civil_from_days(utc_days);
    Some(DateTimeUtc {
        year: uy,
        month: um,
        day: ud,
        hour: day_secs / 3600,
        min: (day_secs % 3600) / 60,
        sec: day_secs % 60,
        nanos,
    })
}

fn format_utc(dt: DateTimeUtc) -> String {
    if dt.nanos == 0 {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            dt.year, dt.month, dt.day, dt.hour, dt.min, dt.sec
        )
    } else {
        let frac = format!("{:09}", dt.nanos);
        let trimmed = frac.trim_end_matches('0');
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{trimmed}Z",
            dt.year, dt.month, dt.day, dt.hour, dt.min, dt.sec
        )
    }
}

fn parse_digits(bytes: &[u8]) -> Option<i64> {
    let mut val = 0i64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val * 10 + i64::from(b - b'0');
    }
    Some(val)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant civil-to-days conversion (days since 1970-01-01).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(m);
    let d = u64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Howard Hinnant days-to-civil conversion.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}
