//! The ⌘K palette: one box to find meetings, run commands and ask the notes model about the
//! open meeting or all of them. The drawing is in `ui/palette.rs`.

use std::sync::mpsc::{Receiver, channel};

use rune::{TextEdit, Tx};
use runola_core::jobs::Cancel;
use runola_core::notes::ask::{self, Source};
use runola_core::search::Needle;

use std::collections::HashSet;

use crate::app::{App, Cited, Match, Page, Panel, Typing};

/// The most matches shown for one meeting, and in all.
const PER_MEETING: usize = 3;
const MOST_FOUND: usize = 30;
/// How many of the latest meetings an empty palette offers.
const RECENT: usize = 5;

pub struct Palette {
    /// A short list to choose from in place of the search, where a pop-up menu can't open.
    pub choice: Option<Choice>,
    pub query: TextEdit,
    /// The row Enter does, by position in [`items`]: the first, unless that is asking about
    /// words that aren't a question, which only an arrow key or Tab picks.
    pub selected: Option<usize>,
    /// What the meetings say about what was typed, and what it was found for.
    pub found: Vec<(String, Match)>,
    pub searched_for: Option<String>,
    /// Every meeting that held `searched_for`, by id, so typing on looks only in those.
    matched: Option<(String, HashSet<String>)>,
    typing: Typing,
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
    /// One of the options of [`Palette::choice`], by position.
    Option(usize),
}

/// What the palette can do besides finding and asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewMeeting,
    Import,
    Stop,
    Transcript,
    CopyNotes,
    CopyAll,
    CopyPlain,
    EditNotes,
    Rename,
    Sidebar,
    Appearance,
    Shortcuts,
    Trash,
    WriteUpAgain,
    NotesFor,
    SaveMarkdown,
    ShowInFolder,
    CopyTranscript,
    Keep,
    GoActionItems,
    GoPeople,
    Speed,
    CheckForUpdates,
    WhatsNew,
    Settings(Page),
}

