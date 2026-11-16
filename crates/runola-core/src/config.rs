//! Settings, read from `~/.config/runola/config.toml`, with the API keys in the system keyring
//! and environment variables on top.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::keys::{self, Keyring, Secret};
use crate::notes::local::{self, Preset};
use crate::notes::{self, Writer, opencode};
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
    /// Kept in the system keyring, and here only where there is none. Overridden by
    /// `SONIOX_API_KEY`.
    #[serde(skip_serializing_if = "String::is_empty")]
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

/// Who writes the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotesProvider {
    /// The OpenCode running on this computer, with the model chosen there or in `opencode_model`.
    Opencode,
    /// Any OpenAI-compatible endpoint: `base_url`, `model` and `api_key`.
    Endpoint,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notes {
    /// Unset means the OpenCode running on this computer when nothing else is set up (no key,
    /// and the endpoint still OpenCode Zen or Go), else the endpoint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<NotesProvider>,
    /// Any OpenAI-compatible endpoint. Defaults to OpenCode Zen.
    pub base_url: String,
    /// Kept in the system keyring, and here only where there is none. Overridden by
    /// `RUNOLA_NOTES_API_KEY`, then `OPENCODE_API_KEY`. An endpoint on this computer needs none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    pub model: String,
    /// The OpenCode model, as `provider/model`. Empty means OpenCode's own default.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub opencode_model: String,
    /// The kind of meeting notes are written for unless a meeting chooses: `general`,
    /// `one-on-one`, `standup`, `interview`, `customer-call`, `lecture`, or one of yours.
    pub template: String,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            provider: None,
            base_url: notes::ZEN_BASE_URL.to_owned(),
            api_key: String::new(),
            model: notes::DEFAULT_MODEL.to_owned(),
            opencode_model: String::new(),
            template: notes::templates::GENERAL.to_owned(),
        }
    }
}

/// A key as the settings file holds it.
pub(crate) fn key_field(config: &Config, secret: Secret) -> &str {
    match secret {
        Secret::Soniox => &config.stt.soniox.api_key,
        Secret::Notes => &config.notes.api_key,
    }
}

fn key_field_mut(config: &mut Config, secret: Secret) -> &mut String {
    match secret {
        Secret::Soniox => &mut config.stt.soniox.api_key,
        Secret::Notes => &mut config.notes.api_key,
    }
}

impl Config {
    pub fn path() -> Result<PathBuf> {
        Ok(dirs::config_dir().context("this system has no config directory")?.join("runola/config.toml"))
    }

