//! The OpenCode already running on this computer, reached the way Anomaly's Hex reaches it:
//! nothing is started. Its owner-only registration names a loopback URL and a password,
//! `/api/info` confirms the registered process still answers, and the notes come from its
//! one-shot generate route. The password is never logged or shown.

use std::fmt;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use ureq::Agent;

use super::Failure;
use crate::jobs::Cancel;

const MAX_REGISTRATION_BYTES: u64 = 64 * 1024;
const MAX_REGISTRATIONS: usize = 16;
const INFO_TIMEOUT: Duration = Duration::from_secs(2);
const CATALOG_TIMEOUT: Duration = Duration::from_secs(10);
/// The generate route answers once the whole text is written.
const GENERATE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const GENERATE_ROUTES: [&str; 2] = ["/api/experimental/generate", "/api/generate"];

/// One running OpenCode service.
#[derive(Clone)]
pub struct Service {
    base: String,
    password: Option<String>,
    pub version: String,
}

impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Service").field("base", &self.base).field("version", &self.version).finish_non_exhaustive()
    }
}

/// Why no service was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    NotRunning,
    /// It answered without `/api/info`: an OpenCode from before version 2.
    Outdated,
}

impl Missing {
    pub fn message(self) -> &'static str {
        match self {
            Missing::NotRunning => "OpenCode isn't running on this computer",
            Missing::Outdated => "the OpenCode running here is too old; update it from https://opencode.ai",
        }
    }
}

/// A model OpenCode offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub provider: String,
    pub id: String,
    pub name: String,
    /// Tokens it reads at most, when OpenCode says.
    pub context: Option<u64>,
}

impl Model {
    /// `provider/id`, as settings keep it.
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider, self.id)
    }
}

/// The models a running OpenCode offers, and the one it uses unless told otherwise.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub default: Option<Model>,
    pub models: Vec<Model>,
}

impl Catalog {
    pub fn find(&self, key: &str) -> Option<&Model> {
        self.models.iter().chain(&self.default).find(|m| m.key() == key)
    }
}

/// `$XDG_STATE_HOME/opencode`, else `~/.local/state/opencode`, on every system.
pub fn state_dir() -> Option<PathBuf> {
    let root = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/state")))?;
    Some(root.join("opencode"))
}

/// The running service, or why there is none. Reads registrations and asks each one's
/// `/api/info`; starts nothing.
pub fn find() -> Result<Service, Missing> {
    state_dir().map_or(Err(Missing::NotRunning), |dir| find_in(&dir))
}

/// `service.json` first, then other channels' `service-<channel>.json`; the first that
/// answers wins.
pub fn find_in(state: &Path) -> Result<Service, Missing> {
    let mut others: Vec<PathBuf> = std::fs::read_dir(state)
        .map_err(|_| Missing::NotRunning)?
        .flatten()
        .take(512)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("service-") && name.ends_with(".json"))
        })
        .collect();
    others.sort();
    let mut missing = Missing::NotRunning;
    for registration in std::iter::once(state.join("service.json"))
        .chain(others)
        .take(MAX_REGISTRATIONS)
        .filter_map(|path| read_registration(&path))
    {
        match confirm(&registration) {
            Ok(service) => return Ok(service),
            Err(Missing::Outdated) => missing = Missing::Outdated,
            Err(Missing::NotRunning) => {}
        }
    }
    Err(missing)
}

#[derive(Deserialize)]
struct Registration {
    url: String,
    pid: u32,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    password: Option<String>,
}

