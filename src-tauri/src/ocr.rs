use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{Manager, State};
use tauri::ipc::Channel;
use tokio::sync::watch;

use crate::{app_state::AppState, db, models::ClipContentType};

use crate::plugins::{self, Plugin};

mod protocol;
mod engine;
mod process;

static OCR_JOB: Mutex<()> = Mutex::new(());
static OCR_CANCEL: Mutex<Option<watch::Sender<bool>>> = Mutex::new(None);
use plugins::CANCELLED;

struct InstallCancellation;

impl Drop for InstallCancellation {
    fn drop(&mut self) {
        *OCR_CANCEL.lock() = None;
    }
}
const MAX_MODEL_BYTES: u64 = 16 * 1024 * 1024;
use protocol::{Request, PROTOCOL, MAX_IMAGE_BYTES, MODEL_NAMES};

#[derive(Clone, Serialize)]
pub struct Progress {
    phase: &'static str,
    name: String,
    downloaded: u64,
    total: Option<u64>,
}

#[derive(Serialize)]
pub struct OcrStatus {
    installed_bytes: u64,
    engine_available: bool,
    engine_ready: bool,
    models_ready: bool,
    engine_bytes: Option<u64>,
    missing_models: usize,
    missing_model_bytes: u64,
    engine_version: Option<String>,
    engine_asset: Option<String>,
    engine_url: Option<String>,
}

struct Model {
    name: &'static str,
    size: u64,
    url: &'static str,
    sha256: &'static str,
}

// Official RapidOCR manifest, pinned to a model repository revision. Keep local
// names and hashes unchanged so previously downloaded models remain usable.
const MODELS: &[Model] = &[
    Model {
        name: MODEL_NAMES[0],
        size: 4_745_517,
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/det/ch_PP-OCRv4_det_mobile.onnx?download=true",
        sha256: "d2a7720d45a54257208b1e13e36a8479894cb74155a5efe29462512d42f49da9",
    },
    Model {
        name: MODEL_NAMES[1],
        size: 585_532,
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/cls/ch_ppocr_mobile_v2.0_cls_mobile.onnx?download=true",
        sha256: "e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c",
    },
    Model {
        name: MODEL_NAMES[2],
        size: 10_857_958,
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv4/rec/ch_PP-OCRv4_rec_mobile.onnx?download=true",
        sha256: "48fc40f24f6d2a207a2b1091d3437eb3cc3eb6b676dc3ef9c37384005483683b",
    },
];

fn model_dir(state: &AppState) -> PathBuf {
    ocr_root(state).join("rapidocr-1.3.24")
}

fn ocr_root(state: &AppState) -> PathBuf {
    state.paths.images_dir.with_file_name("ocr")
}

fn select_image<'a>(
    kind: &str,
    image: Option<&'a str>,
    files: &'a [String],
    requested: Option<&str>,
) -> anyhow::Result<&'a str> {
    let candidate = match kind {
        "image" => image.filter(|image| requested.is_none_or(|path| path == *image)),
        "file_paths" => files.iter().find(|path| requested == Some(path.as_str())).map(String::as_str),
        _ => None,
    }.context("Image does not belong to this clipboard record")?;
    let extension = Path::new(candidate).extension().and_then(|ext| ext.to_str()).unwrap_or("");
    if !["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff"]
        .iter().any(|ext| extension.eq_ignore_ascii_case(ext)) {
        bail!("Unsupported OCR image format");
    }
    Ok(candidate)
}

fn models_ready(dir: &Path) -> bool {
    MODELS.iter().all(|model| engine::file_matches(&dir.join(model.name), model.size, model.sha256))
}

fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("TrayClip/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()?)
}

fn install_models(dir: &Path, progress: &dyn Fn(Progress), cancel: &mut watch::Receiver<bool>) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir).context("Cannot create OCR model directory")?;
    let client = http_client()?;
    for model in MODELS {
        let destination = dir.join(model.name);
        if engine::file_matches(&destination, model.size, model.sha256) { continue; }
        download_file(&client, model.url, &destination, model.sha256, MAX_MODEL_BYTES, "models", progress, cancel)
            .with_context(|| format!("Failed to download OCR model {}", model.name))?;
    }
    Ok(())
}

fn download_file(
    client: &reqwest::Client,
    url: &str,
    destination: &Path,
    sha256: &str,
    limit: u64,
    phase: &'static str,
    progress: &dyn Fn(Progress),
    cancel: &mut watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let name = destination.file_name().context("Missing download filename")?.to_string_lossy().into_owned();
    let report = |downloaded, total| progress(Progress { phase, name: name.clone(), downloaded, total });
    report(0, None);
    let mut staged = tempfile::NamedTempFile::new_in(destination.parent().context("Missing model directory")?)?;
    tauri::async_runtime::block_on(plugins::download(client, url, &mut staged, sha256, limit, report, cancel))?;
    staged.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

fn component_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() { return meta.len(); }
    if !meta.is_dir() { return 0; }
    std::fs::read_dir(path).into_iter().flatten().flatten()
        .map(|entry| component_size(&entry.path())).sum()
}

