//! The settings sheet's Assistants and Command line pages, and what their controls do. Unlike
//! the rest of the sheet these act as you click: connecting an assistant runs its own command
//! line or edits its settings file, and the row says how that went.

use rune::{El, Tx, col, el, row, text};
use rune_kit::{Kit, Spinner, Switch};
use runola_cli::clients::{ByHand, Client, Entry};
use runola_core::assistants::Access;

use crate::app::{App, ClientRow, Link, SettingsDraft};
use crate::ui::components::{Chrome, ChromeButton, action_button, rule};
use crate::ui::icons as I;
use crate::ui::theme::{LineHeight, MEDIUM, Pal, SEMIBOLD, mono, serif, ui};

/// What the sheet knows about assistants when it opens: their switches, each assistant here,
/// what they did lately, and the two background settings.
pub struct Opening {
    pub assistants: bool,
    pub access: std::collections::BTreeSet<Access>,
    pub clients: Vec<ClientRow>,
    pub activity: Vec<(String, String)>,
    pub autostart: bool,
    pub cli: Option<bool>,
}

pub fn opening(config: &runola_core::config::Config) -> Opening {
    let connected = runola_cli::clients::connected();
    let clients = Client::ALL
        .into_iter()
        .filter(|c| c.installed() || connected.contains(c))
        .map(|client| ClientRow {
            client,
            found: client.installed(),
            link: if connected.contains(&client) {
                Link::On
            } else if client.has_entry_by_hand() {
                Link::ByHandDone
            } else {
                Link::Off
            },
        })
        .collect();
    let activity = runola_core::assistants::recent(3).unwrap_or_default().iter().map(activity_line).collect();
    Opening {
        assistants: config.assistants.enabled,
        access: config.assistants.access.clone(),
        clients,
        activity,
        autostart: runola_cli::system::autostart_enabled(),
        cli: runola_cli::system::cli_offered().then(runola_cli::system::cli_installed),
    }
}

/// One thing an assistant did, as the page lists it: ("Claude Code read Weekly sync", "Tue 14:03").
fn activity_line(entry: &runola_core::assistants::Entry) -> (String, String) {
    let did = match entry.tool.as_str() {
        "list_meetings" => "listed your meetings",
        "search_meetings" => "searched your meetings",
        "read_meeting" | "read meeting" => "read",
        "read_transcript" | "read transcript" => "read the transcript of",
        "read notes" => "read the notes of",
        "rename_speaker" => "named a speaker in",
        "retitle_meeting" => "retitled",
        "write_up_meeting" => "wrote up",
        "rewrite_notes" => "rewrote the notes of",
        "start_recording" => "started recording",
        "stop_recording" => "stopped recording",
        "recording_status" => "checked on recording",
        tool if tool.starts_with("prompt ") => "used a prompt",
        _ => "checked what it may do",
    };
    // "2026-11-10 09.00 Weekly sync" is the meeting called "Weekly sync".
    let meeting = match entry.meetings.as_slice() {
        [one] if !did.ends_with("meetings") => format!(" {}", one.get(17..).unwrap_or(one)),
        _ => String::new(),
    };
    let refused = if entry.ok { "" } else { ", which wasn’t allowed" };
    let at = entry.at.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%a %H:%M").to_string();
    (format!("{} {did}{meeting}{refused}", entry.client), at)
}

// MARK: What the controls do

fn draft(s: &mut App) -> Option<&mut SettingsDraft> {
    s.settings.as_mut()
}

/// How the sheet starts its line about a save that failed.
const SAVE_FAILED: &str = "Couldn’t save";

