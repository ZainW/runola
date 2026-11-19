//! The ⌘K palette: one box to find meetings, run commands and ask the notes model about the
//! open meeting or all of them. The drawing is in `ui/palette.rs`.

use std::sync::mpsc::{Receiver, channel};

use rune::{TextEdit, Tx};
use runola_core::jobs::Cancel;
use runola_core::notes::ask::{self, Source};
use runola_core::search::Needle;

use crate::app::{App, Flash, Match, Page};

/// How long a line jumped to stays lit, in seconds.
const FLASH: f64 = 1.6;
/// The most matches shown for one meeting, and in all.
const PER_MEETING: usize = 3;
const MOST_FOUND: usize = 30;
/// How many of the latest meetings an empty palette offers.
const RECENT: usize = 5;
/// How long typing pauses before the palette searches, in seconds.
const TYPING_PAUSE: f64 = 0.1;

pub struct Palette {
    pub query: TextEdit,
    /// The row picked with the arrow keys, by position in [`items`].
    pub selected: usize,
    /// What the meetings say about what was typed, and what it was found for.
    pub found: Vec<(String, Match)>,
    pub searched_for: Option<String>,
    /// What was typed last, and on the frame clock when.
    typed: Option<(String, f64)>,
    /// Ask about every meeting, rather than the open one.
    pub everywhere: bool,
    pub ask: Option<Asking>,
    /// Who answers questions: the model's name, or why nobody can. `None` while looking.
    pub model: Option<Result<String, String>>,
    looking: Option<Receiver<Result<String, String>>>,
}

/// A question asked, and its answer as far as it has come.
pub struct Asking {
    pub question: String,
    /// The meeting asked about, by id, or `None` for all of them.
    pub meeting: Option<String>,
    /// The meetings it reads, by the number the answer cites them with.
    pub sources: Vec<Source>,
    pub answer: String,
    pub done: bool,
    pub problem: Option<String>,
    news: Option<Receiver<News>>,
    cancel: Cancel,
    /// Without an engine: the answer to show, a little more each frame, from `started`.
    made_up: Option<String>,
    started: f64,
}

impl Drop for Asking {
    fn drop(&mut self) {
        // An answer nobody will see is not worth paying for.
        self.cancel.cancel();
    }
}

enum News {
    Sources(Vec<Source>),
    Text(String),
    Done(Result<(), String>),
}

/// A row of the palette.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// Ask the notes model what was typed.
    Ask,
    /// One of the latest meetings, by id, offered before anything is typed.
    Recent(String),
    /// A match in a meeting, by its place in [`Palette::found`].
    Found(usize),
    Command(Command),
}

/// What the palette can do besides finding and asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewMeeting,
    Stop,
    Transcript,
    CopyNotes,
    CopyAll,
    EditNotes,
    Rename,
    Sidebar,
    Appearance,
    Settings(Page),
}

impl Command {
    const ALL: [Command; 15] = [
        Command::NewMeeting,
        Command::Stop,
        Command::Transcript,
        Command::CopyNotes,
        Command::CopyAll,
        Command::EditNotes,
        Command::Rename,
        Command::Sidebar,
        Command::Appearance,
        Command::Settings(Page::Recording),
        Command::Settings(Page::Transcription),
        Command::Settings(Page::Notes),
        Command::Settings(Page::Assistants),
        Command::Settings(Page::CommandLine),
        Command::Settings(Page::Updates),
    ];

    pub fn title(self, s: &App) -> String {
        match self {
            Command::NewMeeting => "New meeting".into(),
            Command::Stop => "Stop recording".into(),
            Command::Transcript if s.transcript_visible => "Hide transcript".into(),
            Command::Transcript => "Show transcript".into(),
            Command::CopyNotes => "Copy notes".into(),
            Command::CopyAll => "Copy notes and transcript".into(),
            Command::EditNotes => "Edit notes".into(),
            Command::Rename => "Rename meeting".into(),
            Command::Sidebar if s.sidebar_visible => "Hide sidebar".into(),
            Command::Sidebar => "Show sidebar".into(),
            Command::Appearance => "Switch appearance".into(),
            Command::Settings(Page::Recording) => "Settings".into(),
            Command::Settings(page) => format!("Settings → {}", page.title()),
        }
    }

