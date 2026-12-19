//! Made-up meetings for headless scenes, where nothing real is recorded or read from disk.
//! Names are long, short, missing and accented on purpose.

use crate::app::{Meeting, Stage, Turn, Voice};
use crate::doc;

const TITLE: &str = "Q1 roadmap review and pricing follow-up with Priya, Marcus and the Hamburg team";

const NOTES: &str = "pricing — $12/seat? annual only\npriya → finance, thursday\nhamburg: SSO before pilot!! (SAML)\ndiscount for pilot — NO for now\nlaunch → dec 9";

/// What the notes model would write: your own words in bold, and the moments each point came from.
const ENHANCED: &str = "\
## Pricing
- **$12 per seat, annual only** at launch. Monthly billing comes later if churn looks fine. [01:12]
- **Priya checks with finance by Thursday** that the margin holds once SSO support costs are added. [02:30, 02:51]

## Hamburg pilot
- **SSO before the pilot (SAML)** is a hard requirement. Hamburg’s security team will block the pilot without it. [11:48]
- **No pilot discount for now.** A discounted 20-seat start was asked for; revisit after the pilot numbers. [13:02, 13:15]

## Launch date
- **Launch moves to 9 December** from the 2nd, to fit SAML and a staging dry run of the migration script. [12:34, 31:40]

## Action items
- Priya: confirm the $12 margin with finance by Thursday [02:51]
- Marcus: dry-run the migration script on staging [12:34]
- You: send Hamburg the SSO timeline tomorrow [32:05]
";

fn turn(at: u32, voice: Voice, text: &str) -> Turn {
    Turn { at, voice, text: text.to_string() }
}

fn others() -> Vec<String> {
    ["Priya Raman", "Marcus Feld", "", "Aleksandra Wiśniewska-Okonkwo"].map(str::to_string).to_vec()
}

fn transcript() -> Vec<Turn> {
    use Voice::{Other, You};
    vec![
        turn(42, Other(0), "Okay, let’s start with pricing, because Hamburg is waiting on a number from us."),
        turn(65, You, "Where did we land after the finance review?"),
        turn(
            72,
            Other(0),
            "Twelve dollars per seat per month, annual billing only at launch. Monthly comes later if churn looks fine.",
        ),
        turn(
            150,
            Other(1),
            "Twelve works for me. I’d want finance to confirm the margin holds once we add SSO support costs.",
        ),
        turn(171, Other(0), "I’ll get that confirmed by Thursday."),
        turn(
            708,
            Other(3),
            "From the Hamburg side, SSO is not optional. Our security team will block the pilot without SAML.",
        ),
        turn(740, You, "Understood. If we commit to SAML before the pilot, what does that do to the launch date?"),
        turn(754, Other(1), "It pushes us about a week. The migration script also needs a dry run on staging first."),
        turn(776, Other(0), "Jonas, you had a question about the pilot?"),
        turn(782, Other(2), "Could the pilot start with twenty seats at a discount while SSO is being finished?"),
        turn(795, Other(0), "We can’t agree to a discount today. Let’s revisit after the pilot numbers."),
        turn(1900, Other(1), "So the new date is the ninth of December instead of the second."),
        turn(1925, You, "Ninth works. I’ll send Hamburg the SSO timeline tomorrow."),
        turn(2772, Other(3), "Thank you. We will prepare the pilot group on our side."),
    ]
}

/// The made-up meetings' "today": Tuesday 10 November 2026, where it is now 15:00.
const TODAY: i8 = 10;
const NOW: (i8, i8) = (15, 0);

/// The made-up meetings' today, for whatever says the date.
pub fn today() -> jiff::civil::Date {
    jiff::civil::date(2026, 11, TODAY)
}

/// When a made-up meeting started, `days_ago` before [`TODAY`], as the card writes it.
fn date(days_ago: i8, hour: i8, minute: i8) -> String {
    jiff::civil::date(2026, 11, TODAY - days_ago).at(hour, minute, 0, 0).strftime(crate::app::DATE_FORMAT).to_string()
}

