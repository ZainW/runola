//! The assistants Runola can connect to, and how each one is told about `runola mcp`.
//!
//! A client's own command line is used where it has one, since it knows its own format.
//! Otherwise Runola edits the client's config file: it backs the file up first, changes only
//! the `runola` entry, writes the file whole or not at all, and keeps its mode. What it added
//! is remembered in `~/.config/runola/connected.toml`, so disconnecting removes exactly that
//! and never an entry someone else made.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The name Runola's entry has in every client.
pub const NAME: &str = "runola";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub enum Client {
    ClaudeCode,
    ClaudeDesktop,
    Codex,
    Cursor,
    #[value(name = "vscode")]
    VsCode,
    Opencode,
}

/// What a client runs to start Runola's MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub command: String,
    pub args: Vec<String>,
}

impl Entry {
    /// This program, by absolute path: GUI apps such as Claude Desktop start with a PATH that
    /// may not hold it, and a path can't be taken over by another `runola` earlier on the PATH.
    /// It is the app's own `runola`, even when connected from the old `runola-cli` name, which
    /// goes away.
    pub fn this_program(access: Option<&str>) -> Result<Entry> {
        let exe = match crate::service::app_binary() {
            Some(app) => app,
            None => std::env::current_exe().context("finding this program")?,
        };
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        let mut args = vec!["mcp".to_string()];
        if let Some(access) = access {
            args.extend(["--access".to_string(), access.to_string()]);
        }
        Ok(Entry { command: exe.display().to_string(), args })
    }

    fn shell(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .map(crate::term::shell_quote)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn home() -> Result<PathBuf> {
    dirs::home_dir().context("this system has no home folder")
}

/// `$XDG_CONFIG_HOME` or `~/.config`, which some clients use on macOS too.
fn xdg_config() -> Result<PathBuf> {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => Ok(dir.into()),
        None => Ok(home()?.join(".config")),
    }
}

/// Where `program` is on the PATH, if it is.
pub fn on_path(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

/// How a client's config is changed.
enum How {
    /// Through the client's own command line.
    Program(PathBuf),
    /// By editing a JSON file, under this key.
    Json {
        file: PathBuf,
        key: &'static str,
    },
    Toml {
        file: PathBuf,
    },
}

impl Client {
    pub const ALL: [Client; 6] =
        [Client::ClaudeCode, Client::ClaudeDesktop, Client::Codex, Client::Cursor, Client::VsCode, Client::Opencode];

    pub fn name(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::ClaudeDesktop => "Claude Desktop",
            Client::Codex => "Codex",
            Client::Cursor => "Cursor",
            Client::VsCode => "VS Code",
            Client::Opencode => "OpenCode",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Client::ClaudeCode => "claude-code",
            Client::ClaudeDesktop => "claude-desktop",
            Client::Codex => "codex",
            Client::Cursor => "cursor",
            Client::VsCode => "vscode",
            Client::Opencode => "opencode",
        }
    }

    /// The client calls Runola's prompts this, as slash commands.
    pub fn try_this(self) -> &'static str {
        match self {
            Client::ClaudeCode => "type /mcp__runola__catch-up, or ask \"what did we decide in my last meeting?\"",
            _ => "ask \"what did we decide in my last meeting?\"",
        }
    }

    fn how(self) -> Result<How> {
        Ok(match self {
            Client::ClaudeCode => How::Program(on_path("claude").context("Claude Code's `claude` isn't on the PATH")?),
            Client::Codex => match on_path("codex") {
                Some(codex) => How::Program(codex),
                None => How::Toml { file: codex_home()?.join("config.toml") },
            },
            Client::ClaudeDesktop => How::Json {
                file: dirs::config_dir().context("no config folder")?.join("Claude/claude_desktop_config.json"),
                key: "mcpServers",
            },
            Client::Cursor => How::Json { file: home()?.join(".cursor/mcp.json"), key: "mcpServers" },
            Client::VsCode => How::Json {
                file: dirs::config_dir().context("no config folder")?.join("Code/User/mcp.json"),
                key: "servers",
            },
            Client::Opencode => How::Json { file: xdg_config()?.join("opencode/opencode.json"), key: "mcp" },
        })
    }