    /// More words it answers to than its title has.
    fn also(self) -> &'static str {
        match self {
            Command::NewMeeting => "record start call",
            Command::Stop => "end finish",
            Command::Transcript => "toggle",
            Command::CopyNotes | Command::CopyAll => "clipboard export markdown",
            Command::EditNotes => "change",
            Command::Rename => "title",
            Command::Sidebar => "toggle library",
            Command::Appearance => "dark light theme mode",
            Command::Settings(_) => "preferences options",
        }
    }

    pub fn keys(self) -> Option<&'static str> {
        match self {
            Command::NewMeeting => Some("⌘N"),
            Command::Stop => Some("⇧⌘R"),
            Command::Transcript => Some("⌘L"),
            Command::CopyNotes => Some("⇧⌘C"),
            Command::EditNotes => Some("⌘E"),
            Command::Sidebar => Some("⌘\\"),
            Command::Settings(Page::Recording) => Some("⌘,"),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static rune::Icon {
        use crate::ui::icons as I;
        match self {
            Command::NewMeeting => &I::PLUS,
            Command::Stop => &I::STOP,
            Command::Transcript => &I::TRANSCRIPT,
            Command::CopyNotes | Command::CopyAll => &I::COPY,
            Command::EditNotes | Command::Rename => &I::PEN,
            Command::Sidebar => &I::SIDEBAR,
            Command::Appearance => &I::APPEARANCE,
            Command::Settings(_) => &I::GEAR,
        }
    }

    /// Whether it can be done now; the palette leaves out what can't.
    fn available(self, s: &App) -> bool {
        let open = s.open();
        let notes = open.is_some_and(|m| !m.markdown.trim().is_empty());
        match self {
            Command::NewMeeting => s.live.is_none(),
            Command::Stop => s.live.is_some(),
            Command::Transcript => open.is_some(),
            Command::CopyNotes | Command::EditNotes => notes && s.editing.is_none(),
            Command::CopyAll => open.is_some_and(|m| !m.markdown.trim().is_empty() || !m.transcript.is_empty()),
            Command::Rename => open.is_some_and(|m| !m.working()),
            Command::Sidebar | Command::Appearance | Command::Settings(_) => true,
        }
    }

    /// Whether every word typed starts a word of its title, or of the words it also answers to.
    fn matches(self, s: &App, words: &[String]) -> bool {
        let title = self.title(s).to_lowercase();
        let own: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).chain(self.also().split(' ')).collect();
        words.iter().all(|w| own.iter().any(|o| o.starts_with(w.as_str())))
    }

    fn run(self, s: &mut App, tx: &mut Tx) {
        use crate::ui::actions;
        match self {
            Command::NewMeeting => actions::new_meeting(s, tx),
            Command::Stop => actions::stop(s, tx),
            Command::Transcript => actions::toggle_transcript(s, tx),
            Command::CopyNotes => actions::copy_notes(s, tx),
            Command::CopyAll => actions::copy_notes_and_transcript(s, tx),
            Command::EditNotes => actions::edit_notes(s, tx),
            Command::Rename => actions::rename_open(s, tx),
            Command::Sidebar => actions::toggle_sidebar(s, tx),
            Command::Appearance => {
                tx.instant();
                s.dark = Some(!crate::ui::shown_dark());
            }
            Command::Settings(page) => settings_at(s, tx, page),
        }
    }
}

/// Opens Settings at `page`.
pub fn settings_at(s: &mut App, tx: &mut Tx, page: Page) {
    tx.instant();
    crate::ui::actions::open_settings(s, tx);
    if let Some(draft) = &mut s.settings {
        draft.page = page;
    }
}

impl Palette {
    /// The palette as it opens over `s`: empty, and asking about the open meeting.
    pub fn new(s: &App) -> Palette {
        let (model, looking) = match &s.engine {
            Some(engine) => {
                let (tx, rx) = channel();
                let waker = engine.waker();
                std::thread::spawn(move || {
                    let _ = tx.send(who_answers());
                    waker();
                });
                (None, Some(rx))
            }
            // Made-up meetings get made-up answers, in headless scenes only.
            None => match &s.unavailable {
                Some(why) => (Some(Err(why.clone())), None),
                None => (Some(Ok(crate::fixtures::ANSWERED_BY.to_string())), None),
            },
        };
        Palette {
            query: TextEdit::new(""),
            selected: 0,
            found: Vec::new(),
            searched_for: None,
            typed: None,
            everywhere: s.open().is_none(),
            ask: None,
            model,
            looking,
        }
    }