fn brief(id: &str, title: &str, day: &'static str, when: &str, minutes: u32, stage: Stage) -> Meeting {
    // The sidebar's "now", "Thu" or "16:00" read back into a date and time. A meeting this
    // week is put at the hour it is now; its day is what the sidebar shows.
    let days_ago = match day {
        "Today" => 0,
        "Yesterday" => 1,
        // Days back from a Tuesday.
        _ => ["Tue", "Mon", "Sun", "Sat", "Fri", "Thu", "Wed"].iter().position(|d| *d == when).unwrap_or(6) as i8,
    };
    let (hour, minute) = match when.split_once(':') {
        Some((h, m)) => (h.parse().unwrap_or(NOW.0), m.parse().unwrap_or(NOW.1)),
        None => NOW,
    };
    Meeting {
        id: id.to_string(),
        uid: id.to_string(),
        title: title.to_string(),
        day,
        when: when.to_string(),
        date: date(days_ago, hour, minute),
        minutes,
        seconds: minutes * 60 + 10,
        stage,
        interrupted: false,
        others: Vec::new(),
        has_you: false,
        said: Vec::new(),
        guesses: Vec::new(),
        names_changed: false,
        rewriting: false,
        notes: String::new(),
        doc: doc::Doc::default(),
        markdown: String::new(),
        transcript: Vec::new(),
        heard_by: None,
        written_by: None,
        unread: false,
        problem: None,
        write_up_stopped: false,
        replacing_write_up: false,
        stopping_write_up: false,
        transcribed: stage == Stage::Done,
        here_once: false,
        downloading: None,
        step: None,
        time_left: Default::default(),
        dir: None,
        loaded: true,
        kept: false,
        unsaved_notes: None,
        keep_audio: false,
        recording_problems: Vec::new(),
        template: None,
        edited: false,
        imported: None,
        audio_removed: None,
        speakers: Default::default(),
    }
}

/// The transcript as it would be saved: each line runs until the next one starts.
fn said(turns: &[Turn]) -> Vec<runola_core::stt::Segment> {
    turns
        .iter()
        .enumerate()
        .map(|(i, t)| runola_core::stt::Segment {
            speaker: t.voice.id(),
            start_ms: t.at as u64 * 1000,
            end_ms: turns.get(i + 1).map_or(t.at + 5, |next| next.at) as u64 * 1000,
            text: t.text.clone(),
        })
        .collect()
}

/// The made-up call's levels `seconds` in, as meter positions: your microphone, then everyone
/// else. Speech comes in turns, theirs longer than yours, with the gaps between words that a
/// real level has.
pub fn levels(seconds: f64) -> (f32, f32) {
    // Who has the floor, and for how many seconds: (you, they, seconds). It comes round again
    // inside a minute, and neither side is ever silent for long.
    const TURNS: [(bool, bool, f64); 14] = [
        (false, true, 7.0),
        (true, false, 3.0),
        (false, true, 11.0),
        (false, false, 1.5),
        (true, false, 5.5),
        (false, true, 4.0),
        (true, true, 1.5),
        (true, false, 2.0),
        (false, true, 9.0),
        (false, false, 2.0),
        (true, false, 6.5),
        (false, true, 5.0),
        (true, false, 1.5),
        (false, true, 3.0),
    ];
    let round: f64 = TURNS.iter().map(|turn| turn.2).sum();
    let mut into = seconds.rem_euclid(round);
    let (mut you, mut they) = (false, false);
    for (a, b, length) in TURNS {
        if into < length {
            (you, they) = (a, b);
            break;
        }
        into -= length;
    }
    // One syllable in five is a breath; the rest vary in loudness.
    let voice = |speaking: bool, floor: f32, salt: u64| {
        let chance = scatter((seconds / 0.16) as u64 ^ salt);
        if speaking && chance > 0.2 { 0.34 + 0.5 * chance } else { floor }
    };
    (voice(you, 0.04, 0x9E37), voice(they, 0.02, 0x51ED))
}

/// A number from 0 to 1 that looks random and is the same every time for the same `n`.
fn scatter(n: u64) -> f32 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

/// The last minute of the made-up call as it stands `seconds` in. `through` says what came
/// through of the levels at each moment, counted in seconds before now.
pub fn heard(seconds: f64, through: impl Fn(f64, (f32, f32)) -> (f32, f32)) -> crate::heard::Heard {
    let mut heard = crate::heard::Heard::default();
    let mut t = (seconds - 90.0).max(0.0);
    while t < seconds {
        let (mic, system) = through(seconds - t, levels(t));
        heard.feed(t, mic, system);
        t += 0.1;
    }
    heard
}