    /// Whether the client seems to be installed here.
    pub fn installed(self) -> bool {
        let exists = |path: Result<PathBuf>| path.is_ok_and(|p| p.exists());
        match self {
            Client::ClaudeCode => on_path("claude").is_some(),
            Client::Codex => on_path("codex").is_some() || exists(codex_home()),
            Client::ClaudeDesktop => exists(dirs::config_dir().context("").map(|d| d.join("Claude"))),
            Client::Cursor => on_path("cursor").is_some() || exists(home().map(|h| h.join(".cursor"))),
            Client::VsCode => {
                on_path("code").is_some() || exists(dirs::config_dir().context("").map(|d| d.join("Code")))
            }
            Client::Opencode => on_path("opencode").is_some() || exists(xdg_config().map(|d| d.join("opencode"))),
        }
    }

    /// What connecting will do, in words, before it is done.
    pub fn describe(self, entry: &Entry) -> Result<String> {
        Ok(match self.how()? {
            How::Program(program) => {
                let name = program.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let scope = if self == Client::ClaudeCode { " --scope user" } else { "" };
                format!("runs `{name} mcp add{scope} {NAME} -- {}`", entry.shell())
            }
            How::Json { file, .. } | How::Toml { file } => {
                let backup = if file.exists() { " (backed up first)" } else { "" };
                format!("adds \"{NAME}\" to {}{backup}", crate::term::tilde(&file))
            }
        })
    }

    pub fn connect(self, entry: &Entry) -> Result<()> {
        // Connected already, the same way: nothing to do, and nothing someone added since (an
        // `--access`) is undone.
        if record()?.clients.get(self.key()) == Some(entry) {
            return Ok(());
        }
        match self.how()? {
            How::Program(program) => {
                let scope: &[&str] = if self == Client::ClaudeCode { &["--scope", "user"] } else { &[] };
                // Connecting again replaces the entry Runola made before, and only that one.
                if connected().contains(&self) {
                    let _ = run(Command::new(&program).args(["mcp", "remove"]).args(scope).arg(NAME));
                }
                let mut add = Command::new(&program);
                add.args(["mcp", "add"]).args(scope).arg(NAME).arg("--").arg(&entry.command).args(&entry.args);
                run(&mut add).map_err(|e| {
                    anyhow::anyhow!(
                        "{e:#}\nIf {} already has a server called \"{NAME}\", remove it first: `{} mcp remove {NAME}`",
                        self.name(),
                        program.file_name().unwrap_or_default().to_string_lossy()
                    )
                })?;
            }
            How::Json { file, key } => edit_json(&file, |root| {
                let servers = object_at(root, key)?;
                // Only an entry exactly as Runola last wrote it is replaced.
                let ours = record()?.clients.get(self.key()).map(|e| json_entry(self, e));
                if let Some(existing) = servers.get(NAME)
                    && Some(existing) != ours.as_ref()
                    && *existing != json_entry(self, entry)
                {
                    bail!(
                        "{} already has a server called \"{NAME}\" that Runola didn't add, or that was changed since",
                        crate::term::tilde(&file)
                    );
                }
                servers.insert(NAME.to_string(), json_entry(self, entry));
                Ok(())
            })
            .map_err(|e| self.by_hand(entry, &e))?,
            How::Toml { file } => edit_toml(&file, |doc| {
                let servers = doc.entry("mcp_servers").or_insert(toml_edit::table());
                let servers = servers.as_table_mut().context("mcp_servers isn't a table")?;
                if servers.contains_key(NAME) && !connected().contains(&self) {
                    bail!(
                        "{} already has a server called \"{NAME}\" that Runola didn't add",
                        crate::term::tilde(&file)
                    );
                }
                servers.set_implicit(true);
                let mut table = toml_edit::Table::new();
                table.insert("command", toml_edit::value(entry.command.clone()));
                let mut args = toml_edit::Array::new();
                entry.args.iter().for_each(|arg| args.push(arg.as_str()));
                table.insert("args", toml_edit::value(args));
                servers.insert(NAME, toml_edit::Item::Table(table));
                Ok(())
            })
            .map_err(|e| self.by_hand(entry, &e))?,
        }
        remember(self, Some(entry))
    }

