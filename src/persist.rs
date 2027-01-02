//! Persisted recent files and resume positions (`state.tsv`).

use std::path::PathBuf;

pub(crate) const RECENT_MAX: usize = 8;
pub(crate) const RECENT_SHOWN: usize = 4;

pub(crate) fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("octoplay"));
        }
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state/octoplay"))
}

pub(crate) fn escape_field(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn unescape_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v as char);
                    i += 3;
                    continue;
                }
            }
        }
        // Re-decode the remainder as UTF-8-safe chars by stepping one char.
        let rest = &raw[i..];
        let ch = rest.chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn resume_time_in(resume: &[(String, f64)], target: &str) -> f64 {
    resume
        .iter()
        .find(|(t, _)| t == target)
        .map(|(_, secs)| *secs)
        .unwrap_or(0.0)
}

pub(crate) fn set_resume_in(resume: &mut Vec<(String, f64)>, target: &str, secs: f64) {
    if let Some(pos) = resume.iter().position(|(t, _)| t == target) {
        if secs <= 0.0 {
            resume.remove(pos);
        } else {
            resume[pos].1 = secs;
        }
    } else if secs > 0.0 {
        resume.push((target.to_string(), secs));
    }
    if resume.len() > 64 {
        let drop_n = resume.len() - 64;
        resume.drain(0..drop_n);
    }
}

pub(crate) fn parse_state_text(text: &str) -> (Vec<String>, Vec<(String, f64)>) {
    let mut recent: Vec<String> = Vec::new();
    let mut resume: Vec<(String, f64)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("recent ") {
            let target = unescape_field(rest.trim_end());
            if !target.is_empty() && !recent.contains(&target) {
                recent.push(target);
            }
        } else if let Some(rest) = line.strip_prefix("resume ") {
            let mut parts = rest.splitn(2, ' ');
            let (Some(secs), Some(path)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Ok(secs) = secs.parse::<f64>() else {
                continue;
            };
            let target = unescape_field(path.trim_end());
            if secs.is_finite() && secs > 0.0 && !target.is_empty() {
                set_resume_in(&mut resume, &target, secs);
            }
        }
    }
    recent.truncate(RECENT_MAX);
    (recent, resume)
}

pub(crate) fn serialize_state(recent: &[String], resume: &[(String, f64)]) -> String {
    let mut out = String::from("version 1\n");
    for target in recent.iter().take(RECENT_MAX) {
        out.push_str("recent ");
        out.push_str(&escape_field(target));
        out.push('\n');
    }
    for (target, secs) in resume {
        if *secs > 0.0 && secs.is_finite() {
            out.push_str(&format!("resume {secs:.3} {}\n", escape_field(target)));
        }
    }
    out
}

pub(crate) fn load_persisted_state() -> (Vec<String>, Vec<(String, f64)>) {
    let Some(dir) = state_dir() else {
        return (Vec::new(), Vec::new());
    };
    match std::fs::read_to_string(dir.join("state.tsv")) {
        Ok(text) => parse_state_text(&text),
        Err(_) => (Vec::new(), Vec::new()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_escapes_special_paths() {
        let recent = vec![
            "/home/me/Videos/My Film (2026).mkv".to_string(),
            "https://example.com/a?b=1&c=2".to_string(),
            "/tmp/tab\tnewline\npercent%.mp4".to_string(),
        ];
        let resume = vec![
            ("/home/me/Videos/My Film (2026).mkv".to_string(), 742.5),
            ("https://example.com/a?b=1&c=2".to_string(), 12.0),
        ];
        let text = serialize_state(&recent, &resume);
        let (recent2, resume2) = parse_state_text(&text);
        assert_eq!(recent, recent2);
        assert_eq!(resume, resume2);
    }

    #[test]
    fn state_parser_dedupes_and_truncates_recent() {
        let mut text = String::from("version 1\n");
        for i in 0..(RECENT_MAX + 4) {
            text.push_str(&format!("recent /tmp/file-{i}.mp4\n"));
        }
        text.push_str("recent /tmp/file-0.mp4\n");
        text.push_str("resume not-a-number /tmp/x.mp4\n");
        let (recent, resume) = parse_state_text(&text);
        assert_eq!(recent.len(), RECENT_MAX);
        assert_eq!(recent[0], "/tmp/file-0.mp4");
        assert!(resume.is_empty());
    }

    #[test]
    fn resume_entries_update_and_clear() {
        let mut resume = Vec::new();
        set_resume_in(&mut resume, "/tmp/a.mp4", 30.0);
        set_resume_in(&mut resume, "/tmp/b.mp4", 50.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 30.0);
        set_resume_in(&mut resume, "/tmp/a.mp4", 45.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 45.0);
        set_resume_in(&mut resume, "/tmp/a.mp4", 0.0);
        assert_eq!(resume_time_in(&resume, "/tmp/a.mp4"), 0.0);
        assert_eq!(resume.len(), 1);
    }
}
