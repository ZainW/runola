//! The transcript, on its own card beside the meeting: who said what, and when. While the call
//! is still on, the same card shows that Runola is listening.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use rune::{Color, El, GrowthSpec, ScrollSpec, Transition, Tx, col, el, icon, memo, row, text};
use rune_kit::ScrollBar as _;
use rune_kit::{Kit, Spinner, TextInput};

use crate::app::{
    App, Cited, Meeting, Panel, Reveal, Rough, RoughKind, RoughLine, RoughState, Stage, Voice, speed_label,
};
use crate::heard::Which;
use crate::ui::components::{Chrome, ChromeButton, clock, level_history, message, rule, voice_disc};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CARD_RADIUS, MEDIUM, Pal, SEMIBOLD, mono, shade, ui};
use crate::ui::{actions, meeting};
use runola_core::search::Needle;

pub fn panel(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let needle = needle(s);
    // Each by its place in the whole transcript, which a filter doesn't change.
    let shown = shown(m, &needle);
    let turns = m.transcript.len();
    let rows_shown = shown.as_ref().map_or(turns, |found| found.len());
    let count = match (turns, &shown) {
        (0, _) => String::new(),
        (n, None) => format!("{n} turns"),
        (n, Some(found)) => format!("{} of {n}", found.len()),
    };
    let head = row()
        .key("transcript-head")
        .w_full()
        .h(44.0)
        .pl(16.0)
        .pr(8.0)
        .gap(8.0)
        .center_y()
        .child(icon(&I::TRANSCRIPT, 14.0).color(p.accent))
        .child(text("Transcript").font(ui(13.0, SEMIBOLD)).color(p.text).single_line())
        .child(text(count).font(mono(11.0, 400.0)).color(p.secondary).single_line())
        .child(el().grow(1.0))
        .child(
            ChromeButton::new("transcript-close", "Hide Transcript")
                .icon(&I::CLOSE, 13.0)
                .build(p)
                .on_press_tx(actions::toggle_transcript),
        );
    let body = match m.stage {
        Stage::Recording => listening(s, p, k),
        Stage::Transcribing | Stage::Writing => waiting(p),
        _ if m.transcript.is_empty() => el().w_full().grow(1.0).center().child(message(
            p,
            Some(&I::TRANSCRIPT),
            &[if m.stage == Stage::Unfinished {
                "There is no transcript yet."
            } else {
                "There is no transcript for this meeting."
            }],
        )),
        _ if rows_shown == 0 => el().w_full().grow(1.0).center().child(message(
            p,
            None,
            &[&format!("Nothing in the transcript matches “{}”", s.find.text.trim())],
        )),
        _ => {
            // Only the turns near the screen are built: a long meeting has thousands.
            // The line being played, when the find box leaves it showing.
            let current =
                playing_line(s, m).filter(|line| shown.as_ref().is_none_or(|f| f.binary_search(line).is_ok()));
            let (id, dark) = (m.id.clone(), p.dark);
            let keys = shown.clone();
            let version = (m.id.as_str(), m.transcript.as_ptr() as usize, needle.as_str(), rows_shown);
            // Each turn pads itself, so the one being played has room for its wash.
            let rows = col()
                .key(TURNS)
                .w_full()
                .px(6.0)
                .pt(6.0)
                .pb(8.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version(version)
                .virtual_rows(
                    rows_shown,
                    ROW_ESTIMATE,
                    move |_: &App, i| Cow::Owned(turn_key(keys.as_ref().map_or(i, |keys| keys[i]))),
                    move |s: &App, i| {
                        let Some(m) = s.meeting(&id) else { return el() };
                        let line = shown.as_ref().map_or(i, |lines| lines[i]);
                        if line >= m.transcript.len() {
                            return el();
                        }
                        let look = crate::ui::look(dark);
                        let lit = s.cited.as_ref().filter(|c| c.id == m.id && c.line == line).map(|c| c.fading);
                        turn(s, &look.p, &look.k, m, line, Some(line) == current, lit)
                    },
                );
            let list = col()
                .key(format!("transcript-scroll-{}", m.id))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(rows)
                .scroll(ScrollSpec { stick_bottom: false })
                // Scrolling by hand while it plays stops the list following playback.
                .on_wheel(|s: &mut App, wheel: rune::WheelEvent, _: &mut Tx| {
                    if s.following && wheel.dy != 0.0 && s.playback.as_ref().is_some_and(|p| p.playing) {
                        s.following = false;
                    }
                    false
                })
                .scroll_bar(k)
                // So does dragging the scroll bar, which sends no wheel.
                .on_any_press(|s: &mut App, _, at: rune::PointerEvent, _: &mut Tx| {
                    let on_bar = at.x > at.w - SCROLL_BAR_WIDTH && at.x <= at.w && at.y >= 0.0 && at.y <= at.h;
                    if on_bar && s.playback.as_ref().is_some_and(|p| p.playing) {
                        s.following = false;
                    }
                });
            let mut body = col().w_full().grow(1.0).min_h(0.0).child(list);
            if !s.following && current.is_some() {
                body = body.child(back_to_now(p));
            }
            body
        }
    };
    let mut card = col()
        .key(PANEL)
        .instant_changes()
        .w(s.transcript_width)
        .h_full()
        .min_h(0.0)
        .radius(CARD_RADIUS)
        .fill(p.paper)
        .border(1.0, p.line)
        .clip_rounded(CARD_RADIUS)
        .child(head)
        .child(rule(p))
        .child(body);
    if m.playable() && !matches!(m.stage, Stage::Recording) {
        card = card.child(rule(p)).child(player(s, p, m));
    } else if let Some(days) = m.audio_removed {
        card = card.child(rule(p)).child(
            row().key("audio-removed").w_full().h(40.0).px(16.0).center_y().child(
                text(format!("The recording was removed after {days} days."))
                    .font(ui(12.0, 400.0))
                    .color(p.secondary)
                    .single_line()
                    .truncate()
                    .min_w(0.0),
            ),
        );
    }
    if !m.transcript.is_empty() {
        card = card.child(find_box(s, p, k));
    }
    card
}

/// The transcript card: the scope its list is scrolled within.
pub const PANEL: &str = "transcript";

/// The list of turns, and how much room a turn is reckoned to take before it is measured.
pub const TURNS: &str = "turns";
const ROW_ESTIMATE: f32 = 78.0;
/// The strip at the list's trailing edge that the kit's scroll bar takes presses on.
const SCROLL_BAR_WIDTH: f32 = 14.0;

pub fn turn_key(line: usize) -> String {
    format!("turn-{line}")
}

/// The line being said right now, by its place in the transcript, while this meeting plays:
/// [`Meeting::turn_at`] the playhead, so before anyone speaks it is the first.
pub fn playing_line(s: &App, m: &Meeting) -> Option<usize> {
    let playback = s.playback.as_ref().filter(|playback| playback.id == m.id)?;
    m.turn_at((playback.position.max(0.0) * 1000.0) as u64)
}

/// What is typed in the find box, as it is looked for.
fn needle(s: &App) -> String {
    s.find.text.trim().to_lowercase()
}

/// Keeps the line being played in the middle of the list, once each time playback reaches a
/// new line, unless the list was scrolled away by hand; and goes to it when asked, playing or
/// not. A line the find box hides is left alone.
pub fn follow(s: &mut App, tx: &mut Tx) {
    let reveal = s.reveal.take();
    let playing = s.playback.as_ref().is_some_and(|p| p.playing);
    let line = s
        .open()
        .filter(|_| s.showing(Panel::Transcript) && s.following && (playing || reveal.is_some()))
        .and_then(|m| {
            playing_line(s, m).filter(|line| shown(m, &needle(s)).is_none_or(|lines| lines.binary_search(line).is_ok()))
        });
    if let Some(line) = line
        && (reveal.is_some() || Some(line) != s.followed)
    {
        match reveal {
            Some(Reveal::Jump) => tx.scroll_center_in_instant(PANEL, turn_key(line)),
            _ => tx.scroll_center_in(PANEL, turn_key(line)),
        }
    }
    // Paused, nothing is followed, so playing again goes back to the line.
    s.followed = line.filter(|_| playing);
}

/// Over the bottom of a list scrolled away from playback: a way back to the line being played.
fn back_to_now(p: &Pal) -> El {
    follow_pill(p, "to-now", "Back to now", &I::TO_NOW, "Follow playback again", actions::follow_again)
}

/// A pill over the bottom of a list scrolled away from where it would follow, to go back there:
/// playback's line in a finished transcript, the latest line in a rough one.
fn follow_pill(
    p: &Pal,
    key: &str,
    label: &str,
    glyph: &'static rune::Icon,
    help: &str,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    row()
        .key(format!("{key}-layer"))
        .pin(Some(0.0), None, Some(0.0), Some(12.0))
        .justify_center()
        .transition(rune::Transition::offset(0.0, 6.0).combined(rune::Transition::opacity()))
        .child(
            row()
                .key(key.to_string())
                .role("button")
                .focusable(true)
                .keyboard_focus_only()
                .label(label.to_string())
                .help(help.to_string())
                .h(30.0)
                .pl(10.0)
                .pr(12.0)
                .gap(6.0)
                .radius(15.0)
                .center_y()
                .fill(p.elevated)
                .border(1.0, p.line)
                .shadow(4.0, 14.0, shade(if p.dark { 0.4 } else { 0.1 }))
                .hover_group()
                .hover(p.selected)
                .press(p.selected)
                .child(icon(glyph, 12.0).color(p.accent))
                .child(text(label.to_string()).font(ui(12.5, MEDIUM)).color(p.text).single_line())
                .on_press_tx(press),
        )
}

/// How long a line jumped to (from a point of the notes, a search or an answer) stays lit, in
/// seconds, and then takes to fade.
pub const LIT: f64 = 2.2;
pub const FADE: f64 = 0.3;

/// Goes to a moment a point of the notes cites, `ms` into the meeting: playback moves there
/// (playing on only if it was playing), the transcript opens if it was hidden, and the line said
/// then is scrolled to and lit for a moment.
pub fn show_moment(s: &mut App, tx: &mut Tx, ms: u64) {
    let Some((id, line)) = s.open().and_then(|m| Some((m.id.clone(), m.turn_at(ms)?))) else { return };
    s.seek(ms as f64 / 1000.0);
    // In a window too narrow for it, the transcript floats over the card.
    let opened = !s.showing(Panel::Transcript);
    if opened {
        tx.instant();
        s.show_panel(Panel::Transcript);
    }
    // A find that hides the line would make it impossible to show.
    if let Some(m) = s.open()
        && shown(m, &needle(s)).is_some_and(|lines| lines.binary_search(&line).is_err())
    {
        s.find.clear();
    }
    let until = tx.clock() + LIT;
    s.cited = Some(Cited { id, line, until, fading: false });
    // A chosen moment brings the transcript back to following playback, as playing from a
    // line does; playback is at this line now, so following needn't scroll there again.
    s.following = true;
    s.followed = s.open().and_then(|m| playing_line(s, m));
    if opened {
        tx.scroll_center_in_instant(PANEL, turn_key(line));
    } else {
        tx.scroll_center_in(PANEL, turn_key(line));
    }
    tx.wake_at(until);
}

/// The matching turn positions, or `None` when the find box is empty and every turn shows.
fn shown(m: &Meeting, needle: &str) -> Option<Rc<Vec<usize>>> {
    if needle.is_empty() {
        return None;
    }
    let names: Vec<String> = m.voices().into_iter().map(|v| m.voice_name(v).to_lowercase()).collect();
    let key = (m.id.clone(), m.transcript.as_ptr() as usize, m.transcript.len());
    FOUND.with(|found| {
        let mut found = found.borrow_mut();
        let cache = match found.as_mut() {
            Some(cache) if cache.key == key => cache,
            _ => found.insert(Found {
                key,
                lower: m.transcript.iter().map(|t| t.text.to_lowercase()).collect(),
                last: None,
            }),
        };
        if let Some((for_needle, for_names, lines)) = &cache.last
            && for_needle == needle
            && *for_names == names
        {
            return Some(lines.clone());
        }
        let finder = Needle::new(needle);
        let voices = m.voices();
        let named = |voice: Voice| voices.iter().position(|v| *v == voice).is_some_and(|i| names[i].contains(needle));
        let lines: Rc<Vec<usize>> = Rc::new(
            (0..m.transcript.len())
                .filter(|&i| finder.is_in(&cache.lower[i]) || named(m.transcript[i].voice))
                .collect(),
        );
        cache.last = Some((needle.to_string(), names, lines.clone()));
        Some(lines)
    })
}

/// The open transcript's lines lowercased, and the last lines found in them.
struct Found {
    key: (String, usize, usize),
    lower: Vec<String>,
    last: Option<(String, Vec<String>, Rc<Vec<usize>>)>,
}

thread_local! {
    static FOUND: RefCell<Option<Found>> = const { RefCell::new(None) };
}

/// One turn, built again only when something it shows changes. A `lit` one is where a point of
/// the notes just led: `Some(false)` while it holds its light, `Some(true)` as it fades.
fn turn(s: &App, p: &Pal, k: &Kit, m: &Meeting, line: usize, current: bool, lit: Option<bool>) -> El {
    let t = &m.transcript[line];
    let index = match t.voice {
        Voice::You => None,
        Voice::Other(i) => Some(i),
    };
    let editing = s.renaming.as_ref().filter(|r| Some(r.voice) == index && r.line == Some(line));
    if editing.is_some() {
        return turn_row(s, p, k, m, line, current, lit);
    }
    let version = (
        &t.text,
        t.at,
        current,
        lit,
        m.voice_name(t.voice),
        m.guess(t.voice).map(|g| &g.name),
        m.working(),
        m.playable(),
        p.dark,
    );
    memo(turn_key(line), version, || turn_row(s, p, k, m, line, current, lit))
}

fn turn_row(s: &App, p: &Pal, k: &Kit, m: &Meeting, line: usize, current: bool, lit: Option<bool>) -> El {
    let t = &m.transcript[line];
    let index = match t.voice {
        Voice::You => None,
        Voice::Other(i) => Some(i),
    };
    let named = m.is_named(t.voice);
    let editing = s.renaming.as_ref().filter(|r| Some(r.voice) == index && r.line == Some(line));
    let name = match (editing, index.filter(|_| !m.working())) {
        (Some(renaming), _) => {
            el().px(6.0).ml(-6.0).radius(6.0).fill(p.hover).border(1.0, p.line).child(meeting::rename_field(
                k,
                &renaming.edit,
                160.0,
            ))
        }
        // A name is a button: naming a voice here names it on every line.
        (None, Some(i)) => el()
            .key("who")
            .role("button")
            .label(format!("Rename {}", m.voice_name(t.voice)))
            .shrink()
            .min_w(0.0)
            .px(4.0)
            .ml(-4.0)
            .radius(4.0)
            .hover(p.hover)
            .help(match m.guess(t.voice) {
                Some(guess) => format!("Click to say who this is. Maybe {}?", guess.name),
                None if named => format!("{}. Click to rename, on every line", m.voice_name(t.voice)),
                None => "Click to say who this is, on every line".to_string(),
            })
            .child(speaker_name(p, m, t.voice, named))
            .on_press(move |s: &mut App| meeting::start_renaming(s, i, Some(line))),
        (None, None) => speaker_name(p, m, t.voice, named),
    };
    let who = row()
        .gap(7.0)
        .center_y()
        .child(voice_disc(p, &m.voice_initials(t.voice), p.voice(index), 20.0))
        .child(name)
        .child({
            let time = text(clock(t.at))
                .font(mono(11.0, if current { 500.0 } else { 400.0 }))
                .color(if current { p.accent_ink } else { p.secondary })
                .single_line();
            // The time is a button: press it to hear this moment, while there is a recording.
            let at = t.at as f64;
            match m.playable() {
                true => el()
                    .key("at")
                    .role("button")
                    .label(format!("Play from {}", clock(t.at)))
                    .px(4.0)
                    .py(3.0)
                    .radius(4.0)
                    .hover(p.hover)
                    .help("Play from here")
                    .child(time)
                    .on_press(move |s: &mut App| s.play(Some(at))),
                false => el().key("at").px(4.0).py(3.0).child(time),
            }
        });
    let mut turn = col().key(turn_key(line)).w_full().gap(4.0).px(10.0).py(8.0).radius(8.0);
    if current {
        turn = turn.fill(p.accent_wash);
    }
    if let Some(fading) = lit {
        // Over the turn's own wash and under its words, out of its layout, so lighting it moves
        // nothing. It lands at once and fades out in place, even in this card of instant changes.
        turn = turn.child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .radius(8.0)
                .fill(p.accent.alpha(0.1))
                .opacity(if fading { 0.0 } else { 1.0 })
                .animated_changes()
                .transition(Transition::none()),
        );
    }
    turn.child(who)
        .child(text(t.text.clone()).font(ui(13.5, 400.0).lines(1.5)).color(p.text).wrap().selectable(true).pl(27.0))
}