impl Command {
    const ALL: [Command; 30] = [
        Command::NewMeeting,
        Command::Import,
        Command::Stop,
        Command::Transcript,
        Command::CopyNotes,
        Command::CopyAll,
        Command::CopyPlain,
        Command::EditNotes,
        Command::Rename,
        Command::Sidebar,
        Command::Appearance,
        Command::Shortcuts,
        Command::Trash,
        Command::WriteUpAgain,
        Command::NotesFor,
        Command::SaveMarkdown,
        Command::ShowInFolder,
        Command::CopyTranscript,
        Command::Keep,
        Command::GoActionItems,
        Command::GoPeople,
        Command::Speed,
        Command::CheckForUpdates,
        Command::WhatsNew,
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
            Command::Import => "Import recording…".into(),
            Command::Stop => "Stop recording".into(),
            Command::Transcript if s.showing(Panel::Transcript) => "Hide transcript".into(),
            Command::Transcript => "Show transcript".into(),
            Command::CopyNotes => "Copy notes".into(),
            Command::CopyAll => "Copy notes and transcript".into(),
            Command::CopyPlain => "Copy notes as plain text".into(),
            Command::EditNotes => "Edit notes".into(),
            Command::Rename => "Rename meeting".into(),
            Command::Sidebar if s.showing(Panel::Sidebar) => "Hide sidebar".into(),
            Command::Sidebar => "Show sidebar".into(),
            Command::Appearance => "Switch appearance".into(),
            Command::Shortcuts => "Keyboard shortcuts".into(),
            Command::Trash => "Move to Trash".into(),
            Command::WriteUpAgain => "Write up again".into(),
            Command::NotesFor => "Notes for…".into(),
            Command::SaveMarkdown => "Save as Markdown…".into(),
            Command::ShowInFolder => "Show in folder".into(),
            Command::CopyTranscript => "Copy transcript".into(),
            Command::Keep if s.open().is_some_and(|m| m.kept) => "Let assistants see".into(),
            Command::Keep => "Keep from assistants".into(),
            Command::GoActionItems => "Go to Action items".into(),
            Command::GoPeople => "Go to People".into(),
            Command::Speed => "Playback speed".into(),
            Command::CheckForUpdates => "Check for updates".into(),
            Command::WhatsNew => "What’s new".into(),
            Command::Settings(Page::Recording) => "Settings".into(),
            Command::Settings(page) => format!("Settings → {}", page.title()),
        }
    }

    /// More words it answers to than its title has.
    fn also(self, s: &App) -> &'static str {
        match self {
            Command::NewMeeting => "record start call",
            Command::Import => "open file audio video zoom meet memo",
            Command::Stop => "end finish",
            Command::Transcript => "toggle",
            Command::CopyNotes | Command::CopyAll => "clipboard export markdown",
            Command::CopyPlain => "clipboard email slack paste recap summary clean",
            Command::EditNotes => "change",
            Command::Rename => "title",
            Command::Sidebar => "toggle library",
            Command::Appearance => "dark light theme mode",
            Command::Shortcuts => "keys help hotkeys cheat sheet",
            Command::Trash => "delete remove bin discard",
            Command::WriteUpAgain => "redo regenerate rewrite retry again",
            Command::NotesFor => "template kind type style format",
            Command::SaveMarkdown => "export file download md",
            Command::ShowInFolder => "reveal files finder open location",
            Command::CopyTranscript => "clipboard",
            // Each direction has words of its own, so typing one never finds the other.
            Command::Keep if s.open().is_some_and(|m| m.kept) => "show allow reveal unhide visible",
            Command::Keep => "private hide hidden keep",
            Command::GoActionItems => "tasks todo open page",
            Command::GoPeople => "contacts attendees speakers page",
            Command::Speed => "faster slower rate audio 1x 2x",
            Command::CheckForUpdates => "upgrade version release",
            Command::WhatsNew => "changelog release news",
            Command::Settings(_) => "preferences options",
        }
    }

    pub fn keys(self) -> Option<&'static str> {
        match self {
            Command::NewMeeting => Some("⌘N"),
            Command::Import => Some("⌘O"),
            Command::Stop => Some("⇧⌘R"),
            Command::Transcript => Some("⌘L"),
            Command::CopyNotes => Some("⇧⌘C"),
            Command::EditNotes => Some("⌘E"),
            Command::Sidebar => Some("⌘\\"),
            Command::Settings(Page::Recording) => Some("⌘,"),
            Command::Shortcuts => Some("?"),
            _ => None,
        }
    }

    pub fn icon(self) -> &'static rune::Icon {
        use crate::ui::icons as I;
        match self {
            Command::NewMeeting => &I::PLUS,
            Command::Import => &I::IMPORT,
            Command::Stop => &I::STOP,
            Command::Transcript => &I::TRANSCRIPT,
            Command::CopyNotes | Command::CopyAll | Command::CopyPlain => &I::COPY,
            Command::EditNotes | Command::Rename => &I::PEN,
            Command::Sidebar => &I::SIDEBAR,
            Command::Appearance => &I::APPEARANCE,
            Command::Shortcuts => &I::KEYBOARD,
            Command::Trash => &I::TRASH,
            Command::WriteUpAgain | Command::NotesFor => &I::NOTES,
            Command::SaveMarkdown | Command::CopyTranscript => &I::COPY,
            Command::ShowInFolder => &I::FOLDER,
            Command::Keep => &I::LOCK,
            Command::GoActionItems => &I::CHECKLIST,
            Command::GoPeople => &I::PEOPLE,
            Command::Speed => &I::CLOCK,
            Command::CheckForUpdates => &I::DOWNLOAD,
            Command::WhatsNew => &I::BOLT,
            Command::Settings(_) => &I::GEAR,
        }
    }

    /// Whether it removes or rewrites what a meeting holds, or who can see it. The palette
    /// lists these after everything else, and never does one on Enter alone: it takes an arrow
    /// key or the pointer to pick it, as with Ask.
    pub fn destructive(self) -> bool {
        matches!(self, Command::Trash | Command::WriteUpAgain | Command::NotesFor | Command::Keep)
    }

    /// Whether it can be done now; the palette leaves out what can't.
    fn available(self, s: &App) -> bool {
        let open = s.open();
        let notes = open.is_some_and(|m| !m.markdown.trim().is_empty());
        match self {
            Command::NewMeeting => s.live.is_none(),
            // One import at a time, and not while recording.
            Command::Import => s.live.is_none() && s.import.as_ref().is_none_or(|i| i.failed.is_some()),
            Command::Stop => s.live.is_some(),
            Command::Transcript => open.is_some(),
            Command::CopyNotes | Command::CopyPlain | Command::EditNotes => notes && s.editing.is_none(),
            Command::CopyAll => open.is_some_and(|m| !m.markdown.trim().is_empty() || !m.transcript.is_empty()),
            Command::Rename => open.is_some_and(|m| !m.working()),
            Command::Trash | Command::NotesFor => open.is_some_and(|m| idle(s, m)),
            Command::WriteUpAgain => {
                open.is_some_and(|m| idle(s, m) && m.stage == crate::app::Stage::Done && m.audio_removed.is_none())
            }
            Command::SaveMarkdown => open.is_some_and(|m| !m.markdown.trim().is_empty() || !m.transcript.is_empty()),
            Command::ShowInFolder => open.is_some_and(|m| m.dir.is_some()),
            Command::CopyTranscript => open.is_some_and(|m| !m.transcript.is_empty()),
            Command::Keep => open.is_some(),
            Command::GoActionItems => s.experimental.action_items,
            Command::GoPeople => s.experimental.people,
            Command::Speed => open.is_some_and(|m| m.playable()),
            Command::CheckForUpdates => runola_core::update::ENABLED,
            Command::Sidebar | Command::Appearance | Command::Shortcuts | Command::WhatsNew | Command::Settings(_) => {
                true
            }
        }
    }

    /// Whether every word typed starts a word of its title, or of the words it also answers to.
    fn matches(self, s: &App, words: &[String]) -> bool {
        let title = self.title(s).to_lowercase();
        let own: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).chain(self.also(s).split(' ')).collect();
        // Punctuation after a word, as in the title "Notes for…", is not part of it.
        words
            .iter()
            .map(|w| w.trim_end_matches(|c: char| !c.is_alphanumeric()))
            .all(|w| own.iter().any(|o| o.starts_with(w)))
    }

    /// Does it. `dark` is how the window looks now, which switching appearance turns over.
    fn run(self, s: &mut App, tx: &mut Tx, dark: bool) {
        use crate::ui::actions;
        match self {
            Command::NewMeeting => actions::new_meeting(s, tx),
            Command::Import => actions::import_recording(s, tx),
            Command::Stop => actions::stop(s, tx),
            Command::Transcript => actions::toggle_transcript(s, tx),
            Command::CopyNotes => actions::copy_notes(s, tx),
            Command::CopyAll => actions::copy_notes_and_transcript(s, tx),
            Command::CopyPlain => actions::copy_notes_plain(s, tx),
            Command::EditNotes => actions::edit_notes(s, tx),
            Command::Rename => actions::rename_open(s, tx),
            Command::Sidebar => actions::toggle_sidebar(s, tx),
            Command::Appearance => {
                tx.instant();
                s.dark = Some(!dark);
            }
            Command::Shortcuts => crate::ui::shortcuts::open(s, tx),
            Command::Trash => actions::trash_open(s, tx),
            Command::WriteUpAgain => actions::write_up_again(s, tx),
            Command::NotesFor => actions::pick_meeting_template(s, tx),
            Command::SaveMarkdown => actions::save_markdown(s, tx),
            Command::ShowInFolder => actions::show_in_folder(s, tx),
            Command::CopyTranscript => actions::copy_transcript(s, tx),
            Command::Keep => actions::toggle_keep(s, tx),
            Command::GoActionItems => {
                tx.instant();
                s.show_view(crate::app::View::ActionItems);
            }
            Command::GoPeople => {
                tx.instant();
                s.show_view(crate::app::View::People);
            }
            Command::Speed => actions::cycle_speed(s, tx),
            Command::CheckForUpdates => actions::check_for_updates(s, tx),
            Command::WhatsNew => {
                tx.instant();
                s.whats_new = true;
            }
            Command::Settings(page) => settings_at(s, tx, page),
        }
    }
}

