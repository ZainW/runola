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
    /// The first-run walkthrough was finished or skipped, so the window doesn't open it again.
    pub onboarded: bool,
    pub updates: Updates,
    pub playback: PlaybackConfig,
    /// Left out while all off, so an older Runola still reads the file.
    #[serde(skip_serializing_if = "Experimental::is_off")]
    pub experimental: Experimental,
}

/// Features still being worked out, each off until turned on in Settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Experimental {
    /// Tick off action items in a meeting's notes, and see every open one on the Action items
    /// page and each person's page.
    pub action_items: bool,
    /// The People pages: everyone named in your meetings, and each one's meetings.
    pub people: bool,
    /// Mark misspelt words in the notepad during a call, as the system's dictionaries (hunspell
    /// on Linux, the Mac's checker) know them. Which language follows the system's.
    pub spellcheck: bool,
}

impl Experimental {
    fn is_off(&self) -> bool {
        *self == Experimental::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlaybackConfig {
    /// How fast recordings play, 1.0 being as recorded.
    pub speed: f32,
}

impl Default for PlaybackConfig {
    fn default() -> Self {
        PlaybackConfig { speed: 1.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    /// Look for a new version every few hours and download it, to be put in place on a
    /// restart. Only release builds update.
    pub automatic: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Updates { automatic: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CaptureConfig {
    /// The id of the microphone to record from. Unset means the system's default.
    pub microphone: Option<String>,
    /// Offer to record when a meeting app starts using the microphone.
    pub offer_to_record: bool,
    /// How long a meeting keeps its audio once it is written up. Its transcript and notes
    /// stay either way.
    pub keep_audio: crate::retention::KeepAudio,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        CaptureConfig { microphone: None, offer_to_record: true, keep_audio: crate::retention::KeepAudio::Forever }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttEngine {
    /// Cloud: audio is uploaded to Soniox and deleted after transcription.
    Soniox,
    /// On this machine, with the model in `[stt.local]` and Sortformer. Nothing is uploaded.
    #[default]
    Local,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stt {
    pub engine: SttEngine,
    pub local: LocalConfig,
    pub soniox: SonioxConfig,
}

/// The model that hears the words when transcribing on this machine. Either way Sortformer
/// tells the voices apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalModel {
    /// NVIDIA Parakeet TDT 0.6b v3: fast, 25 European languages, found by itself.
    #[default]
    Parakeet,
    /// Cohere Transcribe 2: the most accurate, and the slowest. 14 languages. Until 0.4.0 this
    /// was Cohere Transcribe 03-2026, so a config that chose that one now gets this.
    Cohere,
    /// Cohere Transcribe 2 Nano: the same 14 languages, small and fast.
    CohereNano,
}

impl LocalModel {
    pub const ALL: [LocalModel; 3] = [LocalModel::Parakeet, LocalModel::CohereNano, LocalModel::Cohere];

    pub fn name(self) -> &'static str {
        match self {
            LocalModel::Parakeet => "Parakeet",
            LocalModel::Cohere => "Cohere Transcribe 2",
            LocalModel::CohereNano => "Cohere Transcribe 2 Nano",
        }
    }

    /// Roughly what its first use downloads, the speaker model included.
    pub fn download_size(self) -> &'static str {
        match self {
            LocalModel::Parakeet => "880 MB",
            LocalModel::Cohere => "2.5 GB",
            LocalModel::CohereNano => "670 MB",
        }
    }

    /// One line on what choosing it means.
    pub fn about(self) -> &'static str {
        match self {
            LocalModel::Parakeet => {
                "Fast, even on an ordinary laptop. 25 European languages, recognised by itself, with each word timed."
            }
            LocalModel::Cohere => {
                "The most accurate, and several times slower: best with a recent Mac or a strong processor. 14 languages, including Arabic, Chinese, Japanese and Korean."
            }
            LocalModel::CohereNano => {
                "Small and fast, and nearly as accurate as Transcribe 2. The same 14 languages, including Arabic, Chinese, Japanese and Korean."
            }
        }
    }

    /// Whether it takes a language, and so shows a choice of one. Each also finds it by itself.
    pub fn takes_language(self) -> bool {
        self != LocalModel::Parakeet
    }
}

/// What `[stt.local] language` holds when the model is to find the language itself.
pub const AUTO_LANGUAGE: &str = "auto";

/// The languages Cohere Transcribe takes, as (ISO code, name).
pub const COHERE_LANGUAGES: [(&str, &str); 14] = [
    ("en", "English"),
    ("ar", "Arabic"),
    ("zh", "Chinese"),
    ("nl", "Dutch"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("es", "Spanish"),
    ("vi", "Vietnamese"),
];

/// What the language can be set to, as (value, name): finding it, then each language.
pub fn language_choices() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once((AUTO_LANGUAGE, "Detect automatically")).chain(COHERE_LANGUAGES)
}

/// The name of a language Cohere Transcribe takes, "Detect automatically", or the code itself.
pub fn language_name(code: &str) -> &str {
    language_choices().find(|(c, _)| *c == code).map_or(code, |(_, name)| name)
}

/// Where meetings go unless you say otherwise: `Runola` in the documents folder, or in the home
/// folder where the system names none.
pub fn default_library_dir() -> Result<PathBuf> {
    let documents = dirs::document_dir().or_else(dirs::home_dir).context("could not find a home folder")?;
    Ok(documents.join("Runola"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocalConfig {
    pub model: LocalModel,
    /// What meetings are spoken in, as an ISO code, for a Cohere model; or `auto` for it to
    /// find out. Parakeet always finds it by itself and ignores this.
    pub language: String,
    /// Show a rough transcript while the call is on, heard by Parakeet on this computer. It is
    /// only shown, never kept: the notes come from the full transcript after the call.
    pub live: bool,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self { model: LocalModel::default(), language: AUTO_LANGUAGE.to_owned(), live: false }
    }
}

impl LocalConfig {
    /// The language to tell the model: the one chosen, if the model takes it; otherwise `None`,
    /// and the model finds it by itself.
    pub fn language_hint(&self) -> Option<&str> {
        let chosen = self.language.trim();
        (self.model.takes_language() && COHERE_LANGUAGES.iter().any(|(code, _)| *code == chosen)).then_some(chosen)
    }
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
    /// A plan you pay for, such as ChatGPT or Cursor, through its own app: `plan` and
    /// `plan_model`.
    Plan,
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
    /// The plan whose app writes the notes: `chatgpt`, `claude`, `cursor` or `copilot`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan: String,
    /// The model that plan's app is told to use. Empty means its own default.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub plan_model: String,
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
            plan: String::new(),
            plan_model: String::new(),
            template: notes::templates::GENERAL.to_owned(),
        }
    }
}

/// For each of [`Secret::ALL`], whether the keyring was seen to hold it.
type InKeyring = [bool; 2];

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
        let mut config = Self::read_file(path)?;
        // Keys still in the file (from before Runola used the keyring) are moved into it, with
        // the file read again under the settings lock: a key saved meanwhile is never
        // overwritten by the older one read here.
        if Secret::ALL.iter().any(|secret| !key_field(&config, *secret).is_empty()) {
            config = Self::move_keys_to_keyring(path, keyring)?;
        }
        Self::fill_from_keyring(&mut config, path, keyring);
        let set = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        for secret in Secret::ALL {
            if let Some(key) = secret.env_names().iter().find_map(|name| set(name)) {
                *key_field_mut(&mut config, secret) = key;
            }
        }
        Ok(config.with_library(env("RUNOLA_LIBRARY")))
    }

    fn with_library(mut self, dir: Option<String>) -> Self {
        if let Some(dir) = dir.filter(|v| !v.trim().is_empty()) {
            self.library = Some(dir.into());
        }
        self
    }

    /// Open the right library without asking the keyring or waiting for a settings writer.
    pub fn for_launch() -> Result<Self> {
        Ok(Self::peek()?.with_library(std::env::var("RUNOLA_LIBRARY").ok()))
    }

    /// Keys missing from the file, from the keyring.
    fn fill_from_keyring(config: &mut Config, path: &Path, keyring: &dyn Keyring) {
        for secret in Secret::ALL {
            let field = key_field_mut(config, secret);
            if field.is_empty()
                && let Ok(Some(key)) = keyring.get(&keys::account(secret, path))
            {
                *field = key;
            }
        }
    }

    /// Moves the keys in the settings file into the keyring and out of the file, holding the
    /// lock every writer holds from reading the file to writing it back, so it can't take
    /// turns with [`Config::update`] or a save. Gives the settings as read, keys included.
    /// Where the lock can't be had (a folder that can't be written), nothing moves this time.
    fn move_keys_to_keyring(path: &Path, keyring: &dyn Keyring) -> Result<Config> {
        let _held = match Self::hold(path) {
            Ok(held) => held,
            Err(e) => {
                log::warn!("The keys in {} stay there for now: {e:#}", path.display());
                return Self::read_file(path);
            }
        };
        let config = Self::read_file(path)?;
        let mut file = config.clone();
        let mut moved = false;
        for secret in Secret::ALL {
            let in_file = key_field(&config, secret);
            if in_file.is_empty() {
                continue;
            }
            match keyring.set(&keys::account(secret, path), in_file) {
                Ok(()) => {
                    key_field_mut(&mut file, secret).clear();
                    moved = true;
                }
                Err(why) => keys::warn_no_keyring(&why),
            }
        }
        if moved && let Err(e) = file.write(path) {
            log::warn!("Couldn't take the keys out of {}, which now copies the keyring: {e:#}", path.display());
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

    /// The lock every writer of the settings file holds while it reads and writes it.
    fn hold(path: &Path) -> Result<crate::fsx::Lock> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        crate::fsx::Lock::wait(&path.with_file_name(format!(".{name}.lock")))
    }

    /// The settings file alone, without the keyring or the environment: cheap enough to read
    /// each time a setting is about to matter, so a change made anywhere counts at once.
    pub fn peek() -> Result<Self> {
        Self::read_file(&Self::path()?)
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

    /// Removes a saved key. An inaccessible keyring cannot confirm removal; explicitly
    /// disabling it limits this operation to the settings file.
    pub fn clear_key(secret: Secret) -> Result<()> {
        Self::clear_key_at(&Self::path()?, keys::system(), secret)
    }

    fn clear_key_at(path: &Path, keyring: &dyn Keyring, secret: Secret) -> Result<()> {
        let _held = Self::hold(path)?;
        let mut file = Self::read_file(path)?;
        if !keyring.is_off() {
            let account = keys::account(secret, path);
            if let Err(why) = keyring.delete(&account) {
                match keyring.get(&account) {
                    Ok(None) => {}
                    Ok(Some(left)) if left.is_empty() => {}
                    _ => bail!(
                        "the {} key couldn't be confirmed removed from the keyring: {}. Unlock the keyring and try again; RUNOLA_KEYRING=off clears only the settings file.",
                        secret.name(),
                        why.0
                    ),
                }
            }
        }
        key_field_mut(&mut file, secret).clear();
        file.write(path)
    }

    fn update_at(path: &Path, keyring: &dyn Keyring, change: impl FnOnce(&mut Config) -> Result<()>) -> Result<Config> {
        let _held = Self::hold(path)?;
        let (mut config, in_keyring) = Self::load_from_held(path, keyring)?;
        change(&mut config)?;
        config.save_held(path, keyring, in_keyring)?;
        Ok(config)
    }

    /// [`Self::load_from`] without the environment, by a caller holding the lock: keys are
    /// filled in from the keyring, and none is moved. Also says which keys the keyring was
    /// seen to hold.
    fn load_from_held(path: &Path, keyring: &dyn Keyring) -> Result<(Config, InKeyring)> {
        let file = Self::read_file(path)?;
        let mut config = file.clone();
        Self::fill_from_keyring(&mut config, path, keyring);
        let in_keyring = Secret::ALL.map(|s| key_field(&file, s).is_empty() && !key_field(&config, s).is_empty());
        Ok((config, in_keyring))
    }

    fn save_to(&self, path: &Path, keyring: &dyn Keyring) -> Result<()> {
        let _held = Self::hold(path)?;
        let (_, in_keyring) = Self::load_from_held(path, keyring)?;
        self.save_held(path, keyring, in_keyring)
    }

    /// Writes the settings, the keys to the keyring where there is one and to the private file
    /// where there isn't. A key cleared here is removed from the keyring; if it can't be, that
    /// is an error, since it would otherwise come back the next time the settings are read.
    ///
    /// `in_keyring` is which keys the keyring was seen to hold just before, under the same
    /// lock. A keyring that fails to delete one and then can't be read is in an unknown state:
    /// that is an error for a key it was seen to hold, since it may well still be there. One
    /// that couldn't be read at all, before or now, had nothing Runola could read back either,
    /// so it is taken as no keyring, as a computer without one always is.
    fn save_held(&self, path: &Path, keyring: &dyn Keyring, in_keyring: InKeyring) -> Result<()> {
        let mut file = self.clone();
        for (n, secret) in Secret::ALL.into_iter().enumerate() {
            let account = keys::account(secret, path);
            let key = key_field(self, secret);
            if key.is_empty() {
                if let Err(why) = keyring.delete(&account) {
                    match keyring.get(&account) {
                        Ok(Some(left)) if !left.is_empty() => {
                            bail!("the {} key couldn't be removed from the keyring: {}", secret.name(), why.0)
                        }
                        Ok(_) => {}
                        Err(unknown) if in_keyring[n] && !keyring.is_off() => bail!(
                            "the {} key couldn't be removed from the keyring ({}), and the keyring can't now be read to tell whether it is still there ({}). Unlock the keyring and try again.",
                            secret.name(),
                            why.0,
                            unknown.0
                        ),
                        Err(_) => {}
                    }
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
        match &self.library {
            Some(dir) => Ok(dir.clone()),
            None => default_library_dir(),
        }
    }

    /// The engine meetings are transcribed with: Soniox only once it is both chosen and given
    /// a key, else this computer. Settings written before this computer was the default say
    /// Soniox without anyone choosing it.
    pub fn stt_engine(&self) -> SttEngine {
        match self.stt.engine {
            SttEngine::Soniox if !self.stt.soniox.api_key.trim().is_empty() => SttEngine::Soniox,
            _ => SttEngine::Local,
        }
    }

    /// Whether to show a rough transcript during calls: turned on, and transcribing on this
    /// computer. Audio is never streamed to Soniox.
    pub fn live_transcript(&self) -> bool {
        self.stt.local.live && self.stt_engine() == SttEngine::Local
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
            NotesProvider::Plan => self.plan_writer()?,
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

    fn plan_writer(&self) -> Result<Writer> {
        let plan = notes::plans::Plan::from_id(&self.notes.plan).with_context(|| {
            format!("\"{}\" isn't a plan Runola knows. Choose one in Settings → Notes.", self.notes.plan)
        })?;
        let found = notes::plans::find(plan).with_context(|| {
            format!(
                "{} isn't installed, and it's how Runola uses your {} plan. Install it ({}), sign in, then write the notes again.",
                plan.app(),
                plan.name(),
                plan.install()
            )
        })?;
        if found.signed_in == Some(false) {
            bail!(
                "{} isn't signed in to your {} plan. Run `{}` in a terminal, then write the notes again.",
                plan.app(),
                plan.name(),
                plan.sign_in()
            );
        }
        let model = self.notes.plan_model.trim();
        Ok(Writer::plan(&found, (!model.is_empty()).then_some(model)))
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    #[test]
    fn spellcheck_in_the_notepad_is_off_until_turned_on_and_is_kept_once_it_is() {
        assert!(!load(None, &[]).unwrap().experimental.spellcheck);
        assert!(!load(Some("[experimental]\npeople = true\n"), &[]).unwrap().experimental.spellcheck);
        let on = load(Some("[experimental]\nspellcheck = true\n"), &[]).unwrap();
        assert!(on.experimental.spellcheck);
        let text = toml::to_string(&on).unwrap();
        assert!(text.contains("spellcheck = true"), "{text}");
        assert!(!toml::to_string(&Config::default()).unwrap().contains("spellcheck"));
    }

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
        assert_eq!(config.stt.engine, SttEngine::Local);
        assert_eq!(config.stt_engine(), SttEngine::Local);
        assert_eq!(config.stt.soniox.model, "stt-async-v6");
        assert_eq!(config.notes.base_url, notes::ZEN_BASE_URL);
        assert!(config.soniox().is_err(), "no key yet");
        assert_eq!(config.stt.local.model, LocalModel::Parakeet);
        assert_eq!(config.stt.local.language_hint(), None, "Parakeet finds the language itself");
        assert!(!config.onboarded);
        assert!(config.capture.offer_to_record, "calls are offered, as before there was a choice");
        assert_eq!(config.capture.keep_audio, crate::retention::KeepAudio::Forever);
    }

    #[test]
    fn recording_settings_read_back() {
        let config = load(Some("[capture]\noffer_to_record = false\nkeep_audio = \"30d\"\n"), &[]).unwrap();
        assert!(!config.capture.offer_to_record);
        assert_eq!(config.capture.keep_audio, crate::retention::KeepAudio::Days30);
        let written = toml::to_string(&config).unwrap();
        assert!(written.contains("keep_audio = \"30d\""), "{written}");
        assert!(load(Some("[capture]\nkeep_audio = \"12d\"\n"), &[]).is_err(), "only the periods offered");
    }

    #[test]
    fn cohere_is_told_a_language_it_takes_and_otherwise_finds_it() {
        let chosen = load(Some("[stt.local]\nmodel = \"cohere\"\nlanguage = \"ja\"\n"), &[]).unwrap();
        assert_eq!(chosen.stt.local.model, LocalModel::Cohere, "who chose 03-2026 gets Transcribe 2");
        assert_eq!(chosen.stt.local.language_hint(), Some("ja"));
        let nano = load(Some("[stt.local]\nmodel = \"cohere_nano\"\nlanguage = \"ko\"\n"), &[]).unwrap();
        assert_eq!((nano.stt.local.model, nano.stt.local.language_hint()), (LocalModel::CohereNano, Some("ko")));
        for found in ["[stt.local]\nmodel = \"cohere\"\n", "[stt.local]\nmodel = \"cohere\"\nlanguage = \"tlh\"\n"] {
            assert_eq!(load(Some(found), &[]).unwrap().stt.local.language_hint(), None, "{found}");
        }
        let parakeet = load(Some("[stt.local]\nlanguage = \"ja\"\n"), &[]).unwrap();
        assert_eq!(parakeet.stt.local.language_hint(), None, "Parakeet is never told");
    }

    #[test]
    fn the_rough_transcript_is_off_unless_turned_on_and_never_with_soniox() {
        assert!(!load(None, &[]).unwrap().live_transcript(), "off to begin with");
        assert!(load(Some("[stt.local]\nlive = true\n"), &[]).unwrap().live_transcript());
        let soniox = "[stt]\nengine = \"soniox\"\n[stt.local]\nlive = true\n[stt.soniox]\napi_key = \"k\"\n";
        assert!(!load(Some(soniox), &[]).unwrap().live_transcript(), "audio is never streamed to Soniox");
    }

    #[test]
    fn soniox_is_used_only_once_it_is_chosen_and_has_a_key() {
        let chosen = "[stt]\nengine = \"soniox\"\n";
        assert_eq!(load(Some(chosen), &[]).unwrap().stt_engine(), SttEngine::Local, "no key yet");
        assert_eq!(load(Some(chosen), &[("SONIOX_API_KEY", "k")]).unwrap().stt_engine(), SttEngine::Soniox);
        assert_eq!(load(None, &[("SONIOX_API_KEY", "k")]).unwrap().stt_engine(), SttEngine::Local, "not chosen");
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

    /// A keyring that stops in `set` of one value until told to go on, saying when it got there,
    /// and checks that the settings lock is held meanwhile.
    struct Paused {
        inner: keys::Memory,
        value: String,
        lock: PathBuf,
        reached: std::sync::mpsc::Sender<bool>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    use std::sync::Mutex;

    impl Keyring for Paused {
        fn get(&self, account: &str) -> Result<Option<String>, keys::Unavailable> {
            self.inner.get(account)
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), keys::Unavailable> {
            if secret == self.value {
                let held = crate::fsx::Lock::try_now(&self.lock).unwrap().is_none();
                self.reached.send(held).unwrap();
                self.go.lock().unwrap().recv().unwrap();
            }
            self.inner.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), keys::Unavailable> {
            self.inner.delete(account)
        }
    }

    #[test]
    fn a_key_saved_while_an_old_one_is_moved_is_never_overwritten_by_it() {
        // The review's interleaving: one Runola reads a key left in the file and starts moving
        // it; another saves a new key meanwhile. The new one must be what stays.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[notes]\napi_key = \"old\"\nmodel = \"m\"\n").unwrap();
        let (reached, at_set) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel();
        let keyring = Paused {
            inner: keys::Memory::default(),
            value: "old".into(),
            lock: path.with_file_name(".config.toml.lock"),
            reached,
            go: Mutex::new(wait),
        };
        std::thread::scope(|scope| {
            let mover = scope.spawn(|| Config::load_from(&path, |_| None, &keyring).unwrap());
            assert!(at_set.recv().unwrap(), "the old key is put in the keyring with the settings locked");
            let (done, finished) = std::sync::mpsc::channel();
            let (path, keyring) = (&path, &keyring);
            let saver = scope.spawn(move || {
                Config::update_at(path, keyring, |config| {
                    config.notes.api_key = "new".into();
                    Ok(())
                })
                .unwrap();
                done.send(()).unwrap();
            });
            assert!(
                finished.recv_timeout(Duration::from_millis(300)).is_err(),
                "the update waits for the move instead of going between its read and its write"
            );
            go.send(()).unwrap();
            assert_eq!(mover.join().unwrap().notes.api_key, "old");
            saver.join().unwrap();
        });
        let account = keys::account(Secret::Notes, &path);
        assert_eq!(keyring.inner.get(&account).unwrap().as_deref(), Some("new"));
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("old") && !file.contains("new") && file.contains("model = \"m\""), "{file}");
        assert_eq!(Config::load_from(&path, |_| None, &keyring.inner).unwrap().notes.api_key, "new");
    }

    #[test]
    fn a_key_moved_after_an_update_changed_the_file_moves_what_is_there_now() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[notes]\napi_key = \"newer\"\nmodel = \"edited elsewhere\"\n").unwrap();
        let keyring = keys::Memory::default();
        let config = Config::move_keys_to_keyring(&path, &keyring).unwrap();
        assert_eq!(config.notes.api_key, "newer");
        assert_eq!(keyring.get(&keys::account(Secret::Notes, &path)).unwrap().as_deref(), Some("newer"));
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("newer") && file.contains("edited elsewhere"), "{file}");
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
        config.save_to(&path, &keys::NoKeyring).unwrap();
        let none = keys::Memory { unavailable: true, ..Default::default() };
        config.save_to(&path, &none).unwrap();
    }

    #[test]
    fn a_cleared_key_in_a_keyring_that_cant_be_reached_is_not_said_to_be_gone() {
        // A keyring that held the key, then locked: it can neither delete it nor say whether
        // it is there, so the save says so instead of claiming it worked.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let keyring = Locking { inner: keys::Memory::default(), locked: AtomicBool::new(false) };
        keyring.inner.set(&keys::account(Secret::Notes, &path), "n").unwrap();
        let error = Config::update_at(&path, &keyring, |config| {
            assert_eq!(config.notes.api_key, "n");
            config.notes.api_key.clear();
            keyring.locked.store(true, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
        assert!(format!("{error:#}").contains("can't now be read to tell"), "{error:#}");
        assert!(!path.exists(), "nothing is saved as though it were");
        // Unlocked, it goes.
        keyring.locked.store(false, Ordering::SeqCst);
        Config::update_at(&path, &keyring, |config| {
            config.notes.api_key.clear();
            Ok(())
        })
        .unwrap();
        assert_eq!(keyring.inner.get(&keys::account(Secret::Notes, &path)).unwrap(), None);
        // A keyring that can't be reached at all, a computer without one, still saves.
        let none = keys::Memory { unavailable: true, ..Default::default() };
        Config::update_at(&path, &none, |config| {
            config.notes.model = "m".into();
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn explicit_clear_requires_confirmation_even_if_the_keyring_was_already_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "[notes]\napi_key = \"file-key\"\nmodel = \"kept\"\n[stt.soniox]\napi_key = \"other-key\"\n";
        std::fs::write(&path, original).unwrap();
        let keyring = Locking { inner: keys::Memory::default(), locked: AtomicBool::new(true) };
        let account = keys::account(Secret::Notes, &path);
        keyring.inner.set(&account, "keyring-key").unwrap();

        let error = Config::clear_key_at(&path, &keyring, Secret::Notes).unwrap_err();
        assert!(format!("{error:#}").contains("couldn't be confirmed removed"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert_eq!(keyring.inner.get(&account).unwrap().as_deref(), Some("keyring-key"));

        keyring.locked.store(false, Ordering::SeqCst);
        Config::clear_key_at(&path, &keyring, Secret::Notes).unwrap();
        let file = Config::read_file(&path).unwrap();
        assert!(file.notes.api_key.is_empty());
        assert_eq!(file.notes.model, "kept");
        assert_eq!(file.stt.soniox.api_key, "other-key");
        assert_eq!(keyring.inner.get(&account).unwrap(), None);

        Config::clear_key_at(&path, &keys::NoKeyring, Secret::Soniox).unwrap();
        assert!(Config::read_file(&path).unwrap().stt.soniox.api_key.is_empty());
        Config::clear_key_at(&path, &keyring, Secret::Notes).unwrap();
    }

    /// A keyring that can be locked: then nothing can be read, set or deleted.
    struct Locking {
        inner: keys::Memory,
        locked: AtomicBool,
    }

    impl Locking {
        fn check(&self) -> Result<(), keys::Unavailable> {
            if self.locked.load(Ordering::SeqCst) { Err(keys::Unavailable("locked".into())) } else { Ok(()) }
        }
    }

    impl Keyring for Locking {
        fn get(&self, account: &str) -> Result<Option<String>, keys::Unavailable> {
            self.check()?;
            self.inner.get(account)
        }
        fn set(&self, account: &str, secret: &str) -> Result<(), keys::Unavailable> {
            self.check()?;
            self.inner.set(account, secret)
        }
        fn delete(&self, account: &str) -> Result<(), keys::Unavailable> {
            self.check()?;
            self.inner.delete(account)
        }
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

    #[test]
    fn a_saved_config_reads_back() {
        let mut config = Config { onboarded: true, ..Config::default() };
        config.updates.automatic = false;
        config.stt.local.model = LocalModel::Cohere;
        config.stt.local.language = "ja".into();
        let text = toml::to_string_pretty(&config).expect("writes");
        let back: Config = toml::from_str(&text).expect("reads");
        assert!(back.onboarded);
        assert!(!back.updates.automatic);
        assert_eq!(back.stt.local.model, LocalModel::Cohere);
        assert_eq!(back.stt.local.language, "ja");
    }
}
