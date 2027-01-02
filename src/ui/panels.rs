//! Popover panels: speed, audio/subtitles, chapters, playlist, settings and shortcuts.

use super::*;

#[derive(Clone, Copy)]
pub(crate) enum PanelAnchor {
    Top,
    Bottom,
}

pub(crate) fn panel_shell(key: &str, width: f32, anchor: PanelAnchor) -> El {
    let shell = col()
        .key(key)
        .w(width)
        .gap(6.0)
        .px(18.0)
        .pt(14.0)
        .pb(14.0)
        .radius(PANEL_RADIUS)
        .fill(glass())
        .border(1.0, white(0.10))
        .shadow(14.0, 30.0, black(0.48))
        .on_press(|_s: &mut State| {});
    match anchor {
        PanelAnchor::Top => shell.pin(None, Some(PANEL_TOP), Some(PANEL_RIGHT), None),
        PanelAnchor::Bottom => shell.pin(None, None, Some(PANEL_RIGHT), Some(PANEL_BOTTOM)),
    }
}

pub(crate) fn close_btn() -> El {
    el().key("panel-close")
        .role("button")
        .label("Close panel")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(30.0, 30.0)
        .center()
        .radius(15.0)
        .fill(white(0.10))
        .hover(white(0.18))
        .press(white(0.26))
        .child(icon(&icons::X, 15.0).color(Color::WHITE))
        .on_press(|s: &mut State| s.panel = Panel::None)
}

pub(crate) fn panel_header(title: &'static str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .child(text(title).font(PANEL_TITLE).color(Color::WHITE).grow(1.0))
        .child(close_btn())
}

pub(crate) fn speed_panel(s: &State) -> El {
    let current = s.speed;
    let mut seg = row()
        .key("speed-seg")
        .w_full()
        .items_center()
        .gap(2.0)
        .padding(4.0)
        .radius(999.0)
        .fill(white(0.08));

    for &v in SPEEDS.iter() {
        let selected = (current - v).abs() < 0.005;
        let label = fmt_speed(v);
        let b = el()
            .key(format!("speed-opt-{v}"))
            .role("button")
            .label(format!("{} speed", fmt_speed(v)))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .grow(1.0)
            .h(32.0)
            .center()
            .radius(999.0)
            .fill(if selected {
                Color::WHITE
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.92) } else { white(0.10) })
            .press(if selected { white(0.82) } else { white(0.18) })
            .child(
                text(label)
                    .font(ROW_LABEL)
                    .color(if selected { DARK_INK } else { white(0.86) }),
            )
            .on_press(move |s: &mut State| s.set_speed(v));
        seg = seg.child(b);
    }

    let caption = if (current - 1.0).abs() < 0.005 {
        "Normal speed"
    } else if current < 1.0 {
        "Slower than normal"
    } else {
        "Faster than normal"
    };

    panel_shell("speed-panel", PANEL_W_SPEED, PanelAnchor::Bottom)
        .child(panel_header("Playback speed"))
        .child(
            col()
                .w_full()
                .items_center()
                .gap(2.0)
                .pt(6.0)
                .pb(4.0)
                .child(
                    text(fmt_speed(current))
                        .font(BIG_NUMBER)
                        .color(Color::WHITE),
                )
                .child(text(caption).font(BODY_S).color(white(0.6))),
        )
        .child(seg)
}

pub(crate) fn toggle_switch(on: bool, accent: Color) -> El {
    let knob = el()
        .size(15.0, 15.0)
        .radius(7.5)
        .fill(if on { DARK_INK } else { Color::WHITE })
        .shadow(0.0, 3.0, black(0.35));
    let mut tr = row()
        .size(38.0, 22.0)
        .radius(11.0)
        .px(3.5)
        .items_center()
        .fill(if on { accent } else { white(0.14) });
    tr = if on {
        tr.justify_end()
    } else {
        tr.justify_start()
    };
    tr.child(knob)
}

pub(crate) fn section_label(glyph: &'static Icon, title: &'static str) -> El {
    row()
        .w_full()
        .items_center()
        .gap(7.0)
        .px(2.0)
        .child(icon(glyph, 15.0).color(white(0.85)))
        .child(text(title).font(META).color(white(0.85)))
}

