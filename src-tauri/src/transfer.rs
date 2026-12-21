use crate::{
    app_state::AppState,
    clipboard, db, managed_images,
    models::{ClipContentType, NewClipRecord},
    plugins::{self, Plugin},
};
use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

const HASH: Option<&str> = option_env!("TRAYCLIP_TRANSFER_SHA256");
const LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Default)]
pub struct Service(Mutex<Option<RunningEngine>>);

struct RunningEngine {
    child: Child,
    device_id: Option<String>,
    pairing: Option<Value>,
}
#[derive(Serialize, Deserialize)]
struct Config {
    name: String,
    dir: PathBuf,
    trusted: HashMap<String, String>,
    #[serde(default)]
    sessions: HashMap<String, String>,
    #[serde(default)]
    pending: HashMap<String, String>,
    enabled: bool,
}
#[derive(Serialize, Deserialize)]
struct Preferences {
    name: String,
    dir: PathBuf,
}

impl Preferences {
    fn save(config: &Config, conn: &rusqlite::Connection) -> Result<()> {
        db::save_plugin_config(
            conn,
            "transfer",
            &Self {
                name: config.name.clone(),
                dir: config.dir.clone(),
            },
        )
    }
}

pub fn validate_restored_preferences(conn: &rusqlite::Connection, images: &Path) -> Result<()> {
    if let Some(mut prefs) = db::plugin_config::<Preferences>(conn, "transfer")? {
        if !prefs.dir.is_absolute()
            || !prefs.dir.is_dir()
            || prefs.dir.starts_with(images.parent().unwrap())
        {
            prefs.dir.clear();
            db::save_plugin_config(conn, "transfer", &prefs)?;
        }
    }
    Ok(())
}

impl Config {
    fn load(app: &AppHandle, root: &Path) -> Result<Self> {
        let default_dir = app
            .path()
            .download_dir()
            .or_else(|_| app.path().home_dir())?
            .join("TrayClip");
        let conn = app.state::<AppState>().pool.get()?;
        Self::load_local(&conn, root, default_dir)
    }

    fn load_local(conn: &rusqlite::Connection, root: &Path, default_dir: PathBuf) -> Result<Self> {
        let file = root.join("config.json");
        let mut config: Self = if file.exists() {
            serde_json::from_slice(&fs::read(&file)?)?
        } else {
            Self {
                name: std::env::var("COMPUTERNAME")
                    .or_else(|_| std::env::var("HOSTNAME"))
                    .unwrap_or_else(|_| "TrayClip".into())
                    .chars()
                    .take(32)
                    .collect(),
                dir: default_dir.clone(),
                trusted: HashMap::new(),
                sessions: HashMap::new(),
                pending: HashMap::new(),
                enabled: false,
            }
        };
        if let Some(prefs) = db::plugin_config::<Preferences>(conn, "transfer")? {
            config.name = prefs.name;
            config.dir = if prefs.dir.is_absolute() {
                prefs.dir
            } else {
                default_dir
            };
        } else if file.exists() {
            Preferences::save(&config, conn)?;
        }
        Ok(config)
    }
    fn forget(&mut self, id: String) {
        if self.trusted.remove(&id).is_some() {
            let token = self.sessions.remove(&id).unwrap_or_default();
            self.pending.insert(id, token);
        }
    }

    fn update_pairing(&mut self, event: &Value) -> Result<()> {
        let id = event["id"].as_str().context("Missing peer")?;
        let token = event["token"].as_str().context("Missing pairing")?;
        match event["type"].as_str() {
            Some("store") => {
                let name = event["name"].as_str().context("Missing name")?;
                self.pending.remove(id);
                self.trusted.insert(id.into(), name.into());
                self.sessions.insert(id.into(), token.into());
            }
            Some("revoke") => {
                ensure!(
                    self.sessions
                        .get(id)
                        .map(String::as_str)
                        .unwrap_or_default()
                        == token,
                    "Stale pairing"
                );
                self.trusted.remove(id);
                self.sessions.remove(id);
            }
            Some("delivered") => {
                if self.pending.get(id).is_some_and(|value| value == token) {
                    self.pending.remove(id);
                }
            }
            _ => anyhow::bail!("Invalid pairing event"),
        }
        Ok(())
    }