fn read_registration(path: &Path) -> Option<Registration> {
    let file = open_private(path)?;
    let mut bytes = Vec::new();
    file.take(MAX_REGISTRATION_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_REGISTRATION_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// A regular file this user owns that no one else may read or write.
#[cfg(unix)]
fn open_private(path: &Path) -> Option<std::fs::File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let file =
        std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let metadata = file.metadata().ok()?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    (metadata.is_file() && metadata.uid() == me && metadata.permissions().mode() & 0o077 == 0).then_some(file)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> Option<std::fs::File> {
    let file = std::fs::File::open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// The service a registration names, when it is on loopback and the process answering
/// `/api/info` is the registered one.
fn confirm(registration: &Registration) -> Result<Service, Missing> {
    let address = loopback_address(&registration.url).ok_or(Missing::NotRunning)?;
    let service = Service {
        base: format!("http://{address}"),
        password: registration.password.clone().filter(|p| !p.is_empty()),
        version: registration.version.clone().unwrap_or_default(),
    };
    #[derive(Deserialize)]
    struct Info {
        pid: u32,
        #[serde(default)]
        version: String,
    }
    let (status, body) = service.get("/api/info", INFO_TIMEOUT).map_err(|_| Missing::NotRunning)?;
    match status {
        200 => {}
        404 => return Err(Missing::Outdated),
        _ => return Err(Missing::NotRunning),
    }
    let info: Info = serde_json::from_str(&body).map_err(|_| Missing::NotRunning)?;
    let same_version = registration.version.as_ref().is_none_or(|v| *v == info.version);
    if info.pid != registration.pid || !same_version {
        return Err(Missing::NotRunning);
    }
    Ok(Service { version: info.version, ..service })
}

/// A registered `http://` URL's loopback socket. `localhost`, `0.0.0.0` and `::` are reached
/// through loopback; anything else is refused.
pub fn loopback_address(url: &str) -> Option<SocketAddr> {
    let rest = url.strip_prefix("http://")?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '?', '#', '@']) {
        return None;
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']')?;
            (host, after.strip_prefix(':').map_or(Some(80), |p| p.parse().ok())?)
        }
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, 80),
        },
    };
    if port == 0 {
        return None;
    }
    let ip = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        match host.parse::<IpAddr>().ok()? {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip if ip.is_loopback() => ip,
            _ => return None,
        }
    };
    Some(SocketAddr::new(ip, port))
}

fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        // Loopback only: a proxy from the environment must not see the password.
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(timeout))
        .build()
        .into()
}

impl Service {
    fn authorization(&self) -> Option<String> {
        self.password.as_ref().map(|password| format!("Basic {}", base64(format!("opencode:{password}").as_bytes())))
    }

    fn get(&self, path: &str, timeout: Duration) -> Result<(u16, String), ureq::Error> {
        let mut request = agent(timeout).get(format!("{}{path}", self.base));
        if let Some(auth) = self.authorization() {
            request = request.header("Authorization", auth);
        }
        let mut response = request.call()?;
        let status = response.status().as_u16();
        Ok((status, response.body_mut().with_config().limit(16 << 20).read_to_string().unwrap_or_default()))
    }

    /// The models it offers, by `/api/model` and `/api/model/default`.
    pub fn catalog(&self) -> Result<Catalog> {
        #[derive(Deserialize)]
        struct List {
            data: Vec<Value>,
        }
        #[derive(Deserialize)]
        struct Default {
            data: Option<Value>,
        }
        let read = |path: &str| -> Result<String> {
            let (status, body) =
                self.get(path, CATALOG_TIMEOUT).map_err(|e| anyhow!("asking OpenCode for {path}: {e}"))?;
            if status != 200 {
                bail!(
                    "OpenCode answered {path} with HTTP {status}{}",
                    tagged(&body).map(|m| format!(": {m}")).unwrap_or_default()
                );
            }
            Ok(body)
        };
        let list: List = serde_json::from_str(&read("/api/model")?).context("reading OpenCode's models")?;
        let default = read("/api/model/default")
            .ok()
            .and_then(|body| serde_json::from_str::<Default>(&body).ok())
            .and_then(|d| d.data)
            .and_then(|m| model(&m));
        let mut models: Vec<Model> = Vec::new();
        for m in list.data.iter().filter_map(model) {
            if !models.iter().any(|known| known.key() == m.key()) {
                models.push(m);
            }
        }
        Ok(Catalog { default, models })
    }

