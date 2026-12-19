//! The models the local engine needs, fetched once and kept in the user's data folder.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::config::LocalModel;
use crate::jobs::Cancel;

pub struct ModelFile {
    /// What it is called in the transcript's `engine` field and on disk.
    pub name: &'static str,
    pub file: &'static str,
    /// At a fixed revision, so what is fetched is always what was checked.
    pub url: &'static str,
    /// Its size, for showing progress across both downloads before either has answered.
    pub bytes: u64,
    /// What it must hash to. transcribe.cpp parses these files, so nothing else is loaded.
    pub sha256: &'static str,
}

/// NVIDIA Parakeet TDT 0.6b v3: 25 European languages, with word timings. 740 MB. Q8_0 is
/// the quantization transcribe.cpp tests on every backend, Metal included.
pub const PARAKEET: ModelFile = ModelFile {
    name: "parakeet-tdt-0.6b-v3",
    file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q8_0.gguf",
    bytes: 739_508_576,
    sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
};

/// Cohere Transcribe 2: 2B parameters, 14 languages, found by itself or told, with every word
/// timed. The most accurate here, and the slowest. 2.35 GB, Q8_0 as above.
pub const COHERE: ModelFile = ModelFile {
    name: "cohere-transcribe-2.0",
    file: "cohere-transcribe-2.0-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf/resolve/c5ee570b152bafdede71a08da15a10526d889209/cohere-transcribe-2.0-Q8_0.gguf",
    bytes: 2_352_361_856,
    sha256: "5541edf296d1c2eac72aa299d653ad750dc1161c8986e1a3df560c3f1507d9ca",
};

/// Cohere Transcribe 2 Nano: the same 14 languages and timings from 450M parameters, faster
/// than Parakeet and a little less accurate than its big sibling. 528 MB, Q8_0 as above.
pub const COHERE_NANO: ModelFile = ModelFile {
    name: "cohere-transcribe-2.0-nano",
    file: "cohere-transcribe-2.0-nano-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf",
    bytes: 527_797_280,
    sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
};

/// The recogniser file for a model chosen in the settings.
pub fn recogniser(model: LocalModel) -> &'static ModelFile {
    match model {
        LocalModel::Parakeet => &PARAKEET,
        LocalModel::Cohere => &COHERE,
        LocalModel::CohereNano => &COHERE_NANO,
    }
}

/// Models an earlier Runola downloaded that nothing uses any more, by file name: Cohere
/// Transcribe 03-2026, which Transcribe 2 replaced in 0.4.0.
const RETIRED: [&str; 1] = ["cohere-transcribe-03-2026-Q8_0.gguf"];

/// How many bytes retired models take in `dir`.
pub fn retired(dir: &Path) -> u64 {
    RETIRED.iter().filter_map(|file| std::fs::metadata(dir.join(file)).ok()).map(|meta| meta.len()).sum()
}

/// Deletes retired models from `dir`, with their notes, locks and half-finished downloads, and
/// says how many bytes that freed. A Runola from before the change that is still transcribing
/// with one keeps reading it: the file goes when it lets go.
pub fn remove_retired(dir: &Path) -> Result<u64> {
    let mut freed = 0;
    for file in RETIRED {
        let path = dir.join(file);
        if let Ok(meta) = std::fs::metadata(&path) {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
            freed += meta.len();
        }
        let leftovers = format!(".{file}.");
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&leftovers) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let _ = std::fs::remove_file(path.with_extension("part"));
    }
    Ok(freed)
}

/// NVIDIA Streaming Sortformer: tells up to four speakers apart. 139 MB.
pub const DIARIZER: ModelFile = ModelFile {
    name: "diar_streaming_sortformer_4spk-v2.1",
    file: "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    url: "https://huggingface.co/handy-computer/diar_streaming_sortformer_4spk-v2.1-gguf/resolve/60ebab3ef7cae9869be0abcde13360347e96ba03/diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf",
    bytes: 139_310_336,
    sha256: "a5dacdc650790266c7a362e54e6bf51952015487edaa606c4e11632bc32442a9",
};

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