    /// The question typed, if what is typed reads as one.
    pub fn question(&self) -> Option<&str> {
        let text = self.query.text.trim();
        ask::is_question(text).then_some(text)
    }
}

/// The notes model's name, or why there is none, from the settings as saved.
fn who_answers() -> Result<String, String> {
    let config = runola_core::config::Config::load().map_err(|e| format!("{e:#}"))?;
    config.notes_writer().map(|w| w.model().to_string()).map_err(|e| format!("{e:#}"))
}

/// The palette's rows for what is typed: before anything, the latest meetings and every
/// command; after, the meetings that match, the commands that do, and asking. A question asks
/// first.
pub fn items(s: &App) -> Vec<Item> {
    let Some(palette) = &s.palette else { return Vec::new() };
    let typed = palette.query.text.trim().to_lowercase();
    let commands = Command::ALL.into_iter().filter(|c| c.available(s));
    if typed.is_empty() {
        let recent = s.meetings.iter().take(RECENT).map(|m| Item::Recent(m.id.clone()));
        return recent.chain(commands.map(Item::Command)).collect();
    }
    let words: Vec<String> = typed.split_whitespace().map(str::to_owned).collect();
    let found = (0..palette.found.len()).map(Item::Found);
    let commands = commands.filter(|c| c.matches(s, &words)).map(Item::Command);
    if palette.question().is_some() {
        std::iter::once(Item::Ask).chain(found).chain(commands).collect()
    } else {
        found.chain(commands).chain(std::iter::once(Item::Ask)).collect()
    }
}

pub fn open(s: &mut App, tx: &mut Tx) {
    if s.settings.is_some() || s.onboarding.is_some() {
        return;
    }
    tx.instant();
    if s.palette.is_some() {
        return close(s, tx);
    }
    s.commit_title();
    s.palette = Some(Palette::new(s));
    tx.focus(FIELD, false);
}

/// The palette's text field, for focus.
pub const FIELD: &str = "palette-field/input";

pub fn close(s: &mut App, tx: &mut Tx) {
    tx.instant();
    s.palette = None;
}

/// Moves the picked row up or down, keeping it in sight.
pub fn move_by(s: &mut App, tx: &mut Tx, by: isize) {
    let count = items(s).len();
    let Some(palette) = &mut s.palette else { return };
    if count == 0 || palette.ask.is_some() {
        return;
    }
    palette.selected = (palette.selected as isize + by).rem_euclid(count as isize) as usize;
    tx.instant();
    tx.scroll_into_view_in("palette-results", row_key(palette.selected));
}

pub fn row_key(at: usize) -> String {
    format!("row-{at}")
}

/// Does what the picked row is for.
pub fn enter(s: &mut App, tx: &mut Tx) {
    let Some(palette) = &s.palette else { return };
    if let Some(asking) = &palette.ask {
        // Edited since it was asked, it is asked again.
        if asking.question != palette.query.text.trim() {
            ask_now(s, tx);
        }
        return;
    }
    let selected = palette.selected;
    if let Some(item) = items(s).get(selected).cloned() {
        activate(s, tx, &item);
    }
}

pub fn activate(s: &mut App, tx: &mut Tx, item: &Item) {
    match item {
        Item::Ask => ask_now(s, tx),
        Item::Recent(id) => {
            let id = id.clone();
            close(s, tx);
            s.select(&id);
        }
        Item::Found(at) => {
            let Some((id, found)) = s.palette.as_ref().and_then(|p| p.found.get(*at)).cloned() else { return };
            close(s, tx);
            jump(s, &id, found.line);
        }
        Item::Command(command) => {
            close(s, tx);
            command.run(s, tx);
        }
    }
}

/// Opens a meeting, and if `line` is given shows it in the transcript: scrolled to, lit for a
/// moment, with the player moved there but not playing.
pub fn jump(s: &mut App, id: &str, line: Option<usize>) {
    if s.selected.as_deref() != Some(id) {
        s.select(id);
    }
    let Some(line) = line else { return };
    let Some(at) = s.meeting(id).and_then(|m| m.transcript.get(line)).map(|t| t.at) else { return };
    s.transcript_visible = true;
    s.find.clear();
    s.flash = Some(Flash { id: id.to_string(), line, until: s.now + FLASH });
    s.scroll_to_line = Some(line);
    s.seek(at as f64);
}

