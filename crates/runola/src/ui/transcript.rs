//! The transcript, on its own card beside the meeting: who said what, and when. While the call
//! is still on, the same card shows that Runola is listening.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Spinner, TextInput};

use crate::app::{App, Meeting, Stage, Turn, Voice};
use crate::ui::components::{ChromeButton, clock, level_bar, message, rule, voice_disc};
use crate::ui::icons as I;
use crate::ui::theme::LineHeight as _;
use crate::ui::theme::{CARD_RADIUS, MEDIUM, Pal, SEMIBOLD, mono, ui};
use crate::ui::{actions, meeting};

pub fn panel(s: &App, p: &Pal, k: &Kit, m: &Meeting) -> El {
    let needle = s.find.text.trim().to_lowercase();
    // Each with its place in the whole transcript, which a filter doesn't change.
    let turns: Vec<(usize, &Turn)> = m
        .transcript
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            needle.is_empty()
                || t.text.to_lowercase().contains(&needle)
                || m.voice_name(t.voice).to_lowercase().contains(&needle)
        })
        .collect();
    let count = match (m.transcript.len(), needle.is_empty()) {
        (0, _) => String::new(),
        (n, true) => format!("{n} turns"),
        (n, false) => format!("{} of {n}", turns.len()),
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
    // The line being said right now, while this meeting plays.
    let playing_turn = s
        .playback
        .as_ref()
        .filter(|playback| playback.id == m.id)
        .and_then(|playback| m.transcript.iter().rev().find(|t| t.at as f64 <= playback.position).map(|t| t.at));
    let body = match m.stage {
        Stage::Recording => listening(s, p),
        Stage::Transcribing | Stage::Writing => waiting(s, p, k, m),
        _ if m.transcript.is_empty() => el().w_full().grow(1.0).center().child(message(
            p,
            Some(&I::TRANSCRIPT),
            &["There is no transcript for this meeting."],
        )),
        _ if turns.is_empty() => el().w_full().grow(1.0).center().child(message(
            p,
            None,
            &[&format!("Nothing in the transcript matches “{}”", s.find.text.trim())],
        )),
        _ => {
            let mut rows = col().key("turns").w_full().px(16.0).pt(14.0).pb(16.0).gap(16.0);
            for (line, t) in turns {
                rows = rows.child(turn(s, p, k, m, line, t, Some(t.at) == playing_turn));
            }
            col()
                .key(format!("transcript-scroll-{}", m.id))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(rows)
                .scroll(ScrollSpec { stick_bottom: false })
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
    if m.seconds > 0 && !matches!(m.stage, Stage::Recording) {
        card = card.child(rule(p)).child(player(s, p, m));
    }
    if !m.transcript.is_empty() {
        card = card.child(find_box(s, p, k));
    }
    card
}

fn turn(s: &App, p: &Pal, k: &Kit, m: &Meeting, line: usize, t: &Turn, current: bool) -> El {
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
            // The time is a button: press it to hear this moment.
            let at = t.at as f64;
            el().key("at")
                .role("button")
                .label(format!("Play from {}", clock(t.at)))
                .px(4.0)
                .radius(4.0)
                .hover(p.hover)
                .help("Play from here")
                .child(
                    text(clock(t.at))
                        .font(mono(11.0, if current { 500.0 } else { 400.0 }))
                        .color(if current { p.accent } else { p.tertiary })
                        .single_line(),
                )
                .on_press(move |s: &mut App| s.play(Some(at)))
        });
    col()
        .key(format!("turn-{line}"))
        .w_full()
        .gap(4.0)
        .child(who)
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
    row()
        .key("player")
        .w_full()
        .h(40.0)
        .pl(8.0)
        .pr(14.0)
        .gap(8.0)
        .center_y()
        .child(
            ChromeButton::new("play", if playing { "Pause" } else { "Play Recording" })
                .icon(if playing { &I::PAUSE } else { &I::PLAY }, 13.0)
                .hint("Space")
                .build(p)
                .on_press_tx(actions::toggle_play),
        )
        .child(
            text(clock(position as u32)).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.secondary).single_line(),
        )
        .child(scrubber)
        .child(text(clock(m.seconds)).font(mono(11.0, 400.0).features("'tnum' 1")).color(p.tertiary).single_line())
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
        .child(col().gap(10.0).child(meter("You", "mic", mic)).child(meter("Others", "system", system)))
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
        (Stage::Transcribing, None) => ("Transcribing…", "Usually under a minute."),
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