/// Saves a change to the settings file as written, so keys from the environment stay out of it.
/// False when it couldn't be saved, which the sheet then says; a preview (headless scenes, with
/// no engine) changes nothing on disk and counts as saved.
pub(crate) fn change_settings(s: &mut App, change: impl FnOnce(&mut runola_core::config::Config)) -> bool {
    if s.engine.is_none() {
        return true;
    }
    let saved = runola_core::config::Config::load_file().and_then(|mut config| {
        change(&mut config);
        config.save()
    });
    let Some(draft) = draft(s) else { return saved.is_ok() };
    match &saved {
        Err(e) => draft.problem = Some(format!("{SAVE_FAILED}: {e:#}")),
        // A save that works after one that didn't takes the complaint back.
        Ok(()) if draft.problem.as_deref().is_some_and(|p| p.starts_with(SAVE_FAILED)) => draft.problem = None,
        Ok(()) => {}
    }
    saved.is_ok()
}

pub fn toggle_assistants(s: &mut App) {
    let Some(on) = draft(s).map(|d| {
        d.assistants = !d.assistants;
        d.assistants
    }) else {
        return;
    };
    if !change_settings(s, |config| config.assistants.enabled = on)
        && let Some(d) = draft(s)
    {
        d.assistants = !on;
    }
}

fn toggle_access(s: &mut App, access: Access) {
    let Some(before) = draft(s).map(|d| d.access.clone()) else { return };
    let Some(granted) = draft(s).map(|d| {
        if !d.access.remove(&access) {
            d.access.insert(access);
        }
        d.access.clone()
    }) else {
        return;
    };
    if !change_settings(s, |config| config.assistants.access = granted)
        && let Some(d) = draft(s)
    {
        d.access = before;
    }
}

/// Connects (or disconnects) one assistant, off the app's thread: `claude mcp add` alone takes a
/// moment to start.
fn link(s: &mut App, at: usize, connect: bool) {
    let real = s.engine.is_some();
    let Some(row) = draft(s).and_then(|d| d.clients.get_mut(at)) else { return };
    row.link = Link::Working { connecting: connect };
    let client = row.client;
    let work = move || -> Link {
        if !real {
            return if connect { Link::On } else { Link::Off };
        }
        let done = match connect {
            true => Entry::this_program(None).and_then(|entry| client.connect(&entry)),
            false => client.disconnect(),
        };
        match done {
            Ok(()) if connect => Link::On,
            Ok(()) => Link::Off,
            Err(e) => match e.downcast_ref::<ByHand>() {
                Some(by_hand) => Link::ByHand {
                    file: by_hand.file.clone(),
                    snippet: by_hand.snippet.clone(),
                    why: by_hand.why.clone(),
                },
                None => Link::Failed(format!("{e:#}")),
            },
        }
    };
    // Lands even if the sheet was closed meanwhile: the assistant is connected either way.
    let land = move |s: &mut App, link: Link| {
        if link == Link::On {
            // Connecting one means assistants are wanted: turn them on, as `runola assistants
            // connect` does.
            if let Some(d) = s.settings.as_mut() {
                d.assistants = true;
            }
            change_settings(s, |config| config.assistants.enabled = true);
            s.say(format!("Connected {}. Restart it if it’s open.", client.name()));
        } else if let (Link::Failed(why), None) = (&link, &s.settings) {
            s.say(format!("Couldn’t change {}: {why}", client.name()));
        }
        if let Some(row) = s.settings.as_mut().and_then(|d| d.clients.iter_mut().find(|r| r.client == client)) {
            row.link = link;
        }
    };
    if let Some(now) = crate::desktop::in_background(work, land) {
        now(s);
    }
}

fn set_link(s: &mut App, at: usize, link: Link) {
    if let Some(row) = draft(s).and_then(|d| d.clients.get_mut(at)) {
        row.link = link;
    }
}

/// Said under the sheet when macOS wants starting at login allowed by hand.
const LOGIN_ITEM_APPROVAL: &str =
    "macOS needs you to allow this: turn Runola on in System Settings, General, Login Items.";

const AUTOSTART_FAILED: &str = "Couldn’t change starting at login";

