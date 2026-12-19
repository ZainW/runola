//! Runola's icons: small SVG bodies on a 16 pt grid with round 1.3 to 1.4 pt strokes, the same
//! hand as Mrow's (several are Mrow's), so they rasterise into Rune's glyph atlas everywhere.

use rune::Icon;

macro_rules! icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon { name: concat!("runola-", $id), view: 16.0, body: $body };
    };
}

icon!(
    SIDEBAR,
    "sidebar",
    r#"<rect x="2" y="3" width="12" height="10" rx="2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M6 3v10" stroke="currentColor" stroke-width="1.3"/><path d="M3.6 5.4h1M3.6 7.2h1" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>"#
);
icon!(
    SEARCH,
    "search",
    r#"<circle cx="7" cy="7" r="4.3" stroke="currentColor" stroke-width="1.4" fill="none"/><path d="M10.2 10.2L13.5 13.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#
);
icon!(
    CHEVRON_UP_DOWN,
    "chevron-up-down",
    r#"<path d="M5.5 6.2L8 3.7l2.5 2.5M5.5 9.8L8 12.3l2.5-2.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    ELLIPSIS,
    "ellipsis",
    r#"<circle cx="3.5" cy="8" r="1.2" fill="currentColor"/><circle cx="8" cy="8" r="1.2" fill="currentColor"/><circle cx="12.5" cy="8" r="1.2" fill="currentColor"/>"#
);
icon!(
    CLOSE,
    "close",
    r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#
);
icon!(DISC, "disc", r#"<circle cx="8" cy="8" r="6.2" fill="currentColor"/>"#);
icon!(
    SMALL_X,
    "small-x",
    r#"<path d="M6 6l4 4M10 6l-4 4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
);
icon!(
    GEAR,
    "gear",
    r#"<circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 1.8l1 1.6 1.8-.4.5 1.8 1.8.5-.4 1.8 1.6 1-1.6 1 .4 1.8-1.8.5-.5 1.8-1.8-.4-1 1.6-1-1.6-1.8.4-.5-1.8-1.8-.5.4-1.8-1.6-1 1.6-1-.4-1.8 1.8-.5.5-1.8 1.8.4z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    APPEARANCE,
    "appearance",
    r#"<circle cx="8" cy="8" r="5.6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 2.4a5.6 5.6 0 0 0 0 11.2z" fill="currentColor"/>"#
);
icon!(
    FILTER,
    "filter",
    r#"<path d="M2.5 4.5h11M4.5 8h7M6.5 11.5h3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
);
icon!(
    COPY,
    "copy",
    r#"<rect x="5.2" y="5.2" width="8.3" height="8.3" rx="1.8" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M10.6 3.4c-.2-.6-.8-.9-1.4-.9H4c-.8 0-1.5.7-1.5 1.5v5.2c0 .7.4 1.2.9 1.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#
);
icon!(
    WARNING,
    "warning",
    r#"<path d="M8 2.6l5.8 10.2H2.2z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M8 6.6v3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/><circle cx="8" cy="11.3" r=".8" fill="currentColor"/>"#
);
icon!(
    FOLDER,
    "folder",
    r#"<path d="M2.4 4.4c0-.7.6-1.2 1.2-1.2h2.8l1.4 1.5h4.6c.7 0 1.2.5 1.2 1.2v5.9c0 .7-.5 1.2-1.2 1.2H3.6c-.7 0-1.2-.5-1.2-1.2z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#
);
// The transcript: lines of speech, each led by who said it.
icon!(
    TRANSCRIPT,
    "transcript",
    r#"<circle cx="3.6" cy="4.6" r="1.1" fill="currentColor"/><circle cx="3.6" cy="8" r="1.1" fill="currentColor"/><circle cx="3.6" cy="11.4" r="1.1" fill="currentColor"/><path d="M6.6 4.6h7M6.6 8h5M6.6 11.4h6.2" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
);
icon!(
    PLAY,
    "play",
    r#"<path d="M5.4 3.6v8.8l7.2-4.4z" fill="currentColor" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/>"#
);
icon!(
    PAUSE,
    "pause",
    r#"<path d="M5.6 3.8v8.4M10.4 3.8v8.4" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>"#
);
// An arrow going back round, and one going forward, with room inside for the seconds:
// skipping 15 seconds.
icon!(
    SKIP_BACK,
    "skip-back",
    r#"<path d="M3.76 4.56A6 6 0 1 0 8 2.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/><path d="M9.5 1.3L8 2.8l1.5 1.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    SKIP_FORWARD,
    "skip-forward",
    r#"<path d="M12.24 4.56A6 6 0 1 1 8 2.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/><path d="M6.5 1.3L8 2.8 6.5 4.3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
// A target: back to where playback is.
icon!(
    TO_NOW,
    "to-now",
    r#"<circle cx="8" cy="8" r="5" stroke="currentColor" stroke-width="1.4" fill="none"/><circle cx="8" cy="8" r="1.9" fill="currentColor"/>"#
);
// An arrow down to a line: on to the latest of a list that grows.
icon!(
    TO_LATEST,
    "to-latest",
    r#"<path d="M8 2.8v7.6M4.8 7.4L8 10.6l3.2-3.2M4.2 13.2h7.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(STOP, "stop", r#"<rect x="4" y="4" width="8" height="8" rx="1.8" fill="currentColor"/>"#);
icon!(
    MIC,
    "mic",
    r#"<rect x="6" y="2.2" width="4" height="7" rx="2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M3.8 7.6a4.2 4.2 0 0 0 8.4 0M8 11.8v2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#
);
icon!(
    CLOCK,
    "clock",
    r#"<circle cx="8" cy="8" r="5.6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 4.9V8l2.1 1.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
// A pen on a line: notes you write yourself.
icon!(
    PEN,
    "pen",
    r#"<path d="M3 13l.7-3 6.6-6.6a1.4 1.4 0 0 1 2 0l.3.3a1.4 1.4 0 0 1 0 2L6 12.3z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M9.3 4.4l2.3 2.3" stroke="currentColor" stroke-width="1.3"/>"#
);
icon!(
    PLUS,
    "plus",
    r#"<path d="M8 3.4v9.2M3.4 8h9.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#
);
icon!(
    CHECK,
    "check",
    r#"<path d="M3.5 8.4l2.9 2.9 6.1-6.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    IMPORT,
    "import",
    r#"<path d="M8 2.6v7M5.3 7L8 9.7 10.7 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M2.8 10.2v1.4c0 .9.7 1.6 1.6 1.6h7.2c.9 0 1.6-.7 1.6-1.6v-1.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#
);
// An arrow coming round again: try again.
icon!(
    RETRY,
    "retry",
    r#"<path d="M13.6 8a5.6 5.6 0 1 1-5.6-5.6c1.57 0 3.07.62 4.19 1.71L13.6 5.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M13.6 2.4v3h-3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    ASK,
    "ask",
    r#"<path d="M2.6 4c0-.9.7-1.6 1.6-1.6h7.6c.9 0 1.6.7 1.6 1.6v5.2c0 .9-.7 1.6-1.6 1.6H7l-3 2.6v-2.6h0c-.8 0-1.4-.7-1.4-1.6z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/><path d="M5.2 5.4h5.6M5.2 7.6h3.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#
);
icon!(
    NOTES,
    "notes",
    r#"<path d="M3 4.5h10M3 8h10M3 11.5h6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
);
// A ticked box beside two lines: the action items.
icon!(
    CHECKLIST,
    "checklist",
    r#"<rect x="2.2" y="2.6" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M3.3 4.9l1 1 1.6-1.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><rect x="2.2" y="8.8" width="4.6" height="4.6" rx="1.2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M9.2 4.9h4.6M9.2 11.1h4.6" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#
);
// Two heads: the people in your meetings.
icon!(
    PEOPLE,
    "people",
    r#"<circle cx="6" cy="5.6" r="2.3" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M1.9 13c.4-2.2 2-3.5 4.1-3.5s3.7 1.3 4.1 3.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/><path d="M10.4 3.6a2.2 2.2 0 0 1 0 4.2M12 9.8c1.1.5 1.9 1.6 2.1 3.2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#
);
icon!(
    CHEVRON_LEFT,
    "chevron-left",
    r#"<path d="M9.8 3.8L5.6 8l4.2 4.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    CHEVRON_RIGHT,
    "chevron-right",
    r#"<path d="M6.2 3.8L10.4 8l-4.2 4.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    WAVE,
    "wave",
    r#"<path d="M2 8h.01M4.5 6v4M7 3.5v9M9.5 5.5v5M12 7v2M14 8h.01" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" fill="none"/>"#
);
icon!(
    GLOBE,
    "globe",
    r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M2.2 8h11.6M8 2c1.7 1.7 2.5 3.7 2.5 6S9.7 12.3 8 14C6.3 12.3 5.5 10.3 5.5 8S6.3 3.7 8 2z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    BOLT,
    "bolt",
    r#"<path d="M9 1.8L3.6 9h4l-.6 5.2L12.4 7h-4z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    DOWNLOAD,
    "download",
    r#"<path d="M8 2.5v7.5M5 7.2L8 10.2l3-3M3 12.5h10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    KEYBOARD,
    "keyboard",
    r#"<rect x="1.8" y="3.8" width="12.4" height="8.4" rx="2" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M4.6 6.6h.1M7.2 6.6h.1M9.8 6.6h.1M11.6 6.6h.1M4.6 9.4h6.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#
);
icon!(
    TRASH,
    "trash",
    r#"<path d="M3 4.6h10M6.2 4.6V3.2h3.6v1.4M4.4 4.6l.5 8.2h6.2l.5-8.2M6.8 7v3.8M9.2 7v3.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
icon!(
    LOCK,
    "lock",
    r#"<rect x="3.6" y="7" width="8.8" height="6.2" rx="1.6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M5.6 7V5.4a2.4 2.4 0 014.8 0V7" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#
);
icon!(
    PIN,
    "pin",
    r#"<path d="M6 2.8h4l-.6 3.6 2 2H4.6l2-2zM8 8.4v4.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
);
