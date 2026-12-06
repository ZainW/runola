//! Writes a small, fixed library for verification runs: three finished meetings with notes,
//! a transcript, a named speaker and action items. `.claude/skills/verify` uses it.
//!
//! ```sh
//! cargo run -p runola-cli --example seed -- <empty folder>
//! ```

use runola_core::store::Library;
use runola_core::stt::{Segment, Transcript};

struct Seed {
    title: &'static str,
    at: &'static str,
    /// (speaker, words), six seconds apart.
    lines: &'static [(&'static str, &'static str)],
    notes: &'static str,
}

const MEETINGS: &[Seed] = &[
    Seed {
        title: "Pricing call",
        at: "2026-11-16T15:00:00Z",
        lines: &[
            ("you", "Where did we land on the seat price?"),
            ("s1", "Twelve dollars per seat, and Hamburg needs SAML before launch."),
            ("you", "Then I'll confirm the margin with finance by Thursday."),
        ],
        notes: "## Pricing\n- **Twelve dollars per seat**\n- Hamburg needs SAML before launch\n\n## Action items\n- Me: confirm the margin with finance by Thursday\n- Priya: send Hamburg the SAML timeline",
    },
    Seed {
        title: "Design crit",
        at: "2026-11-17T10:30:00Z",
        lines: &[
            ("s1", "The onboarding sheet is too tall on small windows."),
            ("you", "Let's cut the second step and review it again next week."),
        ],
        notes: "## Onboarding\n- The sheet is too tall on small windows\n- Cut the second step\n\n## Action items\n- Me: cut the onboarding's second step",
    },
    Seed {
        title: "Weekly sync",
        at: "2026-11-18T09:00:00Z",
        lines: &[("you", "Staging migration is done."), ("s1", "Good, then the pilot ships on Friday.")],
        notes: "## Status\n- The staging migration is done\n- **The pilot ships on Friday**\n\n## Action items\n- Priya: tell support the pilot ships Friday",
    },
];

fn main() {
    let root = std::env::args().nth(1).expect("usage: seed <empty folder>");
    let library = Library::open(&root).expect("open the library");
    assert!(library.meetings().expect("read the library").is_empty(), "{root} already has meetings");
    for Seed { title, at, lines, notes } in MEETINGS {
        let at: jiff::Timestamp = at.parse().unwrap();
        let mut m = library.create(title, at.to_zoned_datetime(jiff::tz::TimeZone::UTC)).unwrap();
        m.set_notes("- jotted during the call").unwrap();
        let segments = lines
            .iter()
            .enumerate()
            .map(|(n, (speaker, text))| {
                let start_ms = n as u64 * 6_000;
                Segment { speaker: speaker.to_string(), start_ms, end_ms: start_ms + 5_000, text: text.to_string() }
            })
            .collect();
        m.set_transcript(&Transcript { engine: "soniox:stt-async-v6".into(), segments }).unwrap();
        m.rename_speaker("s1", "Priya").unwrap();
        m.set_enhanced(notes, "seed").unwrap();
        m.modify(|meta| meta.duration_ms = lines.len() as u64 * 6_000).unwrap();
    }
    println!("seeded {} meetings in {root}", MEETINGS.len());
}