/// Whether the meeting is at rest: no write-up reading its folder, and not the one recording.
fn idle(s: &App, m: &crate::app::Meeting) -> bool {
    !m.working() && !s.is_recording(&m.id)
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
            choice: None,
            query: TextEdit::new(""),
            selected: Some(0),
            found: Vec::new(),
            searched_for: None,
            matched: None,
            typing: Typing::default(),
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
    if let Some(choice) = &palette.choice {
        let typed = palette.query.text.trim().to_lowercase();
        return (0..choice.options.len())
            .filter(|i| choice.options[*i].label.to_lowercase().contains(&typed))
            .map(Item::Option)
            .collect();
    }
    let typed = palette.query.text.trim().to_lowercase();
    let commands = Command::ALL.into_iter().filter(|c| c.available(s));
    if typed.is_empty() {
        let recent = s.meetings.iter().take(RECENT).map(|m| Item::Recent(m.id.clone()));
        let (careful, plain): (Vec<Command>, Vec<Command>) = commands.partition(|c| c.destructive());
        return recent.chain(plain.into_iter().chain(careful).map(Item::Command)).collect();
    }
    let words: Vec<String> = typed.split_whitespace().map(str::to_owned).collect();
    let found = (0..palette.found.len()).map(Item::Found);
    // What changes or removes data comes last, below every other command.
    let (careful, plain): (Vec<Command>, Vec<Command>) =
        commands.filter(|c| c.matches(s, &words)).partition(|c| c.destructive());
    let commands = plain.into_iter().chain(careful).map(Item::Command);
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

/// What is done with the id of the option chosen.
type Pick = std::rc::Rc<dyn Fn(&mut App, &mut Tx, &str)>;

/// One option of a [`Choice`].
pub struct ChoiceOption {
    pub id: String,
    pub label: String,
    pub checked: bool,
}

/// What the palette shows in place of its search while one of a few things is to be picked:
/// the way to choose where the window can't open a pop-up menu (Linux has none).
pub struct Choice {
    pub title: String,
    pub options: Vec<ChoiceOption>,
    pick: Pick,
}

/// Opens the palette to choose among `options`; `pick` is called with the id of the one chosen.
/// Escape goes back to the search, and Enter alone chooses nothing.
pub fn open_choice(
    s: &mut App,
    tx: &mut Tx,
    title: &str,
    options: Vec<ChoiceOption>,
    pick: impl Fn(&mut App, &mut Tx, &str) + 'static,
) {
    if s.settings.is_some() || s.onboarding.is_some() {
        return;
    }
    tx.instant();
    s.commit_title();
    let mut palette = Palette::new(s);
    palette.choice = Some(Choice { title: title.to_string(), options, pick: std::rc::Rc::new(pick) });
    palette.selected = None;
    s.palette = Some(palette);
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
    let next = match palette.selected {
        Some(at) => (at as isize + by).rem_euclid(count as isize) as usize,
        None if by > 0 => 0,
        None => count - 1,
    };
    palette.selected = Some(next);
    tx.instant();
    tx.scroll_into_view_in("palette-scroll", row_key(next));
}

pub fn row_key(at: usize) -> String {
    format!("row-{at}")
}

/// The row Enter does once `palette` has searched: none when the first row is asking about
/// words that aren't a question, or a command that changes data, so Enter never sends your
/// meetings anywhere or rewrites them by surprise.
fn first_row(s: &App) -> Option<usize> {
    let palette = s.palette.as_ref()?;
    // A choice rewrites something: it takes an arrow key or the pointer, never Enter alone.
    if palette.choice.is_some() {
        return None;
    }
    match items(s).first() {
        Some(Item::Ask) if palette.question().is_none() => None,
        Some(Item::Command(command)) if command.destructive() => None,
        Some(_) => Some(0),
        None => None,
    }
}

/// What Enter does now.
#[derive(Clone, Debug, PartialEq)]
pub enum Enter {
    /// The answer is done (or failed): ask it again.
    AskAgain,
    Row(Item),
    Nothing,
}

/// What Enter should do, bringing the palette up to date with the typing first: an answer
/// typed over is dropped, and results a pause behind the typing are searched again.
pub fn what_enter_does(s: &mut App) -> Enter {
    let Some(palette) = &mut s.palette else { return Enter::Nothing };
    let typed = palette.query.text.trim().to_string();
    // Typed over since it was asked, it is a new search, or a new question.
    if palette.ask.as_ref().is_some_and(|a| a.question != typed) {
        palette.ask = None;
    }
    if let Some(asking) = &palette.ask {
        return if asking.done { Enter::AskAgain } else { Enter::Nothing };
    }
    // Enter before the search has caught up with the typing does what the words now find.
    if palette.searched_for.as_deref() != Some(Needle::new(&typed).text.as_str()) {
        search_now(s);
    }
    let picked = s.palette.as_ref().and_then(|p| p.selected);
    picked.and_then(|at| items(s).get(at).cloned()).map_or(Enter::Nothing, Enter::Row)
}

/// Enter: the picked row, or asking again once an answer is done. `dark` is how the window
/// looks now.
pub fn enter(s: &mut App, tx: &mut Tx, dark: bool) {
    match what_enter_does(s) {
        Enter::AskAgain => ask_now(s, tx),
        Enter::Row(item) => activate(s, tx, &item, dark),
        Enter::Nothing => {}
    }
}

/// Whether Tab asks: only something typed and not yet asked. Otherwise Tab moves on as it
/// would, to the choice of meetings.
pub fn tab_asks(s: &App) -> bool {
    s.palette.as_ref().is_some_and(|p| p.choice.is_none() && p.ask.is_none() && !p.query.text.trim().is_empty())
}

/// Tab: asks, when [`tab_asks`]. Returns whether it did.
pub fn tab(s: &mut App, tx: &mut Tx) -> bool {
    let asks = tab_asks(s);
    if asks {
        ask_now(s, tx);
    }
    asks
}

/// Esc: from an answer back to what was found, else closes.
pub fn back_or_close(s: &mut App, tx: &mut Tx) {
    if s.palette.as_ref().is_some_and(|p| p.choice.is_some()) {
        tx.instant();
        if let Some(palette) = &mut s.palette {
            palette.choice = None;
            palette.query = TextEdit::new("");
        }
        search_now(s);
        return;
    }
    let Some(palette) = s.palette.as_mut().filter(|p| p.ask.is_some()) else { return close(s, tx) };
    tx.instant();
    palette.ask = None;
    let first = first_row(s);
    if let Some(palette) = &mut s.palette {
        palette.selected = first;
    }
}

pub fn activate(s: &mut App, tx: &mut Tx, item: &Item, dark: bool) {
    match item {
        Item::Option(at) => {
            let Some(choice) = s.palette.as_mut().and_then(|p| p.choice.take()) else { return };
            let Some(option) = choice.options.get(*at) else { return };
            let (pick, id) = (choice.pick.clone(), option.id.clone());
            close(s, tx);
            pick(s, tx, &id);
        }
        Item::Ask => ask_now(s, tx),
        Item::Recent(id) => {
            let id = id.clone();
            close(s, tx);
            s.select(&id);
        }
        Item::Found(at) => {
            let Some((id, found)) = s.palette.as_ref().and_then(|p| p.found.get(*at)).cloned() else { return };
            close(s, tx);
            jump(s, &id, found.line, true);
        }
        Item::Command(command) => {
            close(s, tx);
            command.run(s, tx, dark);
        }
    }
}

/// Opens a meeting, and if `line` is given shows it in the transcript: scrolled to, lit for a
/// moment, with the player moved there but not playing. A jump you asked for (`float`: a
/// palette or sidebar pick, a cited moment) calls the transcript up even in a window too narrow
/// for it, floating it over the card. One the filter makes as you type or arrow through the
/// list only asks for it beside the card, so the list keeps the keyboard.
pub fn jump(s: &mut App, id: &str, line: Option<usize>, float: bool) {
    if s.selected.as_deref() != Some(id) {
        s.select(id);
    }
    let Some(line) = line else { return };
    let Some(at) = s.meeting(id).and_then(|m| m.transcript.get(line)).map(|t| t.at) else { return };
    if float && !s.showing(Panel::Transcript) {
        s.show_panel(Panel::Transcript);
    } else {
        s.transcript_visible = true;
    }
    s.find.clear();
    s.cited = Some(Cited { id: id.to_string(), line, until: s.now + crate::ui::transcript::LIT, fading: false });
    s.scroll_to_line = Some(line);
    // The list is at the line now, so playing from here follows it.
    s.following = true;
    // The player waits there, unless there is nothing to play or it would record itself.
    if s.live.is_none() && s.meeting(id).is_some_and(|m| m.seconds > 0) {
        s.seek(at as f64);
    }
}

/// [`jump`] to the moment `at_ms` of a meeting, at the line being said then, calling the
/// transcript up wherever it fits.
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
    jump(s, id, line, true);
}

