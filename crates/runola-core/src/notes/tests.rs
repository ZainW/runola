use super::*;
use crate::store::Library;
use crate::stt::Segment;
use std::sync::mpsc;

mod ask;

fn meeting_with(notes: &str, segments: Vec<Segment>) -> (tempfile::TempDir, Meeting) {
    let tmp = tempfile::tempdir().unwrap();
    let library = Library::open(tmp.path()).unwrap();
    let mut meeting = library.create("Launch review", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
    meeting.set_notes(notes).unwrap();
    meeting.set_transcript(&Transcript { engine: "test".into(), segments }).unwrap();
    (tmp, meeting)
}

fn segment(speaker: &str, start_ms: u64, text: &str) -> Segment {
    Segment { speaker: speaker.into(), start_ms, end_ms: start_ms + 1000, text: text.into() }
}

/// One answer from a stand-in provider.
struct Reply {
    status: u16,
    body: String,
    stream: bool,
    retry_after: Option<&'static str>,
    /// Stops sending partway and holds the connection open.
    stall: bool,
}

fn json_reply(status: u16, value: serde_json::Value) -> Reply {
    Reply { status, body: value.to_string(), stream: false, retry_after: None, stall: false }
}

fn completion(content: &str) -> Reply {
    json_reply(
        200,
        json!({"choices": [{"message": {"role": "assistant", "content": content}, "finish_reason": "stop"}]}),
    )
}

/// Server-sent events, one chunk per piece of text, then `finish`.
fn streamed(pieces: &[&str], finish: &str) -> Reply {
    let mut body = String::new();
    for piece in pieces {
        let chunk = json!({"choices": [{"index": 0, "delta": {"content": piece}, "finish_reason": null}]});
        body.push_str(&format!("data: {chunk}\n\n"));
    }
    let last = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
    body.push_str(&format!("data: {last}\n\ndata: [DONE]\n\n"));
    Reply { status: 200, body, stream: true, retry_after: None, stall: false }
}

/// Sent to a stand-in: (url, authorization, body).
type Sent = (String, Option<String>, serde_json::Value);

/// Answers each request with the next reply and hands back what it was sent.
fn provider(replies: Vec<Reply>) -> (String, mpsc::Receiver<Sent>) {
    let mut replies = replies.into_iter();
    answering(move |_| replies.next())
}

/// Answers each request with what `reply` makes of it, until it gives `None`.
fn answering(mut reply: impl FnMut(&Sent) -> Option<Reply> + Send + 'static) -> (String, mpsc::Receiver<Sent>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1/", server.server_addr());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let Ok(mut request) = server.recv() else { return };
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            let auth = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string());
            let sent: Sent = (request.url().to_owned(), auth, serde_json::from_str(&body).unwrap());
            let Some(reply) = reply(&sent) else { return };
            let _ = tx.send(sent);
            if reply.stall {
                let mut writer = request.into_writer();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 100000\r\n\r\n{}",
                    reply.body
                );
                writer.write_all(head.as_bytes()).unwrap();
                writer.flush().unwrap();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            let mut response = tiny_http::Response::from_string(reply.body).with_status_code(reply.status);
            if reply.stream {
                response.add_header("Content-Type: text/event-stream".parse::<tiny_http::Header>().unwrap());
            }
            if let Some(after) = reply.retry_after {
                response.add_header(format!("Retry-After: {after}").parse::<tiny_http::Header>().unwrap());
            }
            request.respond(response).unwrap();
        }
    });
    (base, rx)
}

/// A writer that doesn't make tests wait.
fn quick(writer: Writer) -> Writer {
    Writer {
        retry: Retry { attempts: 3, backoff: Duration::from_millis(10), longest: Duration::from_secs(2) },
        idle: Idle { first: Duration::from_millis(800), between: Duration::from_millis(300) },
        templates_dir: None,
        ..writer
    }
}

fn user_prompt(sent: &Sent) -> &str {
    sent.2["messages"][1]["content"].as_str().unwrap()
}

