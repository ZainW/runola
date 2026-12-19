//! Asking about meetings: what is found to send, how the prompt fits, and reading citations.

use super::*;
use crate::notes::ask::{self, Cite, Event, Piece, Scope, Source};

/// A library of three meetings: pricing, hiring, and one with nothing in it, newest first.
fn library() -> (tempfile::TempDir, Vec<Meeting>) {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    let mut pricing = library.create("Pricing call", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
    pricing.set_enhanced("## Pricing\n- **$12 per seat**, annual only", "m").unwrap();
    let said = [
        segment("you", 0, "Morning, everyone."),
        segment("s1", 61_000, "The weather in Hamburg is terrible."),
        segment("s1", 724_000, "We settled the pricing at twelve dollars a seat."),
        segment("you", 730_000, "Annual billing only, for now."),
        segment("s1", 2_000_000, "Bye."),
    ];
    pricing.set_transcript(&Transcript { engine: "test".into(), segments: said.to_vec() }).unwrap();
    pricing.rename_speaker("s1", "Priya").unwrap();
    let mut hiring = library.create("Hiring plan", "2026-11-12T09:00:00[UTC]".parse().unwrap()).unwrap();
    hiring.set_notes("- two designers in Q1").unwrap();
    let said = [segment("s1", 5_000, "Two designers, and the pricing page needs one of them.")];
    hiring.set_transcript(&Transcript { engine: "test".into(), segments: said.to_vec() }).unwrap();
    library.create("Empty", "2026-11-13T09:00:00[UTC]".parse().unwrap()).unwrap();
    let meetings = library.meetings().unwrap();
    (tmp, meetings)
}

fn named<'a>(meetings: &'a [Meeting], title: &str) -> &'a Meeting {
    meetings.iter().find(|m| m.meta.title == title).unwrap()
}

#[test]
fn a_question_is_searched_by_its_own_words() {
    assert_eq!(ask::keywords("What did we decide about pricing for Hamburg?"), ["decide", "pricing", "hamburg"]);
    assert_eq!(ask::keywords("Who's doing the Q1 designers' prices? $12?"), ["q1", "designer", "price", "$12"]);
    assert!(ask::keywords("what was it about?").is_empty());
}

#[test]
fn a_question_reads_as_one_by_its_mark_or_first_word() {
    assert!(ask::is_question("pricing?"));
    assert!(ask::is_question("what did Priya say about SSO"));
    assert!(!ask::is_question("pricing"));
    assert!(!ask::is_question("who"), "one word is a search");
    assert!(!ask::is_question("hamburg pilot discount"));
}

#[test]
fn one_meeting_is_sent_whole_when_there_is_room() {
    let (_tmp, meetings) = library();
    let pricing = named(&meetings, "Pricing call");
    let prompt = ask::gather(Scope::Meeting(pricing), "What about pricing?", None).unwrap();
    assert_eq!(prompt.sources.len(), 1);
    assert_eq!(prompt.sources[0].title, "Pricing call");
    assert_eq!((prompt.sources[0].n, prompt.sources[0].date.as_str()), (1, "Tue 10 Nov"));
    let text = &prompt.excerpts;
    assert!(text.starts_with("<meeting n=\"M1\" title=\"Pricing call\""), "{text}");
    assert!(text.contains("<notes>\n## Pricing"));
    assert!(text.contains("[00:00] Me: Morning, everyone."), "every line, the unrelated ones too");
    assert!(text.contains("[12:04] Priya: We settled the pricing"));
    assert!(!text.contains('…'));
}

#[test]
fn all_meetings_send_only_those_that_mention_the_question_best_first() {
    let (_tmp, meetings) = library();
    let prompt = ask::gather(Scope::All(&meetings), "What did we settle on pricing and billing?", None).unwrap();
    let titles: Vec<&str> = prompt.sources.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Pricing call", "Hiring plan"], "more of the words first; the empty meeting is left out");
    assert_eq!(prompt.sources.iter().map(|s| s.n).collect::<Vec<_>>(), [1, 2]);
    assert!(prompt.excerpts.contains("<meeting n=\"M2\" title=\"Hiring plan\""));
}