/// A meeting that has just started.
/// What Settings shows about assistants in headless scenes: Claude Code connected, Codex and
/// Cursor found, and VS Code, whose settings file has comments, waiting to be pasted into.
pub fn assistants() -> crate::ui::assistants::Opening {
    use crate::app::{ClientRow, Link};
    use runola_cli::clients::Client;
    let row = |client, link| ClientRow { client, found: true, link };
    crate::ui::assistants::Opening {
        assistants: true,
        access: [runola_core::assistants::Access::Read].into(),
        clients: vec![
            row(Client::ClaudeCode, Link::On),
            row(Client::Codex, Link::Off),
            row(Client::Cursor, Link::Off),
            row(
                Client::VsCode,
                Link::ByHand {
                    file: "~/.config/Code/User/mcp.json".into(),
                    snippet: "{\n  \"servers\": {\n    \"runola\": {\n      \"type\": \"stdio\",\n      \"command\": \"/home/you/.local/bin/runola\",\n      \"args\": [\"mcp\"]\n    }\n  }\n}".into(),
                    why: "~/.config/Code/User/mcp.json isn’t plain JSON (comments, perhaps)".into(),
                },
            ),
        ],
        activity: vec![
            ("Claude Code read Q1 roadmap review and pricing follow-up with Priya, Marcus and the Hamburg team".into(), "Tue 14:03".into()),
            ("Claude Code searched your meetings".into(), "Tue 14:02".into()),
            ("Codex named a speaker in Standup, which wasn’t allowed".into(), "Mon 09:41".into()),
        ],
        autostart: false,
        cli: Some(false),
    }
}

pub fn blank(id: String) -> Meeting {
    brief(&id, "Untitled meeting", "Today", "now", 0, Stage::Recording)
}

/// Fills a meeting that has just been written up, standing in for the real engines. Notes
/// written again keep the transcript and the names.
pub fn write_up(m: &mut Meeting) {
    if m.transcript.is_empty() {
        transcribe(m);
    }
    m.markdown = ENHANCED.to_string();
    m.read_doc();
    m.heard_by = Some("Soniox".into());
    m.written_by = Some("glm-5.3".into());
}

/// Gives a made-up meeting the roadmap meeting's transcript.
pub fn transcribe(m: &mut Meeting) {
    m.others = others();
    m.speakers = m
        .others
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.is_empty())
        .map(|(i, n)| (Voice::Other(i).id(), n.clone()))
        .collect();
    m.has_you = true;
    m.transcript = transcript();
    m.said = said(&m.transcript);
    m.transcribed = true;
    m.heard_by = Some("Soniox".into());
    m.guess_names();
}

/// The roadmap meeting, written up.
pub fn roadmap() -> Meeting {
    let mut m = brief("roadmap", TITLE, "Today", "14:00", 47, Stage::Done);
    m.notes = NOTES.to_string();
    write_up(&mut m);
    m
}

/// Gives a made-up meeting finished notes and named voices.
fn written(mut m: Meeting, others: &[&str], markdown: &str) -> Meeting {
    m.others = others.iter().map(|name| name.to_string()).collect();
    m.speakers = m.others.iter().enumerate().map(|(i, name)| (Voice::Other(i).id(), name.clone())).collect();
    m.has_you = true;
    m.markdown = markdown.to_string();
    m.read_doc();
    m
}

const DANA: &str = "\
## Growth path
- **Wants to lead the Hamburg rollout.** Agreed she shadows Marcus on the pilot first.

## Action items
- Dana: draft the rollout plan by Friday
- Me: ask Marcus about shadowing on the pilot
- Me: book a follow-up for December
";

const CRIT: &str = "\
## Empty states
- **Too much copy** on the first-run screen. One line, one button.

## Action items
### Corin
- cut the first-run copy to one line
### Priya Raman
- check the empty states with the Hamburg team

**Risks:**
- The Hamburg pilot may slip a week if the copy changes again
";

const KICKOFF: &str = "\
## Scope
- **Twenty seats**, SSO on day one.

## Action items
- **Dana K.**: send the pilot agreement to legal
- Marcus: set up the staging tenant
- You: share the onboarding checklist with Hamburg
";

