//! Pure formatting, media-target, chapter and panel helpers.

use crate::model::{Chapter, Panel};
use rune::SurfaceFit;
use std::path::{Path, PathBuf};

pub(crate) const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "m4v", "avi", "wmv", "flv", "ts", "m2ts", "mpg", "mpeg", "3gp",
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "aac", "aiff", "wma",
];

pub(crate) fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let total = secs.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub(crate) fn fmt_speed(v: f64) -> String {
    let mut s = format!("{v:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    format!("{s}x")
}

pub(crate) fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.to_string())
}

pub(crate) fn looks_like_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    [
        "http://", "https://", "rtsp://", "rtsps://", "rtmp://", "rtmps://", "mms://", "ftp://",
        "file://",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub(crate) fn url_display_name(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or(url);
    let no_query = no_frag.split('?').next().unwrap_or(no_frag);
    let rest = no_query
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(no_query);
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let host = parts.next().unwrap_or(rest);
    let path_name = parts.last();
    match path_name {
        Some(seg) if !seg.is_empty() => seg.to_string(),
        _ => host.to_string(),
    }
}

pub(crate) fn chapter_index_at(chapters: &[Chapter], time: f64) -> Option<usize> {
    if chapters.is_empty() {
        return None;
    }
    let mut idx = 0;
    for (i, ch) in chapters.iter().enumerate() {
        if ch.time <= time + 0.05 {
            idx = i;
        } else {
            break;
        }
    }
    Some(idx)
}

pub(crate) fn ellipsize(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Display title with a trailing media extension stripped ("Movie.mp4" → "Movie").
pub(crate) fn pretty_title(raw: &str) -> String {
    if let Some(dot) = raw.rfind('.') {
        let ext = &raw[dot + 1..];
        if MEDIA_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            let stem = raw[..dot].trim();
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    raw.to_string()
}

pub(crate) fn is_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(ext)))
        .unwrap_or(false)
}

pub(crate) fn collect_media_files(dir: &Path, out: &mut Vec<String>, depth: usize) {
    if depth > 8 || out.len() >= 2000 {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    for path in entries {
        if out.len() >= 2000 {
            break;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            let symlink = std::fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false);
            if !symlink {
                collect_media_files(&path, out, depth + 1);
            }
        } else if is_media_file(&path) {
            out.push(path.to_string_lossy().into_owned());
        }
    }
}

/// Expand dropped/CLI folders into their media files (sorted, depth-limited), keeping files and
/// URLs in the order they were given.
pub(crate) fn expand_targets(targets: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for target in targets {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            continue;
        }
        if looks_like_url(trimmed) {
            out.push(trimmed.to_string());
            continue;
        }
        let path = Path::new(trimmed);
        if path.is_dir() {
            collect_media_files(path, &mut out, 0);
        } else {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub(crate) fn target_loading_name(target: &str) -> String {
    if looks_like_url(target) {
        url_display_name(target)
    } else {
        file_name_of(target)
    }
}

pub(crate) fn target_display_name(target: &str) -> String {
    if looks_like_url(target) {
        url_display_name(target)
    } else {
        pretty_title(&file_name_of(target))
    }
}

pub(crate) fn file_ext_of(raw: &str) -> String {
    Path::new(raw)
        .extension()
        .map(|e| e.to_string_lossy().to_uppercase())
        .unwrap_or_default()
}

pub(crate) fn source_resolution(w: i64, h: i64) -> String {
    if w <= 0 || h <= 0 {
        return "—".into();
    }
    if h >= 2000 {
        "4K".into()
    } else if h >= 1000 {
        "1080p".into()
    } else if h >= 700 {
        "720p".into()
    } else if h >= 400 {
        "480p".into()
    } else {
        format!("{h}p")
    }
}

pub(crate) fn quality_label(q: u8) -> &'static str {
    match q {
        0 => "Native",
        1 => "1080p",
        2 => "720p",
        _ => "480p",
    }
}

pub(crate) fn fit_of(mode: u8) -> SurfaceFit {
    match mode {
        1 => SurfaceFit::Fill,
        2 => SurfaceFit::Stretch,
        _ => SurfaceFit::Fit,
    }
}

pub(crate) fn fit_label(mode: u8) -> &'static str {
    match mode {
        1 => "Fill",
        2 => "Stretch",
        _ => "Fit",
    }
}

pub(crate) fn toggle_panel(current: Panel, next: Panel) -> Panel {
    if current == next {
        Panel::None
    } else {
        next
    }
}