    /// Takes out the entry Runola made. An entry Runola didn't make is left alone.
    pub fn disconnect(self) -> Result<()> {
        let ours = record()?.clients.get(self.key()).cloned();
        let Some(ours) = ours else {
            bail!("Runola didn't connect {}, so it leaves its settings alone", self.name());
        };
        match self.how()? {
            How::Program(program) => {
                let scope: &[&str] = if self == Client::ClaudeCode { &["--scope", "user"] } else { &[] };
                run(Command::new(&program).args(["mcp", "remove"]).args(scope).arg(NAME))?;
            }
            How::Json { file, key } => {
                if file.exists() {
                    edit_json(&file, |root| {
                        let servers = object_at(root, key)?;
                        if servers.get(NAME).is_some_and(|existing| *existing == json_entry(self, &ours)) {
                            servers.remove(NAME);
                        }
                        Ok(())
                    })?;
                }
            }
            How::Toml { file } => {
                if file.exists() {
                    edit_toml(&file, |doc| {
                        if let Some(servers) = doc.get_mut("mcp_servers").and_then(|s| s.as_table_mut()) {
                            // Only the entry as Runola wrote it: one edited since is someone's own.
                            let command = servers.get(NAME).and_then(|e| e.get("command")).and_then(|c| c.as_str());
                            if command == Some(ours.command.as_str()) {
                                servers.remove(NAME);
                            }
                        }
                        Ok(())
                    })?;
                }
            }
        }
        remember(self, None)
    }
}

fn codex_home() -> Result<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|dir| !dir.is_empty()) {
        Some(dir) => Ok(dir.into()),
        None => Ok(home()?.join(".codex")),
    }
}

fn run(command: &mut Command) -> Result<()> {
    let shown = format!("{command:?}");
    let output = command.output().with_context(|| format!("running {shown}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let said = if said.trim().is_empty() { String::from_utf8_lossy(&output.stdout) } else { said };
        bail!("{} said: {}", command.get_program().to_string_lossy(), said.trim());
    }
    Ok(())
}

/// The entry in a client's JSON, in that client's shape.
fn json_entry(client: Client, entry: &Entry) -> Value {
    match client {
        Client::Opencode => {
            let command: Vec<&str> =
                std::iter::once(entry.command.as_str()).chain(entry.args.iter().map(String::as_str)).collect();
            json!({"type": "local", "command": command, "enabled": true})
        }
        Client::VsCode => json!({"type": "stdio", "command": entry.command, "args": entry.args}),
        _ => json!({"command": entry.command, "args": entry.args}),
    }
}

fn object_at<'a>(root: &'a mut Value, key: &str) -> Result<&'a mut Map<String, Value>> {
    let root = root.as_object_mut().context("the file isn't a JSON object")?;
    root.entry(key)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .with_context(|| format!("\"{key}\" isn't an object"))
}