    fn save(&self, root: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(root.join("config.json"))?;
        Ok(())
    }
}
fn verified(path: &Path, hash: &str) -> Result<bool> {
    if !path.is_file() || path.metadata()?.len() > LIMIT {
        return Ok(false);
    }
    Ok(format!("{:x}", Sha256::digest(fs::read(path)?)) == hash)
}
fn binary(root: &Path, suffix: &str) -> PathBuf {
    root.join(format!(
        "trayclip-transfer{suffix}{}",
        std::env::consts::EXE_SUFFIX
    ))
}

struct Engine {
    path: PathBuf,
    version: Option<String>,
    hash: Option<String>,
    size: Option<u64>,
    tag: Option<String>,
}
fn current(root: &Path) -> Engine {
    let version = option_env!("TRAYCLIP_TRANSFER_VERSION");
    if let Some(item) = plugins::active(root, Plugin::Transfer) {
        return Engine {
            path: binary(root, &format!("-{}", item.version)),
            hash: item.asset["sha256"].as_str().map(String::from),
            size: item.asset["size"].as_u64(),
            tag: Some(format!("transfer-v{}", item.version)),
            version: Some(item.version),
        };
    }
    Engine {
        path: binary(root, ""),
        version: version.map(String::from),
        hash: HASH.map(String::from),
        size: option_env!("TRAYCLIP_TRANSFER_BYTES").and_then(|s| s.parse().ok()),
        tag: option_env!("TRAYCLIP_TRANSFER_TAG").map(String::from),
    }
}
pub fn current_version(root: &Path) -> Option<String> {
    current(root).version
}

static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn update(
    root: &Path,
    service: &Service,
    item: plugins::Release,
    raw: Vec<u8>,
) -> Result<()> {
    let _job = INSTALL.try_lock().context("Transfer busy")?;
    ensure!(service.0.lock().is_none(), "Stop transfer first");
    let old = current(root);
    ensure!(
        verified(&old.path, old.hash.as_deref().context("Missing engine")?)?,
        "Install transfer first"
    );
    let path = binary(root, &format!("-{}", item.version));
    ensure!(old.path != path, "Already installed");
    let hash = item.asset["sha256"].as_str().context("Missing digest")?;
    let size = item.asset["size"].as_u64().context("Missing size")?;
    ensure!((1..=LIMIT).contains(&size), "Invalid package size");
    let tag = format!("transfer-v{}", item.version);
    install(&path, None, hash, Some(&tag)).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let _job = _job;
        let result =
            plugins::activate_after_test(path.parent().unwrap(), &item.version, &raw, || {
                plugins::self_test(&path, size)
            });
        let _ = fs::remove_file(if result.is_ok() { old.path } else { path });
        result
    })
    .await?
}