pub(crate) fn track_row(key: String, label: String, selected: bool, pick: Option<Pick>) -> El {
    let mut r = row()
        .key(key)
        .role("button")
        .label(label.clone())
        .checked(selected)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(11.0)
        .py(9.0)
        .radius(12.0)
        .fill(if selected {
            white(0.11)
        } else {
            Color::TRANSPARENT
        })
        .hover(if selected { white(0.14) } else { white(0.07) })
        .press(white(0.16))
        .child(
            text(label)
                .font(ROW_LABEL)
                .color(if selected { Color::WHITE } else { white(0.82) })
                .grow(1.0),
        );
    if selected {
        r = r.child(
            el().size(22.0, 22.0)
                .radius(11.0)
                .fill(Color::WHITE)
                .center()
                .child(icon(&icons::CHECK, 13.0).color(DARK_INK)),
        );
    } else {
        r = r.child(el().size(22.0, 22.0));
    }
    if let Some(p) = pick {
        r = r.on_press(move |s: &mut State| match p {
            Pick::Audio(id) => s.select_audio(id),
            Pick::Sub(id) => s.select_sub(id),
        });
    }
    r
}

pub(crate) fn sub_action_row(
    key: &'static str,
    glyph: &'static Icon,
    title: &'static str,
    caption: &'static str,
    detail: String,
    a11y: &'static str,
) -> El {
    let mut txt = col().gap(1.0).grow(1.0).child(
        text(title)
            .font(if caption.is_empty() { BODY_M } else { BODY_S })
            .color(Color::WHITE),
    );
    if !caption.is_empty() {
        txt = txt.child(text(caption).font(TINY).color(white(0.5)));
    }
    let mut r = row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(9.0)
        .px(9.0)
        .py(8.0)
        .radius(10.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.07))
        .press(white(0.12))
        .child(icon(glyph, 16.0).color(white(0.85)))
        .child(txt);
    if !detail.is_empty() {
        r = r.child(text(detail).font(BODY_S).color(white(0.52)));
    }
    r
}

pub(crate) fn audio_panel(s: &State, accent: Color) -> El {
    let mut audio_list = col().key("audio-list").w_full().gap(4.0);
    if s.audio_tracks.is_empty() {
        audio_list = audio_list.child(track_row(
            "track-audio-default".into(),
            "Original".into(),
            true,
            None,
        ));
    } else {
        for (i, tr) in s.audio_tracks.iter().enumerate() {
            audio_list = audio_list.child(track_row(
                format!("track-audio-{i}"),
                tr.label.clone(),
                tr.selected,
                Some(Pick::Audio(tr.id)),
            ));
        }
    }

    let sub_selected = s.sub_tracks.iter().any(|t| t.selected);
    let mut sub_list = col().key("sub-list").w_full().gap(4.0);
    for (i, tr) in s.sub_tracks.iter().enumerate() {
        sub_list = sub_list.child(track_row(
            format!("track-sub-{i}"),
            tr.label.clone(),
            tr.selected,
            Some(Pick::Sub(Some(tr.id))),
        ));
    }
    sub_list = sub_list.child(track_row(
        "track-sub-off".into(),
        "Off".into(),
        !sub_selected,
        Some(Pick::Sub(None)),
    ));

    let auto_hint = if sub_selected {
        "Keep subtitles in sync with playback."
    } else {
        "Select a subtitle track first."
    };
    let auto_row = row()
        .key("auto-sync")
        .role("button")
        .label("Auto-sync subtitles")
        .checked(s.auto_sync)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(8.0)
        .px(11.0)
        .py(9.0)
        .radius(12.0)
        .fill(white(0.07))
        .hover(white(0.10))
        .press(white(0.14))
        .child(
            col()
                .gap(1.0)
                .grow(1.0)
                .child(text("Auto-sync").font(ROW_LABEL).color(Color::WHITE))
                .child(text(auto_hint).font(TINY).color(white(0.5))),
        )
        .child(toggle_switch(s.auto_sync, accent))
        .on_press(|s: &mut State| s.toggle_auto_sync());

    let left = col()
        .key("audio-col")
        .grow(1.0)
        .gap(8.0)
        .child(section_label(&icons::AUDIO_LINES, "Audio"))
        .child(audio_list);

    let style_row = sub_action_row(
        "sub-style",
        &icons::TYPE_ICON,
        "Style and timing",
        "",
        format!("{:.0}%", s.sub_scale * 100.0),
        "Subtitle style and timing",
    )
    .on_press(|s: &mut State| s.cycle_sub_scale());

    let upload_row = sub_action_row(
        "sub-upload",
        &icons::UPLOAD,
        "Upload a file",
        ".srt, .vtt or .ass",
        String::new(),
        "Load a subtitle file",
    )
    .on_press(|_s: &mut State, tx: &mut Tx| open_subtitle_dialog(tx));

    let subs_note = if s.sub_tracks.is_empty() {
        "No subtitle tracks found"
    } else {
        "Choose a track or load a file"
    };

    let right = col()
        .key("subs-col")
        .grow(1.0)
        .gap(8.0)
        .child(section_label(&icons::CAPTIONS, "Subtitles"))
        .child(auto_row)
        .child(sub_list)
        .child(
            row()
                .key("subs-note")
                .w_full()
                .items_center()
                .gap(6.0)
                .px(4.0)
                .py(2.0)
                .child(icon(&icons::LOADER, 13.0).color(white(0.45)))
                .child(text(subs_note).font(TINY).color(white(0.45))),
        )
        .child(el().key("subs-divider").w_full().h(1.0).fill(white(0.08)))
        .child(style_row)
        .child(upload_row);

    panel_shell("audio-panel", PANEL_W_AUDIO, PanelAnchor::Bottom)
        .child(panel_header("Audio and subtitles"))
        .child(
            row()
                .key("audio-cols")
                .w_full()
                .items_start()
                .gap(16.0)
                .child(left)
                .child(right),
        )
}

