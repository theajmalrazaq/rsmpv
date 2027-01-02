//! Lucide icons (https://lucide.dev, ISC licence) — 24×24 stroke glyphs drawn by Rune's SVG
//! rasteriser and tinted with the element colour. A few solid variants (play/pause) match the
//! crafted media-control look of the reference.

use rune::Icon;

macro_rules! lucide {
        ($name:ident, $id:literal, $body:literal) => {
            pub static $name: Icon = Icon::svg(
                $id,
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                ),
            );
        };
    }

macro_rules! lucide_solid {
        ($name:ident, $id:literal, $body:literal) => {
            pub static $name: Icon = Icon::svg(
                $id,
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                ),
            );
        };
    }

lucide_solid!(
    PLAY_SOLID,
    "lucide-play-solid",
    r#"<path d="m6 3 14 9-14 9V3Z"/>"#
);
lucide_solid!(
    PAUSE_SOLID,
    "lucide-pause-solid",
    r#"<rect x="14" y="4" width="4" height="16" rx="1.1"/><rect x="6" y="4" width="4" height="16" rx="1.1"/>"#
);
// Circular arrow with "10" inside (replay / forward 10 seconds).
lucide!(
    REPLAY_10,
    "lucide-replay-10",
    r#"<path d="M3 12a9 9 0 1 0 9-9c-2.52 0-4.93 1-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M8.6 10.4v3.4"/><rect x="11" y="9.8" width="3" height="4.4" rx="1.5"/>"#
);
lucide!(
    FORWARD_10,
    "lucide-forward-10",
    r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M8.6 10.4v3.4"/><rect x="11" y="9.8" width="3" height="4.4" rx="1.5"/>"#
);
lucide!(
    VOLUME_2,
    "lucide-volume-2",
    r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>"#
);
lucide!(
    VOLUME_1,
    "lucide-volume-1",
    r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/>"#
);
lucide!(
    VOLUME_X,
    "lucide-volume-x",
    r#"<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="22" x2="16" y1="9" y2="15"/><line x1="16" x2="22" y1="9" y2="15"/>"#
);
lucide!(
    REPEAT,
    "lucide-repeat",
    r#"<path d="m17 2 4 4-4 4"/><path d="M3 11v-1a4 4 0 0 1 4-4h14"/><path d="m7 22-4-4 4-4"/><path d="M21 13v1a4 4 0 0 1-4 4H3"/>"#
);
lucide!(
    SHUFFLE,
    "lucide-shuffle",
    r#"<path d="m18 14 4 4-4 4"/><path d="m18 2 4 4-4 4"/><path d="M2 18h1.973a4 4 0 0 0 3.3-1.7l5.454-8.6a4 4 0 0 1 3.3-1.7H22"/><path d="M2 6h1.972a4 4 0 0 1 3.6 2.2"/><path d="M22 18h-6.041a4 4 0 0 1-3.3-1.8l-.359-.45"/>"#
);
lucide!(
    ROTATE_CCW,
    "lucide-rotate-ccw",
    r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#
);
lucide!(
    MAXIMIZE,
    "lucide-maximize",
    r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
);
lucide!(
    MINIMIZE,
    "lucide-minimize",
    r#"<path d="M8 3v3a2 2 0 0 1-2 2H3"/><path d="M21 8h-3a2 2 0 0 1-2-2V3"/><path d="M3 16h3a2 2 0 0 1 2 2v3"/><path d="M16 21v-3a2 2 0 0 1 2-2h3"/>"#
);
lucide!(
    FOLDER_OPEN,
    "lucide-folder-open",
    r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
);
lucide!(
    LINK,
    "lucide-link",
    r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#
);
lucide!(
    LIST,
    "lucide-list",
    r#"<line x1="8" x2="21" y1="6" y2="6"/><line x1="8" x2="21" y1="12" y2="12"/><line x1="8" x2="21" y1="18" y2="18"/><line x1="3" x2="3.01" y1="6" y2="6"/><line x1="3" x2="3.01" y1="12" y2="12"/><line x1="3" x2="3.01" y1="18" y2="18"/>"#
);
lucide!(
    FILM,
    "lucide-film",
    r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M7 3v18"/><path d="M3 7.5h4"/><path d="M3 12h18"/><path d="M3 16.5h4"/><path d="M17 3v18"/><path d="M17 7.5h4"/><path d="M17 16.5h4"/>"#
);
lucide!(
    MUSIC,
    "lucide-music",
    r#"<path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/>"#
);
lucide!(
    UPLOAD,
    "lucide-upload",
    r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" x2="12" y1="3" y2="15"/>"#
);
lucide!(
    GAUGE,
    "lucide-gauge",
    r#"<path d="m12 14 4-4"/><path d="M3.34 19a10 10 0 1 1 17.32 0"/>"#
);
lucide!(
    CAPTIONS,
    "lucide-captions",
    r#"<rect width="18" height="14" x="3" y="5" rx="2" ry="2"/><path d="M7 15h4M15 15h2M7 11h2M13 11h4"/>"#
);
lucide!(
    SLIDERS,
    "lucide-sliders-horizontal",
    r#"<line x1="21" x2="14" y1="4" y2="4"/><line x1="10" x2="3" y1="4" y2="4"/><line x1="21" x2="12" y1="12" y2="12"/><line x1="8" x2="3" y1="12" y2="12"/><line x1="21" x2="16" y1="20" y2="20"/><line x1="12" x2="3" y1="20" y2="20"/><line x1="14" x2="14" y1="2" y2="6"/><line x1="8" x2="8" y1="10" y2="14"/><line x1="16" x2="16" y1="18" y2="22"/>"#
);
lucide!(
    X,
    "lucide-x",
    r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#
);
lucide!(
    CHEVRON_RIGHT,
    "lucide-chevron-right",
    r#"<path d="m9 18 6-6-6-6"/>"#
);
lucide!(
    LAYERS,
    "lucide-layers",
    r#"<path d="M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83Z"/><path d="m22 17.65-9.17 4.16a2 2 0 0 1-1.66 0L2 17.65"/><path d="m22 12.65-9.17 4.16a2 2 0 0 1-1.66 0L2 12.65"/>"#
);
lucide!(
    AUDIO_LINES,
    "lucide-audio-lines",
    r#"<path d="M2 10v3"/><path d="M6 6v11"/><path d="M10 3v18"/><path d="M14 8v7"/><path d="M18 5v13"/><path d="M22 10v3"/>"#
);
lucide!(
    TYPE_ICON,
    "lucide-type",
    r#"<polyline points="4 7 4 4 20 4 20 7"/><line x1="9" x2="15" y1="20" y2="20"/><line x1="12" x2="12" y1="4" y2="20"/>"#
);
lucide!(CHECK, "lucide-check", r#"<path d="M20 6 9 17l-5-5"/>"#);
lucide!(
    MONITOR,
    "lucide-monitor",
    r#"<rect width="20" height="14" x="2" y="3" rx="2"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#
);
lucide!(
    IMAGE,
    "lucide-image",
    r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#
);
lucide!(
    CLOCK,
    "lucide-clock",
    r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#
);
lucide!(
    LOADER,
    "lucide-loader-circle",
    r#"<path d="M21 12a9 9 0 1 1-6.219-8.56"/>"#
);
lucide!(
    KEYBOARD,
    "lucide-keyboard",
    r#"<rect width="20" height="16" x="2" y="4" rx="2"/><path d="M6 8h.01"/><path d="M10 8h.01"/><path d="M14 8h.01"/><path d="M18 8h.01"/><path d="M8 12h.01"/><path d="M12 12h.01"/><path d="M16 12h.01"/><path d="M7 16h10"/>"#
);
lucide!(
    LIST_VIDEO,
    "lucide-list-video",
    r#"<path d="M21 5H3"/><path d="M10 12H3"/><path d="M10 19H3"/><path d="M15 12.003a1 1 0 0 1 1.517-.859l4.997 2.997a1 1 0 0 1 0 1.718l-4.997 2.997a1 1 0 0 1-1.517-.86z"/>"#
);
lucide_solid!(
    SKIP_BACK,
    "lucide-skip-back-solid",
    r#"<polygon points="19 20 9 12 19 4 19 20"/><rect x="4" y="4" width="2" height="16" rx="1"/>"#
);
lucide_solid!(
    SKIP_FORWARD,
    "lucide-skip-forward-solid",
    r#"<polygon points="5 4 15 12 5 20 5 4"/><rect x="18" y="4" width="2" height="16" rx="1"/>"#
);
