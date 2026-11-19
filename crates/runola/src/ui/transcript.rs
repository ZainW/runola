//! The transcript, on its own card beside the meeting: who said what, and when. While the call
//! is still on, the same card shows that Runola is listening.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSpec, Transition, Tx, col, el, icon, memo, row, text};
use rune_kit::{Kit, Spinner, TextInput};

use crate::app::{App, Cited, Meeting, Reveal, Stage, Voice, speed_label};
use crate::ui::components::{Chrome, ChromeButton, clock, level_bar, message, rule, voice_disc};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CARD_RADIUS, MEDIUM, Pal, SEMIBOLD, mono, shade, ui};
use crate::ui::{actions, meeting};
use runola_core::search::Needle;

pub fn panel(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let needle = needle(s);
    // Each by its place in the whole transcript, which a filter doesn't change.
    let shown = shown(m, &needle);
    let count = match (m.transcript.len(), needle.is_empty()) {
        (0, _) => String::new(),
        (n, true) => format!("{n} turns"),
        (n, false) => format!("{} of {n}", shown.len()),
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
        .child(text(count).font(mono(11.0, 400.0)).color(p.tertiary).single_line())
        .child(el().grow(1.0))
        .child(
            ChromeButton::new("transcript-close", "Hide Transcript")
                .icon(&I::CLOSE, 13.0)
                .build(p)
                .on_press_tx(actions::toggle_transcript),
        );
    let body = match m.stage {
        Stage::Recording => listening(s, p),
        Stage::Transcribing | Stage::Writing => waiting(s, p, k, m),
        _ if m.transcript.is_empty() => el().w_full().grow(1.0).center().child(message(
            p,
            Some(&I::TRANSCRIPT),
            &["There is no transcript for this meeting."],
        )),
        _ if shown.is_empty() => el().w_full().grow(1.0).center().child(message(
            p,
            None,
            &[&format!("Nothing in the transcript matches “{}”", s.find.text.trim())],
        )),
        _ => {
            // Only the turns near the screen are built: a long meeting has thousands.
            // The line being played, when the find box leaves it showing.
            let current = playing_line(s, m).filter(|line| shown.binary_search(line).is_ok());
            let (id, dark) = (m.id.clone(), p.dark);
            let keys = shown.clone();
            let version = (m.id.as_str(), m.transcript.as_ptr() as usize, needle.as_str(), shown.len());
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
                    shown.len(),
                    ROW_ESTIMATE,
                    move |_: &App, i| Cow::Owned(turn_key(keys[i])),
                    move |s: &App, i| {
                        let (Some(m), Some(&line)) = (s.meeting(&id), shown.get(i)) else { return el() };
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
                });
            let mut body = col().w_full().grow(1.0).min_h(0.0).child(list);
            if !s.following && current.is_some() {
                body = body.child(back_to_now(p));
            }
            body
        }
    };
    let mut card = col()
        .key("transcript")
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
                    .color(p.tertiary)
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

/// The list of turns, and how much room a turn is reckoned to take before it is measured.
const TURNS: &str = "turns";
const ROW_ESTIMATE: f32 = 78.0;

fn turn_key(line: usize) -> String {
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
        .filter(|_| s.transcript_visible && s.following && (playing || reveal.is_some()))
        .and_then(|m| playing_line(s, m).filter(|line| shown(m, &needle(s)).binary_search(line).is_ok()));
    if let Some(line) = line
        && (reveal.is_some() || Some(line) != s.followed)
    {
        match reveal {
            Some(Reveal::Jump) => tx.scroll_center_in_instant(TURNS, turn_key(line)),
            _ => tx.scroll_center_in(TURNS, turn_key(line)),
        }
    }
    // Paused, nothing is followed, so playing again goes back to the line.
    s.followed = line.filter(|_| playing);
}

/// Over the bottom of a list scrolled away from playback: a way back to the line being played.
fn back_to_now(p: &Pal) -> El {
    row()
        .key("to-now-layer")
        .pin(Some(0.0), None, Some(0.0), Some(12.0))
        .justify_center()
        .transition(rune::Transition::offset(0.0, 6.0).combined(rune::Transition::opacity()))
        .child(
            row()
                .key("to-now")
                .role("button")
                .label("Back to Now")
                .help("Follow playback again")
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
                .child(icon(&I::TO_NOW, 12.0).color(p.accent))
                .child(text("Back to now").font(ui(12.5, MEDIUM)).color(p.text).single_line())
                .on_press_tx(actions::follow_again),
        )
}

/// How long a line a point of the notes led to stays lit, in seconds, and then takes to fade.
const LIT: f64 = 2.2;
pub const FADE: f64 = 0.3;

/// Goes to a moment a point of the notes cites, `ms` into the meeting: playback moves there
/// (playing on only if it was playing), the transcript opens if it was hidden, and the line said
/// then is scrolled to and lit for a moment.
pub fn show_moment(s: &mut App, tx: &mut Tx, ms: u64) {
    let Some((id, line)) = s.open().and_then(|m| Some((m.id.clone(), m.turn_at(ms)?))) else { return };
    s.seek(ms as f64 / 1000.0);
    let opened = !s.transcript_visible;
    if opened {
        tx.instant();
        s.transcript_visible = true;
    }
    // A find that hides the line would make it impossible to show.
    if let Some(m) = s.open()
        && shown(m, &needle(s)).binary_search(&line).is_err()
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
        tx.scroll_center_in_instant(TURNS, turn_key(line));
    } else {
        tx.scroll_center_in(TURNS, turn_key(line));
    }
    tx.wake_at(until);
}