async fn install(exe: &Path, source: Option<PathBuf>, hash: &str, tag: Option<&str>) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(exe.parent().unwrap())?;
    if let Some(source) = source {
        ensure!(
            source.is_file() && source.metadata()?.len() <= LIMIT,
            "Invalid package"
        );
        std::io::copy(&mut fs::File::open(source)?, &mut tmp)?;
    } else {
        let url = format!(
            "https://github.com/{}/releases/download/{}/trayclip-transfer-{}.bin",
            env!("TRAYCLIP_GITHUB_REPOSITORY"),
            tag.context("No download configured")?,
            env!("TRAYCLIP_TARGET")
        );
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()?;
        let (_sender, mut cancel) = tokio::sync::watch::channel(false);
        plugins::download(&client, &url, &mut tmp, hash, LIMIT, |_, _| {}, &mut cancel).await?;
    }
    tmp.flush()?;
    ensure!(verified(tmp.path(), hash)?, "SHA-256 mismatch");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    }
    tmp.persist(exe)?;
    Ok(())
}
fn import(app: &AppHandle, root: &Path, event: &Value, source: String) -> Result<()> {
    let name = event["path"].as_str().context("Missing file")?;
    ensure!(
        Path::new(name).file_name() == Some(name.as_ref()),
        "Invalid staging path"
    );
    let path = root.join(name);
    let state = app.state::<AppState>();
    let (content_type, plain_text, image_path, summary, content_hash) = if event["kind"] == "text" {
        let value = fs::read_to_string(path)?;
        let summary = clipboard::summarize_text(&value);
        let kind = ClipContentType::PlainText;
        let text = Some(value);
        let hash = db::compute_hash(&kind, &text, &None, &[], &summary);
        (kind, text, None, summary, hash)
    } else {
        clipboard::ensure_file_image_dimensions(path.to_str().context("Invalid image path")?)?;
        let image = image::ImageReader::open(path)?
            .with_guessed_format()?
            .decode()?
            .into_rgba8();
        let (width, height) = image.dimensions();
        let hash = format!("{:x}", Sha256::digest(image.as_raw()));
        let saved = clipboard::save_image(
            &state.paths,
            arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: image.into_raw().into(),
            },
            &hash,
        )?;
        (
            ClipContentType::Image,
            None,
            Some(saved.to_string_lossy().into_owned()),
            format!("图片 {width}x{height}"),
            hash,
        )
    };
    let conn = state.pool.get()?;
    let cleanup = db::ingest_clip(
        &conn,
        &state.settings.read(),
        NewClipRecord {
            content_type,
            plain_text,
            image_path,
            summary,
            content_hash,
            source_app: source,
            source_identity: None,
            is_truncated: false,
            file_paths: vec![],
            rich_text: None,
        },
    )?;
    managed_images::remove_managed_images(&state, cleanup);
    // The database commit, not the UI refresh, determines delivery.
    let _ = app.emit("clips://updated", ());
    Ok(())
}
fn send(child: &mut Child, msg: &impl Serialize) -> Result<()> {
    let stdin = child.stdin.as_mut().context("Engine stopped")?;
    serde_json::to_writer(&mut *stdin, msg)?;
    writeln!(stdin)?;
    Ok(())
}
fn stop(slot: &mut Option<RunningEngine>) {
    if let Some(RunningEngine { mut child, .. }) = slot.take() {
        drop(child.stdin.take());
        for _ in 0..25 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}
#[derive(Default)]
struct Receipts {
    count: usize,
    peer: String,
    kind: String,
}

impl Receipts {
    fn observe(&mut self, event: &Value) -> Option<Self> {
        match event["type"].as_str()? {
            "done" if event["sending"] == false => {
                self.peer = event["peer"].as_str()?.to_owned();
                self.kind = event["kind"].as_str()?.to_owned();
                self.count += 1;
                None
            }
            "idle" if self.count > 0 => Some(std::mem::take(self)),
            _ => None,
        }
    }

    fn notify(self, app: &AppHandle, trusted: &HashMap<String, String>) {
        let Some(sender) = trusted.get(&self.peer) else {
            return;
        };
        let en = app.state::<AppState>().settings.read().locale == "en";
        let message = match (en, self.kind.as_str(), self.count) {
            (true, "text", 1) => format!("Received text from {sender} · Saved to history"),
            (true, "image", 1) => format!("Received an image from {sender} · Saved to history"),
            (true, "file", 1) => format!("Received a file from {sender}"),
            (true, _, n) => format!("Received {n} items from {sender}"),
            (false, "text", 1) => format!("已收到 {sender} 的文本，已加入剪贴板历史"),
            (false, "image", 1) => format!("已收到 {sender} 的图片，已加入剪贴板历史"),
            (false, "file", n) => format!("已收到 {sender} 发来的 {n} 个文件"),
            (false, _, n) => format!("已收到 {sender} 发来的 {n} 项内容"),
        };
        let focused = app
            .get_webview_window("main")
            .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
        if !focused
            && app
                .notification()
                .builder()
                .title("TrayClip")
                .body(&message)
                .show()
                .is_ok()
        {
            return;
        }
        let _ = app.emit_to(
            "main",
            "transfer://event",
            json!({"type":"received","message":message}),
        );
    }
}

fn start(app: AppHandle, root: PathBuf, exe: &Path, config: &Config) -> Result<Child> {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let pid = child.id();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut trusted = config.trusted.clone();
    if let Err(error) = send(&mut child, config) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    thread::spawn(move || {
        let service = app.state::<Service>();
        let mut import_error = None;
        let mut receipts = Receipts::default();
        let mut revoked_name = None;
        for line in reader.lines().map_while(Result::ok) {
            let Ok(mut event) = serde_json::from_str::<Value>(&line) else {
                break;
            };
            {
                let mut slot = service.0.lock();
                let Some(active) = slot.as_mut().filter(|c| c.child.id() == pid) else {
                    break;
                };
                if matches!(
                    event["type"].as_str(),
                    Some("store" | "revoke" | "delivered")
                ) {
                    let stored = (|| -> Result<()> {
                        let mut config = Config::load(&app, &root)?;
                        if event["type"] == "revoke" {
                            revoked_name = config
                                .trusted
                                .get(event["id"].as_str().context("Missing peer")?)
                                .cloned();
                        }
                        config.update_pairing(&event)?;
                        config.save(&root)?;
                        trusted = config.trusted;
                        Ok(())
                    })();
                    if event["type"] != "delivered" {
                        let _ = send(&mut active.child, &json!({"op":"ack","ok":stored.is_ok()}));
                    }
                    continue;
                }
                if event["type"] == "unpaired" {
                    event["name"] = json!(revoked_name.take().unwrap_or_else(|| "TrayClip".into()));
                }
                if event["type"] == "error"
                    && active.pairing.is_some()
                    && !event["message"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("pair_")
                {
                    event["message"] = json!("pair_disconnected");
                }
                if event["type"] == "pairing" {
                    active.pairing = Some(event.clone());
                } else if event["type"] == "idle" {
                    active.pairing = None;
                }
                // A webview reload does not restart the helper or repeat its ready event.
                if event["type"] == "ready" {
                    active.device_id = event["id"].as_str().map(str::to_owned);
                }
            }
            if event["type"] == "pairing"
                && event["incoming"] == true
                && !app.get_webview_window("main").is_some_and(|w| {
                    w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false)
                })
            {
                let en = app.state::<AppState>().settings.read().locale == "en";
                let body = if en {
                    "Pairing request. Open TrayClip within 60 seconds to verify the code."
                } else {
                    "收到配对请求，请在 60 秒内打开 TrayClip 核对配对码。"
                };
                let _ = app
                    .notification()
                    .builder()
                    .title("TrayClip")
                    .body(body)
                    .show();
            }
            if event["type"] == "clip" {
                let result = trusted
                    .get(event["peer"].as_str().unwrap_or_default())
                    .context("Unknown peer")
                    .and_then(|source| import(&app, &root, &event, source.clone()));
                import_error = result.as_ref().err().map(|e| e.to_string());
                if let Some(active) = service.0.lock().as_mut().filter(|c| c.child.id() == pid) {
                    let _ = send(&mut active.child, &json!({"op":"ack","ok":result.is_ok()}));
                }
            } else {
                if let Some(batch) = receipts.observe(&event) {
                    batch.notify(&app, &trusted);
                }
                if event["message"] == "Clipboard import failed" {
                    if let Some(detail) = import_error.take() {
                        event["message"] = Value::String(detail);
                    }
                }
                let _ = app.emit_to("main", "transfer://event", event);
            }
        }
        let mut slot = service.0.lock();
        if slot.as_ref().is_some_and(|c| c.child.id() == pid) {
            stop(&mut slot);
            let _ = app.emit_to("main", "transfer://event", json!({"type":"stopped"}));
        }
    });
    Ok(child)
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Action {
    Init,
    Install {
        source: Option<PathBuf>,
    },
    Uninstall,
    Enable {
        enabled: bool,
    },
    Configure {
        name: String,
        dir: PathBuf,
    },
    Pair {
        id: String,
    },
    Respond {
        token: String,
        accept: bool,
    },
    Forget {
        id: String,
    },
    Send {
        peer: String,
        clip: Option<i64>,
        paths: Vec<PathBuf>,
    },
    Cancel,
}
#[tauri::command]
pub async fn transfer_action(
    window: tauri::WebviewWindow,
    app: AppHandle,
    action: Action,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("Main window only".into());
    }
    run(app, action).await.map_err(|e| e.to_string())
}
async fn run(app: AppHandle, action: Action) -> Result<Value> {
    let state = app.state::<AppState>();
    let root = state.paths.db_path.parent().unwrap().join("transfer");
    let _job = INSTALL.try_lock().context("Transfer busy")?;
    let mut engine = current(&root);
    let exe = engine.path.clone();
    let service = app.state::<Service>();
    if let Action::Install { source } = &action {
        ensure!(service.0.lock().is_none(), "Stop transfer first");
        fs::create_dir_all(&root)?;
        install(
            &exe,
            source.clone(),
            engine.hash.as_deref().context("No compatible engine")?,
            engine.tag.as_deref(),
        )
        .await?;
    }
    let mut slot = service.0.lock();
    match action {
        Action::Pair { id } => {
            send(
                &mut slot.as_mut().context("Offline")?.child,
                &json!({"op":"pair","peer":id}),
            )?;
            return Ok(Value::Null);
        }
        Action::Respond { token, accept } => {
            let active = slot.as_mut().context("Offline")?;
            ensure!(
                active
                    .pairing
                    .as_ref()
                    .is_some_and(|p| p["incoming"] == true && p["token"] == token),
                "pair_timeout"
            );
            send(
                &mut active.child,
                &json!({"op":"respond","token":token,"accept":accept}),
            )?;
            return Ok(Value::Null);
        }
        Action::Send {
            peer,
            clip,
            mut paths,
        } => {
            let mut image = false;
            let mut text = None;
            if let Some(id) = clip {
                let conn = state.pool.get()?;
                let item = db::get_clip_by_id(&conn, id)?;
                paths.clear();
                match item.content_type {
                    ClipContentType::FilePaths => {
                        paths = item.file_paths.into_iter().map(PathBuf::from).collect()
                    }
                    ClipContentType::Image => {
                        image = true;
                        paths.push(item.image_path.context("Missing image")?.into());
                    }
                    _ => text = Some(item.plain_text.context("Missing plain text")?),
                }
            }
            send(
                &mut slot.as_mut().context("Offline")?.child,
                &json!({"op":"send","peer":peer,"paths":paths,"image":image,"text":text}),
            )?;
            return Ok(Value::Null);
        }
        Action::Cancel => {
            send(
                &mut slot.as_mut().context("Offline")?.child,
                &json!({"op":"cancel"}),
            )?;
            return Ok(Value::Null);
        }
        _ => {}
    }
    let mut config = Config::load(&app, &root)?;
    let mut installed =
        engine.hash.is_some() && verified(&exe, engine.hash.as_deref().unwrap_or_default())?;
    match action {
        Action::Init => {}
        Action::Uninstall => {
            stop(&mut slot);
            for path in [
                &exe,
                &root.join(plugins::ACTIVE),
                &root.join("identity"),
                &root.join("config.json"),
            ] {
                if path.is_file() {
                    fs::remove_file(path)?;
                }
            }
            installed = false;
            engine = current(&root);
            config = Config::load(&app, &root)?;
        }
        _ => {
            ensure!(installed, "Install engine first");
            match action {
                // First installs default to off; updates retain the user's preference.
                Action::Install { .. } => {}
                Action::Enable { enabled } => config.enabled = enabled,
                Action::Configure { name, dir } => {
                    ensure!(
                        !name.trim().is_empty()
                            && name.chars().count() <= 32
                            && !name.chars().any(char::is_control)
                            && dir.is_absolute(),
                        "Invalid settings"
                    );
                    ensure!(
                        !dir.starts_with(state.paths.db_path.parent().unwrap()),
                        "Choose a folder outside TrayClip data"
                    );
                    config.name = name.trim().into();
                    config.dir = dir;
                    let conn = state.pool.get()?;
                    Preferences::save(&config, &conn)?;
                }
                Action::Forget { id } => config.forget(id),
                _ => unreachable!(),
            }
            config.save(&root)?;
            stop(&mut slot);
        }
    }
    if config.enabled && installed && slot.is_none() {
        *slot = Some(RunningEngine {
            child: start(app.clone(), root, &exe, &config)?,
            device_id: None,
            pairing: None,
        });
    }
    Ok(
        json!({"installed":installed,"available":engine.hash.is_some(),"download":engine.tag.is_some(),
            "version":engine.version,
            "config":{"name":config.name,"dir":config.dir,"trusted":config.trusted,"enabled":config.enabled},
            "running":slot.is_some(),"present":exe.exists(),
            "installedBytes":exe.metadata().map(|m|m.len()).unwrap_or_default(),
            "downloadBytes":engine.size,
            "pairing":slot.as_ref().and_then(|engine|engine.pairing.as_ref()),
            "deviceId":slot.as_ref().and_then(|engine|engine.device_id.as_deref())}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_preferences_without_pairings_and_reuse_after_uninstall() {
        let root = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db::initialize_database(&db).unwrap();
        let file = root.path().join("config.json");
        let folder = root.path().join("receive");
        fs::write(
            &file,
            json!({"name":"Laptop","dir":folder,"trusted":{"a":"peer"},"enabled":true}).to_string(),
        )
        .unwrap();
        let load = || Config::load_local(&db, root.path(), root.path().join("default")).unwrap();
        assert!(load().enabled);
        assert_eq!(
            db::plugin_config::<Value>(&db, "transfer")
                .unwrap()
                .unwrap(),
            json!({"name":"Laptop","dir":folder})
        );
        fs::remove_file(file).unwrap();
        let reinstalled = load();
        assert_eq!(reinstalled.name, "Laptop");
        assert_eq!(reinstalled.dir, folder);
        assert!(!reinstalled.enabled && reinstalled.trusted.is_empty());
    }

    #[test]
    fn offline_forget_survives_restart_and_cannot_remove_a_new_pairing() {
        let dir = tempfile::tempdir().unwrap();
        let mut config: Config = serde_json::from_value(json!({
            "name":"A","dir":"downloads","enabled":true,"trusted":{"b":"B","c":"C"}
        }))
        .unwrap();
        config.forget("b".into());
        config.save(dir.path()).unwrap();
        let mut config: Config =
            serde_json::from_slice(&fs::read(dir.path().join("config.json")).unwrap()).unwrap();
        assert_eq!(config.pending["b"], "");
        assert!(!config.trusted.contains_key("b"));
        config
            .update_pairing(&json!({"type":"store","id":"b","name":"B","token":"new"}))
            .unwrap();
        assert!(config.pending.is_empty());
        assert!(config
            .update_pairing(&json!({"type":"revoke","id":"b","token":""}))
            .is_err());
        assert_eq!(config.trusted["b"], "B");
        config.forget("b".into());
        config
            .update_pairing(&json!({"type":"delivered","id":"b","token":""}))
            .unwrap();
        assert_eq!(config.pending["b"], "new");
        config
            .update_pairing(&json!({"type":"delivered","id":"b","token":"new"}))
            .unwrap();
        assert!(config.pending.is_empty());
        assert_eq!(config.trusted["c"], "C");
    }

    #[test]
    fn notify_once_per_batch_only_for_successful_receives() {
        let mut receipts = Receipts::default();
        let idle = json!({"type":"idle"});
        let file = json!({"type":"done","sending":false,"peer":"B","kind":"file"});
        assert!(receipts
            .observe(&json!({"type":"done","sending":true,"peer":"A","kind":"text"}))
            .is_none());
        assert!(receipts.observe(&idle).is_none());
        assert!(receipts.observe(&file).is_none());
        assert!(receipts.observe(&file).is_none());
        assert!(receipts.observe(&json!({"type":"error"})).is_none());
        let batch = receipts.observe(&idle).unwrap();
        assert_eq!((batch.peer.as_str(), batch.count), ("B", 2));
        assert!(receipts.observe(&idle).is_none());
    }

    #[test]
    fn local_install_checks_digest_before_replacing_engine() {
        let root = tempfile::tempdir().unwrap();
        let exe = root.path().join("engine");
        let asset = root.path().join("transfer.bin");
        fs::write(&exe, b"old").unwrap();
        fs::write(&asset, b"new").unwrap();
        let hash = format!("{:x}", Sha256::digest(b"new"));
        tauri::async_runtime::block_on(async {
            assert!(install(&exe, Some(asset.clone()), "incorrect", None)
                .await
                .is_err());
            assert_eq!(fs::read(&exe).unwrap(), b"old");
            install(&exe, Some(asset), &hash, None).await.unwrap();
        });
        assert!(verified(&exe, &hash).unwrap());
        fs::write(&exe, b"modified").unwrap();
        assert!(!verified(&exe, &hash).unwrap());
    }
}