fn system_prompt(sent: &Sent) -> &str {
    sent.2["messages"][0]["content"].as_str().unwrap()
}

#[test]
fn sends_notes_and_named_transcript_and_returns_the_markdown() {
    let (_tmp, mut meeting) = meeting_with(
        "- pricing??\n- launch date",
        vec![segment("you", 0, "Where did we land on pricing?"), segment("s1", 754_000, "Twelve dollars a seat.")],
    );
    meeting.rename_speaker("s1", "Priya").unwrap();
    let (base, sent) = provider(vec![completion("```markdown\n## Pricing\n- $12 a seat\n```")]);

    let notes = quick(Writer::new(base, "key-123", "glm-5.3")).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Pricing\n- $12 a seat\n");

    let request = sent.recv().unwrap();
    assert_eq!(request.0, "/v1/chat/completions");
    assert_eq!(request.1.as_deref(), Some("Bearer key-123"));
    assert_eq!(request.2["model"], "glm-5.3");
    assert_eq!(request.2["stream"], true);
    assert_eq!(system_prompt(&request), SYSTEM_PROMPT, "general notes use the base prompt as it is");
    let user = user_prompt(&request);
    assert!(user.contains("Meeting: Launch review"));
    assert!(user.contains("<my_notes>\n- pricing??\n- launch date\n</my_notes>"));
    assert!(user.contains("[00:00] Me: Where did we land on pricing?"));
    assert!(user.contains("[12:34] Priya: Twelve dollars a seat."));
}

#[test]
fn the_prompt_says_what_a_time_at_the_start_of_the_persons_line_means() {
    assert!(SYSTEM_PROMPT.contains("A time in square brackets at the start of one of the person's lines"));
    assert!(SYSTEM_PROMPT.contains("is when they wrote that line"));
    assert!(SYSTEM_PROMPT.contains("Look at the transcript around that time"));
    assert!(SYSTEM_PROMPT.contains("Never copy a bare time marker into the notes as a point"));
}

#[test]
fn a_keyless_endpoint_here_gets_no_authorization() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, sent) = provider(vec![streamed(&["## Hello\n", "- said hello"], "stop")]);
    let notes = quick(Writer::new(base, "", "qwen3-8b")).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Hello\n- said hello\n");
    assert_eq!(sent.recv().unwrap().1, None);
}

#[test]
fn a_streamed_answer_is_put_together() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, _) = provider(vec![streamed(&["## Gr", "eeting", "s\n- Hel", "lo"], "stop")]);
    let notes = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Greetings\n- Hello\n");
}

#[test]
fn an_answer_cut_off_at_the_length_limit_is_not_saved() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, _) = provider(vec![streamed(&["## Half"], "length")]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("ran out of room"), "{error}");

    let (base, _) = provider(vec![json_reply(
        200,
        json!({"choices": [{"message": {"content": "## Half"}, "finish_reason": "length"}]}),
    )]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("ran out of room"), "{error}");
}

#[test]
fn an_empty_answer_is_an_error() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, _) = provider(vec![streamed(&["  "], "stop")]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("returned no notes"), "{error}");
}

#[test]
fn rate_limits_and_server_errors_are_tried_again() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, sent) = provider(vec![
        Reply { retry_after: Some("1"), ..json_reply(429, json!({"error": {"message": "slow down"}})) },
        json_reply(503, json!({"error": "overloaded"})),
        completion("## Done"),
    ]);
    let started = std::time::Instant::now();
    let notes = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Done\n");
    assert_eq!(sent.try_iter().count(), 3);
    assert!(started.elapsed() >= Duration::from_secs(1), "Retry-After was honoured");

    let (base, _) = provider(vec![
        json_reply(500, json!({})),
        json_reply(500, json!({})),
        json_reply(500, json!({"error": "still down"})),
    ]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("HTTP 500") && error.contains("tried 3 times"), "{error}");

    let (base, _) = provider(vec![Reply { retry_after: Some("3600"), ..json_reply(429, json!({})) }]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("try again later"), "{error}");
}