pub fn toggle_autostart(s: &mut App) {
    let Some(on) = draft(s).map(|d| !d.autostart) else { return };
    let real = s.engine.is_some();
    let outcome = if real { runola_cli::system::set_autostart(on) } else { Ok(()) };
    let Some(d) = draft(s) else { return };
    // Said in the sheet: a toast would land behind it.
    match outcome {
        Err(e) => d.problem = Some(format!("{AUTOSTART_FAILED}: {e:#}")),
        Ok(()) => {
            d.autostart = if real { runola_cli::system::autostart_enabled() } else { on };
            // Only what was said about this goes; a problem with the settings file stays.
            if d.problem.as_deref().is_some_and(|p| p == LOGIN_ITEM_APPROVAL || p.starts_with(AUTOSTART_FAILED)) {
                d.problem = None;
            }
            if real && on && runola_cli::system::autostart_needs_approval() {
                d.problem = Some(LOGIN_ITEM_APPROVAL.into());
                runola_cli::system::open_login_items();
            }
        }
    }
}

fn toggle_cli(s: &mut App) {
    let Some(on) = draft(s).and_then(|d| d.cli).map(|on| !on) else { return };
    if s.engine.is_some()
        && let Err(e) = runola_cli::system::set_cli(on)
    {
        return s.say(format!("Couldn’t change that: {e:#}"));
    }
    if let Some(d) = draft(s) {
        d.cli = Some(on);
    }
    s.say(if on { "runola is on your PATH" } else { "Took ~/.local/bin/runola away" });
}

// MARK: The pages

/// A page's title and what it's for.
pub fn heading(p: &Pal, title: &str, about: &str) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(title.to_string()).font(serif(18.0, SEMIBOLD)).color(p.text))
        .child(text(about.to_string()).font(ui(12.5, 400.0)).color(p.secondary).wrap())
}

/// A group of rows in a hairline box, ruled between.
pub(crate) fn rows(p: &Pal, key: &str, items: Vec<El>) -> El {
    let mut c = col().key(key.to_string()).w_full().radius(10.0).border(1.0, p.line);
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            c = c.child(rule(p));
        }
        c = c.child(item);
    }
    c
}

fn label(p: &Pal, title: &str) -> El {
    text(title.to_string()).font(ui(12.0, MEDIUM)).color(p.text)
}

fn note(p: &Pal, line: &str) -> El {
    text(line.to_string()).font(ui(12.0, 400.0)).color(p.secondary).wrap()
}

/// A row that is a switch: all of it toggles, not only the small switch drawn at its end, and
/// the row is what the keyboard focuses. The switch handles its own press too, since a click on
/// it lands there.
pub(crate) fn switch_row(
    p: &Pal,
    k: &Kit,
    key: &str,
    title: &str,
    about: &str,
    on: bool,
    flip: impl Fn(&mut App) + 'static,
) -> El {
    let flip = std::rc::Rc::new(flip);
    let toggle = flip.clone();
    row()
        .key(key.to_string())
        .role("switch")
        .label(title.to_string())
        .description(about.to_string())
        .checked(on)
        .focusable(true)
        .keyboard_focus_only()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .hover(p.hover)
        .press(p.hover)
        .on_press(move |s: &mut App| flip(s))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text(title.to_string()).font(ui(12.5, MEDIUM)).color(p.text).wrap())
                .child(text(about.to_string()).font(ui(11.5, 400.0)).color(p.secondary).wrap()),
        )
        .child(
            el().a11y_hidden()
                .child(Switch::new(on).flat().on_toggle(move |s: &mut App| toggle(s)).build(k).focusable(false)),
        )
}