fn speaker_name(p: &Pal, m: &Meeting, voice: Voice, named: bool) -> El {
    text(m.voice_name(voice))
        .font(ui(12.5, if named { SEMIBOLD } else { MEDIUM }))
        .color(if named { p.text } else { p.secondary })
        .single_line()
        .truncate()
        .shrink()
        .min_w(0.0)
}

/// Play, pause and scrub through the recording.
fn player(s: &App, p: &Pal, m: &Meeting) -> El {
    let playback = s.playback.as_ref().filter(|playback| playback.id == m.id);
    let (position, playing) = playback.map_or((0.0, false), |playback| (playback.position, playback.playing));
    let length = m.seconds as f64;
    let played = (position / length).clamp(0.0, 1.0) as f32;
    // Two bars sharing the width in proportion, with the knob between them.
    let bar = |share: f32, color| el().grow(share.max(0.0001)).h(3.0).radius(1.5).fill(color);
    let scrubber = row()
        .key("scrub")
        .role("slider")
        .label("Position in the recording")
        .grow(1.0)
        .min_w(0.0)
        .h(24.0)
        .center_y()
        .cursor(rune::Cursor::Pointer)
        .child(bar(played, p.accent))
        .child(el().size(9.0, 9.0).radius(4.5).fill(p.accent))
        .child(bar(1.0 - played, p.line))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, _: &mut Tx| {
            let at = (d.x / d.w.max(1.0)).clamp(0.0, 1.0) as f64 * length;
            match d.phase {
                rune::Phase::Down => {
                    // Where it was, to put back if the drag is cancelled.
                    d.data = s.playback.as_ref().map_or(0.0, |p| p.position as f32);
                    if let Some(playback) = &mut s.playback {
                        playback.position = at;
                    }
                }
                // Dragging moves the knob; the audio follows when you let go.
                rune::Phase::Move => {
                    if let Some(playback) = &mut s.playback {
                        playback.position = at;
                    }
                }
                rune::Phase::Up if d.cancelled() => {
                    if let Some(playback) = &mut s.playback {
                        playback.position = f64::from(d.data);
                    }
                }
                rune::Phase::Up => s.play(Some(at)),
            }
        });
    let transport = row()
        .gap(3.0)
        .center_y()
        .child(
            ChromeButton::new("skip-back", "Back 15 Seconds")
                .icon(&I::SKIP_BACK, 18.0)
                .inset("15")
                .hint("←")
                .build(p)
                .on_press_tx(actions::skip_back),
        )
        .child(
            ChromeButton::new("play", if playing { "Pause" } else { "Play Recording" })
                .icon(if playing { &I::PAUSE } else { &I::PLAY }, 13.0)
                .hint("Space")
                .build(p)
                .on_press_tx(actions::toggle_play),
        )
        .child(
            ChromeButton::new("skip-forward", "Forward 15 Seconds")
                .icon(&I::SKIP_FORWARD, 18.0)
                .inset("15")
                .hint("→")
                .build(p)
                .on_press_tx(actions::skip_forward),
        );
    let speed = ChromeButton::new("speed", speed_label(s.speed))
        .style(Chrome::Text)
        .on(s.speed != 1.0)
        .build(p)
        .px(0.0)
        .w(46.0)
        .justify_center()
        .label(format!("Playback Speed, {}", speed_label(s.speed)))
        .help("Playback speed")
        .on_press_tx(actions::cycle_speed);
    row()
        .key("player")
        .w_full()
        .h(40.0)
        .pl(6.0)
        .pr(6.0)
        .gap(8.0)
        .center_y()
        .child(transport)
        .child(
            text(clock(position as u32)).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line(),
        )
        .child(scrubber)
        .child(text(clock(m.seconds)).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line())
        .child(speed)
}

