//! The places notes can be written: OpenAI-compatible endpoints, two of them model servers on
//! this computer (Ollama and LM Studio), and which of those are running now.

use std::time::Duration;

use serde_json::Value;
use ureq::Agent;

/// A known endpoint, or your own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Ollama,
    LmStudio,
    Zen,
    Go,
    Custom,
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::LmStudio, Preset::Ollama, Preset::Zen, Preset::Go, Preset::Custom];
    /// The model servers that run on this computer.
    pub const LOCAL: [Preset; 2] = [Preset::LmStudio, Preset::Ollama];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Ollama => "Ollama",
            Preset::LmStudio => "LM Studio",
            Preset::Zen => "OpenCode Zen",
            Preset::Go => "OpenCode Go",
            Preset::Custom => "Another endpoint",
        }
    }

    pub fn base_url(self) -> &'static str {
        match self {
            Preset::Ollama => "http://localhost:11434/v1",
            Preset::LmStudio => "http://localhost:1234/v1",
            Preset::Zen => super::ZEN_BASE_URL,
            Preset::Go => super::GO_BASE_URL,
            Preset::Custom => "",
        }
    }

    pub fn is_local(self) -> bool {
        Self::LOCAL.contains(&self)
    }

    /// The preset a base URL is, or `Custom`. `127.0.0.1` and `localhost` are the same place.
    pub fn of(base_url: &str) -> Preset {
        let normal = |url: &str| url.trim().trim_end_matches('/').replace("://127.0.0.1:", "://localhost:");
        let url = normal(base_url);
        [Preset::Ollama, Preset::LmStudio, Preset::Zen, Preset::Go]
            .into_iter()
            .find(|preset| normal(preset.base_url()) == url)
            .unwrap_or(Preset::Custom)
    }
}

/// Whether an endpoint is on this computer, so it needs no key and sends nothing away.
pub fn is_loopback(base_url: &str) -> bool {
    let Some(rest) = base_url.trim().strip_prefix("http://").or_else(|| base_url.trim().strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.rsplit_once(':').map_or(host, |(host, _)| host),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A model a server here offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModel {
    pub id: String,
    /// Tokens it reads at most, as the server is set up to run it, when the server says.
    pub context: Option<u64>,
}

/// A model server running on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub preset: Preset,
    pub base_url: String,
    pub models: Vec<LocalModel>,
}

impl Server {
    pub fn model(&self, id: &str) -> Option<&LocalModel> {
        self.models.iter().find(|m| m.id == id)
    }
}

fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        .proxy(None)
        .timeout_connect(Some(Duration::from_millis(500)))
        .timeout_global(Some(timeout))
        .build()
        .into()
}

fn get_json(agent: &Agent, url: &str) -> Option<Value> {
    let mut response = agent.get(url).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    response.body_mut().read_json().ok()
}

/// The server at a preset's address, if it answers `/v1/models` within a moment.
pub fn probe(preset: Preset) -> Option<Server> {
    probe_at(preset, preset.base_url())
}

pub fn probe_at(preset: Preset, base_url: &str) -> Option<Server> {
    let base = base_url.trim_end_matches('/');
    let agent = agent(Duration::from_millis(1500));
    let listed = get_json(&agent, &format!("{base}/models"))?;
    let mut models: Vec<LocalModel> = listed["data"]
        .as_array()?
        .iter()
        .filter_map(|m| m["id"].as_str())
        .map(|id| LocalModel { id: id.to_owned(), context: None })
        .collect();
    let root = base.strip_suffix("/v1").unwrap_or(base);
    match preset {
        Preset::LmStudio => lm_studio_details(&agent, root, &mut models),
        Preset::Ollama => {
            for model in &mut models {
                model.context = ollama_context(&agent, root, &model.id);
            }
        }
        _ => {}
    }
    Some(Server { preset, base_url: base.to_owned(), models })
}

/// LM Studio's own API says which models are for embedding only, and each one's context:
/// the length it is loaded with, else the most it can take.
fn lm_studio_details(agent: &Agent, root: &str, models: &mut Vec<LocalModel>) {
    let Some(details) = get_json(agent, &format!("{root}/api/v0/models")) else { return };
    let Some(details) = details["data"].as_array() else { return };
    models.retain(|m| {
        let kind = details.iter().find(|d| d["id"].as_str() == Some(&m.id)).and_then(|d| d["type"].as_str());
        kind != Some("embeddings")
    });
    for model in models {
        if let Some(d) = details.iter().find(|d| d["id"].as_str() == Some(&model.id)) {
            model.context = d["loaded_context_length"].as_u64().or_else(|| d["max_context_length"].as_u64());
        }
    }
}

