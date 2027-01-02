//! Backdrops, landing, cover, audio-only stage, overlays and the root view.

use super::*;

pub(crate) fn backdrop(key: &str, accent: Color, warm: bool) -> El {
    let (base, glow_a, glow_b, radius_a, radius_b) = if warm {
        (
            Color::srgb(0x0b0809),
            Color::srgb(0xd0874a).alpha(0.50),
            Color::srgb(0x3a49c8).alpha(0.32),
            560.0,
            600.0,
        )
    } else {
        (
            Color::srgb(0x07080d),
            accent.alpha(0.42),
            Color::srgb(0xc17a3a).alpha(0.26),
            620.0,
            520.0,
        )
    };
    el().key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(base)
        .child(
            el().key("glow-a")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.78, 0.10],
                    radius_a,
                    [
                        (0.0, glow_a),
                        (0.45, glow_a.alpha(glow_a.a * 0.32)),
                        (1.0, glow_a.alpha(0.0)),
                    ],
                ),
        )
        .child(
            el().key("glow-b")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.10, 0.96],
                    radius_b,
                    [
                        (0.0, glow_b),
                        (0.50, glow_b.alpha(glow_b.a * 0.30)),
                        (1.0, glow_b.alpha(0.0)),
                    ],
                ),
        )
        .child(
            el().key("scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .linear_gradient(
                    std::f32::consts::PI,
                    [(0.0, black(0.10)), (0.45, black(0.16)), (1.0, black(0.66))],
                ),
        )
}

pub(crate) fn landing(s: &State, accent: Color) -> El {
    let mut hero = col()
        .key("landing-hero")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .gap(12.0)
        .px(28.0)
        .child(
            el().size(84.0, 84.0)
                .radius(28.0)
                .fill(white(0.06))
                .border(1.0, white(0.12))
                .center()
                .shadow(12.0, 28.0, black(0.40))
                .child(icon(&icons::UPLOAD, 34.0).color(Color::WHITE)),
        )
        .child(
            text("Drop a video to play")
                .font(HERO_TITLE)
                .color(Color::WHITE),
        )
        .child(
            text("mpv decodes the media · Rune draws the interface")
                .font(BODY_M)
                .color(white(0.58)),
        )
        .child(
            row()
                .pt(8.0)
                .gap(10.0)
                .items_center()
                .child(
                    primary_pill(
                        "open-hero",
                        &icons::FOLDER_OPEN,
                        "Open file",
                        "Open a media file",
                    )
                    .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx)),
                )
                .child(
                    ghost_pill(
                        "open-link-hero",
                        &icons::LINK,
                        "Paste link",
                        "Open a streaming URL from the clipboard",
                    )
                    .on_press(|_s: &mut State, tx: &mut Tx| open_url_from_clipboard(tx)),
                ),
        );

    if !s.recent.is_empty() {
        let mut recent_list = col().key("recent-list").w_full().gap(2.0);
        for (i, target) in s.recent.iter().take(RECENT_SHOWN).enumerate() {
            let title = target_display_name(target);
            let is_url = looks_like_url(target);
            let ext = if is_url {
                "Stream".to_string()
            } else {
                let ext = file_ext_of(target);
                if ext.is_empty() {
                    "Media".to_string()
                } else {
                    ext
                }
            };
            let saved = resume_time_in(&s.resume, target);
            let detail = if saved >= RESUME_MIN {
                format!("{ext} · Resume {}", fmt_time(saved))
            } else {
                ext
            };
            let target_owned = target.clone();
            let row = row()
                .key(format!("recent-{i}"))
                .role("button")
                .label(format!("Recent: {title}"))
                .focusable(true)
                .cursor(Cursor::Pointer)
                .w_full()
                .items_center()
                .gap(9.0)
                .px(9.0)
                .py(7.0)
                .radius(11.0)
                .fill(Color::TRANSPARENT)
                .hover(white(0.08))
                .press(white(0.14))
                .child(
                    icon(if is_url { &icons::LINK } else { &icons::CLOCK }, 15.0)
                        .color(white(0.55)),
                )
                .child(
                    text(ellipsize(&title, 34))
                        .font(ROW_LABEL)
                        .color(Color::WHITE)
                        .grow(1.0),
                )
                .child(text(detail).font(TINY).color(white(0.46)))
                .on_press(move |s: &mut State| s.open_targets(vec![target_owned.clone()]));
            recent_list = recent_list.child(row);
        }
        let recent_card = col()
            .key("recent-card")
            .w(460.0)
            .gap(2.0)
            .px(10.0)
            .py(10.0)
            .radius(18.0)
            .fill(glass())
            .border(1.0, white(0.10))
            .shadow(12.0, 26.0, black(0.35))
            .child(
                row()
                    .key("recent-head")
                    .w_full()
                    .items_center()
                    .gap(7.0)
                    .px(7.0)
                    .py(3.0)
                    .child(icon(&icons::CLOCK, 14.0).color(accent))
                    .child(text("Recent").font(META).color(white(0.80))),
            )
            .child(recent_list);
        hero = hero.child(recent_card);
    }

    let hints = row()
        .key("landing-hints")
        .pin(Some(0.0), None, Some(0.0), Some(24.0))
        .justify_center()
        .items_center()
        .gap(16.0)
        .child(hint_pair("Space", "Play / pause"))
        .child(hint_pair("← →", "Seek 10s"))
        .child(hint_pair("F", "Fullscreen"))
        .child(hint_pair("O", "Open"))
        .child(hint_pair("U", "Paste link"))
        .child(hint_pair("P", "Screenshot"));

    backdrop("landing-bg", accent, false)
        .on_press(|s: &mut State, tx: &mut Tx| open_dialog(s, tx))
        .child(hero)
        .child(hints)
}