pub fn library() -> Vec<Meeting> {
    let mut dana = written(brief("dana", "1:1 Dana", "Today", "11:30", 26, Stage::Done), &["Dana"], DANA);
    dana.unread = true;
    let crit = written(
        brief("crit", "Design crit: onboarding empty states", "Yesterday", "16:00", 52, Stage::Done),
        &["Priya Raman", "Corin"],
        CRIT,
    );
    let kickoff = written(
        brief("kickoff", "Hamburg pilot kickoff", "This week", "Thu", 64, Stage::Done),
        &["Dana K.", "Marcus Feld", "Speaker 3"],
        KICKOFF,
    );
    let mut standup = brief("standup", "Standup", "This week", "Wed", 11, Stage::Unfinished);
    standup.interrupted = true;
    let mut retro = brief("retro", "Retro: checkout incident", "This week", "Fri", 38, Stage::Unfinished);
    retro.problem = Some(
        "The microphone track couldn't be transcribed: uploading audio to Soniox: Soniox rejected the API key".into(),
    );
    vec![
        roadmap(),
        dana,
        crit,
        brief("untitled", "Untitled meeting", "Yesterday", "09:12", 3, Stage::Done),
        retro,
        kickoff,
        brief("interview", "Interview: staff engineer (loop 2 of 4)", "This week", "Wed", 58, Stage::Done),
        standup,
    ]
}

/// The library seen whole, as the indexer would read it from these meetings on disk: each
/// started on a fixed day, so scenes look the same whenever they are drawn.
pub fn overview(meetings: &[Meeting]) -> runola_core::overview::Overview {
    let started = |id: &str| match id {
        "roadmap" => "2026-11-10T14:00",
        "dana" => "2026-11-10T11:30",
        "crit" => "2026-11-09T16:00",
        "untitled" => "2026-11-09T09:12",
        "kickoff" => "2026-11-05T10:00",
        "interview" => "2026-11-04T15:00",
        "standup" => "2026-11-04T09:30",
        _ => "2026-11-03T13:00",
    };
    let entries = meetings
        .iter()
        .map(|m| {
            let at: jiff::civil::DateTime = started(&m.id).parse().expect("a made-up date");
            let at = at.to_zoned_datetime(jiff::tz::TimeZone::UTC).expect("a made-up date in UTC");
            let speakers = m.speakers.clone();
            runola_core::overview::Entry::new(&m.id, &m.title, at, m.minutes as u64 * 60_000, speakers, &m.markdown)
        })
        .collect();
    runola_core::overview::Overview::new(entries, Default::default())
}

/// The Notes page with OpenCode and LM Studio running here, as found on a typical machine.
/// Three dozen more models, as someone signed in to several providers sees: more than a
/// menu has room for in a small window.
pub fn many_models() -> Vec<runola_core::notes::opencode::Model> {
    let makers = ["anthropic", "openai", "google", "mistral", "openrouter", "groq"];
    let names = ["Aster", "Birch", "Cobalt", "Dune", "Ember", "Fjord"];
    makers
        .iter()
        .flat_map(|maker| {
            names.iter().enumerate().map(move |(i, name)| runola_core::notes::opencode::Model {
                provider: (*maker).into(),
                id: format!("{}-{}", name.to_lowercase(), i + 1),
                name: format!("{name} {}", i + 1),
                context: Some(200_000),
            })
        })
        .collect()
}

pub fn notes() -> crate::app::NotesDraft {
    use runola_core::notes::local::{LocalModel, Preset, Server};
    use runola_core::notes::opencode::{Catalog, Model};
    let model = |provider: &str, id: &str, name: &str| Model {
        provider: provider.into(),
        id: id.into(),
        name: name.into(),
        context: Some(1_000_000),
    };
    let catalog = Catalog {
        default: Some(model("opencode", "iceman-free", "Iceman Free")),
        models: vec![
            model("opencode", "iceman-free", "Iceman Free"),
            model("opencode-go", "glm-5.3-flash", "GLM 5.3 Flash"),
            model("opencode-go", "kimi-k3.1-pro", "Kimi K3.1 Pro"),
            model("openai", "gpt-6.1-sol", "GPT-6.1 Sol"),
        ],
    };
    let lm_studio = Server {
        preset: Preset::LmStudio,
        base_url: Preset::LmStudio.base_url().into(),
        models: vec![
            LocalModel { id: "qwen3-8b".into(), context: Some(4096) },
            LocalModel { id: "gemma-4-12b".into(), context: Some(131_072) },
        ],
    };
    let templates = runola_core::notes::templates::all(None).into_iter().map(|t| (t.id, t.name)).collect();
    crate::app::NotesDraft {
        plan_model: String::new(),
        via: crate::app::NotesVia::OpenCode,
        auto: false,
        picked: false,
        opencode_model: String::new(),
        found: Some(runola_core::notes::Found {
            opencode: Ok(("2.2.5".into(), catalog)),
            servers: vec![lm_studio],
            plans: Vec::new(),
        }),
        looking: None,
        template: runola_core::notes::templates::GENERAL.into(),
        templates,
        no_keyring: false,
    }
}

