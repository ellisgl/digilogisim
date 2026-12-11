//! Simulation time: an integer count of picoseconds.
//!
//! A `u64` of picoseconds covers about 213 days of simulated time with no
//! floating-point drift.

use std::fmt;

/// Simulation time in picoseconds.
pub type Time = u64;

pub const PS: Time = 1;
pub const NS: Time = 1_000;
pub const US: Time = 1_000_000;
pub const MS: Time = 1_000_000_000;
pub const SEC: Time = 1_000_000_000_000;

/// Error from [`parse_time`] or [`parse_frequency`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {what} {text:?}: {reason}")]
pub struct ParseTimeError {
    what: &'static str,
    text: String,
    reason: &'static str,
}

/// Splits `"1.5ns"` into the exact rational `15 / 10` and the unit `"ns"`.
fn split_number(text: &str, what: &'static str) -> Result<(u128, u128, String), ParseTimeError> {
    let err = |reason| ParseTimeError { what, text: text.to_string(), reason };
    let t = text.trim();
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_')).unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let num: String = num.chars().filter(|&c| c != '_').collect();
    if num.is_empty() {
        return Err(err("missing number"));
    }
    let (int, frac) = num.split_once('.').unwrap_or((&num, ""));
    if frac.contains('.') || (int.is_empty() && frac.is_empty()) {
        return Err(err("malformed number"));
    }
    let digits = format!("{int}{frac}");
    let numer: u128 = digits.parse().map_err(|_| err("number too large"))?;
    let denom = 10u128.checked_pow(frac.len() as u32).ok_or(err("too many decimals"))?;
    Ok((numer, denom, unit.trim().to_string()))
}

/// Parses a time such as `10ns`, `1.5us`, `250ps`, `2ms` or `1s`. A bare
/// integer is picoseconds.
pub fn parse_time(text: &str) -> Result<Time, ParseTimeError> {
    let err = |reason| ParseTimeError { what: "time", text: text.to_string(), reason };
    let (numer, denom, unit) = split_number(text, "time")?;
    let scale = match unit.as_str() {
        "" | "ps" => PS,
        "ns" => NS,
        "us" | "µs" => US,
        "ms" => MS,
        "s" => SEC,
        _ => return Err(err("unknown unit (expected ps, ns, us, ms or s)")),
    } as u128;
    let total = numer.checked_mul(scale).ok_or(err("out of range"))?;
    if total % denom != 0 {
        return Err(err("finer than 1ps resolution"));
    }
    Time::try_from(total / denom).map_err(|_| err("out of range"))
}

/// Parses a frequency such as `1MHz`, `32.768kHz` or `60Hz`, and returns
/// the period, rounded to the nearest picosecond.
pub fn parse_frequency(text: &str) -> Result<Time, ParseTimeError> {
    let err = |reason| ParseTimeError { what: "frequency", text: text.to_string(), reason };
    let (numer, denom, unit) = split_number(text, "frequency")?;
    let scale: u128 = match unit.to_ascii_lowercase().as_str() {
        "hz" => 1,
        "khz" => 1_000,
        "mhz" => 1_000_000,
        "ghz" => 1_000_000_000,
        _ => return Err(err("unknown unit (expected Hz, kHz, MHz or GHz)")),
    };
    // period_ps = 1e12 / (numer / denom * scale) = 1e12 * denom / (numer * scale)
    let hz_scaled = numer.checked_mul(scale).ok_or(err("out of range"))?;
    if hz_scaled == 0 {
        return Err(err("must be greater than zero"));
    }
    let top = (SEC as u128).checked_mul(denom).ok_or(err("out of range"))?;
    let period = (top + hz_scaled / 2) / hz_scaled;
    if period == 0 {
        return Err(err("period shorter than 1ps"));
    }
    Time::try_from(period).map_err(|_| err("out of range"))
}

/// Formats a time with the largest unit that keeps it at least 1, for
/// example `10ns`, `1.5us`, `250ps`.
pub fn format_time(t: Time) -> String {
    FormatTime(t).to_string()
}

/// Display adapter for [`Time`].
pub struct FormatTime(pub Time);

impl fmt::Display for FormatTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.0;
        let (unit, name) = [(SEC, "s"), (MS, "ms"), (US, "us"), (NS, "ns")]
            .into_iter()
            .find(|&(u, _)| t >= u)
            .unwrap_or((PS, "ps"));
        let whole = t / unit;
        let rem = t % unit;
        if rem == 0 {
            return write!(f, "{whole}{name}");
        }
        let decimals = unit.ilog10() as usize;
        let frac = format!("{rem:0decimals$}");
        write!(f, "{whole}.{}{name}", frac.trim_end_matches('0'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_times() {
        assert_eq!(parse_time("10ns"), Ok(10 * NS));
        assert_eq!(parse_time("1.5us"), Ok(1_500 * NS));
        assert_eq!(parse_time(" 250 ps "), Ok(250));
        assert_eq!(parse_time("42"), Ok(42));
        assert_eq!(parse_time("1_000ns"), Ok(US));
        assert_eq!(parse_time("2s"), Ok(2 * SEC));
        assert!(parse_time("0.5ps").is_err());
        assert!(parse_time("10 furlongs").is_err());
        assert!(parse_time("ns").is_err());
        assert!(parse_time("1.2.3ns").is_err());
    }

    #[test]
    fn parse_frequencies() {
        assert_eq!(parse_frequency("1MHz"), Ok(US));
        assert_eq!(parse_frequency("1mhz"), Ok(US));
        assert_eq!(parse_frequency("25MHz"), Ok(40 * NS));
        assert_eq!(parse_frequency("60Hz"), Ok(16_666_666_667));
        assert_eq!(parse_frequency("32.768kHz"), Ok(30_517_578));
        assert!(parse_frequency("0Hz").is_err());
    }

    #[test]
    fn format_times() {
        assert_eq!(format_time(0), "0ps");
        assert_eq!(format_time(250), "250ps");
        assert_eq!(format_time(10 * NS), "10ns");
        assert_eq!(format_time(1_500 * NS), "1.5us");
        assert_eq!(format_time(1_234), "1.234ns");
        assert_eq!(format_time(2 * SEC + 5 * MS), "2.005s");
    }
}
