//! What assistants (Claude Code, Cursor and the like, through `runola mcp`) may do, and the
//! record of what they did.
//!
//! The grant lives in Runola's own settings, which no assistant tool can change. An assistant's
//! entry may ask for less (`runola mcp --access read`), never more.

use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use jiff::{Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};

use crate::store::Meeting;

/// One thing an assistant may be allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// List, search and read meetings: notes, finished notes, transcripts. No audio, no paths.
    Read,
    /// Name speakers and retitle meetings. Never your own notes.
    Edit,
    /// Transcribe meetings and write their notes, which may upload and costs money.
    WriteUp,
    /// Start and stop recordings, through the Runola that is running and showing it.
    Record,
}

impl Access {
    pub const ALL: [Access; 4] = [Access::Read, Access::Edit, Access::WriteUp, Access::Record];

    pub fn name(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Edit => "edit",
            Access::WriteUp => "write_up",
            Access::Record => "record",
        }
    }

    /// Takes `write-up` as well as `write_up`, as people will type both.
    pub fn parse(word: &str) -> Result<Access> {
        let word = word.trim().to_lowercase().replace('-', "_");
        match Access::ALL.into_iter().find(|access| access.name() == word) {
            Some(access) => Ok(access),
            None => bail!("\"{word}\" isn't an access level; use read, edit, write_up or record"),
        }
    }

    /// A list such as `read,edit`.
    pub fn parse_list(words: &str) -> Result<BTreeSet<Access>> {
        words.split([',', ' ']).filter(|w| !w.trim().is_empty()).map(Access::parse).collect()
    }

    /// What it lets an assistant do, as the settings and `connect` describe it.
    pub fn describe(self) -> &'static str {
        match self {
            Access::Read => "read your meetings: notes, finished notes and transcripts",
            Access::Edit => "name speakers and retitle meetings",
            Access::WriteUp => "transcribe meetings and write their notes, with the services in your settings",
            Access::Record => "start and stop recordings, which Runola always shows",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AssistantsConfig {
    /// Off until you connect an assistant.
    pub enabled: bool,
    pub access: BTreeSet<Access>,
    /// Hide meetings older than this many days. 0 shows them all.
    pub max_age_days: u32,
}

impl Default for AssistantsConfig {
    fn default() -> Self {
        AssistantsConfig { enabled: false, access: BTreeSet::from([Access::Read]), max_age_days: 0 }
    }
}

/// What one running `runola mcp` may do: the settings, narrowed by its own arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub enabled: bool,
    pub access: BTreeSet<Access>,
    pub max_age_days: u32,
}

impl Policy {
    pub fn new(config: &AssistantsConfig, narrow: Option<&BTreeSet<Access>>) -> Policy {
        let access = match narrow {
            Some(asked) => config.access.intersection(asked).copied().collect(),
            None => config.access.clone(),
        };
        Policy { enabled: config.enabled, access, max_age_days: config.max_age_days }
    }

    pub fn allows(&self, access: Access) -> bool {
        self.enabled && self.access.contains(&access)
    }

    /// Fails with what to change when `access` isn't granted.
    pub fn require(&self, access: Access) -> Result<()> {
        if !self.enabled {
            bail!(
                "Assistants are turned off in Runola. Turn them on in Settings → Assistants, or run `runola assistants connect`."
            );
        }
        if !self.access.contains(&access) {
            let wanted: BTreeSet<Access> = self.access.iter().copied().chain([access]).collect();
            let wanted: Vec<&str> = wanted.into_iter().map(Access::name).collect();
            bail!(
                "Runola hasn't allowed assistants to {} (the \"{}\" level). The person using Runola can allow it in Settings → Assistants, or with `runola assistants access {}`.",
                access.describe(),
                access.name(),
                wanted.join(",")
            );
        }
        Ok(())
    }

    /// Whether assistants may see this meeting at all.
    pub fn shows(&self, meeting: &Meeting, now: &ZonedDateTime) -> bool {
        if meeting.meta.keep_from_assistants {
            return false;
        }
        if self.max_age_days == 0 {
            return true;
        }
        // More days than a calendar holds is "all of them".
        let Ok(span) = jiff::Span::new().try_days(i64::from(self.max_age_days)) else { return true };
        let oldest = now.checked_sub(span).map(|z| z.timestamp());
        oldest.is_err() || oldest.is_ok_and(|oldest| meeting.meta.started_at.timestamp() >= oldest)
    }
}

/// One tool call, as the activity log keeps it. Never what was in the meeting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Timestamp,
    /// What the assistant calls itself. Assistants name themselves, so this is a claim.
    pub client: String,
    pub tool: String,
    /// The meetings it touched, by folder name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meetings: Vec<String>,
    pub ok: bool,
    /// How much text went back, in bytes.
    #[serde(default)]
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where the activity log is kept.
pub fn log_path() -> Result<PathBuf> {
    Ok(crate::paths::state_dir()?.join("assistants.jsonl"))
}