#[test]
fn excerpts_fit_the_room_and_keep_the_lines_around_a_match() {
    let filler = |i: u64| segment("s1", i * 60_000, &format!("We went over the rollout schedule again, item {i}."));
    let mut said: Vec<Segment> = (0..60).map(filler).collect();
    said[30] = segment("s1", 30 * 60_000, "We settled the pricing at twelve dollars a seat.");
    let (_tmp, meeting) = meeting_with("- pricing?", said);
    let whole = ask::gather(Scope::Meeting(&meeting), "pricing", None).unwrap().excerpts;
    let room = tokens(&whole) / 3;
    let cut = ask::gather(Scope::Meeting(&meeting), "pricing", Some(room)).unwrap().excerpts;
    assert!(tokens(&cut) <= room, "{} > {room}", tokens(&cut));
    assert!(cut.contains("<transcript_excerpts>"), "{cut}");
    assert!(cut.contains("[30:00] Speaker 1: We settled the pricing"), "the line that matched: {cut}");
    assert!(cut.contains("item 29.") && cut.contains("item 31."), "and the lines either side");
    assert!(!cut.contains("item 5."), "not the rest");
    assert!(cut.starts_with("<meeting n=\"M1\"") && cut.contains("<notes>\n- pricing?\n</notes>"));
}

#[test]
fn a_question_nothing_mentions_is_not_sent_unless_it_is_about_lately() {
    let (_tmp, meetings) = library();
    let prompt = ask::gather(Scope::All(&meetings), "Who is the CFO?", None).unwrap();
    assert!(prompt.sources.is_empty(), "nothing is sent for words no meeting holds");
    let prompt = ask::gather(Scope::All(&meetings), "What happened this week?", None).unwrap();
    let titles: Vec<&str> = prompt.sources.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Hiring plan", "Pricing call"], "newest first, the empty one left out");
}

#[test]
fn a_meeting_with_only_a_transcript_counts_as_recent() {
    let (tmp, _) = library();
    let library = Library::open(tmp.path()).unwrap();
    let mut said = library.create("Hallway chat", "2026-11-14T09:00:00[UTC]".parse().unwrap()).unwrap();
    said.set_transcript(&Transcript { engine: "test".into(), segments: vec![segment("s1", 0, "Hello there.")] })
        .unwrap();
    let meetings = library.meetings().unwrap();
    let prompt = ask::gather(Scope::All(&meetings), "Catch me up on the latest", None).unwrap();
    assert_eq!(prompt.sources[0].title, "Hallway chat");
}