/// [`jump`] to the moment `at_ms` of a meeting, at the line being said then.
pub fn jump_to_moment(s: &mut App, id: &str, at_ms: Option<u64>) {
    // Opening it reads it in full, if it wasn't.
    if s.selected.as_deref() != Some(id) {
        s.select(id);
    }
    let line = at_ms.and_then(|ms| {
        let said = &s.meeting(id)?.transcript;
        // The line said then; a moment before the first line is the first line.
        (!said.is_empty()).then(|| said.partition_point(|t| t.at as u64 * 1000 <= ms).saturating_sub(1))
    });
    jump(s, id, line);
}

/// When the sidebar's filter has narrowed the list and nothing is open, opens the best match,
/// at the line it matched when that is where.
pub fn open_top_hit(s: &mut App) {
    if s.selected.is_some() || s.filter.text.trim().is_empty() {
        return;
    }
    let Some(id) = s.visible().first().map(|m| m.id.clone()) else { return };
    let line = s.hit_lines.get(&id).copied();
    jump(s, &id, line);
}

/// Asks the notes model what is typed, about the open meeting or all of them.
pub fn ask_now(s: &mut App, tx: &mut Tx) {
    let open = s.open().map(|m| m.id.clone());
    let Some(palette) = &mut s.palette else { return };
    let question = palette.query.text.trim().to_string();
    if question.is_empty() {
        return;
    }
    if let Some(Err(_)) = &palette.model {
        close(s, tx);
        return settings_at(s, tx, Page::Notes);
    }
    tx.instant();
    let meeting = open.filter(|_| !palette.everywhere);
    let cancel = Cancel::default();
    let mut asking = Asking {
        question: question.clone(),
        meeting: meeting.clone(),
        sources: Vec::new(),
        answer: String::new(),
        done: false,
        problem: None,
        news: None,
        cancel: cancel.clone(),
        made_up: None,
        started: s.now,
    };
    // Dropping the answer before it stops it.
    palette.ask = None;
    match &s.engine {
        Some(engine) => {
            let (news, rx) = channel();
            let (root, waker) = (engine.library_root().to_path_buf(), engine.waker());
            std::thread::spawn(move || {
                let send = |item: News| {
                    let _ = news.send(item);
                    waker();
                };
                let outcome = answer(&root, meeting.as_deref(), &question, cancel, &mut |event| match event {
                    ask::Event::Sources(found) => send(News::Sources(found.to_vec())),
                    ask::Event::Text(text) => send(News::Text(text.to_string())),
                });
                send(News::Done(outcome.map_err(|e| {
                    if e.is::<runola_core::jobs::Cancelled>() { String::new() } else { format!("{e:#}") }
                })));
            });
            asking.news = Some(rx);
        }
        None => {
            let (sources, text) = crate::fixtures::answer(meeting.as_deref());
            asking.sources = sources;
            asking.made_up = Some(text);
        }
    }
    if let Some(palette) = &mut s.palette {
        palette.ask = Some(asking);
    }
}

/// For headless scenes: the made-up answer to what is typed, `shown` of the way in (1 is
/// all of it, and done).
pub fn made_up_answer(s: &mut App, shown: f64) {
    let open = s.open().map(|m| m.id.clone());
    let now = s.now;
    let Some(palette) = &mut s.palette else { return };
    let meeting = open.filter(|_| !palette.everywhere);
    let (sources, text) = crate::fixtures::answer(meeting.as_deref());
    let cut = ((text.len() as f64 * shown) as usize).min(text.len());
    let cut = (0..=cut).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
    palette.ask = Some(Asking {
        question: palette.query.text.trim().to_string(),
        meeting,
        sources,
        answer: text[..cut].to_string(),
        done: cut == text.len(),
        problem: None,
        news: None,
        cancel: Cancel::default(),
        made_up: None,
        started: now,
    });
}

/// Asks in the background, from the meetings on disk.
fn answer(
    root: &std::path::Path,
    meeting: Option<&str>,
    question: &str,
    cancel: Cancel,
    on: &mut dyn FnMut(ask::Event),
) -> anyhow::Result<()> {
    use runola_core::store;
    let config = runola_core::config::Config::load()?;
    let writer = config.notes_writer()?.cancel(cancel);
    match meeting {
        Some(id) => {
            let m = store::Meeting::load(root.join(id))?;
            writer.ask(ask::Scope::Meeting(&m), question, on)?;
        }
        None => {
            let meetings = store::Library::open(root)?.meetings()?;
            writer.ask(ask::Scope::All(&meetings), question, on)?;
        }
    }
    Ok(())
}