/// Which lines of the transcript to show for what is typed in the find box, by position.
/// The transcript's lines are lowercased once and kept while it stays the same.
fn shown(m: &Meeting, needle: &str) -> Rc<Vec<usize>> {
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
            return lines.clone();
        }
        let finder = Needle::new(needle);
        let voices = m.voices();
        let named = |voice: Voice| voices.iter().position(|v| *v == voice).is_some_and(|i| names[i].contains(needle));
        let lines: Rc<Vec<usize>> = Rc::new(
            (0..m.transcript.len())
                .filter(|&i| needle.is_empty() || finder.is_in(&cache.lower[i]) || named(m.transcript[i].voice))
                .collect(),
        );
        cache.last = Some((needle.to_string(), names, lines.clone()));
        lines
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
                None if named => "Click to rename, on every line".to_string(),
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
                .color(if current { p.accent } else { p.tertiary })
                .single_line();
            // The time is a button: press it to hear this moment, while there is a recording.
            let at = t.at as f64;
            match m.playable() {
                true => el()
                    .key("at")
                    .role("button")
                    .label(format!("Play from {}", clock(t.at)))
                    .px(4.0)
                    .radius(4.0)
                    .hover(p.hover)
                    .help("Play from here")
                    .child(time)
                    .on_press(move |s: &mut App| s.play(Some(at))),
                false => el().key("at").px(4.0).child(time),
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
                // Dragging moves the knob; the audio follows when you let go.
                rune::Phase::Down | rune::Phase::Move => {
                    if let Some(playback) = &mut s.playback {
                        playback.position = at;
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
        .child(text(clock(m.seconds)).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
        .child(speed)
}

/// The call is still on: the clock, and proof that both sides are being heard.
fn listening(s: &App, p: &Pal) -> El {
    let live = s.live.as_ref();
    let (mic, system) = live.map_or((0.0, 0.0), |l| (l.mic, l.system));
    let bars_width = s.transcript_width - 2.0 * 24.0 - 56.0;
    let meter = |label: &str, key: &str, level: f32| {
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(text(label.to_string()).font(ui(12.0, MEDIUM)).color(p.secondary).w(48.0))
            .child(level_bar(p, key, level, bars_width))
    };
    let mut c = col()
        .key("listening")
        .w_full()
        .grow(1.0)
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
        .child(col().gap(10.0).child(meter("Me", "mic", mic)).child(meter("Others", "system", system)))
        .child(
            text("The transcript appears here when the call ends. Until then, nothing leaves this machine.")
                .font(ui(12.5, 400.0).lines(1.5))
                .color(p.secondary)
                .wrap(),
        );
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
                .color(p.tertiary)
                .wrap(),
        );
    }
    c
}

fn waiting(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let (line, detail) = match (m.stage, m.downloading) {
        (Stage::Transcribing, Some(_)) => ("Getting the models…", "Once, then it all happens here."),
        (Stage::Transcribing, None) if s.transcribes_here => {
            ("Transcribing on this machine…", "A few minutes for a long meeting.")
        }
        (Stage::Transcribing, None) => ("Transcribing…", "Soniox is transcribing it."),
        _ => ("The transcript is back.", "Writing your notes…"),
    };
    col()
        .key("waiting")
        .w_full()
        .grow(1.0)
        .center()
        .gap(6.0)
        .child(el().pb(6.0).child(Spinner::new().size(16.0).build(k)))
        .child(text(line).font(ui(12.5, MEDIUM)).color(p.text).single_line())
        .child(text(detail).font(ui(12.5, 400.0)).color(p.secondary).single_line())
}

fn find_box(s: &App, p: &Pal, k: &Kit) -> El {
    let input = TextInput::new(&s.find)
        .plain()
        .width(None)
        .height(30.0)
        .text_style(ui(13.0, 400.0))
        .placeholder("Find in transcript")
        .on_edit(|s: &mut App| &mut s.find)
        .on_key(|s: &mut App, ev: &rune::KeyEvent, _: &mut Tx| match ev.key {
            rune::Key::Escape => {
                s.find.clear();
                true
            }
            _ => false,
        })
        .build(k);
    el().w_full().padding(12.0).child(
        row()
            .key("find")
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
        assert_eq!(shown(m, "").len(), m.transcript.len());
        let found = shown(m, "discount");
        assert_eq!(*found, [9, 10]);
        assert!(Rc::ptr_eq(&found, &shown(m, "discount")), "asked again, it is the same list");
        let by_name = shown(m, "priya");
        assert!(by_name.iter().all(
            |&i| m.transcript[i].voice == Voice::Other(0) || m.transcript[i].text.to_lowercase().contains("priya")
        ));
        assert!(!by_name.is_empty());
        // Naming a voice is noticed though the transcript is the same.
        app.accept_guess(2);
        let m = app.open().unwrap();
        assert!(shown(m, "jonas").iter().any(|&i| m.transcript[i].voice == Voice::Other(2)));
    }
}