/// Whether both models are already on disk, at the size they should be. Cheap: it reads no
/// model, so a damaged one is only found by [`ensure`].
pub fn present(dir: &Path, recogniser: &ModelFile) -> bool {
    missing(dir, recogniser) == 0
}

/// How much of the two models is still to be downloaded, in bytes: nothing once both are there.
pub fn missing(dir: &Path, recogniser: &ModelFile) -> u64 {
    [recogniser, &DIARIZER]
        .iter()
        .filter(|model| !std::fs::metadata(dir.join(model.file)).is_ok_and(|m| m.len() == model.bytes))
        .map(|model| model.bytes)
        .sum()
}

/// Makes sure both models are in `dir`, whole and the files expected, downloading what is
/// missing or damaged. `on_progress` hears the bytes received and expected across everything
/// being downloaded.
///
/// Every Runola on the computer may ask at once: each model has a lock, so one downloads it and
/// the rest wait, then find it there. A model is checked against its SHA-256 once, after the
/// download (or the first time it is seen); after that a note of the file's size and change
/// time says it was checked, so a gigabyte isn't read again for every meeting. A file whose size
/// or change time no longer matches is checked again, and fetched again if it is wrong.
pub fn ensure(dir: &Path, recogniser: &ModelFile, on_progress: &mut dyn FnMut(u64, u64)) -> Result<Paths> {
    ensure_with(dir, recogniser, &Cancel::never(), on_progress)
}