/// Asks about the other scope: all meetings, or the open one.
pub fn toggle_scope(s: &mut App, tx: &mut Tx, everywhere: bool) {
    let Some(palette) = &mut s.palette else { return };
    if palette.everywhere == everywhere {
        return;
    }
    palette.everywhere = everywhere;
    if palette.ask.is_some() {
        ask_now(s, tx);
    }
    tx.focus(FIELD, false);
}

/// Searches what is typed once typing pauses, lands news from the answer and the model check,
/// and lets a lit line go dark. Returns whether anything changed.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(flash) = &s.flash {
        if flash.until <= s.now {
            s.flash = None;
            changed = true;
        } else {
            tx.wake_at(flash.until);
        }
    }
    if s.palette.is_none() {
        return changed;
    }
    changed |= search(s, tx);
    let now = s.now;
    let Some(palette) = &mut s.palette else { return changed };
    if let Some(rx) = &palette.looking
        && let Ok(model) = rx.try_recv()
    {
        palette.model = Some(model);
        palette.looking = None;
        changed = true;
    }
    // Typing over a question asked goes back to finding.
    if palette.ask.as_ref().is_some_and(|a| a.question != palette.query.text.trim()) {
        palette.ask = None;
        changed = true;
    }
    let Some(asking) = &mut palette.ask else { return changed };
    if let Some(rx) = &asking.news {
        for news in rx.try_iter() {
            changed = true;
            match news {
                News::Sources(sources) => asking.sources = sources,
                News::Text(text) => asking.answer = text,
                News::Done(Ok(())) => asking.done = true,
                News::Done(Err(problem)) => {
                    asking.done = true;
                    asking.problem = (!problem.is_empty()).then_some(problem);
                }
            }
        }
    }
    if let Some(text) = &asking.made_up {
        // A made-up answer arrives as a streamed one would, after a moment's reading.
        let shown = (((now - asking.started - 0.6) * 240.0).max(0.0) as usize).min(text.len());
        let shown = (0..=shown).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        if shown != asking.answer.len() {
            asking.answer = text[..shown].to_string();
            changed = true;
        }
        if shown == text.len() {
            asking.done = true;
            asking.made_up = None;
        } else {
            tx.wake_after(std::time::Duration::from_millis(30));
        }
    }
    changed
}

/// Searches the meetings for what is typed, once typing pauses.
fn search(s: &mut App, tx: &mut Tx) -> bool {
    let now = s.now;
    let Some(palette) = &mut s.palette else { return false };
    let needle = Needle::new(&palette.query.text);
    if palette.searched_for.as_deref() == Some(needle.text.as_str()) {
        return false;
    }
    let since = match &palette.typed {
        Some((seen, since)) if *seen == needle.text => *since,
        _ => {
            palette.typed = Some((needle.text.clone(), now));
            now
        }
    };
    // The first letters search at once; after that, a pause in typing.
    if palette.searched_for.as_deref().is_some_and(|before| !before.is_empty()) && now < since + TYPING_PAUSE {
        tx.wake_at(since + TYPING_PAUSE);
        return false;
    }
    let found = find(s, &needle);
    let Some(palette) = &mut s.palette else { return false };
    palette.found = found;
    palette.searched_for = Some(needle.text);
    palette.selected = 0;
    true
}