#[test]
fn a_stalled_stream_gives_up() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let chunk = json!({"choices": [{"delta": {"content": "## Part"}}]});
    let (base, _) =
        provider(vec![Reply { stall: true, ..streamed(&[], "stop") }.with_body(format!("data: {chunk}\n\n"))]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("stopped answering"), "{error}");
}

impl Reply {
    fn with_body(self, body: String) -> Reply {
        Reply { body, ..self }
    }
}

#[test]
fn a_rejected_key_says_so() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hello.")]);
    let (base, _) = provider(vec![json_reply(401, json!({"error": {"message": "invalid api key"}}))]);
    let error = quick(Writer::new(base, "bad", "glm-5.3")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("rejected the API key"), "{error}");

    let (base, _) = provider(vec![json_reply(401, json!({}))]);
    let error = quick(Writer::new(base, "", "glm-5.3")).enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("needs an API key"), "{error}");
}

#[test]
fn no_transcript_means_no_request() {
    let tmp = tempfile::tempdir().unwrap();
    let meeting =
        Library::open(tmp.path()).unwrap().create("Empty", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
    let error = Writer::new("http://127.0.0.1:9", "k", "m").enhance(&meeting).unwrap_err().to_string();
    assert!(error.contains("no transcript"), "{error}");
}

#[test]
fn only_a_whole_answer_fence_is_stripped() {
    assert_eq!(strip_fence("```\n## A\n```"), "## A");
    assert_eq!(strip_fence("## A\n```sh\nls\n```"), "## A\n```sh\nls\n```");
    assert_eq!(strip_fence("plain"), "plain");
}

/// A meeting of `lines` lines, about 60 tokens each.
fn long_meeting(lines: u64) -> (tempfile::TempDir, Meeting) {
    let said = "We talked through the rollout plan for the new pricing page and who owns each step of it.";
    meeting_with("- **rollout**", (0..lines).map(|i| segment("s1", i * 10_000, &format!("{said} ({i})"))).collect())
}

#[test]
fn a_transcript_longer_than_the_model_reads_is_written_in_parts() {
    let (_tmp, meeting) = long_meeting(120);
    let mut part = 0;
    let (base, sent) = answering(move |sent| {
        if user_prompt(sent).contains("<transcript_notes>") {
            return Some(completion("## Rollout\n- **rollout** in parts"));
        }
        part += 1;
        Some(completion(&format!("- [00:{:02}] part {}", part - 1, part - 1)))
    });
    let writer = quick(Writer::new(base, "k", "m")).context(Some(2400));
    let notes = writer.enhance(&meeting).unwrap();
    assert_eq!(notes, "## Rollout\n- **rollout** in parts\n");

    let requests: Vec<Sent> = sent.try_iter().collect();
    let (finals, parts): (Vec<&Sent>, Vec<&Sent>) =
        requests.iter().partition(|r| user_prompt(r).contains("<transcript_notes>"));
    assert_eq!(finals.len(), 1, "one final write-up");
    assert!(parts.len() >= 3, "{} parts", parts.len());
    for (i, part) in parts.iter().enumerate() {
        assert_eq!(system_prompt(part), PART_PROMPT);
        let user = user_prompt(part);
        assert!(user.contains(&format!("Part {} of {}", i + 1, parts.len())));
        assert!(user.contains("<my_notes>"), "each part knows what mattered");
        assert!(tokens(user) + tokens(PART_PROMPT) <= budget(2400), "part {i} fits");
    }
    let last = finals[0];
    assert_eq!(system_prompt(last), SYSTEM_PROMPT, "the final notes keep the base rules");
    assert!(user_prompt(last).contains("- [00:00] part 0") && !user_prompt(last).contains("<transcript>"));
    // Every line was sent, once.
    let all: String = parts.iter().map(|p| user_prompt(p)).collect();
    for i in 0..120 {
        assert_eq!(all.matches(&format!("it. ({i})")).count(), 1, "line {i}");
    }
}

#[test]
fn a_model_that_says_the_transcript_is_too_long_gets_it_in_parts() {
    let (_tmp, meeting) = long_meeting(400);
    let mut first = true;
    let (base, sent) = answering(move |sent| {
        let user = user_prompt(sent);
        Some(if std::mem::take(&mut first) {
            json_reply(400, json!({"error": {"message": "This model's maximum context length is 8192 tokens"}}))
        } else if user.contains("<transcript_notes>") {
            completion("## Done")
        } else {
            completion("- [00:00] a part")
        })
    });
    let notes = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Done\n");
    let requests: Vec<Sent> = sent.try_iter().collect();
    assert!(user_prompt(&requests[0]).contains("<transcript>"), "the whole transcript is tried first");
    assert!(requests.len() >= 4, "then in parts: {}", requests.len());
}

#[test]
fn the_transcript_carries_the_times_the_notes_cite() {
    let (_tmp, mut meeting) = meeting_with(
        "",
        vec![
            segment("you", 0, "Shall we start?"),
            segment("s1", 754_999, "Twelve dollars a seat."),
            segment("s2", 3_725_000, " Agreed. "),
        ],
    );
    meeting.rename_speaker("s1", "Priya").unwrap();
    let transcript = meeting.transcript().unwrap().unwrap();
    // Whole seconds, hours only past the first, one line a turn: what the prompt tells the
    // model to cite, and what the window reads back.
    assert_eq!(
        render_transcript(&meeting, &transcript),
        "[00:00] Me: Shall we start?\n[12:34] Priya: Twelve dollars a seat.\n[1:02:05] Speaker 2:  Agreed. \n"
    );
    for (prompt, rule) in [
        (SYSTEM_PROMPT, "End each bullet with the transcript times it comes from, in square brackets"),
        (SYSTEM_PROMPT, "`[12:04, 31:40]`"),
        (PART_PROMPT, "each starting with the time it was said, as in `- [12:04] …`"),
        (CONDENSE_PROMPT, "each starting with its time"),
    ] {
        assert!(prompt.contains(rule), "{rule}");
    }
}

#[test]
fn notes_from_parts_are_written_from_notes_that_keep_their_times() {
    let (_tmp, meeting) = long_meeting(120);
    let (base, sent) = answering(move |sent| {
        let user = user_prompt(sent);
        Some(completion(if user.contains("<transcript_notes>") {
            "## Rollout\n- **rollout** in parts [00:00, 19:50]"
        } else if user.contains("Part 1 of") {
            "- [00:00] the plan"
        } else {
            "- [19:50] who owns it"
        }))
    });
    let notes = quick(Writer::new(base, "k", "m")).context(Some(2400)).enhance(&meeting).unwrap();
    assert_eq!(notes, "## Rollout\n- **rollout** in parts [00:00, 19:50]\n", "saved as the model wrote it");
    let requests: Vec<Sent> = sent.try_iter().collect();
    let parts: Vec<&str> = requests.iter().map(user_prompt).filter(|u| u.contains("<transcript_part>")).collect();
    assert!(parts[0].contains("[00:00] Speaker 1: We talked"), "parts are sent with their times");
    assert!(parts.last().unwrap().contains("[19:50] Speaker 1:"));
    let last = requests.iter().map(user_prompt).find(|u| u.contains("<transcript_notes>")).unwrap();
    assert!(last.contains("- [00:00] the plan") && last.contains("- [19:50] who owns it"));
    assert!(last.contains("with the time each thing was said"));
}

#[test]
fn split_keeps_lines_whole_and_cuts_only_overlong_ones() {
    let pieces = split("aaaa\nbbbb\ncccc\n", 4);
    assert_eq!(pieces, ["aaaa\nbbbb\n", "cccc\n"]);
    let pieces = split(&"é".repeat(20), 2);
    assert!(pieces.iter().all(|p| p.len() <= 6), "{pieces:?}");
    assert_eq!(pieces.concat(), "é".repeat(20));
}

#[test]
fn the_meeting_template_wins_over_the_default() {
    let (_tmp, mut meeting) = meeting_with("", vec![segment("s1", 0, "Yesterday I fixed the build.")]);
    let (base, sent) = provider(vec![completion("## A"), completion("## B"), completion("## C")]);

    let writer = quick(Writer::new(base, "k", "m")).template("interview");
    writer.enhance(&meeting).unwrap();
    assert!(system_prompt(&sent.recv().unwrap()).contains("The kind of meeting: Interview."));

    meeting.set_template(Some("standup")).unwrap();
    writer.enhance(&meeting).unwrap();
    let standup = sent.recv().unwrap();
    assert!(system_prompt(&standup).starts_with(SYSTEM_PROMPT), "the base rules come first");
    assert!(system_prompt(&standup).contains("The kind of meeting: Standup."));

    meeting.set_template(Some("gone")).unwrap();
    writer.enhance(&meeting).unwrap();
    assert_eq!(system_prompt(&sent.recv().unwrap()), SYSTEM_PROMPT, "a missing template writes general notes");
}

mod opencode_service {
    use super::*;
    use crate::notes::opencode::tests::{register, stand_in};
    use crate::notes::opencode::{Model, find_in};

    fn writer(
        routes: Vec<(&'static str, u16, serde_json::Value)>,
        model: Option<&Model>,
    ) -> (Writer, mpsc::Receiver<(String, String, String)>, tempfile::TempDir) {
        let (url, sent) = stand_in(77, routes);
        let state = register(&url, 77, 0o600);
        let service = find_in(state.path()).unwrap();
        sent.recv().unwrap();
        (quick(Writer::opencode(service, model, None)), sent, state)
    }

    fn glm() -> Model {
        Model {
            provider: "opencode-go".into(),
            id: "glm-5.3-flash".into(),
            name: "GLM".into(),
            context: Some(1_000_000),
        }
    }

    #[test]
    fn notes_come_from_the_generate_route_with_the_instructions_first() {
        let (_tmp, meeting) = meeting_with("- ship", vec![segment("s1", 0, "Ship it Friday.")]);
        let (writer, sent, _state) = writer(
            vec![("POST /api/experimental/generate", 200, json!({"data": {"text": "## Ship\n- **ship** Friday"}}))],
            Some(&glm()),
        );
        assert_eq!(writer.model(), "opencode-go/glm-5.3-flash");
        assert_eq!(writer.enhance(&meeting).unwrap(), "## Ship\n- **ship** Friday\n");
        let (line, auth, body) = sent.recv().unwrap();
        assert_eq!(line, "POST /api/experimental/generate");
        assert!(auth.starts_with("Basic "));
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["model"], json!({"providerID": "opencode-go", "id": "glm-5.3-flash"}));
        let prompt = body["prompt"].as_str().unwrap();
        assert!(prompt.starts_with(SYSTEM_PROMPT), "no system role, so the instructions lead");
        assert!(prompt.contains("[00:00] Speaker 1: Ship it Friday.") || prompt.contains("Ship it Friday."));
    }

    #[test]
    fn its_default_model_is_used_when_none_is_chosen() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
        let (writer, sent, _state) =
            writer(vec![("POST /api/experimental/generate", 200, json!({"data": {"text": "## Hi"}}))], None);
        assert_eq!(writer.model(), "OpenCode's default model");
        writer.enhance(&meeting).unwrap();
        let body: serde_json::Value = serde_json::from_str(&sent.recv().unwrap().2).unwrap();
        assert!(body.get("model").is_none(), "{body}");
    }

    #[test]
    fn an_older_opencode_is_asked_at_the_old_route() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
        let (writer, sent, _state) =
            writer(vec![("POST /api/generate", 200, json!({"data": {"text": "## Old"}}))], None);
        assert_eq!(writer.enhance(&meeting).unwrap(), "## Old\n");
        let routes: Vec<String> = sent.try_iter().map(|(line, _, _)| line).collect();
        assert_eq!(routes, ["POST /api/experimental/generate", "POST /api/generate"]);
    }

    #[test]
    fn its_own_404_is_an_error_not_a_missing_route() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
        let (writer, sent, _state) = writer(
            vec![(
                "POST /api/experimental/generate",
                404,
                json!({"_tag": "ModelNotFoundError", "message": "Model not found: x/y"}),
            )],
            None,
        );
        let error = writer.enhance(&meeting).unwrap_err().to_string();
        assert!(error.contains("Model not found: x/y"), "{error}");
        assert_eq!(sent.try_iter().count(), 1, "the old route isn't tried");
    }

    #[test]
    fn a_rate_limit_is_waited_out() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
        let (writer, sent, _state) = writer(
            vec![
                (
                    "POST /api/experimental/generate",
                    429,
                    json!({"_tag": "ProviderRequestError", "reason": "rate_limit", "message": "Too many requests", "status": 429, "retryAfterMs": 300}),
                ),
                ("POST /api/experimental/generate", 200, json!({"data": {"text": "## After"}})),
            ],
            None,
        );
        let started = std::time::Instant::now();
        assert_eq!(writer.enhance(&meeting).unwrap(), "## After\n");
        assert!(started.elapsed() >= Duration::from_millis(300), "retryAfterMs was honoured");
        assert_eq!(sent.try_iter().count(), 2);
    }

    #[test]
    fn a_tagged_error_says_what_went_wrong() {
        let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
        let (writer, _, _state) = writer(
            vec![(
                "POST /api/experimental/generate",
                400,
                json!({"_tag": "ProviderRequestError", "reason": "auth", "message": "No API key for opencode-go", "status": 401}),
            )],
            None,
        );
        let error = writer.enhance(&meeting).unwrap_err().to_string();
        assert_eq!(error, "OpenCode: No API key for opencode-go");
    }
}

