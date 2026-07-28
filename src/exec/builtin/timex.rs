//! time family.

use super::{arg_i64_opt, arg_str, arg_str_opt};
use crate::exec::ExecError;
use chrono::{
    DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone,
    Utc,
};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::str::FromStr;

fn parse_tz(name: &str) -> Result<Tz, ExecError> {
    Tz::from_str(name)
        .map_err(|_| ExecError::execution(format!("unknown IANA timezone '{}'", name)))
}

/// Validate a strftime format string so chrono cannot panic mid-write.
fn validate_format(fmt: &str) -> Result<(), ExecError> {
    use chrono::format::{Item, StrftimeItems};
    for item in StrftimeItems::new(fmt) {
        if matches!(item, Item::Error) {
            return Err(ExecError::execution(format!(
                "invalid strftime format '{}'",
                fmt
            )));
        }
    }
    Ok(())
}

/// Parse a timestamp flexibly: RFC3339, RFC2822, several common layouts,
/// bare dates, or a unix number (s or ms).
pub fn parse_flexible(input: &str) -> Result<DateTime<Utc>, ExecError> {
    let t = input.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(t) {
        return Ok(dt.with_timezone(&Utc));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(t) {
        return Ok(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(t, fmt) {
            return Ok(Utc.from_utc_datetime(&naive));
        }
    }
    for fmt in ["%Y-%m-%d", "%Y/%m/%d", "%d/%m/%Y", "%m/%d/%Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(t, fmt) {
            if let Some(naive) = date.and_hms_opt(0, 0, 0) {
                return Ok(Utc.from_utc_datetime(&naive));
            }
        }
    }
    if let Ok(n) = t.parse::<f64>() {
        return from_unix_heuristic(n).map(|(dt, _)| dt);
    }
    Err(ExecError::execution(format!(
        "cannot parse '{}' as a timestamp (tried RFC3339, RFC2822, common formats, unix)",
        input
    )))
}

/// Unix number to DateTime; > 1e12 is interpreted as milliseconds.
fn from_unix_heuristic(n: f64) -> Result<(DateTime<Utc>, &'static str), ExecError> {
    let (secs_f, unit) = if n.abs() > 1e12 { (n / 1000.0, "ms") } else { (n, "s") };
    let secs = secs_f.trunc() as i64;
    let nanos = ((secs_f - secs_f.trunc()) * 1e9) as u32;
    Utc.timestamp_opt(secs, nanos)
        .single()
        .map(|dt| (dt, unit))
        .ok_or_else(|| ExecError::execution(format!("unix value {} out of range", n)))
}

fn weekday_name(dt: &DateTime<Utc>) -> &'static str {
    match dt.weekday() {
        chrono::Weekday::Mon => "Monday",
        chrono::Weekday::Tue => "Tuesday",
        chrono::Weekday::Wed => "Wednesday",
        chrono::Weekday::Thu => "Thursday",
        chrono::Weekday::Fri => "Friday",
        chrono::Weekday::Sat => "Saturday",
        chrono::Weekday::Sun => "Sunday",
    }
}

pub fn now(args: &Value) -> Result<Value, ExecError> {
    let tz_name = arg_str_opt(args, "timezone").unwrap_or("UTC");
    let tz = parse_tz(tz_name)?;
    let utc = Utc::now();
    let local = utc.with_timezone(&tz);
    let mut out = json!({
        "iso": local.to_rfc3339_opts(SecondsFormat::Secs, true),
        "unix": utc.timestamp(),
        "unix_ms": utc.timestamp_millis(),
        "timezone": tz_name,
        "weekday": weekday_name(&utc.with_timezone(&Utc)),
    });
    if let Some(fmt) = arg_str_opt(args, "format") {
        validate_format(fmt)?;
        out["formatted"] = json!(local.format(fmt).to_string());
    }
    Ok(out)
}