pub(crate) fn cover_meta(s: &State, loading: bool) -> String {
    if !s.year.is_empty() {
        return s.year.clone();
    }
    let ext = file_ext_of(&s.title);
    if loading {
        return if ext.is_empty() {
            "Local media".to_string()
        } else {
            format!("{ext} · Local media")
        };
    }
    let res = source_resolution(s.video_w, s.video_h);
    if res != "—" && !ext.is_empty() {
        format!("{res} · {ext}")
    } else if res != "—" {
        res
    } else if !ext.is_empty() {
        format!("{ext} · Local media")
    } else {
        "Local media".to_string()
    }
}

/// Full-window cinematic cover over the paused frame or loading thumbnail. The frame/thumbnail
/// stays visible underneath a dark gradient; title, metadata and a resume/play button sit on top.
pub(crate) fn cover(s: &State, loading: bool) -> El {
    let title = ellipsize(&pretty_title(&s.title), 36);
    let mut meta = cover_meta(s, loading);
    if s.playlist.len() > 1 {
        meta = format!("{meta} · {} of {}", s.playlist_index + 1, s.playlist.len());
    }

    let play_button = el()
        .key("cover-play")
        .role("button")
        .label("Resume playback")
        .focusable(true)
        .cursor(Cursor::Pointer)
        .size(40.0, 40.0)
        .fill(Color::TRANSPARENT)
        .child(icon(&icons::PLAY_SOLID, 40.0).color(white(0.95)))
        .on_press(|s: &mut State| s.toggle_play());

    let loading_button = el()
        .key("cover-play")
        .role("status")
        .label("Starting playback")
        .size(88.0, 88.0)
        .center()
        .radius(44.0)
        .fill(black(0.38))
        .border(1.0, white(0.16))
        .shadow(10.0, 26.0, black(0.45))
        .child(icon(&icons::PLAY_SOLID, 34.0).color(white(0.86)));

    let resume_actions = s.resume_prompt.map(|pos| {
        row()
            .key("cover-resume-actions")
            .items_center()
            .gap(10.0)
            .child(
                row()
                    .key("cover-resume")
                    .role("button")
                    .label(format!("Resume from {}", fmt_time(pos)))
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .items_center()
                    .gap(8.0)
                    .px(20.0)
                    .py(11.0)
                    .radius(999.0)
                    .fill(Color::WHITE)
                    .hover(white(0.90))
                    .press(white(0.80))
                    .child(icon(&icons::PLAY_SOLID, 16.0).color(DARK_INK))
                    .child(
                        text(format!("Resume from {}", fmt_time(pos)))
                            .font(BTN_STYLE)
                            .color(DARK_INK),
                    )
                    .on_press(|s: &mut State| s.resume_from_prompt()),
            )
            .child(
                row()
                    .key("cover-start-over")
                    .role("button")
                    .label("Start over")
                    .focusable(true)
                    .cursor(Cursor::Pointer)
                    .items_center()
                    .gap(8.0)
                    .px(18.0)
                    .py(11.0)
                    .radius(999.0)
                    .fill(white(0.10))
                    .hover(white(0.16))
                    .press(white(0.22))
                    .border(1.0, white(0.14))
                    .child(icon(&icons::ROTATE_CCW, 16.0).color(Color::WHITE))
                    .child(text("Start over").font(BTN_STYLE).color(Color::WHITE))
                    .on_press(|s: &mut State| s.start_over()),
            )
    });

    let mut info = col()
        .key("cover-info")
        .pin(Some(42.0), None, None, Some(40.0))
        .gap(4.0)
        .child(text(title).font(COVER_TITLE).color(Color::WHITE))
        .child(text(meta).font(BODY_M).color(white(0.72)));
    if loading {
        info = info.child(text("Starting playback").font(ROW_LABEL).color(white(0.86)));
    } else if let Some(actions) = resume_actions {
        info = info.child(el().key("cover-action").mt(12.0).child(actions));
    } else {
        info = info.child(el().key("cover-action").mt(12.0).child(play_button));
    }

    let scrim = el()
        .key("cover-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::TRANSPARENT)
        .linear_gradient(
            std::f32::consts::PI,
            [
                (0.0, black(0.22)),
                (0.32, black(0.30)),
                (0.58, black(0.66)),
                (0.82, black(0.93)),
                (1.0, black(0.98)),
            ],
        )
        .child(
            el().key("cover-warm")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::TRANSPARENT)
                .radial_gradient(
                    [0.18, 0.86],
                    760.0,
                    [
                        (0.0, Color::srgb(0xc7773a).alpha(0.14)),
                        (0.55, Color::srgb(0xc7773a).alpha(0.05)),
                        (1.0, Color::srgb(0xc7773a).alpha(0.0)),
                    ],
                ),
        );

    if loading {
        let button_center = el()
            .key("cover-center")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(loading_button);
        scrim.child(info).child(button_center)
    } else {
        scrim.child(info)
    }
}