/// Something to copy: a command or the lines to paste into a file.
pub(crate) fn snippet(p: &Pal, key: &str, body: &str) -> El {
    let copied = body.to_string();
    row()
        .key(key.to_string())
        .w_full()
        .pl(12.0)
        .pr(6.0)
        .py(6.0)
        .gap(8.0)
        .radius(8.0)
        .fill(p.well)
        .border(1.0, p.line)
        .child(
            text(body.to_string())
                .font(mono(11.5, 400.0).lines(1.55))
                .color(p.text)
                .wrap()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .pt(3.0),
        )
        .child(
            ChromeButton::new(format!("{key}-copy"), "Copy")
                .icon(&I::COPY, 13.0)
                .style(Chrome::Text)
                .build(p)
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    tx.copy(copied.clone());
                    s.say("Copied");
                }),
        )
}

fn dot(p: &Pal, link: &Link) -> El {
    let color = match link {
        Link::On | Link::ByHandDone => p.green,
        Link::ByHand { .. } => p.amber,
        Link::Failed(_) => p.red,
        _ => p.strong_line,
    };
    el().size(7.0, 7.0).radius(3.5).fill(color).a11y_hidden()
}

fn client_row(p: &Pal, k: &Kit, at: usize, row_: &ClientRow) -> El {
    let name = row_.client.name();
    let key = row_.client.key();
    let (status, tint) = match &row_.link {
        Link::On => ("Connected".to_string(), p.secondary),
        Link::ByHandDone => ("Set up by hand, so Runola leaves it alone".to_string(), p.secondary),
        Link::Working { connecting: true } => ("Connecting…".to_string(), p.secondary),
        Link::Working { connecting: false } => ("Disconnecting…".to_string(), p.secondary),
        Link::ByHand { why, .. } => (format!("{why}, so Runola left it alone. Paste this in yourself:"), p.amber),
        Link::Failed(why) => (why.clone(), p.red),
        Link::Off if row_.found => ("On this computer, not connected".to_string(), p.secondary),
        Link::Off => ("Not on this computer any more".to_string(), p.secondary),
    };
    let action = match &row_.link {
        Link::Working { .. } => Spinner::new().size(14.0).build(k),
        Link::On => action_button(p, format!("{key}-disconnect"), None, "Disconnect", false, true)
            .on_press(move |s: &mut App| link(s, at, false)),
        Link::ByHand { .. } => action_button(p, format!("{key}-added"), None, "I’ve added it", false, true)
            .on_press(move |s: &mut App| set_link(s, at, Link::ByHandDone)),
        Link::ByHandDone => el(),
        Link::Off | Link::Failed(_) if row_.found => action_button(
            p,
            format!("{key}-connect"),
            None,
            if matches!(row_.link, Link::Failed(_)) { "Try again" } else { "Connect" },
            false,
            true,
        )
        .on_press(move |s: &mut App| link(s, at, true)),
        _ => el(),
    };
    let mut c = col().key(format!("client-{key}")).w_full().px(12.0).py(10.0).gap(8.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(dot(p, &row_.link))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text(name).font(ui(12.5, MEDIUM)).color(p.text))
                    .child(text(status).font(ui(11.5, 400.0)).color(tint).wrap()),
            )
            .child(action),
    );
    if let Link::ByHand { snippet: lines, .. } = &row_.link {
        c = c.child(snippet(p, &format!("{key}-snippet"), lines));
    }
    c
}