/// The widest a level history gets: the minute that is kept, and the level now.
const STRIP_MAX: f32 = (crate::heard::KEPT + 1) as f32 * 3.0 - 1.0;
/// The widest strip that fits the meeting's card at its narrowest, for when the transcript
/// card is hidden and the strips move there.
pub const STRIP_ON_PAGE: f32 = 276.0;

/// Proof that both sides are being heard: the last minute of each as a strip `strip_width`
/// wide, and under a side that has gone quiet while the other talks, for how long. The line's
/// place is kept while it isn't there, so nothing under the strips moves when it comes or goes.
pub fn heard_strips(s: &App, p: &Pal, strip_width: f32) -> El {
    let live = s.live.as_ref();
    let seconds = live.map_or(0.0, |l| l.base + (s.now - l.since).max(0.0));
    let quiet = live.and_then(|l| l.heard.gone_quiet(seconds));
    let meter = |label: &str, key: &str, which: Which, color: Color| {
        // The minute so far, then the level as it is now.
        let (side, level) = match (live, which) {
            (Some(l), Which::Mic) => (Some(&l.heard.mic), l.mic),
            (Some(l), Which::System) => (Some(&l.heard.system), l.system),
            (None, _) => (None, 0.0),
        };
        let mut samples: Vec<f32> = side.into_iter().flat_map(|side| side.samples()).collect();
        samples.push(level);
        let silent = quiet.filter(|(side, _)| *side == which).map(|(_, silent)| silent);
        let strip = level_history(p, key, &samples, strip_width, color)
            .role("meter")
            .label(label.to_string())
            .range_value(f64::from(level.clamp(0.0, 1.0)), 0.0, 1.0)
            .a11y_value(match silent {
                Some(silent) => format!("Nothing heard for {}", since(silent)),
                None if level > crate::heard::SILENT => "Sound coming through".to_string(),
                None => "Quiet".to_string(),
            });
        let mut under = el().h(QUIET_LINE);
        if let Some(silent) = silent {
            under = under.child(
                text(format!("Nothing heard for {}", since(silent)))
                    .key(format!("{key}-quiet"))
                    .font(ui(12.0, 400.0).features("'tnum' 1"))
                    .color(p.amber)
                    .single_line(),
            );
        }
        row()
            .gap(8.0)
            .items_start()
            .child(
                el().w(48.0)
                    .h(24.0)
                    .center_y()
                    .child(text(label.to_string()).font(ui(12.0, MEDIUM)).color(p.secondary)),
            )
            .child(col().child(strip).child(under))
    };
    // The room kept under the second strip is half the gap to whatever comes next.
    col().mb(-QUIET_LINE / 2.0).child(meter("Me", "mic", Which::Mic, p.voice(None))).child(meter(
        "Others",
        "system",
        Which::System,
        p.secondary,
    ))
}