/// What a made-up meetings folder takes: a few months of meetings, most of it audio.
pub fn footprint() -> runola_core::retention::Footprint {
    runola_core::retention::Footprint { total: 2_430_000_000, audio: 2_310_000_000 }
}

/// The made-up meetings old enough for `keep` to take their audio: a few months' worth.
pub fn due(keep: runola_core::retention::KeepAudio) -> Vec<runola_core::retention::Due> {
    let count = match keep.days() {
        None => 0,
        Some(days) if days >= 90 => 4,
        Some(days) if days >= 30 => 12,
        Some(_) => 19,
    };
    (0..count).map(|i| runola_core::retention::Due { id: format!("made-up-{i}"), bytes: 85_000_000 }).collect()
}

/// Microphones for the settings sheet, as (id, name).
pub fn microphones() -> Vec<(String, String)> {
    [("airpods", "AirPods Pro"), ("builtin", "MacBook Pro Microphone"), ("display", "Studio Display Microphone")]
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .to_vec()
}

/// Who answers questions in headless scenes.
pub const ANSWERED_BY: &str = "glm-5.3";

/// What the notes model would answer about pricing: about the roadmap meeting when it is
/// `meeting`, else across the library. The sources and the answer citing them.
pub fn answer(meeting: Option<&str>) -> (Vec<runola_core::notes::ask::Source>, String) {
    let source = |n: usize, id: &str, title: &str, date: &str| runola_core::notes::ask::Source {
        n,
        id: id.into(),
        uid: id.into(),
        title: title.into(),
        date: date.into(),
    };
    let roadmap = source(1, "roadmap", TITLE, "Tue 10 Nov");
    match meeting {
        Some(_) => (
            vec![roadmap],
            "**$12 per seat, billed annually** at launch [M1 01:12]. Monthly billing can come later if churn looks fine [M1 01:12].\n\n- Priya is confirming with finance by Thursday that the margin holds once SSO support costs are added [M1 02:30; M1 02:51].\n- A pilot discount for Hamburg was turned down for now, to revisit after the pilot numbers [M1 13:15]."
                .into(),
        ),
        None => (
            vec![roadmap, source(2, "kickoff", "Hamburg pilot kickoff", "Thu 5 Nov")],
            "Pricing was settled in the roadmap review: **$12 per seat, annual only** at launch [M1 01:12], with finance to confirm the margin by Thursday [M1 02:51].\n\n- Hamburg asked for a discounted 20-seat pilot, which was declined for now [M1 13:02; M1 13:15].\n- The kickoff notes don’t mention pricing [M2]."
                .into(),
        ),
    }
}

/// What the walkthrough's notes step finds in its scenes: ChatGPT and Claude signed in, Copilot
/// here, Cursor missing, and OpenCode running.
pub fn walk_notes() -> runola_core::notes::Found {
    use runola_core::notes::plans::{Found, Model, Plan};
    let model = |id: &str, name: &str, about: &str| Model {
        id: id.into(),
        name: name.into(),
        about: about.into(),
        context: Some(272_000),
    };
    let app = |plan: Plan, program: &str, signed_in: Option<bool>, models: Vec<Model>| Found {
        plan,
        program: format!("/home/you/.local/bin/{program}").into(),
        signed_in,
        models,
    };
    let mut found = notes().found.expect("the Notes fixture has found things");
    found.servers.clear();
    found.plans = vec![
        app(
            Plan::ChatGpt,
            "codex",
            Some(true),
            vec![
                model("gpt-6.2-sol", "GPT-6.2-Sol", "Fast, go-to model for coding and everyday work."),
                model(
                    "gpt-6.2-astra",
                    "GPT-6.2-Astra",
                    "Our most capable model for complex coding and professional work.",
                ),
                model("gpt-6-luna", "GPT-6-Luna", "Fast and affordable model for easier tasks."),
            ],
        ),
        app(
            Plan::Claude,
            "claude",
            Some(true),
            vec![
                model("sonnet", "Sonnet", "Writes clear notes quickly, and goes easy on your plan’s limits."),
                model(
                    "opus",
                    "Opus",
                    "The most careful writer, for long or detailed meetings. Uses more of your plan.",
                ),
            ],
        ),
        app(Plan::Copilot, "copilot", None, vec![model("auto", "Auto", "Copilot picks a model for each write-up.")]),
    ];
    found
}
