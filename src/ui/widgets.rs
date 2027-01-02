//! Reusable controls, top/bottom chrome and hover preview.

use super::*;

pub(crate) fn icon_button(
    key: &str,
    glyph: &'static Icon,
    a11y: impl Into<String>,
    active: bool,
    solid_when_active: bool,
    icon_size: f32,
    accent: Color,
) -> El {
    let (fill, tint) = if active && solid_when_active {
        (Color::WHITE, DARK_INK)
    } else if active {
        (accent.alpha(0.22), accent)
    } else {
        (Color::TRANSPARENT, white(0.95))
    };
    let hover = if active && solid_when_active {
        white(0.92)
    } else if active {
        accent.alpha(0.32)
    } else {
        white(0.10)
    };
    let press = if active && solid_when_active {
        white(0.82)
    } else if active {
        accent.alpha(0.40)
    } else {
        white(0.17)
    };
    let mut b = el()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(42.0, 42.0)
        .center()
        .radius(21.0)
        .fill(fill)
        .hover(hover)
        .press(press)
        .child(icon(glyph, icon_size).color(tint));
    if active && !solid_when_active {
        b = b.border(1.0, accent.alpha(0.55));
    }
    b
}

pub(crate) fn primary_pill(
    key: &str,
    glyph: &'static Icon,
    caption: &'static str,
    a11y: &'static str,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(8.0)
        .px(22.0)
        .py(12.0)
        .radius(999.0)
        .fill(Color::WHITE)
        .hover(white(0.90))
        .press(white(0.80))
        .child(icon(glyph, 18.0).color(DARK_INK))
        .child(text(caption).font(BTN_STYLE).color(DARK_INK))
}

pub(crate) fn ghost_pill(
    key: &str,
    glyph: &'static Icon,
    caption: &'static str,
    a11y: &'static str,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(a11y)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .gap(8.0)
        .px(20.0)
        .py(11.0)
        .radius(999.0)
        .fill(white(0.10))
        .hover(white(0.16))
        .press(white(0.22))
        .border(1.0, white(0.14))
        .child(icon(glyph, 17.0).color(Color::WHITE))
        .child(text(caption).font(BTN_STYLE).color(Color::WHITE))
}

pub(crate) fn keycap(label: &'static str) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(5.0)
        .fill(white(0.12))
        .child(text(label).font(TINY).color(white(0.8)))
}

pub(crate) fn hint_pair(key: &'static str, label: &'static str) -> El {
    row()
        .items_center()
        .gap(6.0)
        .child(keycap(key))
        .child(text(label).font(HINT).color(white(0.42)))
}

// ---------------------------------------------------------------------------------------------
// Top & bottom chrome
// ---------------------------------------------------------------------------------------------

pub(crate) fn top_bar(s: &State, accent: Color) -> El {
    let idle = s.idle && !s.pending_open;
    let title = if idle {
        "Octoplay".to_string()
    } else {
        ellipsize(&pretty_title(&s.title), 34)
    };
    let res = source_resolution(s.video_w, s.video_h);
    let state_label = if s.drag_over {
        "Drop to open".to_string()
    } else if idle {
        "Local media player".to_string()
    } else {
        let st = if s.pending_open && !s.has_video && s.video_track {
            "Starting playback"
        } else if s.buffering {
            "Buffering"
        } else if s.eof {
            "Finished"
        } else if s.paused {
            "Paused"
        } else {
            "Playing"
        };
        if res == "—" {
            st.to_string()
        } else {
            format!("{st} · {res}")
        }
    };

    row()
        .key("top-bar")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(132.0)
        .px(26.0)
        .pt(18.0)
        .gap(14.0)
        .items_center()
        .gradient(black(0.82), black(0.0))
        .on_press(|_s: &mut State| {})
        .child(
            col()
                .key("title-block")
                .grow(1.0)
                .gap(1.0)
                .child(text(state_label).font(META).color(white(0.62)))
                .child(text(title).font(DISPLAY).color(Color::WHITE)),
        )
        .child(
            row()
                .key("top-actions")
                .items_center()
                .gap(4.0)
                .child(
                    icon_button(
                        "playlist",
                        &icons::LIST_VIDEO,
                        "Playlist",
                        s.panel == Panel::Playlist,
                        true,
                        21.0,
                        accent,
                    )
                    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Playlist)),
                )
                .child(
                    icon_button(
                        "shortcuts",
                        &icons::KEYBOARD,
                        "Keyboard shortcuts (?)",
                        s.panel == Panel::Shortcuts,
                        true,
                        21.0,
                        accent,
                    )
                    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Shortcuts)),
                ),
        )
}