    /// One prompt in, the text out. `model` is `(provider, id)`, or `None` for OpenCode's own
    /// default.
    pub(crate) fn generate(
        &self,
        prompt: &str,
        model: Option<(&str, &str)>,
        cancel: &Cancel,
    ) -> Result<String, Failure> {
        let mut body = json!({"prompt": prompt});
        if let Some((provider, id)) = model {
            body["model"] = json!({"providerID": provider, "id": id});
        }
        let agent = agent(GENERATE_TIMEOUT);
        let abort = agent.clone();
        let _interrupt = cancel.on_cancel(move || abort.shutdown()).map_err(Failure::Fatal)?;
        let mut last = None;
        for route in GENERATE_ROUTES {
            let mut request = agent.post(format!("{}{route}", self.base));
            if let Some(auth) = self.authorization() {
                request = request.header("Authorization", auth);
            }
            let mut response = match request.send_json(&body) {
                Ok(response) => response,
                Err(ureq::Error::Timeout(_)) => {
                    return Err(Failure::Fatal(anyhow!("OpenCode took more than 15 minutes to answer")));
                }
                Err(e) => return Err(Failure::Retry { why: format!("reaching OpenCode: {e}"), wait: None }),
            };
            let status = response.status().as_u16();
            let text = response.body_mut().with_config().limit(16 << 20).read_to_string().unwrap_or_default();
            // A 404 is a missing route only when it isn't OpenCode's own tagged error.
            if status == 404 && tagged(&text).is_none() {
                last = Some(status);
                continue;
            }
            return answer(status, &text);
        }
        Err(Failure::Fatal(anyhow!("OpenCode has no generate route (HTTP {})", last.unwrap_or(404))))
    }
}

/// The text from a generate answer, or what went wrong and whether to try again.
fn answer(status: u16, body: &str) -> Result<String, Failure> {
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if let Some(message) = tagged(body) {
        let code = value["status"].as_u64().map_or(status, |s| s as u16);
        let reason = value["reason"].as_str().unwrap_or_default();
        let wait = value["retryAfterMs"].as_u64().map(Duration::from_millis);
        let why = format!("OpenCode: {message}");
        if code == 429 || code >= 500 || reason == "rate_limit" || message.starts_with("Model unavailable") {
            return Err(Failure::Retry { why, wait });
        }
        if super::context_overflow(&message) {
            return Err(Failure::TooLong(why));
        }
        return Err(Failure::Fatal(anyhow!(why)));
    }
    if status == 429 || status >= 500 {
        return Err(Failure::Retry { why: format!("OpenCode answered HTTP {status}"), wait: None });
    }
    if status != 200 {
        let detail: String = body.chars().take(300).collect();
        return Err(Failure::Fatal(anyhow!("OpenCode answered HTTP {status} {detail}")));
    }
    match value["data"]["text"].as_str() {
        Some(text) => Ok(text.to_owned()),
        None => Err(Failure::Fatal(anyhow!("OpenCode's answer had no text"))),
    }
}

/// The message of an OpenCode error: `{"_tag": "…", "message": "…"}`.
fn tagged(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    value.get("_tag")?;
    value.get("message")?.as_str().map(str::to_owned)
}