/// Target time for chapter navigation. `dir < 0` goes to the previous chapter (or restarts the
/// current one if playback is more than 2.5 s into it); `dir >= 0` goes to the next chapter.
pub(crate) fn chapter_nav_target(
    chapters: &[Chapter],
    time: f64,
    dir: i32,
    duration: f64,
) -> Option<f64> {
    if chapters.is_empty() {
        return None;
    }
    let cur = chapter_index_at(chapters, time).unwrap_or(0);
    let next = if dir < 0 {
        if cur == 0 {
            0
        } else if time - chapters[cur].time > 2.5 {
            cur
        } else {
            cur - 1
        }
    } else {
        (cur + 1).min(chapters.len() - 1)
    };
    let target = chapters[next].time;
    let max = if duration > 0.0 { duration } else { target };
    Some(target.clamp(0.0, max))
}

/// Parse CLI arguments into media targets, skipping Rune's own flags and their values.
pub(crate) fn parse_cli_args(args: &[String]) -> Vec<String> {
    let mut targets = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "--" {
            continue;
        }
        if arg.starts_with('-') {
            if matches!(
                arg.as_str(),
                "--watch-later-dir" | "--script" | "--snap" | "--tree" | "--scene"
            ) {
                i += 1;
            }
            continue;
        }
        targets.push(arg.clone());
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters() -> Vec<Chapter> {
        vec![
            Chapter {
                time: 0.0,
                title: "One".into(),
            },
            Chapter {
                time: 60.0,
                title: "Two".into(),
            },
            Chapter {
                time: 120.0,
                title: "Three".into(),
            },
        ]
    }

    #[test]
    fn chapter_index_tracks_time_and_tolerates_small_skew() {
        let ch = chapters();
        assert_eq!(chapter_index_at(&ch, -1.0), Some(0));
        assert_eq!(chapter_index_at(&ch, 0.0), Some(0));
        // A chapter is considered active up to 50 ms before its timestamp.
        assert_eq!(chapter_index_at(&ch, 59.90), Some(0));
        assert_eq!(chapter_index_at(&ch, 59.96), Some(1));
        assert_eq!(chapter_index_at(&ch, 60.0), Some(1));
        assert_eq!(chapter_index_at(&ch, 500.0), Some(2));
        assert_eq!(chapter_index_at(&[], 10.0), None);
    }

    #[test]
    fn chapter_navigation_moves_and_clamps() {
        let ch = chapters();
        assert_eq!(chapter_nav_target(&ch, 10.0, 1, 180.0), Some(60.0));
        assert_eq!(chapter_nav_target(&ch, 70.0, 1, 180.0), Some(120.0));
        assert_eq!(chapter_nav_target(&ch, 150.0, 1, 180.0), Some(120.0));
        // Less than 2.5 s into a chapter, back jumps to the previous chapter.
        assert_eq!(chapter_nav_target(&ch, 61.0, -1, 180.0), Some(0.0));
        // More than 2.5 s in, back restarts the current chapter.
        assert_eq!(chapter_nav_target(&ch, 63.0, -1, 180.0), Some(60.0));
        assert_eq!(chapter_nav_target(&ch, 5.0, -1, 180.0), Some(0.0));
        assert_eq!(chapter_nav_target(&ch, 150.0, 1, 90.0), Some(90.0));
        assert_eq!(chapter_nav_target(&[], 10.0, 1, 180.0), None);
    }

    #[test]
    fn expand_targets_walks_folders_and_keeps_urls() {
        let base = std::env::temp_dir().join(format!("octoplay-expand-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let nested = base.join("Season 1");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(base.join("b.mp4"), b"x").unwrap();
        std::fs::write(base.join("a.MKV"), b"x").unwrap();
        std::fs::write(base.join("notes.txt"), b"x").unwrap();
        std::fs::write(nested.join("c.webm"), b"x").unwrap();
        std::fs::write(base.join(".hidden.mp4"), b"x").unwrap();
        let out = expand_targets(vec![
            base.to_string_lossy().into_owned(),
            "https://example.com/live.m3u8".into(),
            "/tmp/single.flac".into(),
        ]);
        let names: Vec<String> = out
            .iter()
            .map(|t| {
                if t.starts_with("http") || !Path::new(t).exists() {
                    t.clone()
                } else {
                    Path::new(t)
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                }
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "a.MKV",
                "b.mp4",
                "c.webm",
                "https://example.com/live.m3u8",
                "/tmp/single.flac"
            ]
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cli_targets_parse_multiple_and_skip_flag_values() {
        let args = vec![
            "--watch-later-dir".to_string(),
            "/tmp/wl".to_string(),
            "/tmp/a.mp4".to_string(),
            "https://example.com/b.m3u8".to_string(),
        ];
        assert_eq!(
            parse_cli_args(&args),
            vec![
                "/tmp/a.mp4".to_string(),
                "https://example.com/b.m3u8".to_string()
            ]
        );
    }
}
