//! Terminal styling, sizes and dates, with no external dependencies.

use std::io::IsTerminal;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

static COLOR: OnceLock<bool> = OnceLock::new();

/// Enable or disable colored output for the rest of the process.
/// Respects $NO_COLOR and only enables color on terminals.
pub fn init_color(force_off: bool) {
    let enabled = !force_off
        && std::env::var_os("NO_COLOR").is_none()
        && std::io::stderr().is_terminal()
        && std::io::stdout().is_terminal();
    let _ = COLOR.set(enabled);
}

fn on() -> bool {
    *COLOR.get().unwrap_or(&false)
}

fn wrap(code: &str, s: &str) -> String {
    if on() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn bold(s: &str) -> String {
    wrap("1", s)
}
pub fn dim(s: &str) -> String {
    wrap("2", s)
}
pub fn green(s: &str) -> String {
    wrap("32", s)
}
pub fn yellow(s: &str) -> String {
    wrap("33", s)
}
pub fn red(s: &str) -> String {
    wrap("31", s)
}
pub fn cyan(s: &str) -> String {
    wrap("36", s)
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Human-readable byte count, binary units.
pub fn human_bytes(n: u64) -> String {
    const KIB: f64 = 1024.0;
    let v = n as f64;
    let (size, unit) = if v >= KIB * KIB * KIB * KIB {
        (v / (KIB * KIB * KIB * KIB), "TiB")
    } else if v >= KIB * KIB * KIB {
        (v / (KIB * KIB * KIB), "GiB")
    } else if v >= KIB * KIB {
        (v / (KIB * KIB), "MiB")
    } else if v >= KIB {
        (v / KIB, "KiB")
    } else {
        (v, "B")
    };
    if unit == "B" {
        format!("{n} B")
    } else {
        format!("{size:.1} {unit}")
    }
}

/// Format a unix timestamp (seconds) as YYYY-MM-DD (UTC).
pub fn format_date(unix: u64) -> String {
    let days = (unix / 86400) as i64;
    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Shell-quote a whole argv vector for display purposes.
pub fn quote_join(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty()
                || a.chars()
                    .any(|c| matches!(c, ' ' | '\t' | '\n' | '\'' | '"' | '\\' | '$' | '`' | ':' |
                        '(' | ')' | '[' | ']' | '{' | '}' | '*' | '?' | '|' | '&' | ';' | '<' | '>' | '#'))
            {
                format!("'{}'", a.replace('\'', "'\\''"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }

    #[test]
    fn dates() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(86_400 * 51 + 12_345), "1970-02-21");
        assert_eq!(format_date(1_767_225_600), "2026-01-01");
    }

    #[test]
    fn quoting() {
        let args = vec!["systemd-nspawn".into(), "--bind=a b:/root".into()];
        assert_eq!(quote_join(&args), "systemd-nspawn '--bind=a b:/root'");
    }
}