pub(crate) fn menu_row(
    key: &str,
    glyph: &'static Icon,
    label: &'static str,
    detail: String,
    a11y: &'static str,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(12.0)
        .px(10.0)
        .py(7.0)
        .radius(12.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.07))
        .press(white(0.12))
        .child(icon(glyph, 18.0).color(white(0.88)))
        .child(text(label).font(ROW_LABEL).color(Color::WHITE).grow(1.0))
        .child(text(detail).font(BODY_S).color(white(0.52)))
        .child(icon(&icons::CHEVRON_RIGHT, 15.0).color(white(0.36)))
}

pub(crate) fn settings_panel(s: &State, accent: Color, fullscreen: bool) -> El {
    let audio_detail = s
        .audio_tracks
        .iter()
        .find(|t| t.selected)
        .map(|t| t.label.clone())
        .unwrap_or_else(|| "Original".into());
    let sub_detail = s
        .sub_tracks
        .iter()
        .find(|t| t.selected)
        .map(|t| t.label.clone())
        .unwrap_or_else(|| "Off".into());
    let res = source_resolution(s.video_w, s.video_h);
    let raw_title = pretty_title(&s.title);
    let title = if s.idle || raw_title.is_empty() {
        "No media".to_string()
    } else {
        ellipsize(&raw_title, 24)
    };
    let renderer = mode_label(s.render_mode.load(Ordering::Relaxed));
    let renderer_line = if s.preview {
        "mpv".to_string()
    } else if s.idle {
        format!("mpv · {renderer}")
    } else {
        format!("mpv · {res} · {renderer}")
    };

    let profile = row()
        .key("profile")
        .role("button")
        .label("Open a different file")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .w_full()
        .items_center()
        .gap(11.0)
        .padding(7.0)
        .radius(15.0)
        .fill(white(0.05))
        .hover(white(0.09))
        .press(white(0.13))
        .border(1.0, white(0.06))
        .child(
            el().size(44.0, 44.0)
                .radius(11.0)
                .fill(Color::srgb(0x0c1420))
                .radial_gradient(
                    [0.28, 0.22],
                    44.0,
                    [
                        (0.0, accent.alpha(0.95)),
                        (0.55, brand_deep().alpha(0.9)),
                        (1.0, Color::srgb(0x070a12).alpha(0.0)),
                    ],
                )
                .center()
                .child(icon(&icons::FILM, 20.0).color(white(0.92))),
        )
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(text(title).font(ROW_LABEL).color(Color::WHITE))
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .child(icon(&icons::LAYERS, 12.0).color(white(0.5)))
                        .child(text(renderer_line).font(TINY).color(white(0.52))),
                ),
        )
        .child(icon(&icons::CHEVRON_RIGHT, 16.0).color(white(0.4)))
        .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx));

    let quality = menu_row(
        "set-quality",
        &icons::MONITOR,
        "Quality",
        quality_label(s.quality).to_string(),
        "Render quality",
    )
    .on_press(|s: &mut State| s.cycle_quality());

    let audio = menu_row(
        "set-audio",
        &icons::CAPTIONS,
        "Audio and subtitles",
        format!("{audio_detail} · {sub_detail}"),
        "Audio and subtitles",
    )
    .on_press(|s: &mut State| s.panel = Panel::Audio);

    let speed = menu_row(
        "set-speed",
        &icons::GAUGE,
        "Playback speed",
        fmt_speed(s.speed),
        "Playback speed",
    )
    .on_press(|s: &mut State| s.panel = Panel::Speed);

    let picture = menu_row(
        "set-picture",
        &icons::IMAGE,
        "Picture",
        fit_label(s.fit_mode).to_string(),
        "Picture fit mode",
    )
    .on_press(|s: &mut State| s.cycle_fit());

    let sound_detail = if s.muted {
        "Muted".to_string()
    } else {
        format!("{:.0}%", s.volume)
    };
    let sound = menu_row(
        "set-sound",
        &icons::VOLUME_2,
        "Sound",
        sound_detail,
        "Sound volume and mute",
    )
    .on_press(|s: &mut State| s.toggle_mute());

    let playback = menu_row(
        "set-playback",
        &icons::CLOCK,
        "Playback",
        if s.loop_file { "Loop on" } else { "Loop off" }.to_string(),
        "Loop playback",
    )
    .on_press(|s: &mut State| s.toggle_loop());

    let window = menu_row(
        "set-window",
        if fullscreen {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        "Window",
        if fullscreen { "Fullscreen" } else { "Windowed" }.to_string(),
        "Toggle fullscreen",
    )
    .on_press(|_s: &mut State, tx: &mut Tx| tx.toggle_full_screen());

    let open = menu_row(
        "set-open",
        &icons::FOLDER_OPEN,
        "Open media",
        "Browse".to_string(),
        "Open a media file",
    )
    .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx));

    panel_shell("settings-panel", PANEL_W_SETTINGS, PanelAnchor::Bottom)
        .child(panel_header("Settings"))
        .child(profile)
        .child(quality)
        .child(audio)
        .child(speed)
        .child(
            el().key("settings-divider")
                .w_full()
                .h(1.0)
                .fill(white(0.08)),
        )
        .child(picture)
        .child(sound)
        .child(playback)
        .child(window)
        .child(open)
}

