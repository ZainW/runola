//! Writing notes with a plan you already pay for, through that plan's own command-line app:
//! ChatGPT through Codex, Claude through Claude Code, Cursor through its agent, and GitHub
//! Copilot through its CLI. Runola never sees a password or a token. It runs the app you
//! signed in to, with its tools off, in an empty folder of its own, and reads the answer.
//!
//! Only text is sent: the instructions, your notes and the transcript, on standard input, or
//! for Cursor over the Agent Client Protocol, the way Mrow speaks to it (see [`super::acp`]).

use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use serde_json::Value;

use super::Failure;
use crate::jobs::Cancel;

/// The longest a write-up may take before it is given up on.
const RUN_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// The longest asking an app whether you're signed in, or for its models, may take.
const ASK_TIMEOUT: Duration = Duration::from_secs(20);
/// The most of an app's error output kept for a message.
const MAX_DETAIL: usize = 600;

/// A plan whose app can write notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Plan {
    ChatGpt,
    Claude,
    Cursor,
    Copilot,
}

impl Plan {
    /// In the order they're offered: the plans people most often have first.
    pub const ALL: [Plan; 4] = [Plan::ChatGpt, Plan::Claude, Plan::Cursor, Plan::Copilot];

    /// As the settings file keeps it.
    pub fn id(self) -> &'static str {
        match self {
            Plan::ChatGpt => "chatgpt",
            Plan::Claude => "claude",
            Plan::Cursor => "cursor",
            Plan::Copilot => "copilot",
        }
    }

    pub fn from_id(id: &str) -> Option<Plan> {
        let id = id.trim().to_ascii_lowercase();
        Plan::ALL.into_iter().find(|p| p.id() == id || p.program() == id)
    }

    /// The plan, as people call it.
    pub fn name(self) -> &'static str {
        match self {
            Plan::ChatGpt => "ChatGPT",
            Plan::Claude => "Claude",
            Plan::Cursor => "Cursor",
            Plan::Copilot => "GitHub Copilot",
        }
    }

    /// The app that does the work.
    pub fn app(self) -> &'static str {
        match self {
            Plan::ChatGpt => "Codex",
            Plan::Claude => "Claude Code",
            Plan::Cursor => "Cursor’s agent",
            Plan::Copilot => "Copilot CLI",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Plan::ChatGpt => "codex",
            Plan::Claude => "claude",
            Plan::Cursor => "cursor-agent",
            Plan::Copilot => "copilot",
        }
    }

    /// How to get the app.
    pub fn install(self) -> &'static str {
        match self {
            Plan::ChatGpt => "npm install -g @openai/codex",
            Plan::Claude => "curl -fsSL https://claude.ai/install.sh | bash",
            Plan::Cursor => "curl https://cursor.com/install -fsS | bash",
            Plan::Copilot => "npm install -g @github/copilot",
        }
    }

    /// How to sign in to it, in a terminal.
    pub fn sign_in(self) -> &'static str {
        match self {
            Plan::ChatGpt => "codex login",
            Plan::Claude => "claude auth login",
            Plan::Cursor => "cursor-agent login",
            Plan::Copilot => "copilot login",
        }
    }
}

/// A model a plan's app offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// What the app is told.
    pub id: String,
    pub name: String,
    /// What it's good for, in a few words.
    pub about: String,
    /// Tokens it reads at most, when the app says.
    pub context: Option<u64>,
}

/// What Runola found of one plan's app on this computer.
#[derive(Debug, Clone)]
pub struct Found {
    pub plan: Plan,
    pub program: PathBuf,
    /// Whether the app says you're signed in. `None` when it can't say without trying.
    pub signed_in: Option<bool>,
    /// The models it offers, the recommended one first.
    pub models: Vec<Model>,
}

impl Found {
    /// The model recommended for notes: good writing, quick, and light on the plan's limits.
    pub fn recommended(&self) -> Option<&Model> {
        self.models.first()
    }

    /// What a picker shows for model `id`: its name, marked when it is the recommended one.
    pub fn label(&self, id: &str) -> String {
        match self.model(id) {
            Some(m) if self.recommended().is_some_and(|r| r.id == m.id) => format!("{} (recommended)", m.name),
            Some(m) => m.name.clone(),
            None if id.is_empty() => format!("{}’s default", self.plan.app()),
            None => id.to_string(),
        }
    }

    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }

    /// Ready to write, as far as can be told without trying.
    pub fn usable(&self) -> bool {
        self.signed_in != Some(false)
    }
}

