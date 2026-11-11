//! The models the local engine needs, fetched once and kept in the user's data folder.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

pub struct ModelFile {
    /// What it is called in the transcript's `engine` field and on disk.
    pub name: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    /// Its size, for showing progress across both downloads before either has answered.
    pub bytes: u64,
}

/// NVIDIA Parakeet TDT 0.6b v3: 25 European languages, with word timings. 740 MB. Q8_0 is
/// the quantization transcribe.cpp tests on every backend, Metal included.
pub const RECOGNISER: ModelFile = ModelFile {
    name: "parakeet-tdt-0.6b-v3",
    file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/main/parakeet-tdt-0.6b-v3-Q8_0.gguf",
    bytes: 739_508_576,
};

/// NVIDIA Streaming Sortformer: tells up to four speakers apart. 139 MB.
pub const DIARIZER: ModelFile = ModelFile {
    name: "diar_streaming_sortformer_4spk-v2.1",
    file: "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/diar_streaming_sortformer_4spk-v2.1-gguf/resolve/main/diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    bytes: 139_310_336,
};

/// Roughly what the first use downloads, for telling people before they wait.
pub const DOWNLOAD_SIZE: &str = "880 MB";

pub struct Paths {
    pub recogniser: PathBuf,
    pub diarizer: PathBuf,
}

/// Where models are kept: `RUNOLA_MODELS`, or `runola/models` in the user's data folder.
pub fn dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("RUNOLA_MODELS").filter(|dir| !dir.is_empty()) {
        return Ok(dir.into());
    }
    Ok(dirs::data_dir().context("this system has no data folder")?.join("runola/models"))
}

/// Whether both models are already on disk.
pub fn present(dir: &Path) -> bool {
    [RECOGNISER, DIARIZER].iter().all(|model| dir.join(model.file).is_file())
}

/// Makes sure both models are in `dir`, downloading what is missing. `on_progress` hears the
/// bytes received and expected across everything being downloaded.
pub fn ensure(dir: &Path, on_progress: &mut dyn FnMut(u64, u64)) -> Result<Paths> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let missing: Vec<ModelFile> =
        [RECOGNISER, DIARIZER].into_iter().filter(|model| !dir.join(model.file).is_file()).collect();
    // Measured against everything there is to fetch, so the figure never falls back when the
    // second download starts.
    let expected: u64 = missing.iter().map(|model| model.bytes).sum();
    let mut done = 0;
    for model in missing {
        done += download(model.url, &dir.join(model.file), STALL, &mut |received, _| {
            on_progress((done + received).min(expected), expected)
        })
        .with_context(|| format!("downloading the {} model", model.name))?;
    }
    Ok(Paths { recogniser: dir.join(RECOGNISER.file), diarizer: dir.join(DIARIZER.file) })
}

/// How long a download may go without receiving anything before it is given up on.
const STALL: Duration = Duration::from_secs(60);

/// Downloads `url` to `path` by way of a `.part` file, so a model is either whole or absent.
fn download(url: &str, path: &Path, stall: Duration, on_progress: &mut dyn FnMut(u64, u64)) -> Result<u64> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(20)))
        // No overall limit: this is hundreds of megabytes. A stall still ends it, because this
        // clock restarts with every read (`timeout_recv_body` would time the whole download).
        .timeout_per_read(Some(stall))
        .build()
        .into();
    let mut response = agent.get(url).call().context("connecting")?;
    let total: u64 = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let part = path.with_extension("part");
    let outcome = (|| -> Result<u64> {
        let mut file = std::fs::File::create(&part).with_context(|| format!("creating {}", part.display()))?;
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0u8; 256 * 1024];
        let mut received = 0u64;
        loop {
            let n = reader.read(&mut buffer).context("the download was interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n]).with_context(|| format!("writing {}", part.display()))?;
            received += n as u64;
            on_progress(received, total.max(received));
        }
        if total > 0 && received != total {
            bail!("the download stopped at {received} of {total} bytes");
        }
        file.sync_all().ok();
        Ok(received)
    })();
    match outcome {
        Ok(received) => {
            std::fs::rename(&part, path).with_context(|| format!("moving the model into {}", path.display()))?;
            Ok(received)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves `body` once, claiming it is `claimed` bytes long.
    fn serve(body: Vec<u8>, claimed: usize) -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gguf", server.server_addr());
        std::thread::spawn(move || {
            let request = server.recv().unwrap();
            let response = tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![],
                std::io::Cursor::new(body),
                Some(claimed),
                None,
            );
            let _ = request.respond(response);
        });
        url
    }

    #[test]
    fn a_download_reports_progress_and_lands_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let body: Vec<u8> = (0..600_000u32).map(|i| i as u8).collect();
        let mut seen = Vec::new();
        let received =
            download(&serve(body.clone(), body.len()), &path, STALL, &mut |got, total| seen.push((got, total)))
                .unwrap();
        assert_eq!(received, 600_000);
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(seen.last(), Some(&(600_000, 600_000)));
        assert!(seen.len() > 1 && seen.windows(2).all(|w| w[0].0 < w[1].0), "progress only moves forward");
        assert!(!path.with_extension("part").exists());
    }

    #[test]
    fn a_download_cut_short_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let error =
            download(&serve(vec![7; 1000], 5000), &path, Duration::from_millis(500), &mut |_, _| {}).unwrap_err();
        assert!(!path.exists() && !path.with_extension("part").exists(), "no half model on disk: {error:#}");
    }

    #[test]
    fn models_already_there_are_not_fetched_again() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!present(dir.path()));
        for model in [RECOGNISER, DIARIZER] {
            std::fs::write(dir.path().join(model.file), b"gguf").unwrap();
        }
        assert!(present(dir.path()));
        let paths = ensure(dir.path(), &mut |_, _| panic!("nothing should be downloaded")).unwrap();
        assert_eq!(paths.recogniser, dir.path().join(RECOGNISER.file));
    }
}
