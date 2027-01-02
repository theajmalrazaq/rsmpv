//! Headless preview scenes (for `--scene playing --snap preview.png` and visual tests).

use super::*;

pub(crate) fn demo_chapters() -> Vec<Chapter> {
    [
        (0.0, "Opening"),
        (420.0, "The Cyclops"),
        (1620.0, "Circe's Island"),
        (2580.0, "The Underworld"),
        (4020.0, "Sirens and Scylla"),
        (6030.0, "Calypso"),
        (8460.0, "Homecoming"),
    ]
    .into_iter()
    .map(|(time, title)| Chapter {
        time,
        title: title.to_string(),
    })
    .collect()
}

pub(crate) fn demo_tracks() -> (Vec<Track>, Vec<Track>) {
    (
        vec![Track {
            id: 1,
            label: "Original".into(),
            selected: true,
        }],
        vec![Track {
            id: 2,
            label: "English".into(),
            selected: false,
        }],
    )
}

pub(crate) fn scene_paused(s: &mut State) {
    use rune::native_surface::synthetic;
    s.preview = true;
    s.idle = false;
    s.paused = true;
    s.eof = false;
    s.buffering = false;
    s.pending_open = false;
    s.has_video = true;
    s.video_track = true;
    s.tracks_loaded = true;
    s.video_w = 1920;
    s.video_h = 1080;
    s.time = 8.0;
    s.duration = 10227.0;
    s.volume = 100.0;
    s.muted = false;
    s.speed = 1.0;
    s.loop_file = false;
    s.fit_mode = 0;
    s.quality = 0;
    s.auto_sync = false;
    s.sub_scale = 1.0;
    s.panel = Panel::None;
    s.title = "The Odyssey".into();
    s.year = "2026".into();
    let (a, subs) = demo_tracks();
    s.audio_tracks = a;
    s.sub_tracks = subs;
    s.chapters = demo_chapters();
    s.playlist = vec!["/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into()];
    s.playlist_index = 0;
    let _ = s.surface.push_bytes(synthetic(640, 360, 0), 1);
}

pub(crate) fn scene_playing(s: &mut State) {
    scene_paused(s);
    s.paused = false;
    s.time = 83.0;
    s.duration = 10227.0;
    s.volume = 72.0;
}

pub(crate) fn scene_speed(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Speed;
    s.speed = 1.0;
}

pub(crate) fn scene_audio(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Audio;
}

pub(crate) fn scene_settings(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Settings;
}

pub(crate) fn scene_chapters(s: &mut State) {
    scene_paused(s);
    s.panel = Panel::Chapters;
}

pub(crate) fn scene_playlist(s: &mut State) {
    scene_playing(s);
    s.playlist = vec![
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
        "/home/theajmalrazaq/Videos/Arrival (2016).mkv".into(),
        "https://example.com/live/stream.m3u8".into(),
        "/home/theajmalrazaq/Videos/Blade Runner 2049.mkv".into(),
    ];
    s.playlist_index = 1;
    s.shuffle_played = vec![false; s.playlist.len()];
    s.shuffle_played[1] = true;
    s.repeat_all = true;
    s.panel = Panel::Playlist;
}

pub(crate) fn scene_resume(s: &mut State) {
    scene_paused(s);
    s.time = 742.0;
    s.resume_prompt = Some(742.0);
    s.resume = vec![(
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        742.0,
    )];
}

pub(crate) fn scene_shortcuts(s: &mut State) {
    scene_playing(s);
    s.panel = Panel::Shortcuts;
}

pub(crate) fn scene_hover(s: &mut State) {
    use rune::native_surface::synthetic;
    scene_playing(s);
    s.hover_time = Some(1710.0);
    s.hover_x = 480.0;
    s.scrub_x = 98.0;
    s.scrub_y = 672.0;
    let _ = s
        .thumb_surface
        .push_bytes(synthetic(THUMB_W, THUMB_H, 1), 1);
    s.thumb_frames.store(1, Ordering::Relaxed);
}

pub(crate) fn scene_empty(s: &mut State) {
    s.preview = true;
    s.idle = true;
    s.pending_open = false;
    s.has_video = false;
    s.panel = Panel::None;
    s.recent.clear();
    s.resume.clear();
    s.playlist.clear();
    s.pending_resume = None;
    s.resume_prompt = None;
    s.shuffle = false;
    s.repeat_all = false;
    s.shuffle_played.clear();
}

pub(crate) fn scene_recent(s: &mut State) {
    scene_empty(s);
    s.recent = vec![
        "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
        "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
        "https://example.com/live/stream.m3u8".into(),
        "/home/theajmalrazaq/Videos/Arrival (2016).mkv".into(),
    ];
    s.resume = vec![
        (
            "/home/theajmalrazaq/Videos/The Odyssey (2026).mkv".into(),
            742.0,
        ),
        (
            "/home/theajmalrazaq/Videos/Interstellar (2014).mp4".into(),
            1910.0,
        ),
    ];
}

pub(crate) fn scene_loading(s: &mut State) {
    s.preview = true;
    s.idle = false;
    s.pending_open = true;
    s.has_video = false;
    s.video_track = true;
    s.tracks_loaded = false;
    s.time = 0.0;
    s.duration = 0.0;
    s.title = "The Odyssey.mkv".into();
    s.year = "2026".into();
}

pub(crate) fn scene_audioonly(s: &mut State) {
    s.preview = true;
    s.idle = false;
    s.pending_open = false;
    s.has_video = false;
    s.video_track = false;
    s.tracks_loaded = true;
    s.time = 42.0;
    s.duration = 245.0;
    s.volume = 88.0;
    s.speed = 1.0;
    s.title = "Moonlight Sonata.flac".into();
    s.audio_tracks = vec![Track {
        id: 1,
        label: "Original".into(),
        selected: true,
    }];
    s.sub_tracks = Vec::new();
}