/// Looks for every plan's app, all at once. Takes a few seconds at most.
pub fn discover() -> Vec<Found> {
    let looks: Vec<_> = Plan::ALL.into_iter().map(|plan| std::thread::spawn(move || find(plan))).collect();
    looks.into_iter().filter_map(|look| look.join().ok().flatten()).collect()
}

/// One plan's app, whether you're signed in, and its models; `None` when it isn't installed.
pub fn find(plan: Plan) -> Option<Found> {
    let program = match plan {
        // Cursor's installer puts its agent at ~/.local/bin/agent; `cursor-agent` is the older name.
        Plan::Cursor => dirs::home_dir()
            .map(|home| home.join(".local/bin/agent"))
            .filter(|path| executable(path))
            .or_else(|| locate(plan.program()))?,
        _ => locate(plan.program())?,
    };
    let signed_in = signed_in(plan, &program);
    let models = if signed_in == Some(false) { fallback(plan) } else { models(plan, &program) };
    Some(Found { plan, program, signed_in, models })
}

/// The app's program: on the PATH, else where installers usually put it. An app opened from
/// the desktop often has a shorter PATH than a terminal has, so the usual places are looked in
/// too, and last the login shell is asked.
pub fn locate(program: &str) -> Option<PathBuf> {
    let home = dirs::home_dir();
    let mut places: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = &home {
        for dir in [
            ".local/bin",
            ".npm-global/bin",
            ".bun/bin",
            ".volta/bin",
            ".local/share/mise/shims",
            ".local/share/pnpm",
            ".cursor/bin",
            ".claude/local",
        ] {
            places.push(home.join(dir));
        }
    }
    places.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    if let Some(found) = places.iter().map(|dir| dir.join(program)).find(|path| executable(path)) {
        return Some(found);
    }
    from_login_shell(program)
}

fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where the login shell finds `program`, for PATHs set up only in shell startup files.
fn from_login_shell(program: &str) -> Option<PathBuf> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let mut command = Command::new(shell);
    command.args(["-lc", &format!("command -v {program}")]);
    let out = output(command, None, Duration::from_secs(5), &Cancel::never()).ok()?;
    let path = PathBuf::from(out.stdout.lines().last()?.trim());
    (out.ok && path.is_absolute() && executable(&path)).then_some(path)
}

/// Whether the app says you're signed in.
fn signed_in(plan: Plan, program: &Path) -> Option<bool> {
    let ask = |args: &[&str]| {
        let mut command = Command::new(program);
        command.args(args);
        output(command, None, ASK_TIMEOUT, &Cancel::never()).ok()
    };
    match plan {
        Plan::ChatGpt => {
            let out = ask(&["login", "status"])?;
            let said = format!("{}{}", out.stdout, out.stderr).to_lowercase();
            Some(out.ok && said.contains("logged in") && !said.contains("not logged in"))
        }
        Plan::Claude => {
            let out = ask(&["auth", "status"])?;
            let status: Value = serde_json::from_str(out.stdout.trim()).ok()?;
            status["loggedIn"].as_bool()
        }
        Plan::Cursor => {
            let out = ask(&["status"])?;
            let said = format!("{}{}", out.stdout, out.stderr).to_lowercase();
            if said.contains("not logged in") || said.contains("authentication required") {
                Some(false)
            } else {
                Some(said.contains("logged in"))
            }
        }
        // Copilot can't say without being asked something.
        Plan::Copilot => None,
    }
}

/// The models the app offers, the recommended one first.
fn models(plan: Plan, program: &Path) -> Vec<Model> {
    let listed = match plan {
        Plan::ChatGpt => {
            let mut command = Command::new(program);
            command.args(["debug", "models"]);
            output(command, None, ASK_TIMEOUT, &Cancel::never()).ok().map(|out| codex_models(&out.stdout))
        }
        Plan::Claude => {
            let until = Instant::now() + ASK_TIMEOUT;
            Scratch::new()
                .ok()
                .and_then(|dir| super::claude::Session::open(program, &dir.0, "", until, &Cancel::never()).ok())
                .map(|session| claude_listed(&session.models))
        }
        Plan::Cursor => {
            let until = Instant::now() + ASK_TIMEOUT;
            Scratch::new()
                .ok()
                .and_then(|dir| super::acp::Session::open(program, &dir.0, until, &Cancel::never()).ok())
                .map(|session| cursor_models(session.models()))
        }
        Plan::Copilot => {
            let mut command = Command::new(program);
            command.args(["help", "config"]);
            output(command, None, ASK_TIMEOUT, &Cancel::never()).ok().map(|out| copilot_models(&out.stdout))
        }
    };
    match listed {
        Some(models) if !models.is_empty() => models,
        _ => fallback(plan),
    }
}