    /// Loads the config file if there is one, with the keys from the keyring, then applies
    /// the environment.
    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?, |name| std::env::var(name).ok(), keys::system())
    }

    fn load_from(path: &Path, env: impl Fn(&str) -> Option<String>, keyring: &dyn Keyring) -> Result<Self> {
        let file = Self::read_file(path)?;
        let mut config = file.clone();
        // Keys still in the file (from before Runola used the keyring) are moved into it. Only
        // `file`, as written, ever goes back to disk: a key read from the keyring never does.
        let mut moved = Vec::new();
        for secret in Secret::ALL {
            let account = keys::account(secret, path);
            let in_file = key_field(&file, secret);
            if in_file.is_empty() {
                if let Ok(Some(key)) = keyring.get(&account) {
                    *key_field_mut(&mut config, secret) = key;
                }
                continue;
            }
            match keyring.set(&account, in_file) {
                Ok(()) => moved.push((secret, in_file.to_owned())),
                Err(why) => keys::warn_no_keyring(&why),
            }
        }
        if !moved.is_empty()
            && let Err(e) = Self::take_out_of_file(path, &moved)
        {
            log::warn!("Couldn't take the keys out of {}, which now copies the keyring: {e:#}", path.display());
        }
        let set = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        for secret in Secret::ALL {
            if let Some(key) = secret.env_names().iter().find_map(|name| set(name)) {
                *key_field_mut(&mut config, secret) = key;
            }
        }
        if let Some(dir) = set("RUNOLA_LIBRARY") {
            config.library = Some(dir.into());
        }
        Ok(config)
    }

    /// The settings file as it is, keys and all, without the keyring or the environment.
    fn read_file(path: &Path) -> Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Clears keys that are now in the keyring from the settings file, as it is on disk at the
    /// moment, with every other writer kept out. A key changed in the file meanwhile stays.
    fn take_out_of_file(path: &Path, moved: &[(Secret, String)]) -> Result<()> {
        let _held = Self::hold(path)?;
        let mut file = Self::read_file(path)?;
        let mut changed = false;
        for (secret, key) in moved {
            let field = key_field_mut(&mut file, *secret);
            if field == key {
                field.clear();
                changed = true;
            }
        }
        if changed { file.write(path) } else { Ok(()) }
    }

    /// The lock every writer of the settings file holds while it reads and writes it.
    fn hold(path: &Path) -> Result<crate::fsx::Lock> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        crate::fsx::Lock::wait(&path.with_file_name(format!(".{name}.lock")))
    }

    /// The config file and the keyring, without the environment on top. This is what settings
    /// screens edit, so a key that only lives in the environment is never saved.
    pub fn load_file() -> Result<Self> {
        Self::load_from(&Self::path()?, |_| None, keys::system())
    }

    /// Saves the settings, with the keys in the keyring where there is one.
    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?, keys::system())
    }

    /// Changes the settings as they are on disk now, with every other Runola that saves them
    /// kept out meanwhile, so a change made elsewhere since this one was read is not lost.
    pub fn update(change: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
        Self::update_at(&Self::path()?, keys::system(), change)
    }

    fn update_at(path: &Path, keyring: &dyn Keyring, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
        let _held = Self::hold(path)?;
        let mut config = Self::load_from_held(path, keyring)?;
        change(&mut config)?;
        config.save_held(path, keyring)?;
        Ok(config)
    }

    /// [`Self::load_from`] without the environment, by a caller holding the lock: keys are
    /// filled in from the keyring, and none is moved.
    fn load_from_held(path: &Path, keyring: &dyn Keyring) -> Result<Config> {
        let mut config = Self::read_file(path)?;
        for secret in Secret::ALL {
            let field = key_field_mut(&mut config, secret);
            if field.is_empty()
                && let Ok(Some(key)) = keyring.get(&keys::account(secret, path))
            {
                *field = key;
            }
        }
        Ok(config)
    }

    fn save_to(&self, path: &Path, keyring: &dyn Keyring) -> Result<()> {
        let _held = Self::hold(path)?;
        self.save_held(path, keyring)
    }

    /// Writes the settings, the keys to the keyring where there is one and to the private file
    /// where there isn't. A key cleared here is removed from the keyring; if it can't be, that
    /// is an error, since it would otherwise come back the next time the settings are read.
    fn save_held(&self, path: &Path, keyring: &dyn Keyring) -> Result<()> {
        let mut file = self.clone();
        for secret in Secret::ALL {
            let account = keys::account(secret, path);
            let key = key_field(self, secret);
            if key.is_empty() {
                if let Err(why) = keyring.delete(&account)
                    && matches!(keyring.get(&account), Ok(Some(left)) if !left.is_empty())
                {
                    bail!("the {} key couldn't be removed from the keyring: {}", secret.name(), why.0);
                }
                continue;
            }
            let stored = match keyring.get(&account) {
                Ok(Some(known)) if known == key => Ok(()),
                _ => keyring.set(&account, key),
            };
            match stored {
                Ok(()) => key_field_mut(&mut file, secret).clear(),
                Err(why) => keys::warn_no_keyring(&why),
            }
        }
        file.write(path)
    }

    /// Writes the file whole, through a temporary file of its own that is private from the
    /// moment it exists: without a keyring the settings hold API keys.
    fn write(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let text = toml::to_string_pretty(self).context("writing settings as TOML")?;
        crate::fsx::write_atomic(path, text.as_bytes(), true)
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
        let soniox = Soniox::new(&config.api_key)
            .base_url(&config.base_url)
            .model(&config.model)
            .language_hints(config.language_hints.clone());
        Ok(match soniox::journal_path() {
            Ok(path) => soniox.journal(path),
            Err(e) => {
                log::warn!("what is uploaded to Soniox can't be noted for deleting later: {e:#}");
                soniox
            }
        })
    }

    /// Nothing is set up for notes: no provider chosen, no key, and the endpoint still one of
    /// the cloud ones that need a key.
    pub fn notes_unconfigured(&self) -> bool {
        self.notes.provider.is_none()
            && self.notes.api_key.is_empty()
            && matches!(Preset::of(&self.notes.base_url), Preset::Zen | Preset::Go)
    }

    /// Who writes the notes. An unset provider is the OpenCode running here when nothing else
    /// is set up; finding out asks it over loopback.
    pub fn notes_provider(&self) -> NotesProvider {
        self.notes_provider_with(|| opencode::find().is_ok())
    }

    fn notes_provider_with(&self, opencode_running: impl FnOnce() -> bool) -> NotesProvider {
        match self.notes.provider {
            Some(provider) => provider,
            None if self.notes_unconfigured() && opencode_running() => NotesProvider::Opencode,
            None => NotesProvider::Endpoint,
        }
    }

    pub fn notes_writer(&self) -> Result<Writer> {
        let writer = match self.notes_provider() {
            NotesProvider::Opencode => self.opencode_writer(opencode::find())?,
            NotesProvider::Endpoint => {
                let config = &self.notes;
                if config.api_key.is_empty() && !local::is_loopback(&config.base_url) {
                    bail!(
                        "The notes model needs an API key. Add one in Settings, or set OPENCODE_API_KEY. Or write notes on this computer with OpenCode, LM Studio or Ollama, chosen in Settings."
                    );
                }
                let context = local::context_of(&config.base_url, &config.model);
                Writer::new(&config.base_url, &config.api_key, &config.model).context(context)
            }
        };
        Ok(writer.template(&self.notes.template))
    }

    fn opencode_writer(&self, found: Result<opencode::Service, opencode::Missing>) -> Result<Writer> {
        let service = found.map_err(|missing| {
            anyhow::anyhow!(
                "{}. Open OpenCode, or choose another way to write notes in Settings.",
                capitalised(missing.message())
            )
        })?;
        let chosen = self.notes.opencode_model.trim();
        let catalog = service.catalog();
        if chosen.is_empty() {
            let default = catalog.ok().and_then(|c| c.default);
            return Ok(Writer::opencode(service, None, default.as_ref()));
        }
        let model = match catalog {
            Ok(catalog) => catalog.find(chosen).cloned().with_context(|| {
                format!("OpenCode has no model \"{chosen}\" now. Choose another in Settings, or with `runola setup`.")
            })?,
            Err(_) => {
                let (provider, id) = chosen
                    .split_once('/')
                    .with_context(|| format!("\"{chosen}\" isn't an OpenCode model; they look like provider/model"))?;
                opencode::Model { provider: provider.into(), id: id.into(), name: id.into(), context: None }
            }
        };
        Ok(Writer::opencode(service, Some(&model), None))
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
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
        Config::load_from(
            &path,
            |name| env.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string()),
            &keys::NoKeyring,
        )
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
        config.save_to(&path, &keys::NoKeyring).unwrap();

        let read = Config::load_from(&path, |_| None, &keys::NoKeyring).unwrap();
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

    #[test]
    fn plaintext_keys_move_into_the_keyring_and_out_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[stt.soniox]\napi_key = \"s-old\"\n[notes]\napi_key = \"n-old\"\nmodel = \"m\"\n")
            .unwrap();
        let keyring = keys::Memory::default();

        let config = Config::load_from(&path, |_| None, &keyring).unwrap();
        assert_eq!((config.stt.soniox.api_key.as_str(), config.notes.api_key.as_str()), ("s-old", "n-old"));
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("s-old") && !file.contains("n-old"), "{file}");
        assert!(file.contains("model = \"m\""), "the rest is kept: {file}");
        let stored = keyring.secrets.lock().unwrap().clone();
        assert_eq!(stored.get(&keys::account(Secret::Soniox, &path)).map(String::as_str), Some("s-old"));
        assert!(keys::account(Secret::Notes, &path).starts_with("notes:"), "a test's file has accounts of its own");

        // Read again, the keys come from the keyring.
        let again = Config::load_from(&path, |_| None, &keyring).unwrap();
        assert_eq!(again.notes.api_key, "n-old");

        // Saved, a changed key replaces the old one there, and a cleared one leaves it.
        let mut changed = again;
        changed.notes.api_key = "n-new".into();
        changed.stt.soniox.api_key.clear();
        changed.save_to(&path, &keyring).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("n-new"));
        let read = Config::load_from(&path, |_| None, &keyring).unwrap();
        assert_eq!((read.stt.soniox.api_key.as_str(), read.notes.api_key.as_str()), ("", "n-new"));

        // The environment still wins.
        let env =
            Config::load_from(&path, |name| (name == "OPENCODE_API_KEY").then(|| "env".into()), &keyring).unwrap();
        assert_eq!(env.notes.api_key, "env");
    }

    #[test]
    fn without_a_keyring_keys_stay_in_the_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let none = keys::Memory { unavailable: true, ..Default::default() };
        let mut config = Config::default();
        config.notes.api_key = "n-key".into();
        config.save_to(&path, &none).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("n-key"));
        let read = Config::load_from(&path, |_| None, &none).unwrap();
        assert_eq!(read.notes.api_key, "n-key");
        assert!(std::fs::read_to_string(&path).unwrap().contains("n-key"), "nowhere to move it to");
        assert_eq!(keys::source(Secret::Notes, &path, &none), keys::Source::File);
        assert_eq!(keys::source(Secret::Soniox, &path, &none), keys::Source::None);
    }

    #[test]
    fn opencode_writes_notes_only_when_nothing_else_is_set_up() {
        let fresh = Config::default();
        assert_eq!(fresh.notes_provider_with(|| true), NotesProvider::Opencode);
        assert_eq!(fresh.notes_provider_with(|| false), NotesProvider::Endpoint);

        let mut keyed = Config::default();
        keyed.notes.api_key = "k".into();
        assert_eq!(keyed.notes_provider_with(|| true), NotesProvider::Endpoint, "an existing key keeps working");

        let mut local = Config::default();
        local.notes.base_url = local::Preset::LmStudio.base_url().into();
        assert_eq!(local.notes_provider_with(|| true), NotesProvider::Endpoint, "a chosen endpoint keeps working");

        let mut chosen = Config::default();
        chosen.notes.provider = Some(NotesProvider::Endpoint);
        assert_eq!(chosen.notes_provider_with(|| true), NotesProvider::Endpoint);
        let file =
            load(Some("[notes]\nprovider = \"opencode\"\nopencode_model = \"opencode-go/glm-5.3-flash\"\n"), &[])
                .unwrap();
        assert_eq!(file.notes.provider, Some(NotesProvider::Opencode));
    }

    #[test]
    fn an_endpoint_here_needs_no_key_and_one_away_does() {
        let mut config = Config::default();
        config.notes.provider = Some(NotesProvider::Endpoint);
        config.notes.base_url = "http://127.0.0.1:9/v1".into();
        assert!(config.notes_writer().is_ok());
        config.notes.base_url = "https://llm.example.com/v1".into();
        let error = config.notes_writer().err().unwrap().to_string();
        assert!(error.contains("needs an API key"), "{error}");
    }

    #[test]
    fn the_opencode_writer_uses_the_chosen_model_or_names_the_default() {
        use crate::notes::opencode::tests::{register, stand_in};
        use serde_json::json;
        let catalog = || {
            vec![
                (
                    "GET /api/model",
                    200,
                    json!({"data": [{"id": "glm-5.3-flash", "providerID": "opencode-go", "name": "GLM", "enabled": true, "limit": {"context": 1000000}}]}),
                ),
                (
                    "GET /api/model/default",
                    200,
                    json!({"data": {"id": "iceman-free", "providerID": "opencode", "name": "Iceman", "enabled": true}}),
                ),
            ]
        };
        let (url, _) = stand_in(9, catalog());
        let state = register(&url, 9, 0o600);
        let mut config = Config::default();
        config.notes.provider = Some(NotesProvider::Opencode);
        let writer = config.opencode_writer(opencode::find_in(state.path())).unwrap();
        assert_eq!(writer.model(), "opencode/iceman-free");

        let (url, _) = stand_in(9, catalog());
        let state = register(&url, 9, 0o600);
        config.notes.opencode_model = "opencode-go/glm-5.3-flash".into();
        let writer = config.opencode_writer(opencode::find_in(state.path())).unwrap();
        assert_eq!(writer.model(), "opencode-go/glm-5.3-flash");

        let (url, _) = stand_in(9, catalog());
        let state = register(&url, 9, 0o600);
        config.notes.opencode_model = "gone/model".into();
        let error = config.opencode_writer(opencode::find_in(state.path())).err().unwrap().to_string();
        assert!(error.contains("no model \"gone/model\""), "{error}");

        let error = config.opencode_writer(Err(opencode::Missing::NotRunning)).err().unwrap().to_string();
        assert!(error.starts_with("OpenCode isn't running"), "{error}");
    }

    #[test]
    fn a_key_from_the_keyring_never_lands_in_the_file_when_another_moves() {
        // The audit's reproduction: a Soniox key still in the file, the notes key only in the
        // keyring. Moving the first must not write the second out.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[stt.soniox]\napi_key = \"legacy-soniox\"\n[notes]\nmodel = \"m\"\n").unwrap();
        let keyring = keys::Memory::default();
        keyring.set(&keys::account(Secret::Notes, &path), "keyring-only-notes-secret").unwrap();
        let config = Config::load_from(&path, |_| None, &keyring).unwrap();
        assert_eq!(config.notes.api_key, "keyring-only-notes-secret", "still resolved for use");
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("keyring-only-notes-secret") && !file.contains("legacy-soniox"), "{file}");
        assert!(file.contains("model = \"m\""), "the rest stays: {file}");
        let stored = keyring.secrets.lock().unwrap().clone();
        assert_eq!(stored.get(&keys::account(Secret::Soniox, &path)).map(String::as_str), Some("legacy-soniox"));
    }

    #[test]
    fn a_key_changed_in_the_file_while_it_was_moved_is_not_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[notes]\napi_key = \"newer\"\nmodel = \"edited elsewhere\"\n").unwrap();
        // What was moved was an older key; the file has since been given another.
        Config::take_out_of_file(&path, &[(Secret::Notes, "older".into())]).unwrap();
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(file.contains("newer") && file.contains("edited elsewhere"), "{file}");
    }

    /// A keyring that won't delete.
    struct Stuck(keys::Memory);

    impl Keyring for Stuck {
        fn get(&self, account: &str) -> Result<Option<String>, keys::Unavailable> {
            self.0.get(account)
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), keys::Unavailable> {
            self.0.set(account, secret)
        }
        fn delete(&self, _: &str) -> Result<(), keys::Unavailable> {
            Err(keys::Unavailable("locked".into()))
        }
    }

    #[test]
    fn a_cleared_key_the_keyring_wont_let_go_of_is_an_error_not_a_silent_comeback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let keyring = Stuck(keys::Memory::default());
        let mut config = Config::default();
        config.notes.api_key = "n".into();
        config.save_to(&path, &keyring).unwrap();
        config.notes.api_key.clear();
        let error = config.save_to(&path, &keyring).unwrap_err();
        assert!(format!("{error:#}").contains("couldn't be removed from the keyring"), "{error:#}");
        // Without any keyring there is nothing to remove, and clearing it works as before.
        let none = keys::Memory { unavailable: true, ..Default::default() };
        config.save_to(&path, &none).unwrap();
    }

    #[test]
    fn settings_changed_from_many_places_at_once_keep_every_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let keyring = keys::Memory::default();
        Config::default().save_to(&path, &keyring).unwrap();
        std::thread::scope(|scope| {
            for i in 0..16 {
                let (path, keyring) = (&path, &keyring);
                scope.spawn(move || {
                    Config::update_at(path, keyring, |config| {
                        config.stt.soniox.language_hints.push(format!("l{i}"));
                        Ok(())
                    })
                    .unwrap();
                });
            }
        });
        let read = Config::load_from(&path, |_| None, &keyring).unwrap();
        assert_eq!(read.stt.soniox.language_hints.len(), 16, "{:?}", read.stt.soniox.language_hints);
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(crate::fsx::TEMP_SUFFIX))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
