//! Settings, read from `~/.config/runola/config.toml` with environment
//! variables on top so keys never have to be written to disk.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::notes::{self, Writer};
use crate::stt::soniox::{self, Soniox};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Where meetings are kept. Defaults to `Runola` in the documents folder.
    pub library: Option<PathBuf>,
    pub capture: CaptureConfig,
    pub stt: Stt,
    pub notes: Notes,
    pub assistants: crate::assistants::AssistantsConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureConfig {
    /// The id of the microphone to record from. Unset means the system's default.
    pub microphone: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttEngine {
    /// Cloud: audio is uploaded to Soniox and deleted after transcription.
    #[default]
    Soniox,
    /// On this machine, with Parakeet and Sortformer. Nothing is uploaded.
    Local,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stt {
    pub engine: SttEngine,
    pub soniox: SonioxConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SonioxConfig {
    /// Overridden by `SONIOX_API_KEY`.
    pub api_key: String,
    pub model: String,
    /// ISO language codes to expect. Empty means detect.
    pub language_hints: Vec<String>,
    /// Soniox's API, or one of its regional hosts.
    pub base_url: String,
}

impl Default for SonioxConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: soniox::DEFAULT_MODEL.to_owned(),
            language_hints: Vec::new(),
            base_url: soniox::DEFAULT_BASE_URL.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notes {
    /// Any OpenAI-compatible endpoint. Defaults to OpenCode Zen.
    pub base_url: String,
    /// Overridden by `RUNOLA_NOTES_API_KEY`, then `OPENCODE_API_KEY`.
    pub api_key: String,
    pub model: String,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            base_url: notes::ZEN_BASE_URL.to_owned(),
            api_key: String::new(),
            model: notes::DEFAULT_MODEL.to_owned(),
        }
    }
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        Ok(dirs::config_dir().context("this system has no config directory")?.join("runola/config.toml"))
    }

    /// Loads the config file if there is one, then applies the environment.
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?, |name| std::env::var(name).ok())
    }

    fn load_from(path: &Path, env: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut config: Config = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let set = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        if let Some(key) = set("SONIOX_API_KEY") {
            config.stt.soniox.api_key = key;
        }
        if let Some(key) = set("RUNOLA_NOTES_API_KEY").or_else(|| set("OPENCODE_API_KEY")) {
            config.notes.api_key = key;
        }
        if let Some(dir) = set("RUNOLA_LIBRARY") {
            config.library = Some(dir.into());
        }
        Ok(config)
    }

    /// The config file as written, without the environment on top. This is what settings
    /// screens edit, so a key that only lives in the environment is never written to disk.
    pub fn load_file() -> Result<Self> {
        Self::load_from(&Self::path()?, |_| None)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(self).context("writing settings as TOML")?;
        // Written to a temp file first, which is private from the moment it exists: the config
        // holds API keys.
        let tmp = path.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        std::io::Write::write_all(&mut file, text.as_bytes()).with_context(|| format!("writing {}", tmp.display()))?;
        drop(file);
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
    }

    pub fn library_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.library {
            return Ok(dir.clone());
        }
        let documents = dirs::document_dir().or_else(dirs::home_dir).context("could not find a home folder")?;
        Ok(documents.join("Runola"))
    }

    pub fn soniox(&self) -> Result<Soniox> {
        let config = &self.stt.soniox;
        if config.api_key.is_empty() {
            bail!("Soniox needs an API key. Add one in Settings, or set SONIOX_API_KEY.");
        }
        Ok(Soniox::new(&config.api_key)
            .base_url(&config.base_url)
            .model(&config.model)
            .language_hints(config.language_hints.clone()))
    }

    pub fn notes_writer(&self) -> Result<Writer> {
        let config = &self.notes;
        if config.api_key.is_empty() {
            bail!("The notes model needs an API key. Add one in Settings, or set OPENCODE_API_KEY.");
        }
        Ok(Writer::new(&config.base_url, &config.api_key, &config.model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(toml: Option<&str>, env: &[(&str, &str)]) -> Result<Config> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        if let Some(toml) = toml {
            std::fs::write(&path, toml).unwrap();
        }
        Config::load_from(&path, |name| env.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn no_file_gives_working_defaults() {
        let config = load(None, &[]).unwrap();
        assert_eq!(config.stt.engine, SttEngine::Soniox);
        assert_eq!(config.stt.soniox.model, "stt-async-v6");
        assert_eq!(config.notes.base_url, notes::ZEN_BASE_URL);
        assert!(config.soniox().is_err(), "no key yet");
    }

    #[test]
    fn file_values_are_read_and_environment_keys_win() {
        let toml = r#"
            library = "/data/meetings"
            [stt]
            engine = "local"
            [stt.soniox]
            api_key = "from-file"
            language_hints = ["en", "fr"]
            [notes]
            base_url = "http://localhost:11434/v1"
            model = "qwen3"
            api_key = "file-key"
        "#;
        let config = load(
            Some(toml),
            &[("SONIOX_API_KEY", "from-env"), ("OPENCODE_API_KEY", "oc"), ("RUNOLA_NOTES_API_KEY", " ")],
        )
        .unwrap();
        assert_eq!(config.library_dir().unwrap(), PathBuf::from("/data/meetings"));
        assert_eq!(config.stt.engine, SttEngine::Local);
        assert_eq!(config.stt.soniox.api_key, "from-env");
        assert_eq!(config.stt.soniox.language_hints, ["en", "fr"]);
        assert_eq!(config.notes.model, "qwen3");
        assert_eq!(config.notes.api_key, "oc", "a blank variable is ignored");
    }

    #[test]
    fn saved_settings_read_back_and_stay_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/config.toml");
        let mut config = Config::default();
        config.stt.soniox.api_key = "s-key".into();
        config.notes.model = "kimi-k3".into();
        config.capture.microphone = Some("alsa_input.usb-mic".into());
        config.save_to(&path).unwrap();

        let read = Config::load_from(&path, |_| None).unwrap();
        assert_eq!(read.stt.soniox.api_key, "s-key");
        assert_eq!(read.notes.model, "kimi-k3");
        assert_eq!(read.capture.microphone.as_deref(), Some("alsa_input.usb-mic"));
        assert_eq!(read.stt.soniox.base_url, soniox::DEFAULT_BASE_URL);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_misspelled_setting_is_an_error_not_a_silent_default() {
        let error = load(Some("[notes]\nmodle = \"x\"\n"), &[]).unwrap_err();
        assert!(format!("{error:#}").contains("modle"), "{error:#}");
    }
}