#[test]
fn numbers_and_words_match_what_was_said_not_its_times_or_names() {
    assert_eq!(ask::keywords("what about sprint 2 and Q1?"), ["sprint", "q1"]);
    assert!(ask::holds("we raised prices", "price"));
    assert!(!ask::holds("the sprice", "price"), "a word starts where the match does");
    assert!(ask::holds("$12 a seat", "12") && !ask::holds("120 seats", "12"), "a number is whole");
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    let mut m = library.create("Budget", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
    // Said at 00:12, by a speaker whose label is a number: neither is what was said.
    m.set_transcript(&Transcript { engine: "test".into(), segments: vec![segment("s12", 12_000, "Hello.")] }).unwrap();
    let meetings = library.meetings().unwrap();
    assert!(ask::gather(Scope::All(&meetings), "who said 12?", None).unwrap().sources.is_empty());
}

#[test]
fn a_meeting_that_cant_be_read_is_left_out_not_fatal() {
    let (_tmp, meetings) = library();
    let hiring = named(&meetings, "Hiring plan");
    std::fs::write(hiring.dir().join("transcript.json"), "{ pricing, not json").unwrap();
    let prompt = ask::gather(Scope::All(&meetings), "pricing", None).unwrap();
    let titles: Vec<&str> = prompt.sources.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Pricing call"]);
}

#[test]
fn meetings_kept_from_assistants_are_left_out_of_all_but_can_be_asked_about() {
    let (tmp, _) = library();
    let library = Library::open(tmp.path()).unwrap();
    let mut pricing = library.find("Pricing call").unwrap();
    pricing.set_keep_from_assistants(true).unwrap();
    let meetings = library.meetings().unwrap();
    let all = ask::gather(Scope::All(&meetings), "pricing", None).unwrap();
    assert!(all.sources.iter().all(|s| s.title != "Pricing call"), "{:?}", all.sources);
    let one = ask::gather(Scope::Meeting(named(&meetings, "Pricing call")), "pricing", None).unwrap();
    assert_eq!(one.sources[0].title, "Pricing call", "asked about by name, it is answered");
}

#[test]
fn an_answer_still_arriving_shows_no_half_written_citation() {
    assert_eq!(ask::settled("Twelve dollars [M1 01:"), "Twelve dollars");
    assert_eq!(ask::settled("Twelve dollars [M1 01:12] a "), "Twelve dollars [M1 01:12] a");
    assert_eq!(ask::settled("Twelve"), "Twelve");
}

#[test]
fn an_empty_answer_says_answer_not_notes() {
    let (_tmp, meetings) = library();
    let (base, _sent) = provider(vec![completion("  ")]);
    let error = quick(Writer::new(base, "k", "m")).ask(Scope::All(&meetings), "pricing?", &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("returned no answer"), "{error}");
}

#[test]
fn a_question_no_meeting_mentions_is_answered_without_asking() {
    let (_tmp, meetings) = library();
    let writer = Writer::new("http://127.0.0.1:9/v1", "k", "m");
    let answer = writer.ask(Scope::All(&meetings), "Who is the CFO?", &mut |_| {}).unwrap();
    assert_eq!((answer.text.as_str(), answer.sources.len()), (ask::NOT_MENTIONED, 0));
}

#[test]
fn citations_are_read_out_of_the_answer() {
    let text = "Twelve dollars a seat [M1 12:04], annual only [M1, 12:10; M2]. Not [M9 01:00], not [my notes], [M1 soon] [M1 12:0";
    let pieces = ask::pieces(text, 2);
    let cite = |source, at_ms| Cite { source, at_ms };
    assert_eq!(
        pieces,
        [
            Piece::Text("Twelve dollars a seat"),
            Piece::Cite(vec![cite(1, Some(724_000))]),
            Piece::Text(", annual only"),
            Piece::Cite(vec![cite(1, Some(730_000)), cite(2, None)]),
            Piece::Text(". Not [M9 01:00], not [my notes], [M1 soon] [M1 12:0"),
        ]
    );
    assert_eq!(
        ask::pieces("[M2 at 1:02:03–1:03:00, 1:05:00]", 2),
        [Piece::Cite(vec![cite(2, Some(3_723_000)), cite(2, Some(3_900_000))])]
    );
    assert_eq!(ask::pieces("[m1 @ 00:05]", 1), [Piece::Cite(vec![cite(1, Some(5_000))])]);
    assert_eq!(ask::pieces("no citations", 1), [Piece::Text("no citations")]);
}

#[test]
fn a_plain_answer_names_the_meetings_it_cites() {
    let source = |n: usize, title: &str| Source {
        n,
        id: title.into(),
        uid: format!("m{n}"),
        title: title.into(),
        date: "Tue 10 Nov".into(),
    };
    let sources = [source(1, "Pricing call"), source(2, "Hiring plan")];
    assert_eq!(
        ask::plain("Twelve dollars [M1 12:04]. Designers [M2].", &sources),
        "Twelve dollars [Pricing call 12:04]. Designers [Hiring plan]."
    );
}

#[test]
fn an_answer_streams_with_the_meetings_it_read() {
    let (_tmp, meetings) = library();
    let (base, sent) = provider(vec![streamed(&["Twelve dollars", " a seat [M1 12:04]."], "stop")]);
    let writer = quick(Writer::new(base, "k", "m"));
    let (mut texts, mut sources) = (Vec::new(), Vec::new());
    let answer = writer
        .ask(Scope::All(&meetings), "What did we settle on pricing?", &mut |event| match event {
            Event::Sources(found) => sources = found.to_vec(),
            Event::Text(text) => texts.push(text.to_owned()),
        })
        .unwrap();
    assert_eq!(answer.text, "Twelve dollars a seat [M1 12:04].");
    assert_eq!(texts, ["Twelve dollars", "Twelve dollars a seat [M1 12:04].", "Twelve dollars a seat [M1 12:04]."]);
    assert_eq!(sources, answer.sources);
    assert_eq!(answer.sources[0].title, "Pricing call");
    let request = sent.recv().unwrap();
    assert_eq!(system_prompt(&request), ask::ASK_PROMPT);
    let user = user_prompt(&request);
    assert!(user.starts_with("Today is "), "{user}");
    assert!(user.ends_with("Question: What did we settle on pricing?\n"), "{user}");
    assert!(user.contains("[12:04] Priya: We settled the pricing"));
}

#[test]
fn an_answer_too_long_for_the_model_is_asked_again_with_less() {
    let (_tmp, meetings) = library();
    let pricing = named(&meetings, "Pricing call");
    let mut first = true;
    let (base, sent) = answering(move |_| {
        Some(if std::mem::take(&mut first) {
            json_reply(400, json!({"error": {"message": "This model's maximum context length is 8192 tokens"}}))
        } else {
            completion("Your meetings don't say.")
        })
    });
    let mut texts = Vec::new();
    let answer = quick(Writer::new(base, "k", "m"))
        .ask(Scope::Meeting(pricing), "Who is the CFO?", &mut |event| {
            if let Event::Text(text) = event {
                texts.push(text.to_owned());
            }
        })
        .unwrap();
    assert_eq!(answer.text, "Your meetings don't say.");
    let requests: Vec<Sent> = sent.try_iter().collect();
    assert_eq!(requests.len(), 2);
    assert!(user_prompt(&requests[0]).contains("<transcript>"), "sent whole first");
    assert!(texts.contains(&String::new()), "the answer so far is started over");
}

#[test]
fn retrying_an_answer_across_meetings_uses_what_was_already_read() {
    let (_tmp, meetings) = library();
    let transcript = named(&meetings, "Pricing call").dir().join("transcript.json");
    let mut first = true;
    let (base, sent) = answering(move |_| {
        Some(if std::mem::take(&mut first) {
            std::fs::remove_file(&transcript).unwrap();
            json_reply(400, json!({"error": {"message": "This model's maximum context length is 8192 tokens"}}))
        } else {
            completion("Twelve dollars a seat [M1 12:04].")
        })
    });
    let answer = quick(Writer::new(base, "k", "m"))
        .ask(Scope::All(&meetings), "What did we settle on pricing?", &mut |_| {})
        .unwrap();
    assert_eq!(answer.sources[0].title, "Pricing call");
    let requests: Vec<Sent> = sent.try_iter().collect();
    assert_eq!(requests.len(), 2);
    assert!(user_prompt(&requests[1]).contains("[12:04] Priya: We settled the pricing"));
}

#[test]
fn an_empty_library_is_answered_without_asking() {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    library.create("Empty", "2026-11-13T09:00:00[UTC]".parse().unwrap()).unwrap();
    let meetings = library.meetings().unwrap();
    let writer = Writer::new("http://127.0.0.1:9/v1", "k", "m");
    let answer = writer.ask(Scope::All(&meetings), "Anything?", &mut |_| {}).unwrap();
    assert_eq!((answer.text.as_str(), answer.sources.len()), (ask::NOTHING_TO_READ, 0));
}