/// Changes a JSON file in place, keeping the order of what is already there.
fn edit_json(file: &Path, change: impl FnOnce(&mut Value) -> Result<()>) -> Result<()> {
    let mut root = match std::fs::read_to_string(file) {
        Ok(text) if text.trim().is_empty() => json!({}),
        Ok(text) => serde_json::from_str(&text).with_context(|| {
            format!("{} isn't plain JSON (comments, perhaps), so Runola won't edit it; add the entry by hand (`runola assistants connect --print`)", crate::term::tilde(file))
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };
    change(&mut root)?;
    let mut text = serde_json::to_string_pretty(&root)?;
    text.push('\n');
    replace(file, &text)
}

fn edit_toml(file: &Path, change: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<()>) -> Result<()> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().with_context(|| format!("parsing {}", file.display()))?;
    change(&mut doc)?;
    replace(file, &doc.to_string())
}

/// Writes `text` over another program's `file`: a copy of the old file beside it first, then a
/// temporary file with the old file's permissions, renamed into place.
fn replace(file: &Path, text: &str) -> Result<()> {
    write(file, text, true)
}

fn write(file: &Path, text: &str, backup: bool) -> Result<()> {
    // A config kept elsewhere (a dotfiles folder) and linked here is changed where it is, and
    // the link stays.
    let resolved;
    let file = match std::fs::symlink_metadata(file) {
        Ok(meta) if meta.file_type().is_symlink() => {
            resolved = std::fs::canonicalize(file).with_context(|| format!("following the link {}", file.display()))?;
            resolved.as_path()
        }
        _ => file,
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mode = file_mode(file);
    // The first backup is of the file as it was before Runola ever touched it, and stays.
    let backup_path =
        file.with_file_name(format!("{}.runola-backup", file.file_name().unwrap_or_default().to_string_lossy()));
    if backup && file.exists() && !backup_path.exists() {
        std::fs::copy(file, &backup_path).with_context(|| format!("backing up {}", file.display()))?;
    }
    let tmp = file.with_file_name(format!(".{}.runola-tmp", file.file_name().unwrap_or_default().to_string_lossy()));
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Config files can hold keys: never wider than the file was, and private when new.
        options.mode(mode.unwrap_or(0o600));
    }
    let mut out = options.open(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
    std::io::Write::write_all(&mut out, text.as_bytes()).with_context(|| format!("writing {}", tmp.display()))?;
    drop(out);
    std::fs::rename(&tmp, file).with_context(|| format!("replacing {}", file.display()))
}

fn file_mode(file: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(file).ok().map(|meta| meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

/// What Runola connected, and with what.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    /// By [`Client::key`].
    #[serde(default)]
    clients: BTreeMap<String, Entry>,
}

fn record_path() -> Result<PathBuf> {
    Ok(runola_core::config::Config::path()?.with_file_name("connected.toml"))
}

fn record() -> Result<Record> {
    let path = record_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn remember(client: Client, entry: Option<&Entry>) -> Result<()> {
    let mut all = record()?;
    match entry {
        Some(entry) => all.clients.insert(client.key().to_string(), entry.clone()),
        None => all.clients.remove(client.key()),
    };
    write(&record_path()?, &toml::to_string_pretty(&all)?, false)
}

/// The clients Runola has connected.
pub fn connected() -> Vec<Client> {
    let record = record().unwrap_or_default();
    Client::ALL.into_iter().filter(|client| record.clients.contains_key(client.key())).collect()
}

/// A client's settings file Runola wouldn't edit (it has comments, or someone else's `runola`
/// entry), with what to add to it by hand.
#[derive(Debug)]
pub struct ByHand {
    /// Where the file is, with `~` for the home folder.
    pub file: String,
    pub snippet: String,
    /// Why Runola left it alone.
    pub why: String,
}

impl std::fmt::Display for ByHand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; add this to {} by hand:\n{}", self.why, self.file, self.snippet)
    }
}

impl std::error::Error for ByHand {}

impl Client {
    /// Whether the client's settings file has a `runola` entry Runola didn't record making:
    /// one added by hand. Only clients configured through a file can tell.
    pub fn has_entry_by_hand(self) -> bool {
        if record().is_ok_and(|r| r.clients.contains_key(self.key())) {
            return false;
        }
        match self.how() {
            Ok(How::Json { file, key }) => std::fs::read_to_string(&file).is_ok_and(|text| {
                // Read leniently: a file with comments still counts.
                text.contains(&format!("\"{NAME}\"")) && text.contains(&format!("\"{key}\""))
            }),
            Ok(How::Toml { file }) => {
                std::fs::read_to_string(file).is_ok_and(|text| text.contains(&format!("[mcp_servers.{NAME}]")))
            }
            _ => false,
        }
    }

    /// What to add to this client's settings by hand, in its own format.
    pub fn manual_snippet(self, entry: &Entry) -> String {
        match self.how() {
            Ok(How::Json { key, .. }) => {
                serde_json::to_string_pretty(&json!({ key: { NAME: json_entry(self, entry) } })).unwrap_or_default()
            }
            Ok(How::Toml { .. }) => {
                let args: Vec<String> = entry.args.iter().map(|a| format!("{a:?}")).collect();
                format!("[mcp_servers.{NAME}]\ncommand = {:?}\nargs = [{}]\n", entry.command, args.join(", "))
            }
            _ => {
                let program = if self == Client::ClaudeCode { "claude mcp add --scope user" } else { "codex mcp add" };
                format!("{program} {NAME} -- {}", entry.shell())
            }
        }
    }

    fn by_hand(self, entry: &Entry, why: &anyhow::Error) -> anyhow::Error {
        let file = match self.how() {
            Ok(How::Json { file, .. } | How::Toml { file }) => crate::term::tilde(&file),
            _ => self.name().to_string(),
        };
        // The reason without the advice to run `--print`, which the snippet replaces.
        let why = format!("{why:#}");
        let why = why.split(", so Runola won't edit it").next().unwrap_or(&why).to_string();
        ByHand { file, snippet: self.manual_snippet(entry), why }.into()
    }
}

/// What to paste into a client Runola doesn't know.
pub fn snippet(entry: &Entry) -> String {
    let servers = json!({"mcpServers": {NAME: {"command": entry.command, "args": entry.args}}});
    serde_json::to_string_pretty(&servers).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each client test runs alone in a child process. Changing the parent's environment
    /// would race other tests and could leave their cached paths inside a deleted fixture.
    fn home_dir(test: &str) -> Option<PathBuf> {
        let test = format!("clients::tests::{test}");
        if std::env::var("RUNOLA_CLIENT_TEST").as_deref() == Ok(test.as_str()) {
            return Some(std::env::var_os("RUNOLA_CLIENT_TEST_HOME").unwrap().into());
        }
        let dir = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env("RUNOLA_CLIENT_TEST", &test)
            .env("RUNOLA_CLIENT_TEST_HOME", dir.path())
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path().join(".config"))
            .env("CODEX_HOME", dir.path().join(".codex"))
            .env("PATH", dir.path().join("bin"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{test} failed in its isolated process:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        None
    }

    fn entry() -> Entry {
        Entry { command: "/opt/runola/runola".into(), args: vec!["mcp".into()] }
    }

    #[test]
    fn a_json_client_is_connected_beside_what_was_there_and_disconnected_cleanly() {
        let Some(home) = home_dir("a_json_client_is_connected_beside_what_was_there_and_disconnected_cleanly") else {
            return;
        };
        let file = home.as_path().join(".cursor/mcp.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"mcpServers": {"other": {"command": "x"}}, "keep": 1}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        }

        Client::Cursor.connect(&entry()).unwrap();
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(after["mcpServers"]["runola"]["args"], json!(["mcp"]));
        assert_eq!(after["mcpServers"]["other"]["command"], "x", "the rest is kept");
        assert_eq!(after["keep"], 1);
        assert!(home.as_path().join(".cursor/mcp.json.runola-backup").is_file());
        assert_eq!(file_mode(&file), Some(0o640), "the file keeps its permissions");
        assert_eq!(connected(), [Client::Cursor]);

        Client::Cursor.disconnect().unwrap();
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(after["mcpServers"].get("runola").is_none());
        assert_eq!(after["mcpServers"]["other"]["command"], "x");
        assert!(connected().is_empty());
    }

    #[test]
    fn an_entry_someone_else_made_is_never_replaced_or_removed() {
        let Some(home) = home_dir("an_entry_someone_else_made_is_never_replaced_or_removed") else { return };
        let file = home.as_path().join(".cursor/mcp.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"mcpServers": {"runola": {"command": "/their/own/runola"}}}"#).unwrap();
        assert!(Client::Cursor.connect(&entry()).is_err());
        assert!(Client::Cursor.disconnect().is_err(), "Runola didn't connect it");
        assert!(std::fs::read_to_string(&file).unwrap().contains("/their/own/runola"));
    }

    #[test]
    fn a_linked_config_is_changed_where_it_lives_and_stays_linked() {
        let Some(home) = home_dir("a_linked_config_is_changed_where_it_lives_and_stays_linked") else { return };
        let dotfiles = home.as_path().join("dotfiles/mcp.json");
        std::fs::create_dir_all(dotfiles.parent().unwrap()).unwrap();
        std::fs::write(&dotfiles, "{}").unwrap();
        std::fs::create_dir_all(home.as_path().join(".cursor")).unwrap();
        let link = home.as_path().join(".cursor/mcp.json");
        std::os::unix::fs::symlink(&dotfiles, &link).unwrap();
        Client::Cursor.connect(&entry()).unwrap();
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "still a link");
        assert!(std::fs::read_to_string(&dotfiles).unwrap().contains("runola"));
    }

    #[test]
    fn a_codex_entry_someone_else_made_is_left_alone() {
        let Some(home) = home_dir("a_codex_entry_someone_else_made_is_left_alone") else { return };
        let codex = home.as_path().join(".codex/config.toml");
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        let theirs = "[mcp_servers.runola]\ncommand = \"/my/fork\"\n";
        std::fs::write(&codex, theirs).unwrap();
        assert!(Client::Codex.connect(&entry()).is_err());
        assert_eq!(std::fs::read_to_string(&codex).unwrap(), theirs);
    }

    #[test]
    fn a_file_with_comments_is_left_alone() {
        let Some(home) = home_dir("a_file_with_comments_is_left_alone") else { return };
        let file = home.as_path().join(".config/opencode/opencode.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = "{\n  // mine\n  \"mcp\": {}\n}\n";
        std::fs::write(&file, text).unwrap();
        let error = Client::Opencode.connect(&entry()).unwrap_err();
        let by_hand = error.downcast_ref::<ByHand>().expect("says what to paste instead");
        assert!(
            by_hand.snippet.contains("\"type\": \"local\"") && by_hand.file.ends_with("opencode.json"),
            "{by_hand}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn each_client_gets_its_own_shape() {
        let Some(home) = home_dir("each_client_gets_its_own_shape") else { return };
        Client::Opencode.connect(&entry()).unwrap();
        let file = home.as_path().join(".config/opencode/opencode.json");
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            written["mcp"]["runola"],
            json!({"type": "local", "command": ["/opt/runola/runola", "mcp"], "enabled": true})
        );
        assert_eq!(file_mode(&file), Some(0o600), "a new file is private");

        // Codex without its command line: its TOML, edited in place.
        let codex = home.as_path().join(".codex/config.toml");
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        std::fs::write(&codex, "model = \"x\" # mine\n").unwrap();
        Client::Codex.connect(&entry()).unwrap();
        let text = std::fs::read_to_string(&codex).unwrap();
        assert!(text.starts_with("model = \"x\" # mine\n"), "{text}");
        assert!(text.contains("[mcp_servers.runola]") && text.contains("args = [\"mcp\"]"), "{text}");
        Client::Codex.disconnect().unwrap();
        assert!(!std::fs::read_to_string(&codex).unwrap().contains("runola"));
    }

    #[test]
    fn a_client_with_a_command_line_is_told_through_it() {
        let Some(home) = home_dir("a_client_with_a_command_line_is_told_through_it") else { return };
        let bin = home.as_path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = home.as_path().join("claude.log");
        let script = format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display());
        std::fs::write(bin.join("claude"), script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(Client::ClaudeCode.installed());
        assert!(
            Client::ClaudeCode
                .describe(&entry())
                .unwrap()
                .contains("claude mcp add --scope user runola -- /opt/runola/runola mcp")
        );
        Client::ClaudeCode.connect(&entry()).unwrap();
        Client::ClaudeCode.disconnect().unwrap();
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls, "mcp add --scope user runola -- /opt/runola/runola mcp\nmcp remove --scope user runola\n");
    }
}
