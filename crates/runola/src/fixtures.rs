//! Made-up meetings for headless scenes, where nothing real is recorded or read from disk.
//! Names are long, short, missing and accented on purpose.

use crate::app::{Meeting, Stage, Turn, Voice};
use crate::doc;

const TITLE: &str = "Q1 roadmap review and pricing follow-up with Priya, Marcus and the Hamburg team";

const NOTES: &str = "pricing — $12/seat? annual only\npriya → finance, thursday\nhamburg: SSO before pilot!! (SAML)\ndiscount for pilot — NO for now\nlaunch → dec 9";

/// What the notes model would write: your own words in bold.
const ENHANCED: &str = "\
## Pricing
- **$12 per seat, annual only** at launch. Monthly billing comes later if churn looks fine.
- **Priya checks with finance by Thursday** that the margin holds once SSO support costs are added.

## Hamburg pilot
- **SSO before the pilot (SAML)** is a hard requirement. Hamburg’s security team will block the pilot without it.
- **No pilot discount for now.** A discounted 20-seat start was asked for; revisit after the pilot numbers.

## Launch date
- **Launch moves to 9 December** from the 2nd, to fit SAML and a staging dry run of the migration script.

## Action items
- Priya: confirm the $12 margin with finance by Thursday
- Marcus: dry-run the migration script on staging
- You: send Hamburg the SSO timeline tomorrow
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

fn brief(id: &str, title: &str, day: &'static str, when: &str, minutes: u32, stage: Stage) -> Meeting {
    Meeting {
        id: id.to_string(),
        title: title.to_string(),
        day,
        when: when.to_string(),
        date: format!("{day} · {when}"),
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
        downloading: None,
        step: None,
        time_left: Default::default(),
        dir: None,
        loaded: true,
        kept: false,
        recording_problems: Vec::new(),
        template: None,
        edited: false,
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
        m.guess_names();
    }
    m.markdown = ENHANCED.to_string();
    m.doc = doc::parse(ENHANCED);
    m.heard_by = Some("Soniox".into());
    m.written_by = Some("glm-5.3".into());
}

/// The roadmap meeting, written up.
pub fn roadmap() -> Meeting {
    let mut m = brief("roadmap", TITLE, "Today", "14:00", 47, Stage::Done);
    m.date = "Tue 10 Nov · 14:00".into();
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
    m.doc = doc::parse(markdown);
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
    let mut retro = brief("retro", "Retro: checkout incident", "This week", "Tue", 38, Stage::Unfinished);
    retro.problem = Some("Soniox needs an API key. Add one in Settings, or set SONIOX_API_KEY.".into());
    vec![
        roadmap(),
        dana,
        crit,
        brief("untitled", "Untitled meeting", "Yesterday", "09:12", 3, Stage::Done),
        kickoff,
        brief("interview", "Interview: staff engineer (loop 2 of 4)", "This week", "Wed", 58, Stage::Done),
        standup,
        retro,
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
            let at = at.to_zoned(jiff::tz::TimeZone::UTC).expect("a made-up date in UTC");
            let speakers = m.speakers.clone();
            runola_core::overview::Entry::new(&m.id, &m.title, at, m.minutes as u64 * 60_000, speakers, &m.markdown)
        })
        .collect();
    runola_core::overview::Overview::new(entries, Default::default())
}

/// The Notes page with OpenCode and LM Studio running here, as found on a typical machine.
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
        via: crate::app::NotesVia::OpenCode,
        auto: false,
        picked: false,
        opencode_model: String::new(),
        found: Some(runola_core::notes::Found { opencode: Ok(("2.2.5".into(), catalog)), servers: vec![lm_studio] }),
        looking: None,
        template: runola_core::notes::templates::GENERAL.into(),
        templates,
        no_keyring: false,
    }
}

/// Microphones for the settings sheet, as (id, name).
pub fn microphones() -> Vec<(String, String)> {
    [("airpods", "AirPods Pro"), ("builtin", "MacBook Pro Microphone"), ("display", "Studio Display Microphone")]
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .to_vec()
}
