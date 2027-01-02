//! Local wall-clock formatting with the libc unsafe call kept in one small safe wrapper.

/// Local wall-clock time `remaining` seconds from now, e.g. "Ends at 12:27 AM".
pub(crate) fn ends_at(remaining: f64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let t = (now + remaining.max(0.0).round() as i64) as libc::time_t;
    let Some((h, m)) = local_hour_min(t) else {
        return String::new();
    };
    let ampm = if h < 12 { "AM" } else { "PM" };
    let h12 = match h % 12 {
        0 => 12,
        v => v,
    };
    format!("Ends at {h12}:{m:02} {ampm}")
}

fn local_hour_min(t: libc::time_t) -> Option<(i32, i32)> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if !ok {
        return None;
    }
    Some((tm.tm_hour, tm.tm_min))
}