/// The one model offered when the app can't list its own: one it takes by name, or for Codex,
/// whatever it defaults to.
fn fallback(plan: Plan) -> Vec<Model> {
    let (id, name) = match plan {
        Plan::Claude => ("sonnet", "sonnet"),
        Plan::Cursor | Plan::Copilot => ("auto", "auto"),
        Plan::ChatGpt => ("", "Codex’s default"),
    };
    vec![Model { id: id.into(), name: name.into(), about: String::new(), context: None }]
}

/// Codex's own list, as `codex debug models` prints it: the ones it shows, in its order, with
/// its first, the one it suggests for everyday work, as the recommendation.
pub(crate) fn codex_models(json: &str) -> Vec<Model> {
    let start = json.find('{').unwrap_or(0);
    let Ok(value) =
        serde_json::Deserializer::from_str(&json[start..]).into_iter::<Value>().next().unwrap_or(Ok(Value::Null))
    else {
        return Vec::new();
    };
    let Some(listed) = value["models"].as_array() else { return Vec::new() };
    let mut shown: Vec<&Value> = listed.iter().filter(|m| m["visibility"].as_str() == Some("list")).collect();
    shown.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    shown
        .into_iter()
        .filter_map(|m| {
            let id = m["slug"].as_str()?.to_owned();
            Some(Model {
                name: m["display_name"].as_str().unwrap_or(&id).to_owned(),
                about: m["description"].as_str().unwrap_or_default().to_owned(),
                context: m["context_window"].as_u64(),
                id,
            })
        })
        .collect()
}

/// The models Claude Code listed, Sonnet recommended; what is said about each of the three
/// families replaces Claude Code's own words, which are about coding.
pub(crate) fn claude_listed(listed: &[Value]) -> Vec<Model> {
    let ours = claude_models();
    let mut models: Vec<Model> = super::claude::models(listed)
        .into_iter()
        .filter(|(id, _, _)| id != "default")
        .map(|(id, name, about)| {
            let family = ours.iter().find(|m| id == m.id);
            Model { about: family.map_or(about, |f| f.about.clone()), context: Some(200_000), name, id }
        })
        .collect();
    if models.is_empty() {
        return ours;
    }
    recommend(&mut models, &["sonnet"]);
    models
}

/// Claude Code takes a family's name for its newest model.
fn claude_models() -> Vec<Model> {
    let model = |id: &str, name: &str, about: &str| Model {
        id: id.into(),
        name: name.into(),
        about: about.into(),
        context: Some(200_000),
    };
    vec![
        model("sonnet", "Sonnet", "Writes clear notes quickly, and goes easy on your plan’s limits."),
        model("opus", "Opus", "The most careful writer, for long or detailed meetings. Uses more of your plan."),
        model("haiku", "Haiku", "The quickest and lightest; fine for short calls."),
    ]
}

/// Cursor's models as its agent offers them over ACP, as (id, name). Grok 4.7, at medium effort,
/// is recommended: quick, writes well, and light on the plan; then Auto, Cursor's own pick.
pub(crate) fn cursor_models(listed: Vec<(String, String)>) -> Vec<Model> {
    let mut models: Vec<Model> = listed
        .into_iter()
        .map(|(id, name)| {
            let about =
                if id == "auto" { "Cursor picks a model for each write-up.".to_string() } else { String::new() };
            Model { id, name, about, context: None }
        })
        .collect();
    recommend(&mut models, &["auto"]);
    recommend(&mut models, &["grok-4.7", "grok-4-7", "grok"]);
    if let Some(grok) = models.first_mut().filter(|m| m.id.contains("grok")) {
        grok.about = "Quick and clear, at medium effort, and light on your plan.".into();
    }
    models
}