/// One real write-up through the OpenCode running here, with a cheap model. Run by hand:
/// `cargo test -p runola-core real_opencode -- --ignored --nocapture`.
#[test]
#[ignore = "asks the OpenCode running on this computer, which calls a real model"]
fn real_opencode_writes_short_notes() {
    let (_tmp, meeting) = meeting_with(
        "- ship date?",
        vec![
            segment("you", 0, "So do we ship on Friday?"),
            segment("s1", 4_000, "Yes, Friday, and Priya does the release notes."),
        ],
    );
    let service = opencode::find().expect("OpenCode is running");
    let catalog = service.catalog().unwrap();
    let model = catalog.find("opencode-go/glm-5.3-flash").expect("the cheap model is offered").clone();
    let notes = Writer::opencode(service, Some(&model), None).enhance(&meeting).unwrap();
    println!("{notes}");
    assert!(notes.contains("**"), "the person's own words are bold");
}

#[test]
fn parts_done_before_a_failure_are_not_paid_for_again() {
    let (_tmp, meeting) = long_meeting(120);
    // The third part fails for good the first time round.
    let failed_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fail = failed_once.clone();
    let (base, sent) = answering(move |sent| {
        let user = user_prompt(sent);
        if user.contains("<transcript_notes>") {
            return Some(completion("## Done"));
        }
        if user.contains("Part 3 of") && !fail.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Some(json_reply(400, json!({"error": {"message": "bad request"}})));
        }
        Some(completion("- [00:00] a part"))
    });
    let writer = quick(Writer::new(base, "k", "m")).context(Some(2400));
    assert!(writer.enhance(&meeting).is_err());
    let first: Vec<Sent> = sent.try_iter().collect();
    assert!(meeting.dir().join(crate::store::NOTES_PARTS).is_file(), "the two parts done are kept");

    assert_eq!(writer.enhance(&meeting).unwrap(), "## Done\n");
    let again: Vec<Sent> = sent.try_iter().collect();
    let asked = |requests: &[Sent], part: &str| requests.iter().filter(|r| user_prompt(r).contains(part)).count();
    assert_eq!((asked(&first, "Part 1 of"), asked(&again, "Part 1 of")), (1, 0), "part 1 isn't asked for twice");
    assert_eq!(asked(&again, "Part 3 of"), 1, "the failed one is");

    // Saved with the finished notes, they go.
    let mut saved = meeting.clone();
    saved.set_enhanced("## Done", "m").unwrap();
    assert!(!saved.dir().join(crate::store::NOTES_PARTS).exists());
}