/// The room kept under each strip for the line that says it has gone quiet.
const QUIET_LINE: f32 = 16.0;

/// How long a side has been silent, as the card counts it: "0:42", "1:05".
fn since(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The call is still on: the clock, and proof that both sides are being heard. With the rough
/// transcript on, what is being said, below them.
fn listening(s: &App, p: &Pal, k: &Kit) -> El {
    let live = s.live.as_ref();
    let rough = live.and_then(|l| l.rough.as_ref());
    // No wider than the minute that is kept, so the strip never has a stretch it can't fill.
    let strip_width = (s.transcript_width - 2.0 * 24.0 - 56.0).min(STRIP_MAX);
    let mut c = col()
        .key("listening")
        .w_full()
        .padding(24.0)
        .gap(18.0)
        .child(
            col()
                .gap(4.0)
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .child(el().size(7.0, 7.0).radius(3.5).fill(p.red))
                        .child(text("Recording").font(ui(12.0, SEMIBOLD)).color(p.red).single_line()),
                )
                .child(
                    text(clock(s.elapsed()))
                        .font(ui(34.0, SEMIBOLD).features("'tnum' 1").tracking(-0.6))
                        .color(p.text)
                        .single_line(),
                ),
        )
        .child(heard_strips(s, p, strip_width));
    if rough.is_none() {
        c = c.child(
            text("The transcript appears here when the call ends. Until then, nothing leaves this machine.")
                .font(ui(12.5, 400.0).lines(1.5))
                .color(p.secondary)
                .wrap(),
        );
    }
    if let Some(by) = live.and_then(|l| l.started_by.clone()) {
        c = c.child(
            text(format!("{by} started this recording. Stop it whenever you like."))
                .font(ui(12.0, 400.0))
                .color(p.amber)
                .wrap(),
        );
    }
    if let Some(source) = live.and_then(|l| l.source.clone()) {
        c = c.child(
            text(format!("Started because {source} opened the microphone."))
                .font(ui(12.0, 400.0))
                .color(p.secondary)
                .wrap(),
        );
    }
    match rough {
        None => c.grow(1.0),
        Some(rough) => col()
            .key("listening-rough")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(c.pb(20.0))
            .child(rule(p))
            .child(rough_transcript(s, p, k, rough)),
    }
}