/// Copilot's models, from the `model` setting in `copilot help config`. Auto, Copilot's own pick,
/// comes first. It lists every model it knows; your plan may offer fewer.
pub(crate) fn copilot_models(text: &str) -> Vec<Model> {
    let mut models = vec![Model {
        id: "auto".into(),
        name: "Auto".into(),
        about: "Copilot picks a model for each write-up.".into(),
        context: None,
    }];
    let mut lines = text.lines().skip_while(|line| !line.trim_start().starts_with("`model`")).skip(1);
    for line in lines.by_ref() {
        let line = line.trim();
        let Some(id) = line.strip_prefix("- \"").and_then(|rest| rest.strip_suffix('"')) else {
            if line.starts_with('`') {
                break;
            }
            continue;
        };
        models.push(Model { id: id.into(), name: id.into(), about: String::new(), context: None });
    }
    recommend(&mut models[1..], &["sonnet"]);
    models
}

/// Moves the first model whose id has one of `liked` in it (in that order of liking) to the
/// front of `models`, keeping the rest in order.
fn recommend(models: &mut [Model], liked: &[&str]) {
    let at = liked.iter().find_map(|word| models.iter().position(|m| m.id.contains(word) && !m.id.contains("fast")));
    if let Some(at) = at {
        models[..=at].rotate_right(1);
    }
}

/// One answer from a plan's app. `system` is the instructions, `user` the material.
pub(crate) fn generate(
    plan: Plan,
    program: &Path,
    model: Option<&str>,
    system: &str,
    user: &str,
    cancel: &Cancel,
) -> Result<String, Failure> {
    let dir = Scratch::new().map_err(|e| Failure::Fatal(anyhow!("making a folder for {}: {e}", plan.app())))?;
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let both = format!("{system}\n\n---\n\n{user}");
    let mut command = Command::new(program);
    command.current_dir(&dir.0).env("NO_COLOR", "1");
    let input = Some(both.as_str());
    let answer_file = dir.0.join("answer.md");
    match plan {
        Plan::ChatGpt => {
            command.args([
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--ignore-rules",
                "--sandbox",
                "read-only",
                "--color",
                "never",
                // Notes need no deep reasoning; this keeps them quick and light on the plan.
                "-c",
                "model_reasoning_effort=\"low\"",
                "-o",
            ]);
            command.arg(&answer_file);
            if let Some(model) = model {
                command.args(["-m", model]);
            }
            command.arg("-");
        }
        Plan::Claude => return claude(program, &dir.0, model, system, user, cancel),
        Plan::Cursor => return cursor(program, &dir.0, model, &both, cancel),
        Plan::Copilot => {
            command.args([
                "-s",
                "--no-color",
                "--available-tools",
                "--no-custom-instructions",
                "--disable-builtin-mcps",
            ]);
            if let Some(model) = model {
                command.args(["--model", model]);
            }
        }
    }
    let out = output(command, input, RUN_TIMEOUT, cancel).map_err(|e| match e {
        RunError::Cancelled => Failure::Fatal(anyhow::Error::new(crate::jobs::Cancelled)),
        RunError::TimedOut => {
            Failure::Fatal(anyhow!("{} took more than {} minutes to answer", plan.app(), RUN_TIMEOUT.as_secs() / 60))
        }
        RunError::Start(e) => Failure::Fatal(anyhow!("couldn’t start {}: {e}", plan.app())),
    })?;
    if !out.ok {
        return Err(failed(plan, &out));
    }
    let answer = match plan {
        Plan::ChatGpt => std::fs::read_to_string(&answer_file).unwrap_or(out.stdout),
        _ => out.stdout,
    };
    Ok(answer)
}

/// One answer from Claude Code, through the Agent SDK's stream-json protocol, as Mdow does it.
fn claude(
    program: &Path,
    dir: &Path,
    model: Option<&str>,
    system: &str,
    user: &str,
    cancel: &Cancel,
) -> Result<String, Failure> {
    use super::claude::Session;
    let until = Instant::now() + RUN_TIMEOUT;
    let answer = Session::open(program, dir, system, until, cancel).and_then(|mut session| {
        if let Some(model) = model {
            session.set_model(model, until, cancel)?;
        }
        session.prompt(user, until, cancel)
    });
    answer.map_err(|e| acp_failure(Plan::Claude, e))
}

fn acp_failure(plan: Plan, e: super::acp::AcpError) -> Failure {
    use super::acp::AcpError;
    match e {
        AcpError::Cancelled => Failure::Fatal(anyhow::Error::new(crate::jobs::Cancelled)),
        AcpError::TimedOut => {
            Failure::Fatal(anyhow!("{} took more than {} minutes to answer", plan.app(), RUN_TIMEOUT.as_secs() / 60))
        }
        AcpError::Said(said) => failed(plan, &Output { ok: false, stdout: String::new(), stderr: said }),
    }
}