#[test]
fn parts_kept_from_one_provider_are_not_taken_for_another_with_a_model_of_the_same_name() {
    let (_tmp, meeting) = long_meeting(120);
    let parts_then_fail = || {
        answering(move |sent| {
            let user = user_prompt(sent);
            if user.contains("<transcript_notes>") {
                return Some(completion("## Done"));
            }
            if user.contains("Part 3 of") {
                return Some(json_reply(400, json!({"error": {"message": "bad request"}})));
            }
            Some(completion("- [00:00] a part"))
        })
    };
    let (first, _) = parts_then_fail();
    assert!(quick(Writer::new(first, "k", "m")).context(Some(2400)).enhance(&meeting).is_err());
    assert!(meeting.dir().join(crate::store::NOTES_PARTS).is_file());

    // Another endpoint, a model there with the same name.
    let (second, sent) = parts_then_fail();
    assert!(quick(Writer::new(second, "k", "m")).context(Some(2400)).enhance(&meeting).is_err());
    let asked: Vec<Sent> = sent.try_iter().collect();
    assert_eq!(asked.iter().filter(|r| user_prompt(r).contains("Part 1 of")).count(), 1, "asked afresh");
}

#[test]
fn a_kept_answers_key_tells_its_fields_apart() {
    // "ab" + "c" and "a" + "bc" are different requests.
    let one = crate::fsx::digest("runola notes part v2", &[b"id", b"ab", b"c"]);
    let two = crate::fsx::digest("runola notes part v2", &[b"id", b"a", b"bc"]);
    assert_ne!(one, two);
    assert_ne!(one, crate::fsx::digest("runola stt part v2", &[b"id", b"ab", b"c"]));
}