/// The rough transcript, newest at the bottom. It follows what is said while scrolled to the
/// bottom, and stays put once you scroll up to read, pointing out what has come since.
fn rough_transcript(s: &App, p: &Pal, k: &Kit, rough: &Rough) -> El {
    let mut note = col().key("rough-note").w_full().px(16.0).py(12.0).gap(4.0).child(
        text("Rough transcript. The full one, with speakers, comes after the call.")
            .font(ui(12.0, MEDIUM).lines(1.4))
            .color(p.secondary)
            .wrap(),
    );
    if let RoughState::Failed(why) = &rough.state {
        note = note.child(
            text(format!("It stopped: {why}. The recording carries on."))
                .font(ui(11.5, 400.0).lines(1.4))
                .color(p.amber)
                .wrap(),
        );
    }
    let centred = |content: El| el().key("rough-waiting").w_full().grow(1.0).min_h(0.0).center().child(content);
    let body = match &rough.state {
        _ if !rough.lines.is_empty() => {
            let (count, dark) = (rough.lines.len(), p.dark);
            let line_of = |s: &App, i: usize| s.live.as_ref()?.rough.as_ref()?.lines.get(i).cloned();
            let rows = col()
                .key(ROUGH_LINES)
                .w_full()
                .px(16.0)
                .pt(14.0)
                .pb(4.0)
                .growth(GrowthSpec::default())
                .virtual_rows_version((rough.revision, count))
                .virtual_rows(
                    count,
                    ROUGH_ESTIMATE,
                    move |s: &App, i| Cow::Owned(line_of(s, i).map_or_else(String::new, |line| rough_key(line.id))),
                    move |s: &App, i| {
                        let Some(line) = line_of(s, i) else { return el() };
                        let look = crate::ui::look(dark);
                        let version = (&line.text, line.at, line.until, line.kind, dark);
                        memo(rough_key(line.id), version, || rough_line(&look.p, &line))
                    },
                );
            let list = col()
                .key(ROUGH_SCROLL)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(rows)
                .scroll(ScrollSpec { stick_bottom: true })
                .on_at_bottom(|s: &mut App, at: bool| {
                    let Some(live) = &mut s.live else { return };
                    let count = live.rough.as_ref().map_or(0, |rough| rough.lines.len());
                    live.rough_away = if at { None } else { Some(live.rough_away.unwrap_or(count)) };
                });
            let mut body = col().key("rough-body").w_full().grow(1.0).min_h(0.0).child(list);
            if s.live.as_ref().and_then(|live| live.rough_away).is_some_and(|seen| count > seen) {
                body = body.child(latest(p));
            }
            body
        }
        RoughState::GettingModels(percent) => centred(
            col()
                .items_center()
                .gap(6.0)
                .padding(24.0)
                .child(el().pb(6.0).child(Spinner::new().size(16.0).build(k)))
                .child(
                    text(match percent {
                        Some(percent) => format!("Getting the models… {percent}%"),
                        None => "Getting the models…".to_string(),
                    })
                    .font(ui(12.5, MEDIUM).features("'tnum' 1"))
                    .color(p.text)
                    .single_line(),
                )
                .child(
                    text("The rough transcript starts once they’re here. They download once, and the recording isn’t affected.")
                        .font(ui(12.5, 400.0).lines(1.5))
                        .color(p.secondary)
                        .wrap()
                        .max_w(280.0)
                        .align(rune::Align::Center),
                ),
        ),
        RoughState::Starting => centred(
            col()
                .items_center()
                .gap(6.0)
                .child(el().pb(6.0).child(Spinner::new().size(16.0).build(k)))
                .child(text("Starting the rough transcript…").font(ui(12.5, MEDIUM)).color(p.text).single_line()),
        ),
        RoughState::Listening => centred(message(p, None, &["Listening. What’s said shows here a few seconds later."])),
        RoughState::Failed(_) => {
            centred(message(p, None, &["The full transcript still comes after the call, as it always does."]))
        }
    };
    let mut c = col().key("rough").w_full().grow(1.0).min_h(0.0).child(note);
    if !rough.lines.is_empty() {
        // The lines scroll under it.
        c = c.child(rule(p));
    }
    c.child(body)
}