/// One answer from Cursor's agent, over ACP, on `model` at medium effort.
fn cursor(program: &Path, dir: &Path, model: Option<&str>, prompt: &str, cancel: &Cancel) -> Result<String, Failure> {
    use super::acp::Session;
    let until = Instant::now() + RUN_TIMEOUT;
    let answer = Session::open(program, dir, until, cancel).and_then(|mut session| {
        if let Some(model) = model.filter(|m| *m != "auto") {
            session.choose(model, "medium", until, cancel)?;
        }
        session.prompt(prompt, until, cancel)
    });
    answer.map_err(|e| acp_failure(Plan::Cursor, e))
}

/// What a failed run means, from what the app said.
fn failed(plan: Plan, out: &Output) -> Failure {
    let said = if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr };
    let detail: String = said.trim().chars().rev().take(MAX_DETAIL).collect::<Vec<_>>().into_iter().rev().collect();
    let lower = detail.to_lowercase();
    let why = format!("{}: {detail}", plan.app());
    if ["not logged in", "login", "log in", "sign in", "authenticat", "unauthorized", "401"]
        .iter()
        .any(|w| lower.contains(w))
    {
        return Failure::Fatal(anyhow!(
            "{} isn’t signed in to your {} plan. Run `{}` in a terminal, then try again. ({detail})",
            plan.app(),
            plan.name(),
            plan.sign_in()
        ));
    }
    if super::context_overflow(&detail) {
        return Failure::TooLong(why);
    }
    if lower.contains("usage limit") || lower.contains("quota") || lower.contains("limit reached") {
        return Failure::Fatal(anyhow!("your {} plan has reached its usage limit for now. {why}", plan.name()));
    }
    if lower.contains("not available") || lower.contains("unknown model") || lower.contains("invalid model") {
        return Failure::Fatal(anyhow!(
            "{} doesn’t offer this model on your plan. Choose another in Settings → Notes. ({detail})",
            plan.app()
        ));
    }
    if ["rate limit", "429", "overloaded", "timed out", "timeout", "network", "connection", "503", "502", "500"]
        .iter()
        .any(|w| lower.contains(w))
    {
        return Failure::Retry { why, wait: None };
    }
    Failure::Fatal(anyhow!(why))
}

/// Asks a plan's app something tiny, to see that it answers: signed in, and the model offered.
pub fn try_it(found: &Found, model: Option<&str>) -> Result<(), String> {
    let answer = generate(
        found.plan,
        &found.program,
        model,
        "You check that a connection works. Reply with the single word: ready",
        "Are you there?",
        &Cancel::never(),
    );
    match answer {
        Ok(text) if !text.trim().is_empty() => Ok(()),
        Ok(_) => Err(format!("{} answered with nothing", found.plan.app())),
        Err(Failure::Retry { why, .. } | Failure::TooLong(why)) => Err(why),
        Err(Failure::Fatal(e)) => Err(format!("{e:#}")),
    }
}

/// A folder of its own for one run, removed after.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Scratch> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("runola-notes-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

enum RunError {
    Start(std::io::Error),
    TimedOut,
    Cancelled,
}