pub(crate) fn audio_stage(_s: &State, accent: Color) -> El {
    let art = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("audio-art")
                .size(210.0, 210.0)
                .radius(34.0)
                .fill(Color::srgb(0x17130f))
                .radial_gradient(
                    [0.30, 0.25],
                    180.0,
                    [
                        (0.0, Color::srgb(0xd99455).alpha(0.85)),
                        (0.45, Color::srgb(0x6b3d2a).alpha(0.75)),
                        (1.0, Color::srgb(0x0b0a0c).alpha(0.95)),
                    ],
                )
                .center()
                .shadow(16.0, 40.0, black(0.50))
                .border(1.0, white(0.10))
                .child(icon(&icons::MUSIC, 78.0).color(Color::WHITE)),
        );

    let _ = accent;
    backdrop("audio-bg", accent, true).child(art)
}

pub(crate) fn drop_overlay(accent: Color) -> El {
    el().key("drop-overlay")
        .pin(Some(14.0), Some(14.0), Some(14.0), Some(14.0))
        .radius(24.0)
        .fill(accent.alpha(0.12))
        .border(2.0, accent.alpha(0.85))
        .center()
        .child(
            col()
                .center()
                .gap(10.0)
                .child(icon(&icons::UPLOAD, 34.0).color(Color::WHITE))
                .child(text("Drop to play").font(DROP_TITLE).color(Color::WHITE)),
        )
}