#[test]
fn parts_shrink_when_the_model_counts_more_tokens_than_estimated() {
    let (_tmp, meeting) = long_meeting(120);
    // The model reads less than it says: anything over 3000 characters is too long.
    let (base, sent) = answering(move |sent| {
        let user = user_prompt(sent);
        Some(if user.len() > 3000 {
            json_reply(400, json!({"error": {"message": "This model's maximum context length was exceeded"}}))
        } else if user.contains("<transcript_notes>") {
            completion("## Done")
        } else {
            completion("- [00:00] a part")
        })
    });
    let writer = quick(Writer::new(base, "k", "m")).context(Some(2400));
    assert_eq!(writer.enhance(&meeting).unwrap(), "## Done\n");
    let requests: Vec<Sent> = sent.try_iter().collect();
    assert!(requests.iter().any(|r| user_prompt(r).len() > 3000), "the first parts were too long");
    let parts: Vec<&Sent> = requests.iter().filter(|r| user_prompt(r).contains("<transcript_part>")).collect();
    let last_round = parts.iter().rev().take_while(|r| user_prompt(r).len() <= 3000).count();
    assert!(last_round >= 3, "then smaller ones got through: {last_round}");
}

#[test]
fn notes_too_long_to_leave_room_for_any_transcript_say_so() {
    let notes = "- my own long notes about everything\n".repeat(400);
    let (_tmp, meeting) =
        meeting_with(&notes, (0..50).map(|i| segment("s1", i * 10_000, "Something was said here.")).collect());
    let (base, sent) = provider(vec![]);
    let error = quick(Writer::new(base, "k", "m")).context(Some(4000)).enhance(&meeting).unwrap_err();
    assert!(format!("{error:#}").contains("Shorten your notes"), "{error:#}");
    assert!(sent.try_iter().next().is_none(), "nothing was sent that couldn't fit");
}