pub fn assistants_page(p: &Pal, k: &Kit, d: &SettingsDraft) -> Vec<El> {
    let mut out = vec![
        heading(
            p,
            "Assistants",
            "Claude Code, Codex and others can read your meetings when you ask them. They run on this computer and reach Runola directly, never through a server.",
        ),
        rows(
            p,
            "assistants-switch",
            vec![switch_row(
                p,
                k,
                "assistants-on",
                "Let assistants use Runola",
                if d.assistants {
                    "Turning this off stops every assistant at once; they stay connected."
                } else {
                    "Off. Nothing can reach your meetings."
                },
                d.assistants,
                toggle_assistants,
            )],
        ),
    ];
    if !d.assistants {
        return out;
    }

    let mut here: Vec<El> = d.clients.iter().enumerate().map(|(at, r)| client_row(p, k, at, r)).collect();
    // Any other assistant that takes MCP servers.
    let mut other = col().key("client-other").w_full().px(12.0).py(10.0).gap(8.0).child(
        row()
            .w_full()
            .gap(12.0)
            .center_y()
            .child(dot(p, &Link::Off))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(text("Another assistant").font(ui(12.5, MEDIUM)).color(p.text))
                    .child(text("Any app that takes MCP servers").font(ui(11.5, 400.0)).color(p.secondary)),
            )
            .child(
                ChromeButton::new("other-setup", if d.other { "Hide" } else { "Show setup" })
                    .style(Chrome::Text)
                    .build(p)
                    .on_press(|s: &mut App| {
                        if let Some(d) = s.settings.as_mut() {
                            d.other = !d.other;
                        }
                    }),
            ),
    );
    if d.other {
        let entry =
            Entry::this_program(None).unwrap_or_else(|_| Entry { command: "runola".into(), args: vec!["mcp".into()] });
        other = other.child(snippet(p, "other-snippet", &runola_cli::clients::snippet(&entry)));
    }
    here.push(other);
    out.push(col().w_full().gap(8.0).child(label(p, "On this computer")).child(rows(p, "clients", here)));

    let levels: Vec<El> = Access::ALL
        .into_iter()
        .map(|access| {
            let (title, about) = match access {
                Access::Read => ("Read meetings", "Your notes, the finished notes and transcripts. Never audio."),
                Access::Edit => ("Name speakers and retitle meetings", "Never your own notes."),
                Access::WriteUp => {
                    ("Write meetings up", "With the transcription and notes services set here. Costs money.")
                }
                Access::Record => {
                    ("Start and stop recordings", "Runola always shows it, and says which assistant started it.")
                }
            };
            switch_row(p, k, &format!("access-{}", access.name()), title, about, d.access.contains(&access), move |s| {
                toggle_access(s, access)
            })
        })
        .collect();
    out.push(
        col()
            .w_full()
            .gap(8.0)
            .child(label(p, "They may"))
            .child(rows(p, "access", levels))
            .child(note(p, "Never: delete meetings, hear the audio, see where files are, or read your keys.")),
    );

    let mut lately = col().key("lately").w_full().gap(6.0).child(label(p, "Lately"));
    if d.activity.is_empty() {
        lately = lately.child(note(p, "Nothing yet. What assistants read shows here, never what was in it."));
    }
    for (what, at) in &d.activity {
        lately = lately.child(
            row()
                .w_full()
                .gap(12.0)
                .child(text(what.clone()).font(ui(12.0, 400.0)).color(p.secondary).wrap().grow(1.0).shrink().min_w(0.0))
                .child(text(at.clone()).font(mono(11.0, 400.0)).color(p.secondary).single_line()),
        );
    }
    out.push(lately);
    out
}