pub(crate) fn toast(msg: &str) -> El {
    let positive = msg.starts_with("Resumed")
        || msg.starts_with("Saved")
        || msg.starts_with("Shuffle on")
        || msg.starts_with("Repeat playlist on");
    let tint = if positive {
        Color::srgb(0xd9a066)
    } else {
        ERROR_RED
    };
    row()
        .key("toast-wrap")
        .pin(Some(0.0), Some(122.0), Some(0.0), None)
        .justify_center()
        .child(
            row()
                .key("toast")
                .role("status")
                .items_center()
                .gap(8.0)
                .px(14.0)
                .py(8.0)
                .radius(999.0)
                .fill(black(0.78))
                .border(1.0, tint.alpha(0.35))
                .child(icon(if positive { &icons::CHECK } else { &icons::X }, 14.0).color(tint))
                .child(text(msg.to_string()).font(BODY_S).color(Color::WHITE)),
        )
}

// ---------------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------------

pub(crate) fn view(s: &State, cx: &mut Cx<State>) -> El {
    let accent = ember();
    let fullscreen = cx.is_full_screen();
    let (vw, vh) = cx.window_size();
    let scale = cx.env().scale;
    if scale.is_finite() && scale > 0.0 && vw.is_finite() && vh.is_finite() && vw > 0.0 && vh > 0.0
    {
        let pw = (vw * scale).round().clamp(0.0, 16384.0) as u32;
        let ph = (vh * scale).round().clamp(0.0, 16384.0) as u32;
        s.targets.set_display(pw, ph, s.fit_mode);
    }
    let idle = s.idle && !s.pending_open;
    let loading = !idle && !s.has_video && s.pending_open;
    let audio_only = !idle && !s.has_video && !s.pending_open;
    let paused_cover = s.has_video && s.paused && !s.eof && s.panel == Panel::None;
    let cover_mode = loading || paused_cover;

    let mut root = el().key("root").w_full().h_full().fill(APP_BG);

    if cover_mode {
        root = root.child(backdrop("cover-bg", accent, true));
        if s.has_video || (loading && s.targets.has_frame()) {
            root = root.child(
                el().key("video")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(Color::BLACK)
                    .native_surface(&s.surface, fit_of(s.fit_mode)),
            );
        }
        root = root.child(cover(s, loading));
    } else if s.has_video {
        root = root.child(
            el().key("video")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(Color::BLACK)
                .native_surface(&s.surface, fit_of(s.fit_mode))
                .on_press(|s: &mut State| s.toggle_play()),
        );
    } else if idle {
        root = root.child(landing(s, accent));
    } else {
        root = root.child(audio_stage(s, accent).on_press(|s: &mut State| s.toggle_play()));
    }

    if idle || cover_mode {
        // Landing and cover screens carry their own chrome.
    } else {
        root = root.child(top_bar(s, accent));
        root = root.child(bottom_bar(s, accent, fullscreen));
        if let Some(hover) = hover_preview(s, vw) {
            root = root.child(hover);
        }
        if let Some(p) = panel(s, accent, fullscreen) {
            root = root.child(p);
        }
    }

    if let Some(msg) = &s.status_msg {
        root = root.child(toast(msg));
    }
    if s.drag_over {
        root = root.child(drop_overlay(accent));
    }

    let _ = audio_only;
    root.on_drop_files(|s: &mut State, files: &[PathBuf], _: &mut Tx| {
        if files.is_empty() {
            return;
        }
        let targets: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        s.open_targets(targets);
    })
    .on_drop_hover_within(|s: &mut State, over: bool, tx: &mut Tx| {
        if s.drag_over != over {
            s.drag_over = over;
            tx.instant();
        }
    })
}