#[test]
fn an_endless_stream_line_is_cut_off_without_holding_it() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
    let body = format!("data: {}\n\ndata: [DONE]\n\n", "x".repeat(MAX_STREAM_LINE + 100));
    let (base, _) = provider(vec![Reply { status: 200, body, stream: true, retry_after: None, stall: false }]);
    let error = quick(Writer::new(base, "k", "m")).enhance(&meeting).unwrap_err();
    assert!(format!("{error:#}").contains("ran past"), "{error:#}");
}

#[test]
fn a_cancelled_write_up_stops_while_the_model_is_quiet() {
    let (_tmp, meeting) = meeting_with("", vec![segment("s1", 0, "Hi.")]);
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "Some"}, "finish_reason": null}]});
    let body = format!("data: {chunk}\n\n");
    let (base, _) = provider(vec![Reply { status: 200, body, stream: true, retry_after: None, stall: true }]);
    let cancel = Cancel::default();
    let writer = Writer {
        idle: Idle { first: Duration::from_secs(30), between: Duration::from_secs(30) },
        ..quick(Writer::new(base, "k", "m"))
    }
    .cancel(cancel.clone());
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        cancel.cancel();
    });
    let started = std::time::Instant::now();
    let error = writer.enhance(&meeting).unwrap_err();
    stop.join().unwrap();
    assert!(error.is::<crate::jobs::Cancelled>(), "{error:#}");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn reading_stream_lines_stops_at_the_limit() {
    let mut input = BufReader::with_capacity(4, std::io::Cursor::new(b"data: a\r\n\nlong line here\nz".to_vec()));
    assert_eq!(read_line(&mut input, 8).unwrap(), Some("data: a".into()));
    assert_eq!(read_line(&mut input, 8).unwrap(), Some(String::new()));
    assert_eq!(read_line(&mut input, 8).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn a_title_is_asked_for_from_the_notes_and_tidied() {
    let (base, sent) = provider(vec![completion("**\"Q3 pricing review.\"**\n\nThis meeting covered pricing.")]);
    let title = quick(Writer::new(base, "k", "m")).title("## Pricing\n- $12 a seat\n").unwrap();
    assert_eq!(title, "Q3 pricing review");
    let request = sent.recv().unwrap();
    assert_eq!(system_prompt(&request), TITLE_PROMPT);
    assert!(user_prompt(&request).contains("- $12 a seat"));
}

#[test]
fn a_long_title_is_cut_at_a_word() {
    let long = "word ".repeat(40);
    let title = clean_title(&long);
    assert!(title.len() <= MAX_TITLE && title.ends_with("word"), "{title}");
    assert_eq!(clean_title("Title: Hiring plan"), "Hiring plan");
    assert_eq!(clean_title("# Standup"), "Standup");
}

/// Writes a short meeting's notes with each plan's app installed and signed in here. Spends a
/// little of each plan: `cargo test -p runola-core real_plan_notes -- --ignored --nocapture`.
#[test]
#[ignore = "asks the plans' apps installed here, which spends a little of each plan"]
fn real_plan_notes() {
    let (_dir, meeting) = meeting_with(
        "pricing — move to annual?\nPriya owns the deck",
        vec![
            segment(
                "s1",
                4_000,
                "Okay so the main thing today is whether we move the starter tier to annual billing only.",
            ),
            segment(
                "s2",
                12_000,
                "I'd push back. Half our starter signups churn in month two, annual only would scare them off.",
            ),
            segment("s1", 25_000, "Fair. What if annual is the default but monthly stays, at twenty percent more?"),
            segment("s2", 33_000, "That I can live with. We should test it on the pricing page for two weeks first."),
            segment("s1", 41_000, "Agreed. Priya, can you have the deck with the numbers by Thursday?"),
            segment("s3", 47_000, "Yes, Thursday works. I'll pull churn by cohort too."),
        ],
    );
    for found in plans::discover().into_iter().filter(|f| f.usable()) {
        let model = found.recommended().map(|m| m.id.clone());
        let writer = Writer::plan(&found, model.as_deref());
        let started = std::time::Instant::now();
        match writer.enhance(&meeting) {
            Ok(notes) => println!("=== {} in {:.1}s\n{notes}", writer.model(), started.elapsed().as_secs_f32()),
            Err(e) => println!("=== {} failed: {e:#}", writer.model()),
        }
    }
}