/// The places the meetings say `needle`, newest meeting first.
pub fn find(s: &mut App, needle: &Needle) -> Vec<(String, Match)> {
    if needle.text.is_empty() {
        return Vec::new();
    }
    s.read_for(needle, |_| true);
    let empty = runola_core::search::Index::default();
    let mut found = Vec::new();
    for m in &s.meetings {
        let index = s.indexes.get(&m.id).filter(|_| m.loaded).map_or(&empty, |(_, index)| index);
        let left = (MOST_FOUND - found.len()).min(PER_MEETING);
        found.extend(m.find_all(index, needle, left).into_iter().map(|hit| (m.id.clone(), hit)));
        if found.len() >= MOST_FOUND {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.palette = Some(Palette::new(&app));
        app
    }

    fn typed(app: &mut App, text: &str) {
        let palette = app.palette.as_mut().unwrap();
        palette.query = TextEdit::new(text);
        let needle = Needle::new(text);
        let found = find(app, &needle);
        let palette = app.palette.as_mut().unwrap();
        (palette.found, palette.searched_for) = (found, Some(needle.text));
    }

    #[test]
    fn an_empty_palette_offers_the_latest_meetings_and_what_can_be_done() {
        let app = app();
        let rows = items(&app);
        assert_eq!(rows[0], Item::Recent("roadmap".into()));
        assert!(rows.contains(&Item::Command(Command::NewMeeting)));
        assert!(!rows.contains(&Item::Command(Command::Stop)), "nothing is being recorded");
        assert!(!rows.contains(&Item::Command(Command::CopyNotes)), "no meeting is open");
        assert!(!rows.contains(&Item::Ask), "there is nothing to ask");
    }

    #[test]
    fn words_find_meetings_then_commands_then_asking() {
        let mut app = app();
        app.select("roadmap");
        typed(&mut app, "discount");
        let rows = items(&app);
        let found = &app.palette.as_ref().unwrap().found;
        assert!(!found.is_empty());
        let (id, first) = &found[0];
        assert_eq!(id, "roadmap");
        assert_eq!(first.place, runola_core::search::Place::MyNotes);
        let said = found.iter().find(|(_, m)| m.line.is_some()).expect("a line of the transcript");
        assert!(said.1.snippet.as_ref().unwrap().text.contains("discount"));
        assert!(found.iter().filter(|(id, _)| id == "roadmap").count() <= PER_MEETING);
        assert_eq!(rows.last(), Some(&Item::Ask), "asking comes last for words");
        typed(&mut app, "copy");
        let rows = items(&app);
        assert!(rows.contains(&Item::Command(Command::CopyNotes)) && rows.contains(&Item::Command(Command::CopyAll)));
        typed(&mut app, "set no");
        assert!(items(&app).contains(&Item::Command(Command::Settings(Page::Notes))), "each word starts a word");
    }

    #[test]
    fn a_question_asks_first() {
        let mut app = app();
        typed(&mut app, "what did we agree on pricing?");
        assert_eq!(items(&app)[0], Item::Ask);
    }

    #[test]
    fn a_line_jumped_to_is_shown_lit_and_the_player_waits_there() {
        let mut app = app();
        app.transcript_visible = false;
        app.now = 10.0;
        jump(&mut app, "roadmap", Some(9));
        assert_eq!(app.selected.as_deref(), Some("roadmap"));
        assert!(app.transcript_visible);
        assert_eq!(app.flash, Some(Flash { id: "roadmap".into(), line: 9, until: 10.0 + FLASH }));
        assert_eq!(app.scroll_to_line, Some(9));
        let playback = app.playback.as_ref().unwrap();
        assert_eq!((playback.position, playback.playing), (782.0, false));
        // A moment between lines is the line being said then.
        jump_to_moment(&mut app, "roadmap", Some(790_000));
        assert_eq!(app.flash.as_ref().map(|f| f.line), Some(9));
        jump_to_moment(&mut app, "roadmap", Some(0));
        assert_eq!(app.flash.as_ref().map(|f| f.line), Some(0));
    }

    #[test]
    fn the_filter_opens_its_best_match_at_the_line() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.filter = TextEdit::new("twenty seats");
        app.refilter();
        open_top_hit(&mut app);
        assert_eq!(app.selected.as_deref(), Some("roadmap"));
        assert_eq!(app.flash.as_ref().map(|f| f.line), Some(9));
        // Something open already stays open.
        app.select("dana");
        open_top_hit(&mut app);
        assert_eq!(app.selected.as_deref(), Some("dana"));
    }

    #[test]
    fn a_made_up_answer_cites_the_meetings_it_read() {
        for meeting in [Some("roadmap"), None] {
            let (sources, text) = crate::fixtures::answer(meeting);
            assert!(sources.iter().all(|source| crate::fixtures::library().iter().any(|m| m.id == source.id)));
            let cites: Vec<_> =
                ask::pieces(&text, sources.len()).into_iter().filter(|p| matches!(p, ask::Piece::Cite(_))).collect();
            assert!(cites.len() >= 2, "{text}");
        }
    }
}