pub(crate) fn scrub_bar(s: &State, _accent: Color) -> El {
    let duration = if s.duration.is_finite() && s.duration > 0.0 {
        s.duration
    } else {
        0.0
    };
    let shown = s
        .scrub_target
        .unwrap_or(s.time)
        .clamp(0.0, duration.max(0.0));
    let progress = if duration > 0.0 {
        (shown / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let w = s.scrub_w.max(KNOB * 2.0);
    let travel = w - KNOB;
    let fill_w = KNOB * 0.5 + progress * travel;
    let remaining = (duration - shown).max(0.0);
    let step = if duration > 0.0 {
        (duration / 20.0).clamp(1.0, 30.0)
    } else {
        1.0
    };
    let a11y = format!("{} / {}", fmt_time(shown), fmt_time(duration));
    let current_idx = chapter_index_at(&s.chapters, shown);

    let mut seek = el()
        .key("seek")
        .role("slider")
        .label("Playback position")
        .range_value(shown, 0.0, duration.max(1e-6))
        .range_step(step)
        .a11y_value(a11y)
        .grow(1.0)
        .h(SCRUB_H)
        .on_layout(|s: &mut State, [x, y, width, _]| {
            if (s.scrub_x - x).abs() > 0.5
                || (s.scrub_y - y).abs() > 0.5
                || (s.scrub_w - width).abs() > 0.5
            {
                s.scrub_x = x;
                s.scrub_y = y;
                s.scrub_w = width;
            }
        })
        .on_hover_change(|s: &mut State, inside: bool, tx: &mut Tx| {
            if !inside && s.hover_time.is_some() {
                s.clear_hover_preview();
                tx.instant();
            }
        })
        .on_pointer_move_local(|s: &mut State, p: PointerEvent, tx: &mut Tx| {
            if s.duration <= 0.0 || s.idle {
                return;
            }
            let w = p.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((p.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            let time = frac * s.duration;
            let old_time = s.hover_time;
            let old_x = s.hover_x;
            let moved = (old_x - p.x).abs() > 0.25;
            let time_changed = old_time.is_none_or(|old| (old - time).abs() > 0.02);
            if moved || time_changed {
                s.hover_time = Some(time);
                s.hover_x = p.x.clamp(0.0, w);
                if old_time.is_none_or(|old| (old - time).abs() > 0.08) {
                    s.request_thumb(time);
                }
                tx.instant();
            }
        })
        .on_step(move |s: &mut State, steps: i32, _| {
            if s.duration > 0.0 {
                let next = (s.time + steps as f64 * step).clamp(0.0, s.duration);
                s.seek(next, false);
                s.time = next;
            }
        })
        .on_set_value(|s: &mut State, value: f64, _| {
            if s.duration > 0.0 {
                let next = value.clamp(0.0, s.duration);
                s.seek(next, false);
                s.time = next;
            }
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if s.duration <= 0.0 {
                return;
            }
            let w = d.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((d.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            let target = frac * s.duration;
            match d.phase {
                Phase::Down => {
                    d.data = s.time as f32;
                    s.scrub_target = Some(target);
                    s.hover_time = Some(target);
                    s.hover_x = d.x.clamp(0.0, w);
                    s.request_thumb(target);
                    s.seek(target, true);
                    tx.instant();
                }
                Phase::Move => {
                    s.scrub_target = Some(target);
                    s.hover_time = Some(target);
                    s.hover_x = d.x.clamp(0.0, w);
                    s.request_thumb(target);
                    s.seek(target, true);
                    tx.instant();
                }
                Phase::Up => {
                    s.scrub_target = None;
                    s.clear_hover_preview();
                    let final_time = if d.cancelled() {
                        f64::from(d.data)
                    } else {
                        target
                    };
                    s.seek(final_time, false);
                    s.time = final_time;
                    tx.instant();
                }
            }
        });

    let active_end = KNOB * 0.5 + progress * travel;
    let mut bounds: Vec<f64> = Vec::new();
    if duration > 0.0 {
        bounds.push(0.0);
        for ch in &s.chapters {
            if ch.time > 0.05
                && ch.time < duration - 0.05
                && bounds.last().is_none_or(|last| ch.time - *last > 0.25)
            {
                bounds.push(ch.time);
            }
        }
        bounds.push(duration);
    }
    let segment_count = if duration > 0.0 {
        bounds.len().saturating_sub(1)
    } else {
        0
    };
    if segment_count > 1 {
        let gap = 3.0;
        for k in 0..segment_count {
            let x0 = (bounds[k] / duration) as f32 * w;
            let x1 = (bounds[k + 1] / duration) as f32 * w;
            let left_trim = if k > 0 { gap * 0.5 } else { 0.0 };
            let right_trim = if k + 1 < segment_count {
                gap * 0.5
            } else {
                0.0
            };
            let x = x0 + left_trim;
            let seg_w = (x1 - x0 - left_trim - right_trim).max(0.0);
            if seg_w < 0.5 {
                continue;
            }
            let base = if current_idx == Some(k) {
                white(0.30)
            } else {
                white(0.22)
            };
            seek = seek.child(
                el().key(format!("seek-chapter-{k}"))
                    .size(seg_w, TRACK_H)
                    .absolute(x, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(base)
                    .a11y_hidden(),
            );
            let filled = (active_end - x).clamp(0.0, seg_w);
            if filled > 0.25 {
                seek = seek.child(
                    el().key(format!("seek-chapter-fill-{k}"))
                        .size(filled, TRACK_H)
                        .absolute(x, (SCRUB_H - TRACK_H) / 2.0)
                        .radius(TRACK_H / 2.0)
                        .fill(white(0.94))
                        .a11y_hidden(),
                );
            }
        }
    } else {
        seek = seek
            .child(
                el().key("seek-track")
                    .size(w, TRACK_H)
                    .absolute(0.0, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(white(0.22))
                    .a11y_hidden(),
            )
            .child(
                el().key("seek-fill")
                    .size(fill_w, TRACK_H)
                    .absolute(0.0, (SCRUB_H - TRACK_H) / 2.0)
                    .radius(TRACK_H / 2.0)
                    .fill(white(0.94))
                    .a11y_hidden(),
            );
    }
    seek = seek.child(
        el().key("seek-knob")
            .size(KNOB, KNOB)
            .absolute(progress * travel, (SCRUB_H - KNOB) / 2.0)
            .radius(KNOB / 2.0)
            .fill(Color::WHITE)
            .shadow(0.0, 4.0, black(0.5))
            .a11y_hidden(),
    );

    row()
        .key("seek-row")
        .w_full()
        .items_center()
        .gap(14.0)
        .child(
            text(fmt_time(shown))
                .key("time-current")
                .w(58.0)
                .font(TIME_STYLE)
                .color(Color::WHITE),
        )
        .child(seek)
        .child(
            text(format!("-{}", fmt_time(remaining)))
                .key("time-remaining")
                .w(58.0)
                .align(rune::Align::End)
                .font(TIME_STYLE)
                .color(white(0.8)),
        )
}

/// Floating timeline preview card: a small frame rendered by the background mpv instance,
/// with the chapter title and timestamp for the hovered position.
pub(crate) fn hover_preview(s: &State, vw: f32) -> Option<El> {
    let hover = s.hover_time?;
    let duration = if s.duration.is_finite() && s.duration > 0.0 {
        s.duration
    } else {
        0.0
    };
    let time = hover.clamp(0.0, duration.max(0.0));
    let card_h = HOVER_IMAGE_H + HOVER_FOOTER_H;
    let cursor_x = s.scrub_x + s.hover_x;
    let max_x = (vw - HOVER_CARD_W - 12.0).max(12.0);
    let x = (cursor_x - HOVER_CARD_W * 0.5).clamp(12.0, max_x);
    let y = (s.scrub_y - card_h - 12.0).max(12.0);

    let chapter_idx = chapter_index_at(&s.chapters, time);
    let chapter = chapter_idx.and_then(|i| s.chapters.get(i));
    let title = chapter
        .map(|ch| ch.title.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| pretty_title(&s.title));
    let subtitle = match chapter_idx {
        Some(i) => format!("Chapter {} · {}", i + 1, fmt_time(time)),
        None => format!("Preview · {}", fmt_time(time)),
    };

    let ready = s.thumb_frames.load(Ordering::Relaxed) > 0;
    let mut image = el()
        .key("hover-thumb")
        .w_full()
        .h(HOVER_IMAGE_H)
        .corners([15.0, 15.0, 0.0, 0.0])
        .fill(Color::srgb(0x08090d));
    if ready {
        image = image.native_surface(&s.thumb_surface, SurfaceFit::Fill);
    } else {
        image = image.center().child(
            col()
                .items_center()
                .gap(6.0)
                .child(icon(&icons::LOADER, 20.0).color(white(0.55)))
                .child(text("Loading preview…").font(TINY).color(white(0.5))),
        );
    }

    let footer = col()
        .key("hover-info")
        .w_full()
        .h(HOVER_FOOTER_H)
        .px(12.0)
        .justify_center()
        .gap(1.0)
        .child(
            text(ellipsize(&title, 30))
                .font(ROW_LABEL)
                .color(Color::WHITE),
        )
        .child(text(subtitle).font(TINY).color(white(0.55)));

    Some(
        col()
            .key("hover-preview")
            .absolute(x, y)
            .w(HOVER_CARD_W)
            .radius(16.0)
            .fill(glass())
            .border(1.0, white(0.14))
            .shadow(16.0, 34.0, black(0.55))
            .child(image)
            .child(footer),
    )
}

pub(crate) fn volume_slider(s: &State) -> El {
    let vol = (s.volume / 100.0).clamp(0.0, 1.0) as f32;
    let travel = VOL_W - KNOB;
    let fill_color = if s.muted { white(0.35) } else { white(0.90) };
    el().key("volume")
        .role("slider")
        .label("Volume")
        .range_value(s.volume, 0.0, 100.0)
        .range_step(VOLUME_STEP)
        .a11y_value(format!("{:.0}%", s.volume))
        .size(VOL_W, VOL_H)
        .on_step(|s: &mut State, steps: i32, _| {
            s.set_volume(s.volume + steps as f64 * VOLUME_STEP);
        })
        .on_set_value(|s: &mut State, value: f64, _| s.set_volume(value))
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let w = d.w.max(KNOB * 2.0);
            let travel = w - KNOB;
            let frac = ((d.x - KNOB * 0.5) / travel).clamp(0.0, 1.0) as f64;
            s.set_volume(frac * 100.0);
            tx.instant();
        })
        .child(
            el().key("volume-track")
                .size(VOL_W, TRACK_H)
                .absolute(0.0, (VOL_H - TRACK_H) / 2.0)
                .radius(TRACK_H / 2.0)
                .fill(white(0.22))
                .a11y_hidden(),
        )
        .child(
            el().key("volume-fill")
                .size(KNOB * 0.5 + vol * travel, TRACK_H)
                .absolute(0.0, (VOL_H - TRACK_H) / 2.0)
                .radius(TRACK_H / 2.0)
                .fill(fill_color)
                .a11y_hidden(),
        )
        .child(
            el().key("volume-knob")
                .size(KNOB, KNOB)
                .absolute(vol * travel, (VOL_H - KNOB) / 2.0)
                .radius(KNOB / 2.0)
                .fill(Color::WHITE)
                .a11y_hidden(),
        )
}

pub(crate) fn center_status(s: &State) -> String {
    let base = if s.eof {
        "Finished".to_string()
    } else if s.buffering {
        "Buffering…".to_string()
    } else if s.idle {
        String::new()
    } else if s.duration > 0.0 {
        let remaining = (s.duration - s.time).max(0.0);
        if remaining > 0.5 {
            ends_at(remaining)
        } else {
            "Ended".into()
        }
    } else if s.pending_open {
        "Starting playback".into()
    } else if s.paused {
        "Paused".into()
    } else {
        String::new()
    };
    if let Some(idx) = chapter_index_at(&s.chapters, s.time) {
        let title = ellipsize(s.chapters[idx].title.trim(), 24);
        if !title.is_empty() {
            return if base.is_empty() {
                title
            } else {
                format!("{title}  ·  {base}")
            };
        }
    }
    base
}

pub(crate) fn bottom_bar(s: &State, accent: Color, fullscreen: bool) -> El {
    let has_media = !s.idle;
    let playing_now = !s.paused && !s.eof && !s.idle;
    let play_icon = if playing_now {
        &icons::PAUSE_SOLID
    } else {
        &icons::PLAY_SOLID
    };
    let play_label = if s.idle {
        "Open a media file"
    } else if s.paused || s.eof {
        "Play"
    } else {
        "Pause"
    };
    let play = el()
        .key("play")
        .role("button")
        .label(play_label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(46.0, 46.0)
        .center()
        .radius(23.0)
        .fill(Color::TRANSPARENT)
        .hover(white(0.12))
        .press(white(0.20))
        .child(icon(play_icon, 30.0).color(if has_media { Color::WHITE } else { white(0.55) }))
        .on_press(|s: &mut State, tx: &mut Tx| {
            if s.idle {
                open_dialog(s, tx);
            } else {
                s.toggle_play();
            }
        });

    let back = icon_button(
        "back-10",
        &icons::REPLAY_10,
        "Back 10 seconds",
        false,
        false,
        23.0,
        accent,
    )
    .on_press(|s: &mut State| s.nudge(-SEEK_STEP));
    let forward = icon_button(
        "forward-10",
        &icons::FORWARD_10,
        "Forward 10 seconds",
        false,
        false,
        23.0,
        accent,
    )
    .on_press(|s: &mut State| s.nudge(SEEK_STEP));

    let vol_icon = if s.muted || s.volume <= 0.0 {
        &icons::VOLUME_X
    } else if s.volume < 50.0 {
        &icons::VOLUME_1
    } else {
        &icons::VOLUME_2
    };
    let vol_btn = icon_button(
        "volume-btn",
        vol_icon,
        if s.muted { "Unmute" } else { "Mute" },
        false,
        false,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.toggle_mute());

    let mut left = row()
        .key("transport-left")
        .items_center()
        .gap(2.0)
        .child(play);
    if s.playlist.len() > 1 {
        let prev_btn = icon_button(
            "prev-item",
            &icons::SKIP_BACK,
            "Previous in playlist (B)",
            false,
            false,
            18.0,
            accent,
        )
        .on_press(|s: &mut State| s.playlist_prev());
        let next_btn = icon_button(
            "next-item",
            &icons::SKIP_FORWARD,
            "Next in playlist (N)",
            false,
            false,
            18.0,
            accent,
        )
        .on_press(|s: &mut State| s.playlist_next());
        left = left.child(prev_btn).child(next_btn);
    }
    let left = left
        .child(back)
        .child(forward)
        .child(vol_btn)
        .child(volume_slider(s));

    let center_text = center_status(s);
    let center = row()
        .key("transport-center")
        .grow(1.0)
        .justify_center()
        .items_center()
        .child(text(center_text).font(BODY_S).color(white(0.82)));

    let loop_btn = icon_button(
        "loop",
        &icons::REPEAT,
        if s.loop_file {
            "Loop file: on"
        } else {
            "Loop file: off"
        },
        s.loop_file,
        false,
        20.0,
        accent,
    )
    .on_press(|s: &mut State| s.toggle_loop());

    let chapters_btn = (!s.chapters.is_empty()).then(|| {
        icon_button(
            "chapters",
            &icons::LIST,
            "Chapters",
            s.panel == Panel::Chapters,
            true,
            21.0,
            accent,
        )
        .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Chapters))
    });

    let cap_btn = icon_button(
        "captions",
        &icons::CAPTIONS,
        "Audio and subtitles",
        s.panel == Panel::Audio,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Audio));

    let speed_btn = icon_button(
        "speed",
        &icons::GAUGE,
        "Playback speed",
        s.panel == Panel::Speed,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Speed));

    let settings_btn = icon_button(
        "settings",
        &icons::SLIDERS,
        "Settings",
        s.panel == Panel::Settings,
        true,
        21.0,
        accent,
    )
    .on_press(|s: &mut State| s.panel = toggle_panel(s.panel, Panel::Settings));

    let full_btn = icon_button(
        "fullscreen",
        if fullscreen {
            &icons::MINIMIZE
        } else {
            &icons::MAXIMIZE
        },
        if fullscreen {
            "Exit fullscreen"
        } else {
            "Fullscreen"
        },
        false,
        false,
        20.0,
        accent,
    )
    .on_press(|_s: &mut State, tx: &mut Tx| tx.toggle_full_screen());

    let mut right = row()
        .key("transport-right")
        .items_center()
        .gap(4.0)
        .child(loop_btn);
    if let Some(chapters) = chapters_btn {
        right = right.child(chapters);
    }
    let right = right
        .child(cap_btn)
        .child(speed_btn)
        .child(settings_btn)
        .child(full_btn);

    let controls = row()
        .key("transport")
        .w_full()
        .items_center()
        .gap(8.0)
        .child(left)
        .child(center)
        .child(right);

    col()
        .key("bottom-bar")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .gap(2.0)
        .px(26.0)
        .pt(104.0)
        .pb(16.0)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, black(0.0)),
                (0.42, black(0.38)),
                (0.74, black(0.82)),
                (1.0, black(0.96)),
            ],
        )
        .on_press(|_s: &mut State| {})
        .child(scrub_bar(s, accent))
        .child(controls)
}