/// A catalog entry worth offering: enabled, and writing text.
fn model(value: &Value) -> Option<Model> {
    if value["enabled"].as_bool() == Some(false) {
        return None;
    }
    if let Some(output) = value["capabilities"]["output"].as_array()
        && !output.iter().any(|o| o.as_str() == Some("text"))
    {
        return None;
    }
    let id = value["id"].as_str()?.to_owned();
    Some(Model {
        provider: value["providerID"].as_str()?.to_owned(),
        name: value["name"].as_str().unwrap_or(&id).to_owned(),
        context: value["limit"]["context"].as_u64().filter(|c| *c > 0),
        id,
    })
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc;

    pub(crate) const PASSWORD: &str = "s3cret-pass";

    /// A stand-in OpenCode: answers `/api/info` with `pid`, and anything else from `routes`.
    /// Hands back each request as (method url, authorization, body).
    pub(crate) fn stand_in(
        pid: u32,
        routes: Vec<(&'static str, u16, Value)>,
    ) -> (String, mpsc::Receiver<(String, String, String)>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut routes = routes;
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let line = format!("{} {}", request.method(), request.url());
                let auth = request
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Authorization"))
                    .map(|h| h.value.to_string())
                    .unwrap_or_default();
                let (code, reply) = if line == "GET /api/info" {
                    (200, json!({"version": "2.2.5", "pid": pid}))
                } else if let Some(at) = routes.iter().position(|(route, _, _)| *route == line) {
                    let (_, code, reply) = routes.remove(at);
                    (code, reply)
                } else {
                    (404, json!("Not Found"))
                };
                let _ = tx.send((line, auth, body));
                let _ = request.respond(tiny_http::Response::from_string(reply.to_string()).with_status_code(code));
            }
        });
        (url, rx)
    }

    /// A registration in a fresh state folder, private unless `mode` says otherwise.
    pub(crate) fn register(url: &str, pid: u32, mode: u32) -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("service.json");
        let registration = json!({"id": "x", "version": "2.2.5", "url": url, "pid": pid, "password": PASSWORD});
        std::fs::write(&path, registration.to_string()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        dir
    }

    #[test]
    fn a_private_registration_whose_process_answers_is_found() {
        let (url, sent) = stand_in(4242, vec![]);
        let state = register(&url, 4242, 0o600);
        let service = find_in(state.path()).unwrap();
        assert_eq!(service.version, "2.2.5");
        let (line, auth, _) = sent.recv().unwrap();
        assert_eq!(line, "GET /api/info");
        assert_eq!(auth, format!("Basic {}", base64(format!("opencode:{PASSWORD}").as_bytes())));
        assert!(!format!("{service:?}").contains(PASSWORD), "the password stays out of logs");
    }

    #[test]
    fn a_registration_others_can_read_is_ignored() {
        let (url, _) = stand_in(1, vec![]);
        for mode in [0o644, 0o640, 0o604, 0o660] {
            let state = register(&url, 1, mode);
            assert_eq!(find_in(state.path()).unwrap_err(), Missing::NotRunning, "mode {mode:o}");
        }
    }

    #[test]
    fn a_stale_registration_is_not_running() {
        let (url, _) = stand_in(1111, vec![]);
        let state = register(&url, 2222, 0o600);
        assert_eq!(find_in(state.path()).unwrap_err(), Missing::NotRunning);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(find_in(empty.path()).unwrap_err(), Missing::NotRunning);
    }

    #[test]
    fn only_loopback_http_is_reached() {
        assert_eq!(loopback_address("http://127.0.0.1:4096"), Some("127.0.0.1:4096".parse().unwrap()));
        assert_eq!(loopback_address("http://localhost:4096/"), Some("127.0.0.1:4096".parse().unwrap()));
        assert_eq!(loopback_address("http://0.0.0.0:4096"), Some("127.0.0.1:4096".parse().unwrap()));
        assert_eq!(loopback_address("http://[::1]:4096"), Some("[::1]:4096".parse().unwrap()));
        for refused in [
            "https://127.0.0.1:4096",
            "http://192.168.1.2:4096",
            "http://example.com:4096",
            "http://user@127.0.0.1:4096",
            "http://127.0.0.1:4096/api",
            "http://127.0.0.1:0",
        ] {
            assert_eq!(loopback_address(refused), None, "{refused}");
        }
        let state = register("http://10.0.0.5:4096", 1, 0o600);
        assert_eq!(find_in(state.path()).unwrap_err(), Missing::NotRunning);
    }

    #[test]
    fn the_catalog_lists_text_models_with_their_context() {
        let model = |provider: &str, id: &str, output: &str, enabled: bool| {
            json!({"id": id, "providerID": provider, "name": id.to_uppercase(), "enabled": enabled, "status": "active",
                   "capabilities": {"output": [output]}, "limit": {"context": 200000, "output": 8000},
                   "settings": {"apiKey": "never-shown"}})
        };
        let (url, _) = stand_in(
            7,
            vec![
                (
                    "GET /api/model",
                    200,
                    json!({"data": [model("opencode-go", "glm-5.3-flash", "text", true), model("x", "image-only", "image", true), model("x", "off", "text", false)]}),
                ),
                ("GET /api/model/default", 200, json!({"data": model("opencode", "iceman-free", "text", true)})),
            ],
        );
        let state = register(&url, 7, 0o600);
        let catalog = find_in(state.path()).unwrap().catalog().unwrap();
        assert_eq!(catalog.models.iter().map(Model::key).collect::<Vec<_>>(), ["opencode-go/glm-5.3-flash"]);
        assert_eq!(catalog.models[0].context, Some(200_000));
        assert_eq!(catalog.default.as_ref().unwrap().key(), "opencode/iceman-free");
        assert!(catalog.find("opencode/iceman-free").is_some());
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"opencode:pw"), "b3BlbmNvZGU6cHc=");
    }
}