/// Runs `command` to the end, with `input` on its standard input, reading both outputs as it
/// goes so neither side can block the other. Kills it on `timeout` or `cancel`.
fn output(mut command: Command, input: Option<&str>, timeout: Duration, cancel: &Cancel) -> Result<Output, RunError> {
    command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(RunError::Start)?;
    let writer = input.map(str::to_owned).zip(child.stdin.take()).map(|(text, mut stdin)| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        })
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(pipe) = pipe {
                let _ = pipe.take(16 << 20).read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        })
    };
    let stdout = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let stderr = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                end(&mut child);
                return Err(RunError::Start(e));
            }
        }
        if cancel.is_cancelled() {
            end(&mut child);
            return Err(RunError::Cancelled);
        }
        if started.elapsed() > timeout {
            end(&mut child);
            return Err(RunError::TimedOut);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    Ok(Output {
        ok: status.success(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_lists_what_it_shows_in_its_order() {
        let json = r#"noise {"models":[
            {"slug":"b","display_name":"B","description":"second","visibility":"list","priority":2,"context_window":272000},
            {"slug":"hidden","visibility":"hide","priority":0},
            {"slug":"a","display_name":"A","description":"go-to","visibility":"list","priority":1,"context_window":500000}
        ]}"#;
        let models = codex_models(json);
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(models[0].context, Some(500_000));
        assert_eq!(models[0].about, "go-to");
        assert!(codex_models("not json").is_empty());
    }

    #[test]
    fn copilot_reads_the_model_setting_and_recommends_a_sonnet() {
        let help = "  `logLevel`: …\n    - Set it\n\n  `model`: AI model to use …\n    - \"claude-opus-5.5\"\n    - \"claude-sonnet-5.5\"\n    - \"gpt-6-sol\"\n\n  `next`: other\n    - \"not-a-model\"\n";
        let models = copilot_models(help);
        let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["auto", "claude-sonnet-5.5", "claude-opus-5.5", "gpt-6-sol"]);
    }

    #[test]
    fn cursor_recommends_grok_then_auto() {
        let listed = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), id.to_string())).collect();
        let ids = |models: Vec<Model>| models.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(
            ids(cursor_models(listed(&["claude-sonnet-5-5", "auto", "gpt-6-sol", "grok-4.7"]))),
            ["grok-4.7", "auto", "claude-sonnet-5-5", "gpt-6-sol"]
        );
        assert_eq!(ids(cursor_models(listed(&["gpt-6-sol", "auto"]))), ["auto", "gpt-6-sol"], "no Grok: Auto");
    }

    #[test]
    fn plans_are_known_by_their_id_or_their_program() {
        assert_eq!(Plan::from_id("chatgpt"), Some(Plan::ChatGpt));
        assert_eq!(Plan::from_id("codex"), Some(Plan::ChatGpt));
        assert_eq!(Plan::from_id("cursor-agent"), Some(Plan::Cursor));
        assert_eq!(Plan::from_id("gemini"), None);
    }

    #[test]
    fn a_failure_says_what_to_do() {
        let out = |stderr: &str| Output { ok: false, stdout: String::new(), stderr: stderr.into() };
        let Failure::Fatal(e) = failed(Plan::ChatGpt, &out("Error: Not logged in")) else { panic!() };
        assert!(e.to_string().contains("codex login"), "{e}");
        assert!(matches!(failed(Plan::Claude, &out("API Error: 429 rate limit")), Failure::Retry { .. }));
        assert!(matches!(failed(Plan::Claude, &out("prompt is too long: 250000 tokens")), Failure::TooLong(_)));
    }

    /// A stand-in app: echoes what it was given, so the plumbing can be seen without a plan.
    #[test]
    fn an_app_gets_the_material_on_standard_input_and_its_answer_is_read() {
        let dir = std::env::temp_dir().join(format!("runola-plan-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("copilot");
        std::fs::write(&program, "#!/bin/sh\necho \"args: $*\"\ncat\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let answer = generate(Plan::Copilot, &program, Some("auto"), "SYSTEM", "USER", &Cancel::never()).ok().unwrap();
        assert!(answer.contains("--model auto") && answer.contains("--available-tools"), "{answer}");
        assert!(answer.contains("SYSTEM") && answer.contains("USER"), "{answer}");

        std::fs::write(&program, "#!/bin/sh\necho 'Error: Not logged in' >&2\nexit 1\n").unwrap();
        let failed = generate(Plan::Copilot, &program, None, "s", "u", &Cancel::never());
        assert!(matches!(failed, Err(Failure::Fatal(e)) if e.to_string().contains("copilot login")));

        std::fs::write(&program, "#!/bin/sh\nsleep 30\n").unwrap();
        let cancel = Cancel::default();
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stopper.cancel();
        });
        let started = Instant::now();
        assert!(generate(Plan::Copilot, &program, None, "s", "u", &cancel).is_err());
        assert!(started.elapsed() < Duration::from_secs(5), "cancelling ends the app");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Asks each plan's app found here for a word, through the same path the notes take. Spends a
/// little of each plan: run by hand, `cargo test -p runola-core real_plans -- --ignored --nocapture`.
#[cfg(test)]
mod real {
    use super::*;

    #[test]
    #[ignore = "asks the plans' apps installed here, which spends a little of each plan"]
    fn real_plans_answer() {
        for found in discover() {
            let model = found.recommended().map(|m| m.id.clone());
            let started = Instant::now();
            let said = try_it(&found, model.as_deref());
            println!(
                "{}: signed in {:?}, {} models, recommended {:?}: {:?} in {:.1}s",
                found.plan.name(),
                found.signed_in,
                found.models.len(),
                model,
                said,
                started.elapsed().as_secs_f32()
            );
        }
    }
}