/// The context a loaded Ollama model runs with, else what the model was trained for.
fn ollama_context(agent: &Agent, root: &str, model: &str) -> Option<u64> {
    let loaded = get_json(agent, &format!("{root}/api/ps")).and_then(|ps| {
        ps["models"]
            .as_array()?
            .iter()
            .find(|m| m["name"].as_str() == Some(model) || m["model"].as_str() == Some(model))?["context_length"]
            .as_u64()
    });
    if loaded.is_some() {
        return loaded;
    }
    let mut response = agent.post(format!("{root}/api/show")).send_json(serde_json::json!({"model": model})).ok()?;
    if response.status() != 200 {
        return None;
    }
    let show: Value = response.body_mut().read_json().ok()?;
    show["model_info"].as_object()?.iter().find(|(key, _)| key.ends_with(".context_length"))?.1.as_u64()
}

/// The context of a model at a local preset's address, when its server says.
pub fn context_of(base_url: &str, model: &str) -> Option<u64> {
    let preset = Preset::of(base_url);
    if !preset.is_local() {
        return None;
    }
    probe_at(preset, base_url)?.model(model)?.context
}

/// About how many tokens an hour of transcript takes.
pub const TOKENS_PER_MINUTE: u64 = 250;

/// When a model reads too little for a long meeting: about how many minutes of talk it reads
/// whole. Longer meetings are written in parts, which loses some detail.
pub fn too_small(context: u64) -> Option<u64> {
    (context < 24_000).then(|| context.saturating_sub(super::RESERVED_TOKENS) / TOKENS_PER_MINUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_known_by_their_address() {
        assert_eq!(Preset::of("http://localhost:11434/v1/"), Preset::Ollama);
        assert_eq!(Preset::of("http://127.0.0.1:1234/v1"), Preset::LmStudio);
        assert_eq!(Preset::of(super::super::ZEN_BASE_URL), Preset::Zen);
        assert_eq!(Preset::of("https://api.example.com/v1"), Preset::Custom);
    }

    #[test]
    fn loopback_is_this_computer_only() {
        for here in
            ["http://localhost:1234/v1", "http://127.0.0.1:8080", "http://[::1]:11434/v1", "https://127.0.0.2/v1"]
        {
            assert!(is_loopback(here), "{here}");
        }
        for away in ["https://opencode.ai/v1", "http://192.168.1.4:1234/v1", "http://localhost.example.com/v1", ""] {
            assert!(!is_loopback(away), "{away}");
        }
    }

    #[test]
    fn a_running_lm_studio_lists_its_chat_models_and_their_context() {
        use serde_json::json;
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", server.server_addr());
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let reply = match request.url() {
                    "/v1/models" => json!({"data": [{"id": "qwen3-8b"}, {"id": "gemma-4"}, {"id": "nomic-embed"}]}),
                    "/api/v0/models" => json!({"data": [
                        {"id": "qwen3-8b", "type": "llm", "state": "loaded", "max_context_length": 40960, "loaded_context_length": 4096},
                        {"id": "gemma-4", "type": "llm", "state": "not-loaded", "max_context_length": 131072},
                        {"id": "nomic-embed", "type": "embeddings", "max_context_length": 2048},
                    ]}),
                    _ => json!({}),
                };
                let _ = request.respond(tiny_http::Response::from_string(reply.to_string()));
            }
        });
        let found = probe_at(Preset::LmStudio, &base).unwrap();
        assert_eq!(
            found.models,
            [
                LocalModel { id: "qwen3-8b".into(), context: Some(4096) },
                LocalModel { id: "gemma-4".into(), context: Some(131_072) },
            ]
        );
        assert_eq!(too_small(4096), Some(4));
        assert_eq!(too_small(131_072), None);
        assert!(probe_at(Preset::LmStudio, "http://127.0.0.1:9/v1").is_none(), "nothing listens there");
    }
}