pub fn convert_tz(args: &Value) -> Result<Value, ExecError> {
    let time = arg_str(args, "time")?;
    let to_tz = parse_tz(arg_str(args, "to_timezone")?)?;
    let from_tz_name = arg_str_opt(args, "from_timezone").unwrap_or("UTC");
    let from_tz = parse_tz(from_tz_name)?;
    // If the input carries an offset, honor it; otherwise interpret in from_timezone.
    let utc: DateTime<Utc> = if let Ok(dt) = DateTime::parse_from_rfc3339(time.trim()) {
        dt.with_timezone(&Utc)
    } else {
        let naive = parse_flexible(time)?.naive_utc();
        from_tz
            .from_local_datetime(&naive)
            .single()
            .ok_or_else(|| {
                ExecError::execution(format!(
                    "'{}' is ambiguous or invalid in timezone {}",
                    time, from_tz_name
                ))
            })?
            .with_timezone(&Utc)
    };
    let local = utc.with_timezone(&to_tz);
    Ok(json!({
        "iso": local.to_rfc3339_opts(SecondsFormat::Secs, true),
        "timezone": arg_str(args, "to_timezone")?,
    }))
}

pub fn parse(args: &Value) -> Result<Value, ExecError> {
    let input = arg_str(args, "input")?;
    let dt = match arg_str_opt(args, "format") {
        Some(fmt) => {
            validate_format(fmt)?;
            if let Ok(fixed) = DateTime::parse_from_str(input.trim(), fmt) {
                fixed.with_timezone(&Utc)
            } else if let Ok(naive) = NaiveDateTime::parse_from_str(input.trim(), fmt) {
                Utc.from_utc_datetime(&naive)
            } else if let Ok(date) = NaiveDate::parse_from_str(input.trim(), fmt) {
                let naive = date.and_hms_opt(0, 0, 0).ok_or_else(|| {
                    ExecError::execution("date out of range")
                })?;
                Utc.from_utc_datetime(&naive)
            } else {
                return Err(ExecError::execution(format!(
                    "cannot parse '{}' with format '{}'",
                    input, fmt
                )));
            }
        }
        None => parse_flexible(input)?,
    };
    Ok(json!({
        "iso": dt.to_rfc3339_opts(SecondsFormat::Secs, true),
        "unix": dt.timestamp(),
        "weekday": weekday_name(&dt),
    }))
}

pub fn format(args: &Value) -> Result<Value, ExecError> {
    let time = arg_str(args, "time")?;
    let fmt = arg_str(args, "format")?;
    validate_format(fmt)?;
    let dt = parse_flexible(time)?;
    let formatted = match arg_str_opt(args, "timezone") {
        Some(tz_name) => {
            let tz = parse_tz(tz_name)?;
            dt.with_timezone(&tz).format(fmt).to_string()
        }
        None => dt.format(fmt).to_string(),
    };
    Ok(json!({ "formatted": formatted }))
}

pub fn diff(args: &Value) -> Result<Value, ExecError> {
    let start = parse_flexible(arg_str(args, "start")?)?;
    let end = parse_flexible(arg_str(args, "end")?)?;
    let delta = end - start;
    let seconds = delta.num_seconds();
    let human = humanize_delta(seconds);
    Ok(json!({
        "seconds": seconds,
        "minutes": (seconds as f64 / 60.0 * 100.0).round() / 100.0,
        "hours": (seconds as f64 / 3600.0 * 100.0).round() / 100.0,
        "days": (seconds as f64 / 86400.0 * 10000.0).round() / 10000.0,
        "human": human,
    }))
}

fn humanize_delta(total_seconds: i64) -> String {
    let sign = if total_seconds < 0 { "-" } else { "" };
    let mut s = total_seconds.unsigned_abs();
    let days = s / 86400;
    s %= 86400;
    let hours = s / 3600;
    s %= 3600;
    let minutes = s / 60;
    s %= 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{}d", days));
    }
    if hours > 0 {
        parts.push(format!("{}h", hours));
    }
    if minutes > 0 {
        parts.push(format!("{}m", minutes));
    }
    if s > 0 || parts.is_empty() {
        parts.push(format!("{}s", s));
    }
    format!("{}{}", sign, parts.join(" "))
}

pub fn add(args: &Value) -> Result<Value, ExecError> {
    let time = arg_str(args, "time")?;
    let amount = super::arg_i64(args, "amount")?;
    let unit = arg_str(args, "unit")?;
    let delta = match unit {
        "seconds" => Duration::seconds(amount),
        "minutes" => Duration::minutes(amount),
        "hours" => Duration::hours(amount),
        "days" => Duration::days(amount),
        "weeks" => Duration::weeks(amount),
        other => {
            return Err(ExecError::execution(format!(
                "unit must be seconds|minutes|hours|days|weeks, got '{}'",
                other
            )))
        }
    };
    // Preserve the original offset when the input is RFC3339.
    if let Ok(fixed) = DateTime::<FixedOffset>::parse_from_rfc3339(time.trim()) {
        let out = fixed
            .checked_add_signed(delta)
            .ok_or_else(|| ExecError::execution("resulting time out of range"))?;
        return Ok(json!({ "iso": out.to_rfc3339_opts(SecondsFormat::Secs, true) }));
    }
    let dt = parse_flexible(time)?;
    let out = dt
        .checked_add_signed(delta)
        .ok_or_else(|| ExecError::execution("resulting time out of range"))?;
    Ok(json!({ "iso": out.to_rfc3339_opts(SecondsFormat::Secs, true) }))
}

