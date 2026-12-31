//! Number formatting shared by messages and the window.

/// Up to one decimal, without a trailing ".0".
pub fn short(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_string).unwrap_or(text)
}

/// A byte count the way NovaDroid shows it (decimal units).
pub fn size(bytes: i64) -> String {
    let value = bytes as f64;
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", value / 1e9)
    } else if bytes >= 1_000_000 {
        format!("{:.1} MB", value / 1e6)
    } else if bytes >= 1_000 {
        format!("{:.0} KB", value / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// Date and time with seven decimals and offset, for example "2026-12-31T08:02:54.1234567+05:30".
pub fn iso(time: chrono::DateTime<chrono::FixedOffset>) -> String {
    use chrono::Timelike as _;
    format!("{}.{:07}{}", time.format("%Y-%m-%dT%H:%M:%S"), time.nanosecond() / 100, time.format("%:z"))
}