pub fn ensure_with(
    dir: &Path,
    recogniser: &ModelFile,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Paths> {
    ensure_these(dir, &[recogniser, &DIARIZER], cancel, on_progress)?;
    Ok(Paths { recogniser: dir.join(recogniser.file), diarizer: dir.join(DIARIZER.file) })
}

fn ensure_these(
    dir: &Path,
    models: &[&ModelFile],
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    cancel.check()?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    // Measured against everything there may be to fetch, so the figure never falls back when
    // the second download starts.
    let maybe: Vec<&ModelFile> = models.iter().copied().filter(|model| !trusted(dir, model)).collect();
    let expected: u64 = maybe.iter().map(|model| model.bytes).sum();
    let mut done = 0;
    for model in maybe {
        let lock = dir.join(format!(".{}.lock", model.file));
        let _held = loop {
            cancel.check()?;
            if let Some(held) = crate::fsx::Lock::try_now(&lock)? {
                break held;
            }
            cancel.sleep(Duration::from_millis(100))?;
        };
        // Another Runola may have fetched it while this one waited.
        if checked(dir, model, cancel)? {
            done += model.bytes;
            continue;
        }
        sweep_parts(dir, model);
        let path = dir.join(model.file);
        done += download(model.url, model.sha256, model.bytes, &path, STALL, cancel, &mut |received, _| {
            on_progress((done + received).min(expected), expected)
        })
        .with_context(|| format!("downloading the {} model", model.name))?;
        stamp(dir, model)?;
    }
    Ok(())
}

/// The note that says a model was checked: its hash, and the file's size and change time then.
fn stamp_path(dir: &Path, model: &ModelFile) -> PathBuf {
    dir.join(format!(".{}.verified", model.file))
}

fn fingerprint(model: &ModelFile, meta: &std::fs::Metadata) -> String {
    let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(meta);
    #[cfg(not(unix))]
    let inode = 0;
    format!("{} {} {} {}", model.sha256, meta.len(), modified.as_nanos(), inode)
}

/// Whether the model is there and was checked as it now is, without reading it.
fn trusted(dir: &Path, model: &ModelFile) -> bool {
    let Ok(meta) = std::fs::metadata(dir.join(model.file)) else { return false };
    meta.len() == model.bytes
        && std::fs::read_to_string(stamp_path(dir, model)).is_ok_and(|noted| noted.trim() == fingerprint(model, &meta))
}

/// Whether the model is there and right, checking its hash if nothing says it was checked as
/// it now is. A file that is wrong is moved aside, so it is fetched again.
fn checked(dir: &Path, model: &ModelFile, cancel: &Cancel) -> Result<bool> {
    if trusted(dir, model) {
        return Ok(true);
    }
    let path = dir.join(model.file);
    let Ok(meta) = std::fs::metadata(&path) else { return Ok(false) };
    if meta.len() == model.bytes && sha256_of(&path, cancel)? == model.sha256 {
        stamp(dir, model)?;
        return Ok(true);
    }
    log::warn!("{} is damaged or isn't the model expected; fetching it again", path.display());
    let _ = std::fs::remove_file(stamp_path(dir, model));
    std::fs::remove_file(&path).with_context(|| format!("removing the damaged {}", path.display()))?;
    Ok(false)
}

fn stamp(dir: &Path, model: &ModelFile) -> Result<()> {
    let meta = std::fs::metadata(dir.join(model.file))?;
    crate::fsx::write_atomic(&stamp_path(dir, model), fingerprint(model, &meta).as_bytes(), false)
}

/// Says a model is no longer to be trusted without checking: the engine couldn't load it.
pub fn distrust(model_path: &Path) {
    let Some(dir) = model_path.parent() else { return };
    let name = model_path.file_name().unwrap_or_default().to_string_lossy();
    let _ = std::fs::remove_file(dir.join(format!(".{name}.verified")));
}

fn sha256_of(path: &Path, cancel: &Cancel) -> Result<String> {
    use sha2::Digest;
    let mut file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hash = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        cancel.check()?;
        let n = file.read(&mut buffer).with_context(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Removes downloads a crashed or killed Runola left part-way. Only called holding the model's
/// lock, so none of them is still being written.
fn sweep_parts(dir: &Path, model: &ModelFile) {
    let prefix = format!(".{}.", model.file);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(&prefix) && name.ends_with(crate::fsx::TEMP_SUFFIX) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    // What versions before this one left.
    let _ = std::fs::remove_file(dir.join(model.file).with_extension("part"));
}

/// How long a download may go without receiving anything before it is given up on.
const STALL: Duration = Duration::from_secs(60);

/// Downloads `url` to `path` by way of a temporary file of its own, so a model is either whole,
/// and what `sha256` says it is, or absent.
fn download(
    url: &str,
    sha256: &str,
    // What it should come to: a server that keeps sending past this is stopped there, rather
    // than allowed to fill the disk before the hash says no.
    bytes: u64,
    path: &Path,
    stall: Duration,
    cancel: &Cancel,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<u64> {
    use sha2::Digest;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .user_agent(concat!("runola/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(20)))
        // No overall limit: this is hundreds of megabytes. A stall still ends it, because this
        // clock restarts with every read (`timeout_recv_body` would time the whole download).
        .timeout_per_read(Some(stall))
        .build()
        .into();
    let abort = agent.clone();
    let _interrupt = cancel.on_cancel(move || abort.shutdown())?;
    let response = agent.get(url).call();
    cancel.check()?;
    let mut response = response.context("connecting")?;
    let total: u64 = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let (part, mut file) = crate::fsx::create_beside(path, false)?;
    let outcome = (|| -> Result<u64> {
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0u8; 256 * 1024];
        let mut received = 0u64;
        let mut hash = sha2::Sha256::new();
        loop {
            cancel.check()?;
            let read = reader.read(&mut buffer);
            cancel.check()?;
            let n = read.context("the download was interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n]).with_context(|| format!("writing {}", part.display()))?;
            hash.update(&buffer[..n]);
            received += n as u64;
            if received > bytes {
                bail!("the download is bigger than the model should be, so it was stopped");
            }
            on_progress(received, total.max(received));
        }
        if total > 0 && received != total {
            bail!("the download stopped at {received} of {total} bytes");
        }
        if received != bytes {
            bail!("the download is {received} bytes, not the {bytes} the model is");
        }
        let got: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if got != sha256 {
            bail!("the download isn't the file Runola expects (its SHA-256 is {got}), so it was thrown away");
        }
        file.sync_all().with_context(|| format!("flushing {}", part.display()))?;
        cancel.check()?;
        Ok(received)
    })();
    drop(file);
    match outcome {
        Ok(received) => {
            std::fs::rename(&part, path).with_context(|| format!("moving the model into {}", path.display()))?;
            // In place, but not known to survive a power cut: no stamp is written, so the next
            // use checks the file in full.
            crate::fsx::sync_dir(path.parent().unwrap_or(Path::new(".")))
                .with_context(|| format!("{} was downloaded, but may not survive a power cut", path.display()))?;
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
        let url = serve(body.clone(), body.len());
        let received = download(&url, &sha256(&body), 600_000, &path, STALL, &Cancel::never(), &mut |got, total| {
            seen.push((got, total))
        })
        .unwrap();
        assert_eq!(received, 600_000);
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(seen.last(), Some(&(600_000, 600_000)));
        assert!(seen.len() > 1 && seen.windows(2).all(|w| w[0].0 < w[1].0), "progress only moves forward");
        assert!(no_temporary_files(dir.path()));
    }

    #[test]
    fn a_download_cut_short_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let short = Duration::from_millis(500);
        let error = download(
            &serve(vec![7; 1000], 5000),
            &sha256(&[7; 1000]),
            5000,
            &path,
            short,
            &Cancel::never(),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(!path.exists() && no_temporary_files(dir.path()), "no half model on disk: {error:#}");
    }

    #[test]
    fn a_download_that_hashes_wrong_is_thrown_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let error = download(
            &serve(vec![1; 1000], 1000),
            &sha256(b"what was expected"),
            1000,
            &path,
            STALL,
            &Cancel::never(),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("isn't the file"), "{error:#}");
        assert!(!path.exists() && no_temporary_files(dir.path()));
    }

    #[test]
    fn a_model_whose_folder_cant_be_flushed_is_an_error_not_a_stamped_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.gguf");
        let body = vec![3; 1000];
        let url = serve(body.clone(), body.len());
        crate::fsx::tests::FAIL_DIR_SYNC.with(|fail| fail.set(Some(libc::EIO)));
        let error = download(&url, &sha256(&body), 1000, &path, STALL, &Cancel::never(), &mut |_, _| {}).unwrap_err();
        assert!(format!("{error:#}").contains("may not survive a power cut"), "{error:#}");
        assert!(path.exists(), "the rename had happened, and the error says so");
        assert!(!stamp_path(dir.path(), &PARAKEET).exists(), "so it is checked in full next time");
    }

    fn no_temporary_files(dir: &Path) -> bool {
        std::fs::read_dir(dir)
            .unwrap()
            .all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(crate::fsx::TEMP_SUFFIX))
    }

    #[test]
    fn stopping_a_download_leaves_no_partial_model_and_a_retry_starts_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..600_000u32).map(|i| i as u8).collect();
        let (url, fetched) = serve_counting(body.clone(), Duration::ZERO);
        let model = fake(&url, &body);
        let cancel = Cancel::default();
        let outcome = ensure_these(dir.path(), &[&model], &cancel, &mut |bytes, _| {
            assert!(bytes < model.bytes);
            cancel.cancel();
        });
        assert!(outcome.unwrap_err().is::<crate::jobs::Cancelled>());
        assert!(!dir.path().join(model.file).exists() && no_temporary_files(dir.path()));
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(dir.path().join(model.file)).unwrap(), body);
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn the_models_are_pinned() {
        for model in [PARAKEET, COHERE, COHERE_NANO, DIARIZER] {
            assert!(!model.url.contains("/resolve/main/"), "{} follows a branch", model.name);
            assert_eq!(model.sha256.len(), 64);
        }
    }

    #[test]
    fn retired_models_and_what_they_left_are_removed_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let old = RETIRED[0];
        std::fs::write(dir.path().join(old), vec![0; 1000]).unwrap();
        std::fs::write(dir.path().join(format!(".{old}.verified")), b"x").unwrap();
        std::fs::write(dir.path().join(format!(".{old}.lock")), b"").unwrap();
        std::fs::write(dir.path().join(format!(".{old}.123-0-0{}", crate::fsx::TEMP_SUFFIX)), b"x").unwrap();
        std::fs::write(dir.path().join(COHERE.file), b"kept").unwrap();
        std::fs::write(dir.path().join(format!(".{}.verified", COHERE.file)), b"kept").unwrap();
        assert_eq!(retired(dir.path()), 1000);
        assert_eq!(remove_retired(dir.path()).unwrap(), 1000);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, [format!(".{}.verified", COHERE.file), COHERE.file.to_string()]);
        assert_eq!((retired(dir.path()), remove_retired(dir.path()).unwrap()), (0, 0), "nothing more to do");
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// A made-up model served from `url`.
    fn fake(url: &str, body: &[u8]) -> ModelFile {
        ModelFile {
            name: "fake",
            file: "fake.gguf",
            url: Box::leak(url.to_owned().into_boxed_str()),
            bytes: body.len() as u64,
            sha256: Box::leak(sha256(body).into_boxed_str()),
        }
    }

    /// Serves `body` to every request, counting them.
    fn serve_counting(body: Vec<u8>, delay: Duration) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gguf", server.server_addr());
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(delay);
                let _ = request.respond(tiny_http::Response::from_data(body.clone()));
            }
        });
        (url, count)
    }

    #[test]
    fn models_already_there_and_checked_are_not_read_or_fetched_again() {
        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
        let (url, fetched) = serve_counting(body.clone(), Duration::ZERO);
        let model = fake(&url, &body);
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap();
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(trusted(dir.path(), &model), "checked once, noted");
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| panic!("nothing to fetch")).unwrap();
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A model put there by hand, right but never checked here, is checked once and kept.
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join(model.file), &body).unwrap();
        ensure_these(other.path(), &[&model], &Cancel::never(), &mut |_, _| panic!("nothing to fetch")).unwrap();
        assert!(trusted(other.path(), &model));
    }

    #[test]
    fn a_damaged_model_is_found_and_fetched_again() {
        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..50_000u32).map(|i| (i % 241) as u8).collect();
        let (url, fetched) = serve_counting(body.clone(), Duration::ZERO);
        let model = fake(&url, &body);
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap();
        // Damaged in place, the same size: its change time gives it away.
        let path = dir.path().join(model.file);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[100] ^= 0xff;
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, &bytes).unwrap();
        assert!(!trusted(dir.path(), &model));
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 2);
        // Cut short (a full disk, say), it is fetched again too, without reading it.
        std::fs::write(&path, &body[..10]).unwrap();
        ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap();
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 3);
        // And one the engine couldn't load is checked again.
        distrust(&path);
        assert!(!trusted(dir.path(), &model));
    }

    #[test]
    fn many_runolas_asking_at_once_download_it_once() {
        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 239) as u8).collect();
        let (url, fetched) = serve_counting(body.clone(), Duration::from_millis(200));
        let model = fake(&url, &body);
        // Left by a download that crashed long ago.
        std::fs::write(dir.path().join(format!(".{}.123-0-0{}", model.file, crate::fsx::TEMP_SUFFIX)), b"x").unwrap();
        std::thread::scope(|scope| {
            for _ in 0..6 {
                scope.spawn(|| ensure_these(dir.path(), &[&model], &Cancel::never(), &mut |_, _| {}).unwrap());
            }
        });
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 1, "one download, the rest waited for it");
        assert_eq!(std::fs::read(dir.path().join(model.file)).unwrap(), body);
        let left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(crate::fsx::TEMP_SUFFIX))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