pub fn unix_convert(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let op = config.get("op").and_then(|v| v.as_str()).unwrap_or("");
    match op {
        "to_iso" => {
            let n = match args.get("value") {
                Some(Value::Number(num)) => num.as_f64().unwrap_or(f64::NAN),
                Some(Value::String(s)) => s
                    .trim()
                    .parse::<f64>()
                    .map_err(|_| ExecError::execution("value is not a number"))?,
                _ => return Err(ExecError::execution("missing numeric argument 'value'")),
            };
            let (dt, unit) = from_unix_heuristic(n)?;
            Ok(json!({
                "iso": dt.to_rfc3339_opts(SecondsFormat::Secs, true),
                "interpreted_as": unit,
            }))
        }
        "from_iso" => {
            let s = match args.get("value") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => return Err(ExecError::execution("missing argument 'value'")),
            };
            let dt = parse_flexible(&s)?;
            Ok(json!({ "unix": dt.timestamp() }))
        }
        other => Err(ExecError::execution(format!(
            "unknown unix_convert op '{}'",
            other
        ))),
    }
}

pub fn week_info(args: &Value) -> Result<Value, ExecError> {
    let date_str = arg_str(args, "date")?;
    let date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d")
        .map_err(|_| ExecError::execution(format!("'{}' is not YYYY-MM-DD", date_str)))?;
    let iso = date.iso_week();
    let weekday = date.weekday();
    let days_in_month = {
        let (y, m) = (date.year(), date.month());
        let next = if m == 12 {
            NaiveDate::from_ymd_opt(y + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(y, m + 1, 1)
        };
        next.and_then(|n| n.pred_opt())
            .map(|d| d.day())
            .unwrap_or(31)
    };
    let is_leap = NaiveDate::from_ymd_opt(date.year(), 2, 29).is_some();
    Ok(json!({
        "iso_week": iso.week(),
        "iso_week_year": iso.year(),
        "day_of_year": date.ordinal(),
        "weekday": match weekday {
            chrono::Weekday::Mon => "Monday",
            chrono::Weekday::Tue => "Tuesday",
            chrono::Weekday::Wed => "Wednesday",
            chrono::Weekday::Thu => "Thursday",
            chrono::Weekday::Fri => "Friday",
            chrono::Weekday::Sat => "Saturday",
            chrono::Weekday::Sun => "Sunday",
        },
        "is_weekend": matches!(weekday, chrono::Weekday::Sat | chrono::Weekday::Sun),
        "days_in_month": days_in_month,
        "is_leap_year": is_leap,
    }))
}

pub fn cron_explain(args: &Value) -> Result<Value, ExecError> {
    let expression = arg_str(args, "expression")?.trim();
    let count = arg_i64_opt(args, "count").unwrap_or(3).clamp(1, 20) as usize;
    let fields: Vec<&str> = expression.split_whitespace().collect();
    // The cron crate wants 6/7 fields; accept standard 5-field by prepending seconds.
    let normalized = if fields.len() == 5 {
        format!("0 {}", expression)
    } else {
        expression.to_string()
    };
    let schedule = cron::Schedule::from_str(&normalized)
        .map_err(|e| ExecError::execution(format!("invalid cron expression: {}", e)))?;
    let next_runs: Vec<String> = schedule
        .upcoming(Utc)
        .take(count)
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
        .collect();
    let norm_fields: Vec<&str> = normalized.split_whitespace().collect();
    let names = ["second", "minute", "hour", "day-of-month", "month", "day-of-week", "year"];
    let description = norm_fields
        .iter()
        .zip(names.iter())
        .map(|(f, n)| format!("{}={}", n, f))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(json!({
        "next_runs": next_runs,
        "description": format!("runs when {}", description),
    }))
}