/// Past this the log is moved aside, keeping one old file.
const LOG_LIMIT: u64 = 1024 * 1024;

/// Adds an entry to the log.
pub fn record(entry: &Entry) -> Result<()> {
    record_at(&log_path()?, entry)
}

pub fn record_at(path: &Path, entry: &Entry) -> Result<()> {
    // What an assistant sends ends up here, and later on someone's terminal: no control
    // characters, which could rewrite what the terminal shows.
    let clean = |text: &str| -> String { text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() };
    let entry = &Entry {
        client: clean(&entry.client),
        tool: clean(&entry.tool),
        meetings: entry.meetings.iter().map(|m| clean(m)).collect(),
        error: entry.error.as_deref().map(clean),
        ..entry.clone()
    };
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > LOG_LIMIT) {
        let _ = std::fs::rename(path, path.with_extension("jsonl.1"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut line = serde_json::to_string(entry)?;
    line.push('\n');
    file.write_all(line.as_bytes()).with_context(|| format!("writing {}", path.display()))
}

/// The newest entries, newest first.
pub fn recent(limit: usize) -> Result<Vec<Entry>> {
    recent_at(&log_path()?, limit)
}

pub fn recent_at(path: &Path, limit: usize) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for path in [path.with_extension("jsonl.1"), path.to_path_buf()] {
        let Ok(file) = std::fs::File::open(&path) else { continue };
        // A damaged line is skipped, not a reason to show nothing.
        entries.extend(
            std::io::BufReader::new(file)
                .lines()
                .map_while(Result::ok)
                .filter_map(|line| serde_json::from_str(&line).ok()),
        );
    }
    entries.reverse();
    entries.truncate(limit);
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Library;

    fn config(enabled: bool, access: &[Access]) -> AssistantsConfig {
        AssistantsConfig { enabled, access: access.iter().copied().collect(), max_age_days: 0 }
    }

    #[test]
    fn arguments_narrow_the_grant_but_never_widen_it() {
        let granted = config(true, &[Access::Read, Access::Edit]);
        let asked = BTreeSet::from([Access::Edit, Access::Record]);
        let policy = Policy::new(&granted, Some(&asked));
        assert_eq!(policy.access, BTreeSet::from([Access::Edit]));
        assert!(!policy.allows(Access::Record), "asking is not granting");
        assert!(!policy.allows(Access::Read), "asked for less");
        assert!(Policy::new(&granted, None).allows(Access::Read));
    }

    #[test]
    fn nothing_is_allowed_while_assistants_are_off() {
        let policy = Policy::new(&config(false, &Access::ALL), None);
        for access in Access::ALL {
            assert!(!policy.allows(access));
            assert!(format!("{:#}", policy.require(access).unwrap_err()).contains("turned off"));
        }
        let error = Policy::new(&config(true, &[Access::Read]), None).require(Access::Record).unwrap_err();
        assert!(format!("{error:#}").contains("runola assistants access read,record"), "{error:#}");
    }

    #[test]
    fn the_default_is_read_only_and_off() {
        let default = AssistantsConfig::default();
        assert!(!default.enabled);
        assert_eq!(default.access, BTreeSet::from([Access::Read]));
        assert_eq!(Access::parse_list("read, write-up").unwrap(), BTreeSet::from([Access::Read, Access::WriteUp]));
        assert!(Access::parse("delete").is_err());
    }

    #[test]
    fn kept_and_old_meetings_are_hidden() {
        let tmp = tempfile::tempdir().unwrap();
        let library = Library::open(tmp.path()).unwrap();
        let now: ZonedDateTime = "2026-11-12T12:00:00[UTC]".parse().unwrap();
        let recent = library.create("Recent", "2026-11-10T09:00:00[UTC]".parse().unwrap()).unwrap();
        let old = library.create("Old", "2026-08-01T09:00:00[UTC]".parse().unwrap()).unwrap();
        let mut kept = library.create("Kept", "2026-11-11T09:00:00[UTC]".parse().unwrap()).unwrap();
        kept.set_keep_from_assistants(true).unwrap();

        let mut all = Policy::new(&config(true, &[Access::Read]), None);
        assert!(all.shows(&recent, &now) && all.shows(&old, &now) && !all.shows(&kept, &now));
        all.max_age_days = 30;
        assert!(all.shows(&recent, &now) && !all.shows(&old, &now));
    }

    #[test]
    fn the_log_keeps_entries_newest_first_and_stays_private() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("assistants.jsonl");
        for tool in ["list_meetings", "search"] {
            let entry = Entry {
                at: Timestamp::now(),
                client: "Claude Code".into(),
                tool: tool.into(),
                meetings: vec![],
                ok: true,
                bytes: 10,
                error: None,
            };
            record_at(&path, &entry).unwrap();
        }
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"not json\n").unwrap();
        let tools: Vec<String> = recent_at(&path, 10).unwrap().into_iter().map(|e| e.tool).collect();
        assert_eq!(tools, ["search", "list_meetings"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