fn components(root: &Path) -> [PathBuf; 2] {
    [root.join("engines"), root.join("rapidocr-1.3.24")]
}

fn remove_components(root: &Path) -> anyhow::Result<()> {
    let _job = OCR_JOB.try_lock().context("Another OCR request is running")?;
    anyhow::ensure!(std::fs::symlink_metadata(root)?.is_dir(), "Invalid OCR directory");
    let active = root.join(plugins::ACTIVE);
    if active.is_file() { std::fs::remove_file(active)?; }
    for path in components(root) {
        if path.try_exists()? {
            anyhow::ensure!(std::fs::symlink_metadata(&path)?.is_dir(), "Invalid OCR component directory");
            std::fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn uninstall_ocr(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    if window.label() != "main" { return Err("Main window only".into()); }
    let root = ocr_root(&state);
    tauri::async_runtime::spawn_blocking(move || remove_components(&root))
        .await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
}

fn current(root: &Path) -> anyhow::Result<engine::Manifest> {
    if let Some(item) = plugins::active(root, Plugin::Ocr) {
        let manifest: engine::Manifest = serde_json::from_value(item.asset)?;
        manifest.validate(env!("TRAYCLIP_TARGET"))?;
        anyhow::ensure!(manifest.version == item.version, "Invalid OCR version");
        return Ok(manifest);
    }
    engine::manifest()
}

pub fn current_version(root: &Path) -> Option<String> {
    current(root).ok().map(|m| m.version)
}

pub fn update(root: &Path, item: plugins::Release, raw: &[u8]) -> anyhow::Result<()> {
    let _job = OCR_JOB.try_lock().context("Another OCR request is running")?;
    let old = current(root)?;
    anyhow::ensure!(engine::installed(&old.directory(root), &old), "Install OCR first");
    let manifest: engine::Manifest = serde_json::from_value(item.asset)?;
    manifest.validate(env!("TRAYCLIP_TARGET"))?;
    anyhow::ensure!(manifest.version == item.version && old.version != item.version, "Invalid OCR version");
    let temporary = tempfile::tempdir_in(root)?;
    let archive = temporary.path().join("engine.zip");
    let (_sender, mut cancel) = watch::channel(false);
    download_file(&http_client()?, &manifest.url, &archive, &manifest.archive_sha256,
        manifest.archive_size, "engine", &|_| {}, &mut cancel)?;
    let dir = engine::install_archive(root, &manifest, &archive, env!("TRAYCLIP_TARGET"))?;
    if let Err(error) = plugins::activate_after_test(root, &item.version, raw,
        || process::self_test(&dir.join(&manifest.executable))) {
        let _ = std::fs::remove_dir_all(dir);
        return Err(error);
    }
    let _ = engine::prune_other_versions(root, &manifest);
    Ok(())
}

fn status(root: &Path) -> OcrStatus {
    let installed_bytes = components(root).iter().map(|path| component_size(path)).sum();
    let dir = root.join("rapidocr-1.3.24");
    let missing_models: Vec<_> = MODELS.iter().filter(|model| !engine::file_matches(&dir.join(model.name), model.size, model.sha256)).collect();
    let missing = missing_models.len();
    let missing_bytes = missing_models.iter().map(|model| model.size).sum();
    match current(root) {
        Ok(manifest) => OcrStatus {
            installed_bytes,
            engine_available: true, engine_ready: engine::installed(&manifest.directory(root), &manifest),
            models_ready: missing == 0, engine_bytes: Some(manifest.archive_size),
            missing_models: missing, missing_model_bytes: missing_bytes, engine_version: Some(manifest.version.clone()),
            engine_asset: manifest.url.rsplit('/').next().map(str::to_owned),
            engine_url: Some(manifest.url),
        },
        Err(_) => OcrStatus {
            installed_bytes,
            engine_available: false, engine_ready: false, models_ready: missing == 0,
            engine_bytes: None, missing_models: missing, missing_model_bytes: missing_bytes, engine_version: None, engine_asset: None,
            engine_url: None,
        },
    }
}

#[tauri::command]
pub async fn get_ocr_status(state: State<'_, AppState>) -> Result<OcrStatus, String> {
    let root = ocr_root(&state);
    tauri::async_runtime::spawn_blocking(move || status(&root))
        .await.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn install_ocr(
    state: State<'_, AppState>,
    archive_path: Option<String>,
    on_progress: Channel<Progress>,
) -> Result<(), String> {
    let root = ocr_root(&state);
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let _job = OCR_JOB.try_lock().context("Another OCR request is running")?;
        let (sender, mut cancel) = watch::channel(false);
        *OCR_CANCEL.lock() = Some(sender);
        let _cancellation = InstallCancellation;
        let manifest = current(&root)?;
        std::fs::create_dir_all(&root)?;
        let report = |progress| { let _ = on_progress.send(progress); };
        if let Some(path) = archive_path {
            report(Progress { phase: "verifying", name: String::new(), downloaded: 0, total: None });
            engine::install_archive(&root, &manifest, Path::new(&path), env!("TRAYCLIP_TARGET"))?;
        } else if !engine::installed(&manifest.directory(&root), &manifest) {
            let temporary = tempfile::tempdir_in(&root)?;
            let archive = temporary.path().join("engine.zip");
            download_file(&http_client()?, &manifest.url, &archive, &manifest.archive_sha256,
                engine::MAX_ARCHIVE_BYTES, "engine", &report, &mut cancel)?;
            report(Progress { phase: "verifying", name: String::new(), downloaded: 0, total: None });
            engine::install_archive(&root, &manifest, &archive, env!("TRAYCLIP_TARGET"))?;
        }
        install_models(&root.join("rapidocr-1.3.24"), &report, &mut cancel)?;
        if *cancel.borrow() { bail!(CANCELLED); }
        engine::prune_other_versions(&root, &manifest)?;
        Ok(())
    }).await.map_err(|error| error.to_string())?.map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub fn cancel_ocr_install() {
    if let Some(cancel) = OCR_CANCEL.lock().as_ref() {
        let _ = cancel.send(true);
    }
}

#[tauri::command]
pub async fn recognize_clip_image(
    app: tauri::AppHandle,
    clip_id: i64,
    image_path: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<String> {
        let _job = OCR_JOB.try_lock().context("Another OCR request is running")?;
        let state = app.state::<AppState>();
        let record = {
            let conn = state.pool.get()?;
            db::get_clip_by_id(&conn, clip_id)?
        };
        let kind = match record.content_type {
            ClipContentType::Image => "image",
            ClipContentType::FilePaths => "file_paths",
            _ => "",
        };
        let selected = select_image(kind, record.image_path.as_deref(), &record.file_paths, image_path.as_deref())?;
        let canonical = std::fs::canonicalize(selected).context("OCR image is unavailable")?;
        if kind == "image" && !canonical.starts_with(std::fs::canonicalize(&state.paths.images_dir)?) {
            bail!("Image is outside the managed image directory");
        }
        recognize_path(&state, canonical)
    }).await.map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"))
}

pub(crate) fn recognize_managed(state: &AppState, path: std::path::PathBuf) -> anyhow::Result<String> {
    let _job = OCR_JOB.try_lock().context("Another OCR request is running")?;
    recognize_path(state, path)
}

fn recognize_path(state: &AppState, canonical: std::path::PathBuf) -> anyhow::Result<String> {
    if std::fs::metadata(&canonical)?.len() > MAX_IMAGE_BYTES { bail!("OCR image exceeds 32 MiB"); }
    let manifest = current(&ocr_root(state))?;
    let directory = manifest.directory(&ocr_root(state));
    if !engine::installed(&directory, &manifest) { bail!("OCR engine needs installation or repair"); }
    let models = model_dir(state);
    if !models_ready(&models) { bail!("OCR models need installation or repair"); }
    process::run_engine(&std::fs::canonicalize(directory.join(&manifest.executable))?,
        &Request { protocol: PROTOCOL, image_path: canonical, model_dir: std::fs::canonicalize(models)? })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::io::Read;

    #[test]
    fn uninstall_only_removes_ocr_components_and_respects_running_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in components(root) {
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("component"), b"test").unwrap();
        }
        std::fs::write(root.join("other"), b"keep").unwrap();
        let guard = OCR_JOB.lock();
        assert!(remove_components(root).is_err());
        drop(guard);
        assert_eq!(status(root).installed_bytes, 8);
        remove_components(root).unwrap();
        assert_eq!(status(root).installed_bytes, 0);
        assert!(root.join("other").exists());
    }

    #[test]
    fn cancellation_interrupts_stalled_headers_and_body_without_changing_files() {
        for headers in [false, true] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/model", listener.local_addr().unwrap());
            let (accepted, waiting) = std::sync::mpsc::channel();
            let (release, finish) = std::sync::mpsc::channel();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                stream.read(&mut request).unwrap();
                if headers {
                    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na").unwrap();
                }
                accepted.send(()).unwrap();
                finish.recv_timeout(Duration::from_secs(10)).unwrap();
            });
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("model.onnx");
            std::fs::write(&path, b"previous").unwrap();
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let (sender, mut cancel) = watch::channel(false);
            let cancellation = std::thread::spawn(move || {
                waiting.recv_timeout(Duration::from_secs(5)).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                sender.send(true).unwrap();
            });
            let started = std::time::Instant::now();
            let result = download_file(&client, &url, &path, "", 3, "models", &|_| {}, &mut cancel);
            release.send(()).unwrap();
            server.join().unwrap();
            cancellation.join().unwrap();
            assert!(result.unwrap_err().to_string().contains(CANCELLED));
            assert!(started.elapsed() < Duration::from_secs(2));
            assert_eq!(std::fs::read(&path).unwrap(), b"previous");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    fn model_server(body: &'static [u8]) -> (String, std::thread::JoinHandle<()>) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            stream.read(&mut request).unwrap();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(body).unwrap();
        });
        (url, server)
    }

    #[test]
    fn downloads_and_atomically_replaces_a_corrupt_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.onnx");
        std::fs::write(&path, b"broken").unwrap();
        let (url, server) = model_server(b"abc");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let (_sender, mut cancel) = watch::channel(false);
        download_file(&client, &url, &path, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", 3, "models", &|_| {}, &mut cancel).unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"abc");
    }

    #[test]
    fn invalid_download_never_overwrites_an_existing_model() {
        for (body, limit) in [(&b"abd"[..], 3), (&b"abcd"[..], 3)] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("model.onnx");
            std::fs::write(&path, b"previous").unwrap();
            let (url, server) = model_server(body);
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let (_sender, mut cancel) = watch::channel(false);
            assert!(download_file(&client, &url, &path, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", limit, "models", &|_| {}, &mut cancel).is_err());
            server.join().unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"previous");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn file_integrity_rejects_same_size_modified_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model");
        std::fs::write(&path, b"abc").unwrap();
        assert!(engine::file_matches(&path, 3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        std::fs::write(&path, b"abd").unwrap();
        assert!(!engine::file_matches(&path, 3, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    }

    #[test]
    #[ignore = "requires packaged engine manifest and downloads pinned official models"]
    fn real_packaged_engine_recognition_runs_offline() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let temporary = tempfile::tempdir().unwrap();
        let manifest = engine::manifest().unwrap();
        let zip = std::env::var_os("TRAYCLIP_TEST_ENGINE_ZIP").unwrap();
        let engine_dir = engine::install_archive(temporary.path(), &manifest, Path::new(&zip), env!("TRAYCLIP_TARGET")).unwrap();
        let models = std::env::var_os("TRAYCLIP_TEST_MODEL_DIR").map(PathBuf::from)
            .unwrap_or_else(|| temporary.path().join("models"));
        let (_sender, mut cancel) = watch::channel(false);
        install_models(&models, &|progress| {
            if progress.total == Some(progress.downloaded) {
                println!("{}: {} bytes", progress.name, progress.downloaded);
            }
        }, &mut cancel).unwrap();
        assert!(models_ready(&models));
        let reports = std::cell::Cell::new(0);
        install_models(&models, &|_| reports.set(reports.get() + 1), &mut cancel).unwrap();
        assert_eq!(reports.get(), 0, "Valid cached models must not be downloaded again");
        let screenshot = root.join("../docs/ui-qa/list-400-light.png");
        let request = Request { protocol: PROTOCOL, image_path: std::fs::canonicalize(screenshot).unwrap(),
            model_dir: std::fs::canonicalize(models).unwrap() };
        let executable = std::fs::canonicalize(engine_dir.join(&manifest.executable)).unwrap();
        let result = process::run_engine(&executable, &request).unwrap();
        println!("Recognized text:\n{result}");
        assert!(result.contains("TrayClip"), "Expected application name in actual screenshot: {result}");
    }

    #[test]
    fn image_selection_rejects_a_path_not_in_the_record() {
        assert!(select_image("image", Some("managed.png"), &[], Some("secret.png")).is_err());
        assert!(select_image("plain_text", None, &[], None).is_err());
    }

    #[test]
    fn image_selection_uses_only_images_belonging_to_the_record() {
        assert_eq!(select_image("image", Some("managed.png"), &[], None).unwrap(), "managed.png");
        let files = vec!["notes.txt".into(), "photo.JPG".into()];
        assert_eq!(select_image("file_paths", None, &files, Some("photo.JPG")).unwrap(), "photo.JPG");
        assert!(select_image("file_paths", None, &files, Some("notes.txt")).is_err());
    }

    #[test]
    fn corrupt_model_is_not_considered_ready() {
        let dir = tempfile::tempdir().unwrap();
        for model in MODELS {
            std::fs::write(dir.path().join(model.name), b"not an onnx model").unwrap();
        }
        assert!(!models_ready(dir.path()));
    }

}