/// When the sidebar filter's words change, opens the best match if nothing is open or what
/// is open the filter opened: at the line it matched, when that is where. A meeting you open
/// yourself stays; so does what is open when the list changes under the same words (a meeting
/// trashed, a recording thrown away).
pub fn open_top_hit(s: &mut App) {
    let words = s.filter.text.trim().to_lowercase();
    if words == s.auto_for {
        return;
    }
    s.auto_for = words.clone();
    let ours = s.selected.is_none() || s.selected == s.auto_opened;
    if words.is_empty() || !ours {
        return;
    }
    let Some(id) = s.visible().first().map(|m| m.id.clone()) else { return };
    if s.selected.as_deref() != Some(id.as_str()) {
        let line = s.hit_lines.get(&id).copied();
        jump(s, &id, line, false);
    }
    s.auto_opened = Some(id);
}

/// The meeting a cited source is, by its stable id: a renamed meeting is still found.
pub fn cited_meeting(s: &App, uid: &str) -> Option<String> {
    s.meetings.iter().find(|m| m.uid == uid).map(|m| m.id.clone())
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

/// Searches what is typed once typing pauses, and lands news from the answer and the model
/// check. Returns whether anything changed.
pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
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
    if let Err(due) = palette.typing.due(&needle.text, palette.searched_for.as_deref(), now) {
        tx.wake_at(due);
        return false;
    }
    search_now(s);
    true
}