/// The rough transcript's scroll and its list, and how much room a line is reckoned to take.
const ROUGH_SCROLL: &str = "rough-scroll";
const ROUGH_LINES: &str = "rough-lines";
const ROUGH_ESTIMATE: f32 = 64.0;

fn rough_key(id: u64) -> String {
    format!("rough-{id}")
}

/// Over the bottom of the rough transcript, scrolled up while more was said: back to the latest.
fn latest(p: &Pal) -> El {
    follow_pill(
        p,
        "rough-latest",
        "Latest",
        &I::TO_LATEST,
        "Back to what’s being said",
        |s: &mut App, tx: &mut Tx| {
            tx.scroll_to_bottom(ROUGH_SCROLL);
            if let Some(live) = &mut s.live {
                live.rough_away = None;
            }
        },
    )
}

/// One line of the rough transcript: which side said it, when, and what it sounded like; or
/// where some of the call was skipped.
fn rough_line(p: &Pal, line: &RoughLine) -> El {
    if line.kind == RoughKind::Skipped {
        return row().key(rough_key(line.id)).w_full().pb(14.0).child(
            text(format!("Skipped {}–{} to keep up", clock(line.at), clock(line.until)))
                .font(ui(11.5, 400.0).features("'tnum' 1"))
                .color(p.amber)
                .single_line(),
        );
    }
    let me = line.kind == RoughKind::Me;
    let who = row()
        .gap(8.0)
        .center_y()
        .child(
            text(if me { "Me" } else { "Others" })
                .font(ui(12.0, if me { MEDIUM } else { 400.0 }))
                .color(if me { p.text } else { p.secondary })
                .single_line(),
        )
        .child(text(clock(line.at)).font(mono(11.0, 400.0)).color(p.secondary).single_line());
    col()
        .key(rough_key(line.id))
        .w_full()
        .gap(3.0)
        .pb(14.0)
        .child(who)
        .child(text(line.text.clone()).font(ui(13.5, 400.0).lines(1.5)).color(p.secondary).wrap().selectable(true))
}

