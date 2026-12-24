//! When something happened, as the writer reads it.

use chrono::{DateTime, Local, Utc};
use web_time::{Duration, SystemTime, UNIX_EPOCH};

/// A time from the clock (or a file), in the writer's time zone. chrono
/// converts only `std`'s, which the browser's clock isn't.
pub fn local(time: SystemTime) -> DateTime<Local> {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    DateTime::from_timestamp(since.as_secs() as i64, since.subsec_nanos())
        .unwrap_or_default()
        .with_timezone(&Local)
}

/// A chrono time as the clock's.
pub fn system(time: DateTime<Utc>) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(time.timestamp_millis().max(0) as u64)
}

/// When, as a person says it: "40 min ago", "yesterday", "Monday", "Dec 9".
/// `std`'s clock on the desktop, the browser's in the web build.
pub fn when(time: web_time::SystemTime) -> String {
    let then = local(time);
    let now = Local::now();
    let minutes = (now - then).num_minutes();
    let days = (now.date_naive() - then.date_naive()).num_days();
    match () {
        _ if minutes < 1 => "just now".into(),
        _ if minutes < 60 => format!("{minutes} min ago"),
        _ if days == 0 && minutes < 120 => "an hour ago".into(),
        _ if days == 0 => format!("{} hours ago", minutes / 60),
        _ if days == 1 => "yesterday".into(),
        _ if days < 7 => then.format("%A").to_string(),
        _ if then.format("%Y").to_string() == now.format("%Y").to_string() => {
            then.format("%b %-d").to_string()
        }
        _ => then.format("%b %-d, %Y").to_string(),
    }
}