pub(crate) fn chapters_panel(s: &State, accent: Color) -> El {
    let current = chapter_index_at(&s.chapters, s.time);
    let mut list = col().key("chapter-list").w_full().gap(3.0);
    for (i, ch) in s.chapters.iter().enumerate() {
        let selected = current == Some(i);
        let row = row()
            .key(format!("chapter-{i}"))
            .role("button")
            .label(format!("Chapter {}: {}", i + 1, ch.title))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .items_center()
            .gap(10.0)
            .px(10.0)
            .py(8.0)
            .radius(11.0)
            .fill(if selected {
                white(0.12)
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.15) } else { white(0.07) })
            .press(white(0.16))
            .child(
                text(format!("{:02}", i + 1))
                    .w(22.0)
                    .font(TINY)
                    .color(if selected { accent } else { white(0.45) }),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(
                        text(ellipsize(ch.title.trim(), 32))
                            .font(ROW_LABEL)
                            .color(if selected { Color::WHITE } else { white(0.84) }),
                    )
                    .child(text(fmt_time(ch.time)).font(TINY).color(white(0.45))),
            );
        let row = if selected {
            row.child(icon(&icons::CHECK, 14.0).color(accent))
        } else {
            row
        };
        let row = row.on_press(move |s: &mut State| {
            if let Some(ch) = s.chapters.get(i) {
                let t = ch.time;
                s.seek(t, false);
                s.time = t;
                s.eof = false;
            }
        });
        list = list.child(row);
    }
    let list_h = (s.chapters.len() as f32 * 50.0).clamp(64.0, 300.0);
    panel_shell("chapters-panel", PANEL_W_CHAPTERS, PanelAnchor::Bottom)
        .child(panel_header("Chapters"))
        .child(
            text(format!(
                "{} chapters · click to jump · PageUp / PageDown",
                s.chapters.len()
            ))
            .font(TINY)
            .color(white(0.52)),
        )
        .child(
            col()
                .key("chapters-scroll")
                .w_full()
                .h(list_h)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

pub(crate) fn playlist_toggle(
    key: &str,
    glyph: &'static Icon,
    caption: &'static str,
    a11y: &'static str,
    active: bool,
    accent: Color,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .checked(active)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(7.0)
        .px(11.0)
        .py(7.0)
        .radius(10.0)
        .fill(if active {
            accent.alpha(0.18)
        } else {
            white(0.06)
        })
        .border(
            1.0,
            if active {
                accent.alpha(0.55)
            } else {
                white(0.10)
            },
        )
        .hover(if active {
            accent.alpha(0.26)
        } else {
            white(0.12)
        })
        .press(white(0.18))
        .child(icon(glyph, 14.0).color(if active { accent } else { white(0.78) }))
        .child(
            text(caption)
                .font(TINY)
                .color(if active { Color::WHITE } else { white(0.72) }),
        )
}

pub(crate) fn playlist_panel(s: &State, accent: Color) -> El {
    let mut list = col().key("playlist-list").w_full().gap(3.0);
    if s.playlist.is_empty() {
        list = list.child(
            text("The queue is empty. Open files or drop several videos to build a playlist.")
                .font(BODY_S)
                .color(white(0.55))
                .wrap(),
        );
    }
    for (i, target) in s.playlist.iter().enumerate() {
        let selected = i == s.playlist_index;
        let title = target_display_name(target);
        let detail = if looks_like_url(target) {
            "Stream".to_string()
        } else {
            let ext = file_ext_of(target);
            if ext.is_empty() {
                "Media".to_string()
            } else {
                ext
            }
        };
        let row = row()
            .key(format!("playlist-{i}"))
            .role("button")
            .label(format!("Playlist item {}: {}", i + 1, title))
            .checked(selected)
            .focusable(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .items_center()
            .gap(10.0)
            .px(10.0)
            .py(8.0)
            .radius(11.0)
            .fill(if selected {
                white(0.12)
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { white(0.15) } else { white(0.07) })
            .press(white(0.16))
            .child(
                text(format!("{:02}", i + 1))
                    .w(22.0)
                    .font(TINY)
                    .color(if selected { accent } else { white(0.45) }),
            )
            .child(
                col()
                    .gap(1.0)
                    .grow(1.0)
                    .child(
                        text(ellipsize(&title, 36))
                            .font(ROW_LABEL)
                            .color(if selected { Color::WHITE } else { white(0.84) }),
                    )
                    .child(text(detail).font(TINY).color(white(0.45))),
            );
        let row = if selected {
            row.child(icon(&icons::PLAY_SOLID, 12.0).color(accent))
        } else {
            row
        };
        let row = row.on_press(move |s: &mut State| s.play_playlist_index(i));
        list = list.child(row);
    }
    let list_h = (s.playlist.len() as f32 * 52.0).clamp(64.0, 320.0);
    let position = if s.playlist.is_empty() {
        "0 items".to_string()
    } else {
        format!(
            "{} items · playing {} of {}",
            s.playlist.len(),
            s.playlist_index + 1,
            s.playlist.len()
        )
    };
    panel_shell("playlist-panel", PANEL_W_PLAYLIST, PanelAnchor::Top)
        .child(panel_header("Playlist"))
        .child(
            text(format!("{position} · click to play · N next · B previous"))
                .font(TINY)
                .color(white(0.52)),
        )
        .child(
            row()
                .key("playlist-modes")
                .w_full()
                .items_center()
                .gap(8.0)
                .child(
                    playlist_toggle(
                        "playlist-shuffle",
                        &icons::SHUFFLE,
                        "Shuffle",
                        "Shuffle playlist (X)",
                        s.shuffle,
                        accent,
                    )
                    .on_press(|s: &mut State| s.toggle_shuffle()),
                )
                .child(
                    playlist_toggle(
                        "playlist-repeat",
                        &icons::REPEAT,
                        "Repeat",
                        "Repeat playlist (R)",
                        s.repeat_all,
                        accent,
                    )
                    .on_press(|s: &mut State| s.toggle_repeat_all()),
                ),
        )
        .child(
            col()
                .key("playlist-scroll")
                .w_full()
                .h(list_h)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

pub(crate) fn shortcut_row(keys: &[&'static str], label: &'static str) -> El {
    let mut keys_row = row().items_center().gap(4.0);
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            keys_row = keys_row.child(text("/").font(TINY).color(white(0.28)));
        }
        keys_row = keys_row.child(keycap(key));
    }
    row()
        .w_full()
        .items_center()
        .gap(8.0)
        .py(3.0)
        .child(keys_row.w(112.0))
        .child(text(label).font(BODY_S).color(white(0.80)).grow(1.0))
}

pub(crate) fn shortcuts_panel(accent: Color) -> El {
    let left = col()
        .key("shortcuts-playback")
        .grow(1.0)
        .gap(2.0)
        .child(section_label(&icons::PLAY_SOLID, "Playback"))
        .child(shortcut_row(&["Space"], "Play / pause"))
        .child(shortcut_row(&["←", "→"], "Seek ∓10 seconds"))
        .child(shortcut_row(&["↑", "↓"], "Volume ±5%"))
        .child(shortcut_row(&["<", ">"], "Speed down / up"))
        .child(shortcut_row(&["S"], "Cycle playback speed"))
        .child(shortcut_row(&["M"], "Mute / unmute"))
        .child(shortcut_row(&["L"], "Toggle loop"))
        .child(shortcut_row(&["N", "B"], "Next / previous in playlist"))
        .child(shortcut_row(&["R", "X"], "Repeat / shuffle playlist"))
        .child(shortcut_row(&["0"], "Jump to start"))
        .child(shortcut_row(&[",", "."], "Previous / next frame"))
        .child(shortcut_row(&["PgUp", "PgDn"], "Previous / next chapter"));

    let right = col()
        .key("shortcuts-media")
        .grow(1.0)
        .gap(2.0)
        .child(section_label(&icons::KEYBOARD, "Interface & media"))
        .child(shortcut_row(&["C"], "Audio & subtitles"))
        .child(shortcut_row(&["F"], "Toggle fullscreen"))
        .child(shortcut_row(&["?"], "Keyboard shortcuts"))
        .child(shortcut_row(&["Esc"], "Close panel / fullscreen"))
        .child(shortcut_row(&["O", "Ctrl+O"], "Open media file"))
        .child(shortcut_row(&["U", "Ctrl+U"], "Paste streaming link"))
        .child(shortcut_row(&["P", "Ctrl+P"], "Save screenshot"))
        .child(
            col()
                .key("shortcuts-tip")
                .w_full()
                .gap(4.0)
                .mt(8.0)
                .padding(10.0)
                .radius(12.0)
                .fill(accent.alpha(0.10))
                .border(1.0, accent.alpha(0.22))
                .child(
                    text("Hover the timeline")
                        .font(ROW_LABEL)
                        .color(Color::WHITE),
                )
                .child(
                    text("Preview frames and chapter titles appear above the scrub bar.")
                        .font(TINY)
                        .color(white(0.62))
                        .wrap(),
                ),
        );

    panel_shell("shortcuts-panel", PANEL_W_SHORTCUTS, PanelAnchor::Top)
        .child(panel_header("Keyboard shortcuts"))
        .child(
            text("Press ? anytime to toggle this panel · Esc to close")
                .font(TINY)
                .color(white(0.52)),
        )
        .child(
            el().key("shortcuts-divider")
                .w_full()
                .h(1.0)
                .fill(white(0.08)),
        )
        .child(
            row()
                .key("shortcuts-cols")
                .w_full()
                .items_start()
                .gap(22.0)
                .child(left)
                .child(right),
        )
}

pub(crate) fn panel(s: &State, accent: Color, fullscreen: bool) -> Option<El> {
    match s.panel {
        Panel::None => None,
        Panel::Speed => Some(speed_panel(s)),
        Panel::Audio => Some(audio_panel(s, accent)),
        Panel::Chapters => Some(chapters_panel(s, accent)),
        Panel::Playlist => Some(playlist_panel(s, accent)),
        Panel::Settings => Some(settings_panel(s, accent, fullscreen)),
        Panel::Shortcuts => Some(shortcuts_panel(accent)),
    }
}