/// While the meeting is written up. The notes card says how it is going; this only says
/// where the transcript will be.
fn waiting(p: &Pal) -> El {
    el().key("waiting")
        .w_full()
        .grow(1.0)
        .center()
        .padding(24.0)
        .child(text("The transcript shows here once it’s done.").font(ui(12.5, 400.0)).color(p.secondary).wrap())
}

fn find_box(s: &App, p: &Pal, k: &Kit) -> El {
    let input = TextInput::new(&s.find)
        .plain()
        .width(None)
        .height(30.0)
        .text_style(ui(13.0, 400.0))
        .placeholder("Find in transcript")
        .on_edit(|s: &mut App| &mut s.find)
        .on_key(|s: &mut App, ev: &rune::KeyEvent, tx: &mut Tx| match ev.key {
            // Escape clears the words and gives the keyboard back to the page. Empty, it goes
            // on to put away a transcript floating over the card.
            rune::Key::Escape if !s.find.text.is_empty() || s.floating() != Some(Panel::Transcript) => {
                tx.instant();
                s.find.clear();
                tx.blur();
                true
            }
            _ => false,
        });
    // Floating over the card, the field takes the focus, so Space doesn't press Hide Transcript.
    let input = if s.floating() == Some(Panel::Transcript) { input.autofocus() } else { input }.build(k);
    el().w_full().padding(12.0).child(
        row()
            .key("transcript-find")
            .w_full()
            .h(38.0)
            .pl(12.0)
            .pr(8.0)
            .gap(6.0)
            .center_y()
            .radius(10.0)
            .fill(p.elevated)
            .border(1.0, p.line)
            .child(icon(&I::SEARCH, 12.0).color(p.tertiary))
            .child(input.grow(1.0).shrink().min_w(0.0)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Playback;

    #[test]
    fn opening_the_transcript_does_not_build_its_find_index() {
        let meeting = crate::fixtures::library().remove(0);
        assert!(shown(&meeting, "").is_none());
        FOUND.with(|cache| assert!(cache.borrow().is_none()));
        let found = shown(&meeting, "pricing").unwrap();
        assert!(!found.is_empty());
        FOUND.with(|cache| assert!(cache.borrow().is_some()));
    }

    #[test]
    fn a_citation_reveals_its_turn_in_the_panel() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let line = 9;
        let ms = u64::from(app.open().unwrap().transcript[line].at) * 1000;
        let mut rt = rune::Runtime::new(
            app,
            |s, _| {
                let look = crate::ui::look(false);
                panel(s, &look.p, &look.k, s.open().unwrap())
            },
            (380.0, 400.0),
            rune::Env::new(false, 1.0),
        );
        let key = turn_key(line);
        let visible = |rt: &rune::Runtime<App>| {
            rt.elements().into_iter().any(|el| el.key.as_deref() == Some(key.as_str()) && el.visible[3] > 0.0)
        };
        rt.frame(0.0);
        assert!(!visible(&rt));
        rt.update(|s, tx| show_moment(s, tx, ms));
        rt.settle_all();
        rt.frame(1.0 / 60.0);
        assert!(visible(&rt));
    }

    #[test]
    fn the_line_being_played_is_the_last_one_started() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let at = |app: &App| playing_line(app, app.open().unwrap());
        assert_eq!(at(&app), None, "nothing is playing");
        let first = app.open().unwrap().transcript[0].at as f64;
        // Before the first line it is the first, as a point citing that moment leads there.
        for (position, line) in [(0.0, Some(0)), (first, Some(0)), (first + 0.5, Some(0)), (1e9, Some(13))] {
            app.playback = Some(Playback { id: "roadmap".into(), position, playing: true });
            assert_eq!(at(&app), line, "at {position}");
        }
        app.playback = Some(Playback { id: "dana".into(), position: 1e9, playing: true });
        assert_eq!(at(&app), None, "another meeting is playing");
    }

    #[test]
    fn the_find_box_matches_words_and_names_and_keeps_what_it_found() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.select("roadmap");
        let m = app.open().unwrap();
        assert!(shown(m, "").is_none());
        let found = shown(m, "discount").unwrap();
        assert_eq!(*found, [9, 10]);
        assert!(Rc::ptr_eq(&found, &shown(m, "discount").unwrap()), "asked again, it is the same list");
        let by_name = shown(m, "priya").unwrap();
        assert!(by_name.iter().all(
            |&i| m.transcript[i].voice == Voice::Other(0) || m.transcript[i].text.to_lowercase().contains("priya")
        ));
        assert!(!by_name.is_empty());
        // Naming a voice is noticed though the transcript is the same.
        app.accept_guess(2);
        let m = app.open().unwrap();
        assert!(shown(m, "jonas").unwrap().iter().any(|&i| m.transcript[i].voice == Voice::Other(2)));
    }
}