/// Searches the meetings for what is typed, now.
pub fn search_now(s: &mut App) {
    let Some(palette) = &s.palette else { return };
    let needle = Needle::new(&palette.query.text);
    let found = find(s, &needle);
    let Some(palette) = &mut s.palette else { return };
    palette.found = found;
    palette.searched_for = Some(needle.text);
    let first = first_row(s);
    if let Some(palette) = &mut s.palette {
        palette.selected = first;
    }
}

/// The places the meetings say `needle`, newest meeting first. Typing on from words already
/// searched looks only in the meetings that held them, unless what a meeting says has changed.
pub fn find(s: &mut App, needle: &Needle) -> Vec<(String, Match)> {
    if needle.text.is_empty() {
        if let Some(palette) = &mut s.palette {
            palette.matched = None;
        }
        return Vec::new();
    }
    let before = s.palette.as_mut().and_then(|p| p.matched.take());
    let changed = s.index_loaded();
    let narrowing = before.filter(|(words, _)| !changed && !words.is_empty() && needle.text.contains(words.as_str()));
    let candidate = |m: &crate::app::Meeting| narrowing.as_ref().is_none_or(|(_, ids)| ids.contains(&m.id));
    s.read_for(needle, candidate);
    let empty = runola_core::search::Index::default();
    let (mut found, mut matched) = (Vec::new(), HashSet::new());
    for m in s.meetings.iter().filter(|m| candidate(m)) {
        let index = s.indexes.get(&m.id).filter(|_| m.loaded).map_or(&empty, |(_, index)| index);
        let left = (MOST_FOUND - found.len()).clamp(1, PER_MEETING);
        let here = m.find_all(index, needle, left);
        if here.is_empty() {
            continue;
        }
        matched.insert(m.id.clone());
        if found.len() < MOST_FOUND {
            found.extend(here.into_iter().take(MOST_FOUND - found.len()).map(|hit| (m.id.clone(), hit)));
        }
    }
    if let Some(palette) = &mut s.palette {
        palette.matched = Some((needle.text.clone(), matched));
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
        app.palette.as_mut().unwrap().query = TextEdit::new(text);
        search_now(app);
    }

    fn filter(app: &mut App, text: &str) {
        app.filter = TextEdit::new(text);
        if app.refilter() {
            open_top_hit(app);
        }
    }

    #[test]
    fn the_filter_replaces_what_it_opened_as_the_words_grow() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        filter(&mut app, "r");
        assert_eq!(app.selected.as_deref(), Some("roadmap"), "the best match for one letter");
        for end in 2..="retro".len() {
            filter(&mut app, &"retro"[..end]);
        }
        assert_eq!(app.visible().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["retro"]);
        assert_eq!(app.selected.as_deref(), Some("retro"), "what it opened follows the words");
        // A meeting you open stays open as you type.
        app.select("dana");
        filter(&mut app, "retr");
        assert_eq!(app.selected.as_deref(), Some("dana"));
    }

    #[test]
    fn a_meeting_trashed_while_filtering_opens_nothing_else() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        filter(&mut app, "pilot");
        let opened = app.selected.clone().unwrap();
        app.trash(&opened);
        assert!(app.selected.is_none());
        // The list is searched again under the same words, as the window's poll does.
        filter(&mut app, "pilot");
        assert!(app.selected.is_none(), "nothing opens by itself: {:?}", app.selected);
    }

    #[test]
    fn enter_never_asks_about_words_that_found_nothing() {
        let mut app = app();
        typed(&mut app, "fzz");
        assert_eq!(items(&app), [Item::Ask]);
        assert_eq!(app.palette.as_ref().unwrap().selected, None, "asking isn't picked for words");
        assert_eq!(what_enter_does(&mut app), Enter::Nothing);
        typed(&mut app, "what is fzz?");
        assert_eq!(what_enter_does(&mut app), Enter::Row(Item::Ask), "a question is asked");
    }

    #[test]
    fn enter_asks_again_once_an_answer_is_done_and_tab_only_asks_once() {
        let mut app = app();
        app.select("roadmap");
        typed(&mut app, "What did we agree on pricing?");
        assert!(tab_asks(&app));
        made_up_answer(&mut app, 0.5);
        assert!(!tab_asks(&app), "asked already: Tab moves on");
        assert_eq!(what_enter_does(&mut app), Enter::Nothing, "still answering");
        made_up_answer(&mut app, 1.0);
        assert_eq!(what_enter_does(&mut app), Enter::AskAgain);
        // Typed over, it is a new question.
        typed(&mut app, "What did we agree on SSO?");
        assert_eq!(what_enter_does(&mut app), Enter::Row(Item::Ask));
        assert!(app.palette.as_ref().unwrap().ask.is_none());
        typed(&mut app, "  ");
        assert!(!tab_asks(&app), "nothing typed: Tab moves on");
    }

    #[test]
    fn enter_does_what_the_words_find_now_not_a_pause_ago() {
        let mut app = app();
        typed(&mut app, "dana");
        // Typed on before the search caught up.
        app.palette.as_mut().unwrap().query = TextEdit::new("hamburg pilot kick");
        match what_enter_does(&mut app) {
            Enter::Row(Item::Found(at)) => assert_eq!(app.palette.as_ref().unwrap().found[at].0, "kickoff"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn typing_on_narrows_the_search_without_losing_anything() {
        let mut app = app();
        let word = "migration";
        for end in 1..=word.len() {
            typed(&mut app, &word[..end]);
            let mut fresh = self::app();
            typed(&mut fresh, &word[..end]);
            assert_eq!(app.palette.as_ref().unwrap().found, fresh.palette.as_ref().unwrap().found, "{}", &word[..end]);
        }
        let matched = &app.palette.as_ref().unwrap().matched.as_ref().unwrap().1;
        assert_eq!(matched.iter().collect::<Vec<_>>(), ["roadmap"], "the next letter looks only here");
    }

    #[test]
    fn snippets_leave_out_markdown_marks() {
        let mut app = app();
        typed(&mut app, "hamburg pilot");
        let palette = app.palette.as_ref().unwrap();
        let notes = palette.found.iter().find(|(_, m)| m.place == runola_core::search::Place::Notes).unwrap();
        assert!(notes.1.snippet.as_ref().unwrap().text.starts_with("Hamburg pilot"), "{:?}", notes.1.snippet);
    }

    #[test]
    fn a_cited_meeting_is_found_by_its_id_after_a_rename() {
        let mut app = app();
        app.meeting_mut("roadmap").unwrap().id = "2026-11-10 Q1 roadmap, renamed".into();
        assert_eq!(cited_meeting(&app, "roadmap").as_deref(), Some("2026-11-10 Q1 roadmap, renamed"));
        assert_eq!(cited_meeting(&app, "gone"), None);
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

    /// Whether typing `words` offers `command`.
    fn offers(app: &mut App, words: &str, command: Command) -> bool {
        typed(app, words);
        items(app).contains(&Item::Command(command))
    }

    #[test]
    fn what_the_meeting_menu_does_is_in_the_palette_for_the_words_a_person_would_type() {
        let mut app = app();
        app.select("roadmap");
        app.meeting_mut("roadmap").unwrap().dir = Some(std::env::temp_dir());
        app.experimental = runola_core::config::Experimental { action_items: true, people: true };
        for (words, command) in [
            ("delete", Command::Trash),
            ("remove", Command::Trash),
            ("trash", Command::Trash),
            ("again", Command::WriteUpAgain),
            ("redo", Command::WriteUpAgain),
            ("template", Command::NotesFor),
            ("notes for", Command::NotesFor),
            ("markdown", Command::SaveMarkdown),
            ("export", Command::SaveMarkdown),
            ("folder", Command::ShowInFolder),
            ("reveal", Command::ShowInFolder),
            ("copy transcript", Command::CopyTranscript),
            ("keep", Command::Keep),
            ("private", Command::Keep),
            ("speed", Command::Speed),
            ("faster", Command::Speed),
            ("action", Command::GoActionItems),
            ("people", Command::GoPeople),
            ("keyboard", Command::Shortcuts),
            ("shortcuts", Command::Shortcuts),
            ("new", Command::WhatsNew),
            ("changelog", Command::WhatsNew),
        ] {
            assert!(offers(&mut app, words, command), "{words:?} should find {command:?}");
        }
        if runola_core::update::ENABLED {
            assert!(offers(&mut app, "updates", Command::CheckForUpdates));
        }
        assert_eq!(Command::Keep.title(&app), "Keep from assistants");
        app.meeting_mut("roadmap").unwrap().kept = true;
        assert_eq!(Command::Keep.title(&app), "Let assistants see");
        assert!(offers(&mut app, "let assistants", Command::Keep));
    }

    #[test]
    fn a_recap_to_paste_is_offered_for_finished_notes_only() {
        let mut app = app();
        for words in ["plain", "email", "slack"] {
            assert!(!offers(&mut app, words, Command::CopyPlain), "{words}: no meeting is open");
        }
        app.select("roadmap");
        for words in ["plain text", "email", "paste", "copy notes as"] {
            assert!(offers(&mut app, words, Command::CopyPlain), "{words}");
        }
        assert_eq!(Command::CopyPlain.title(&app), "Copy notes as plain text");
        app.select("retro");
        assert!(!offers(&mut app, "plain", Command::CopyPlain), "not written up, so no finished notes");
    }

    #[test]
    fn what_the_open_meeting_cant_do_is_left_out_of_the_palette() {
        let mut app = app();
        let meeting_only = [
            ("delete", Command::Trash),
            ("again", Command::WriteUpAgain),
            ("template", Command::NotesFor),
            ("markdown", Command::SaveMarkdown),
            ("folder", Command::ShowInFolder),
            ("copy transcript", Command::CopyTranscript),
            ("keep", Command::Keep),
            ("speed", Command::Speed),
        ];
        for (words, command) in meeting_only {
            assert!(!offers(&mut app, words, command), "no meeting is open, so not {command:?}");
        }
        for (words, command) in [("action", Command::GoActionItems), ("people", Command::GoPeople)] {
            assert!(!offers(&mut app, words, command), "its experimental switch is off: {command:?}");
        }
        // The made-up meeting has no folder, and one not written up has nothing to copy or save.
        app.select("roadmap");
        assert!(!offers(&mut app, "folder", Command::ShowInFolder), "a made-up meeting has no folder");
        app.select("retro");
        assert!(!offers(&mut app, "copy transcript", Command::CopyTranscript));
        assert!(!offers(&mut app, "markdown", Command::SaveMarkdown));
        assert!(!offers(&mut app, "again", Command::WriteUpAgain), "it isn't written up yet");
        app.select("roadmap");
        app.meeting_mut("roadmap").unwrap().audio_removed = Some(1);
        assert!(!offers(&mut app, "speed", Command::Speed), "there is no audio to play");
        assert!(!offers(&mut app, "again", Command::WriteUpAgain), "there is no audio to transcribe again");
    }

    #[test]
    fn a_meeting_being_written_up_cant_be_trashed_or_given_another_kind_of_notes() {
        let mut app = app();
        app.select("roadmap");
        app.meeting_mut("roadmap").unwrap().stage = crate::app::Stage::Writing;
        assert!(!offers(&mut app, "delete", Command::Trash));
        assert!(!offers(&mut app, "template", Command::NotesFor));
    }

    #[test]
    fn enter_never_takes_a_command_that_changes_data_however_much_of_its_words_is_typed() {
        for kept in [false, true] {
            let mut app = app();
            app.select("roadmap");
            let m = app.meeting_mut("roadmap").unwrap();
            m.dir = Some(std::env::temp_dir());
            m.kept = kept;
            let mut tried = 0;
            let commands: Vec<Command> =
                Command::ALL.into_iter().filter(|c| c.destructive() && c.available(&app)).collect();
            for command in commands {
                let title = command.title(&app).to_lowercase();
                let mut typed_words: Vec<String> = Vec::new();
                for word in title.split(|c: char| !c.is_alphanumeric()).chain(command.also(&app).split(' ')) {
                    typed_words.extend((1..=word.len()).filter_map(|n| word.get(..n)).map(str::to_string));
                }
                typed_words.extend((1..=title.len()).filter_map(|n| title.get(..n)).map(str::to_string));
                for words in typed_words {
                    typed(&mut app, &words);
                    tried += 1;
                    let first = first_row(&app).map(|at| items(&app)[at].clone());
                    assert!(
                        !matches!(first, Some(Item::Command(c)) if c.destructive()),
                        "{words:?} would run {first:?} on Enter"
                    );
                    // It is still there to pick with the arrow keys, below the other commands.
                    if words == title {
                        let rows = items(&app);
                        assert!(rows.contains(&Item::Command(command)), "{words:?}");
                    }
                }
            }
            assert!(tried > 50, "{tried}");
        }
    }

    #[test]
    fn a_command_that_changes_data_is_listed_below_the_commands_that_do_not() {
        let mut app = app();
        app.select("roadmap");
        typed(&mut app, "re");
        let rows = items(&app);
        let at = |c: Command| rows.iter().position(|r| *r == Item::Command(c));
        assert!(at(Command::Rename).unwrap() < at(Command::WriteUpAgain).unwrap(), "{rows:?}");
        assert_eq!(rows.last(), Some(&Item::Ask));
    }

    #[test]
    fn hiding_and_showing_a_meeting_are_found_by_different_words() {
        let mut app = app();
        app.select("roadmap");
        assert!(offers(&mut app, "private", Command::Keep));
        assert!(!offers(&mut app, "unhide", Command::Keep));
        app.meeting_mut("roadmap").unwrap().kept = true;
        assert!(!offers(&mut app, "private", Command::Keep), "searching private never reveals");
        for words in ["show", "allow", "let", "unhide"] {
            assert!(offers(&mut app, words, Command::Keep), "{words}");
        }
    }

    /// Where a pop-up menu can't open, the palette's own rows stand in for it.
    #[test]
    fn notes_for_is_a_choice_in_the_palette_where_no_menu_can_open() {
        if rune::popup_menu_supported() {
            return;
        }
        let mut app = app();
        app.select("roadmap");
        typed(&mut app, "notes for");
        let tx = &mut Tx::default();
        activate(&mut app, tx, &Item::Command(Command::NotesFor), false);
        let palette = app.palette.as_ref().expect("the palette stays open, to choose");
        let options = &palette.choice.as_ref().unwrap().options;
        assert!(options.len() > 2 && options[0].label.starts_with("As in Settings"), "{}", options.len());
        assert!(options[0].checked, "the meeting follows Settings, so that one is current");
        assert_eq!(first_row(&app), None, "Enter alone chooses nothing");
        let rows = items(&app);
        assert!(rows.iter().all(|r| matches!(r, Item::Option(_))), "{rows:?}");
        // Escape goes back to the search.
        back_or_close(&mut app, tx);
        assert!(app.palette.as_ref().is_some_and(|p| p.choice.is_none()));
        // Picking a kind writes the notes for it.
        activate(&mut app, tx, &Item::Command(Command::NotesFor), false);
        let at = app.palette.as_ref().unwrap().choice.as_ref().unwrap().options.len() - 1;
        let picked = app.palette.as_ref().unwrap().choice.as_ref().unwrap().options[at].id.clone();
        activate(&mut app, tx, &Item::Option(at), false);
        assert!(app.palette.is_none());
        assert_eq!(app.meeting("roadmap").unwrap().template.as_deref(), Some(picked.as_str()));
    }

    #[test]
    fn write_up_again_asks_in_the_palette_before_replacing_edits_where_no_menu_can_open() {
        if rune::popup_menu_supported() {
            return;
        }
        let mut app = app();
        app.select("roadmap");
        app.meeting_mut("roadmap").unwrap().edited = true;
        let tx = &mut Tx::default();
        activate(&mut app, tx, &Item::Command(Command::WriteUpAgain), false);
        let choice = app.palette.as_ref().and_then(|p| p.choice.as_ref()).expect("it asks first");
        assert_eq!(choice.options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["replace", "keep"]);
        assert!(app.meeting("roadmap").unwrap().edited && !app.meeting("roadmap").unwrap().working());
        activate(&mut app, tx, &Item::Option(1), false);
        assert!(!app.meeting("roadmap").unwrap().working(), "keeping the edits writes nothing up");
        assert!(app.meeting("roadmap").unwrap().edited);
    }

    #[test]
    fn a_question_asks_first() {
        let mut app = app();
        typed(&mut app, "what did we agree on pricing?");
        assert_eq!(items(&app)[0], Item::Ask);
    }

    #[test]
    fn a_line_jumped_to_in_a_narrow_window_floats_the_transcript_over_the_card() {
        let mut app = app();
        app.laid_out_at(760.0);
        jump(&mut app, "roadmap", Some(9), true);
        assert_eq!(app.floating(), Some(Panel::Transcript));
        assert_eq!(Command::Transcript.title(&app), "Hide transcript");
    }

    /// The filter, typed into or arrowed through, in a window too narrow for the sidebar (as a
    /// tiling compositor can make it), so ⌘F floats the sidebar over the card.
    fn filtering_narrow(words: &str) -> App {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.laid_out_at(700.0);
        app.toggle_panel(Panel::Sidebar);
        assert_eq!(app.floating(), Some(Panel::Sidebar), "⌘F calls the sidebar up over the card");
        app.filter = TextEdit::new(words);
        app.refilter();
        app
    }

    #[test]
    fn what_the_filter_opens_as_you_type_leaves_the_sidebar_and_its_field_in_place() {
        let mut app = filtering_narrow("twenty seats");
        open_top_hit(&mut app);
        assert_eq!(app.selected.as_deref(), Some("roadmap"));
        assert_eq!(app.cited.as_ref().map(|c| c.line), Some(9), "lit for when the transcript shows");
        assert_eq!(app.floating(), Some(Panel::Sidebar), "the transcript doesn't float over the field");
        assert!(app.transcript_visible);

        // Arrowing through the list is the same.
        crate::ui::actions::select_offset(&mut app, 1);
        crate::ui::actions::select_offset(&mut app, -1);
        assert_eq!(app.floating(), Some(Panel::Sidebar));

        // Where there is room, the transcript is beside the card, as before.
        let mut wide = App { meetings: crate::fixtures::library(), ..App::default() };
        wide.laid_out_at(1240.0);
        wide.transcript_visible = false;
        wide.filter = TextEdit::new("twenty seats");
        wide.refilter();
        open_top_hit(&mut wide);
        assert_eq!((wide.docked(), wide.floating()), ([true, true], None));
    }

    #[test]
    fn a_match_pressed_in_a_floating_sidebar_shows_its_line_in_the_transcript() {
        let mut app = filtering_narrow("twenty seats");
        let list_keeps_the_keyboard = crate::ui::actions::pick_from_list(&mut app, "roadmap");
        assert_eq!(app.floating(), Some(Panel::Transcript), "the sidebar goes, the line shows");
        assert_eq!(app.cited.as_ref().map(|c| c.line), Some(9));
        assert!(!list_keeps_the_keyboard);

        // A meeting pressed without a line to show just closes the sidebar.
        let mut app = filtering_narrow("");
        assert!(crate::ui::actions::pick_from_list(&mut app, "dana"));
        assert_eq!((app.selected.as_deref(), app.floating()), (Some("dana"), None));
    }

    #[test]
    fn importing_is_offered_unless_recording_or_importing() {
        let mut app = app();
        assert!(Command::Import.available(&app));
        app.import("a.m4a".into());
        assert!(!Command::Import.available(&app), "one at a time");
        app.import.as_mut().unwrap().failed = Some("damaged".into());
        assert!(Command::Import.available(&app));
    }

    #[test]
    fn a_line_jumped_to_is_shown_lit_and_the_player_waits_there() {
        let mut app = app();
        app.transcript_visible = false;
        app.now = 10.0;
        jump(&mut app, "roadmap", Some(9), true);
        assert_eq!(app.selected.as_deref(), Some("roadmap"));
        assert!(app.transcript_visible);
        let lit = app.cited.as_ref().map(|c| (c.id.as_str(), c.line, c.until, c.fading));
        assert_eq!(lit, Some(("roadmap", 9, 10.0 + crate::ui::transcript::LIT, false)));
        assert_eq!(app.scroll_to_line, Some(9));
        let playback = app.playback.as_ref().unwrap();
        assert_eq!((playback.position, playback.playing), (782.0, false));
        // A moment between lines is the line being said then.
        jump_to_moment(&mut app, "roadmap", Some(790_000));
        assert_eq!(app.cited.as_ref().map(|c| c.line), Some(9));
        jump_to_moment(&mut app, "roadmap", Some(0));
        assert_eq!(app.cited.as_ref().map(|c| c.line), Some(0));
    }

    #[test]
    fn the_filter_opens_its_best_match_at_the_line() {
        let mut app = App { meetings: crate::fixtures::library(), ..App::default() };
        app.filter = TextEdit::new("twenty seats");
        app.refilter();
        open_top_hit(&mut app);
        assert_eq!(app.selected.as_deref(), Some("roadmap"));
        assert_eq!(app.cited.as_ref().map(|c| c.line), Some(9));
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