pub fn command_line_page(p: &Pal, k: &Kit, d: &SettingsDraft) -> Vec<El> {
    let (status, button) = match d.cli {
        Some(true) => ("Linked at ~/.local/bin/runola", Some("Remove")),
        Some(false) => ("Not on your PATH yet", Some("Install")),
        None => ("Installed with Runola, at ~/.local/bin/runola", None),
    };
    let on_path = d.cli != Some(false);
    let mut install = row()
        .key("cli")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(12.0)
        .center_y()
        .child(dot(p, if on_path { &Link::On } else { &Link::Off }))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(text("runola").font(mono(12.5, 500.0)).color(p.text))
                .child(text(status).font(ui(11.5, 400.0)).color(p.secondary)),
        );
    if let Some(title) = button {
        install = install.child(action_button(p, "cli-toggle", None, title, false, true).on_press(toggle_cli));
    }
    let mut out = vec![
        heading(
            p,
            "Command line",
            "Everything Runola does, from a terminal: record, show, search, write up. Assistants don’t need it; they find Runola by themselves.",
        ),
        rows(p, "cli-rows", vec![install]),
    ];
    if on_path {
        out.push(col().w_full().gap(8.0).child(label(p, "Try")).child(snippet(p, "try-show", "runola show last")));
    }
    out.push(rows(
        p,
        "background",
        vec![switch_row(
            p,
            k,
            "autostart",
            "Start Runola when you log in",
            "With no window, so hotkeys and assistants always find it.",
            d.autostart,
            toggle_autostart,
        )],
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Page, SettingsDraft};
    use rune::TextEdit;

    /// The settings sheet open on the made-up assistants, with no library: nothing is written.
    fn open() -> App {
        let o = crate::fixtures::assistants();
        let draft = SettingsDraft {
            page: Page::Assistants,
            assistants: o.assistants,
            access: o.access,
            clients: o.clients,
            other: false,
            activity: o.activity,
            autostart: o.autostart,
            cli: o.cli,
            soniox_key: TextEdit::new(""),
            notes_url: TextEdit::new(""),
            notes_model: TextEdit::new(""),
            notes_key: TextEdit::new(""),
            notes: Default::default(),
            local: false,
            local_model: runola_core::config::LocalModel::Parakeet,
            language: "en".into(),
            library: "~/Documents/Runola".into(),
            library_was: "~/Documents/Runola".into(),
            microphone: None,
            microphones: vec![],
            recording: Default::default(),
            live: false,
            live_download: 0,
            live_fetch: Default::default(),
            model_download: 0,
            model_fetch: Default::default(),
            freed: 0,
            problem: None,
        };
        App { settings: Some(draft), ..App::default() }
    }

    fn row(s: &App, client: Client) -> Link {
        s.settings.as_ref().unwrap().clients.iter().find(|r| r.client == client).unwrap().link.clone()
    }

    #[test]
    fn connecting_turns_assistants_on_and_says_so() {
        let mut s = open();
        s.settings.as_mut().unwrap().assistants = false;
        link(&mut s, 1, true);
        assert_eq!(row(&s, Client::Codex), Link::On);
        assert!(s.settings.as_ref().unwrap().assistants, "connecting one means assistants are wanted");
        assert!(s.toast.as_ref().is_some_and(|(said, _)| said.contains("Connected Codex")));
        link(&mut s, 1, false);
        assert_eq!(row(&s, Client::Codex), Link::Off);
    }

    #[test]
    fn a_by_hand_assistant_is_marked_added_and_left_alone() {
        let mut s = open();
        assert!(matches!(row(&s, Client::VsCode), Link::ByHand { .. }));
        set_link(&mut s, 3, Link::ByHandDone);
        assert_eq!(row(&s, Client::VsCode), Link::ByHandDone);
    }

    #[test]
    fn switches_flip_what_they_say() {
        let mut s = open();
        toggle_access(&mut s, Access::Edit);
        assert!(s.settings.as_ref().unwrap().access.contains(&Access::Edit));
        toggle_access(&mut s, Access::Edit);
        assert!(!s.settings.as_ref().unwrap().access.contains(&Access::Edit));
        toggle_assistants(&mut s);
        assert!(!s.settings.as_ref().unwrap().assistants);
        toggle_cli(&mut s);
        assert_eq!(s.settings.as_ref().unwrap().cli, Some(true));
    }

    #[test]
    fn activity_reads_as_a_sentence() {
        let entry = runola_core::assistants::Entry {
            at: jiff::Timestamp::now(),
            client: "Claude Code".into(),
            tool: "read_meeting".into(),
            meetings: vec!["2026-11-10 09.00 Weekly sync".into()],
            ok: false,
            bytes: 0,
            error: Some("not allowed".into()),
        };
        assert_eq!(activity_line(&entry).0, "Claude Code read Weekly sync, which wasn’t allowed");
    }
}
