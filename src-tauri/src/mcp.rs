mod tools;
use crate::{
    app_state::{AppState, DbPool},
    clipboard, db,
    plugins::{self, Plugin},
    source_app,
};
use anyhow::{ensure, Context, Result};
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tauri::{Emitter, Manager};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Access {
    remember: bool,
    auto_start: bool,
    get_stats: bool,
    get_clip_image: bool,
    get_clipboard_image: bool,
    ocr_image: bool,
    create_group: bool,
    rename_group: bool,
    update_clip: bool,
    delete_clip: bool,
    delete_group: bool,
    enabled: bool,
    groups: Vec<i64>,
    history: bool,
    get_clipboard: bool,
    set_clipboard: bool,
    create_clip: bool,
    move_clip: bool,
    pin_clip: bool,
}
impl Access {
    fn tools(&self) -> Vec<&'static str> {
        let shared = !self.groups.is_empty();
        let mut tools = Vec::new();
        if shared && self.history {
            tools.extend([
                "list_groups",
                "list_clips",
                "search_clips",
                "get_clip",
                "get_clips",
            ]);
        }
        for (name, granted) in [
            ("get_clipboard", self.get_clipboard),
            ("set_clipboard", self.set_clipboard),
            ("create_group", self.create_group),
            ("get_clipboard_image", self.get_clipboard_image),
            ("get_stats", shared && self.get_stats),
            ("get_clip_image", shared && self.get_clip_image),
            ("ocr_image", shared && self.ocr_image),
            ("rename_group", shared && self.rename_group),
            ("update_clip", shared && self.update_clip),
            ("delete_clip", shared && self.delete_clip),
            ("delete_group", shared && self.delete_group),
            ("create_clip", shared && self.create_clip),
            ("move_clip", shared && self.move_clip),
            ("pin_clip", shared && self.pin_clip),
        ] {
            if granted {
                tools.push(name);
            }
        }
        tools
    }
    fn usable(&self) -> bool {
        !self.tools().is_empty()
    }
    fn save(&self, conn: &Connection) -> Result<()> {
        if self.remember {
            let mut saved = self.clone();
            saved.enabled = false;
            db::save_plugin_config(conn, "mcp", &saved)?;
        } else {
            conn.execute("DELETE FROM plugin_settings WHERE plugin_id='mcp'", [])?;
        }
        Ok(())
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    id: Option<i64>,
    group_id: Option<i64>,
    query: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
    pinned: Option<bool>,
    ids: Option<Vec<i64>>,
    text: Option<String>,
    name: Option<String>,
    source_app: Option<String>,
    content_type: Option<String>,
    from: Option<chrono::DateTime<chrono::FixedOffset>>,
    to: Option<chrono::DateTime<chrono::FixedOffset>>,
}
const TEXT_SCOPE: &str = "group_id IN
    (SELECT id FROM clip_groups WHERE id IN (SELECT value FROM json_each(?1)))
    AND content_type IN ('plain_text','rich_text') AND plain_text IS NOT NULL";

fn query(conn: &Connection, groups: &[i64], name: &str, args: Value) -> Result<Value> {
    let a: Args = serde_json::from_value(args)?;
    let allowed = serde_json::to_string(groups)?;
    if name == "list_groups" {
        let mut stmt = conn.prepare(
            "SELECT id,name FROM clip_groups WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY id"
        )?;
        let rows = stmt.query_map([allowed], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))
        })?;
        return Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?));
    }
    if matches!(name, "get_clip" | "get_clips") {
        let ids = if name == "get_clip" {
            vec![a.id.context("Missing id")?]
        } else {
            a.ids.context("Missing ids")?
        };
        ensure!((1..=20).contains(&ids.len()), "Invalid batch size");
        let mut stmt = conn.prepare(&format!(
            "SELECT plain_text FROM clips WHERE {TEXT_SCOPE} AND id=?2 AND length(CAST(plain_text AS BLOB))<=?3"
        ))?;
        let mut remaining = 1024 * 1024usize;
        let mut items = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            ensure!(*id > 0 && !ids[..i].contains(id), "Invalid id");
            let text: String = stmt.query_row(params![allowed, id, remaining], |r| r.get(0))?;
            remaining -= text.len();
            items.push(json!({"id":id,"text":text}));
        }
        return Ok(if name == "get_clip" {
            items.remove(0)
        } else {
            Value::Array(items)
        });
    }
    ensure!(
        matches!(name, "list_clips" | "search_clips"),
        "Unknown tool"
    );
    tools::list(conn, &allowed, name, a, tools::ListFormat::Legacy)
}

pub(crate) fn contains_token(text: &str) -> bool {
    text.split("tc_mcp_").skip(1).any(|tail| {
        tail.as_bytes()
            .get(..64)
            .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
    })
}

fn input_text(args: Args) -> Result<String> {
    let text = args.text.context("Missing text")?;
    ensure!(
        !text.trim().is_empty()
            && text.chars().count() <= 32768
            && !text.contains('\0')
            && !contains_token(&text)
            && clipboard::classify_text(&text).1.is_some(),
        "Invalid text"
    );
    Ok(text)
}

fn system_clipboard(state: &AppState, write: Option<String>) -> Result<Value> {
    if let Some(text) = write {
        let summary = clipboard::summarize_text(&text);
        let hash = db::compute_hash(
            &crate::models::ClipContentType::PlainText,
            &Some(text.clone()),
            &None,
            &[],
            &summary,
        );
        // Keep this write out of the monitor's history ingestion path.
        let mut last = state.last_clip_signature.lock();
        #[cfg(target_os = "linux")]
        clipboard::write_text_with_state(text, &mut state.clipboard.lock())?;
        #[cfg(not(target_os = "linux"))]
        clipboard::write_text(text)?;
        *last = Some(hash);
        return Ok(json!({"written":true}));
    }
    let revision = source_app::clipboard_revision();
    let source = source_app::detect();
    ensure!(
        !source_app::is_excluded(source.as_ref(), &state.settings.read().excluded_apps),
        "Excluded source"
    );
    #[cfg(target_os = "linux")]
    let text = clipboard::read_plain_text(&mut state.clipboard.lock())?;
    #[cfg(not(target_os = "linux"))]
    let text = clipboard::read_plain_text(&mut arboard::Clipboard::new()?)?;
    ensure!(
        source_app::clipboard_revision() == revision && source_app::detect() == source,
        "Clipboard changed"
    );
    ensure!(!contains_token(&text), "Unavailable text");
    Ok(json!({"text":text}))
}

fn dispatch(
    pool: &DbPool,
    access: &Access,
    name: &str,
    args: Value,
    clipboard_io: impl FnOnce(Option<String>) -> Result<Value>,
    changed: impl FnOnce(),
) -> Result<Value> {
    ensure!(access.enabled, "Disabled");
    match name {
        "get_clipboard" if access.get_clipboard => return clipboard_io(None),
        "set_clipboard" if access.set_clipboard => {
            return clipboard_io(Some(input_text(serde_json::from_value(args)?)?))
        }
        "create_clip" if access.create_clip => (),
        "move_clip" if access.move_clip => (),
        "pin_clip" if access.pin_clip => (),
        "list_groups" | "list_clips" | "search_clips" | "get_clip" | "get_clips"
            if access.history =>
        {
            let conn = pool.get()?;
            let tx = conn.unchecked_transaction()?;
            return query(&tx, &access.groups, name, args);
        }
        _ => anyhow::bail!("Permission denied"),
    }
    let a: Args = serde_json::from_value(args)?;
    let mut conn = pool.get()?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let target = || -> Result<i64> {
        let group = a.group_id.context("Missing group")?;
        ensure!(access.groups.contains(&group), "Group not shared");
        db::get_group(&tx, group)?;
        Ok(group)
    };
    let id = if name == "create_clip" {
        let group = target()?;
        let text = input_text(a)?;
        let summary = clipboard::summarize_text(&text);
        let now = chrono::Utc::now().to_rfc3339();
        // Explicit saves must not deduplicate or evict unrelated clipboard entries.
        let count = tx.execute("INSERT INTO clips(content_type,plain_text,summary,source_app,
            group_id,created_at,updated_at,position_updated_at,content_hash)
            SELECT 'plain_text',?1,?2,'MCP',?3,?4,?4,?4,'mcp:' || hex(randomblob(32))
            WHERE (SELECT count(*) FROM clips) < (SELECT retention_limit FROM app_settings WHERE id=1)",
            params![text,summary,group,now])?;
        ensure!(count == 1, "History full");
        tx.last_insert_rowid()
    } else {
        let id = a.id.context("Missing id")?;
        tx.query_row(
            &format!("SELECT 1 FROM clips WHERE {TEXT_SCOPE} AND id=?2"),
            params![serde_json::to_string(&access.groups)?, id],
            |_| Ok(()),
        )?;
        if name == "move_clip" {
            db::move_clip_to_group(&tx, id, Some(target()?))?;
        } else {
            db::pin_toggle(&tx, id, a.pinned.context("Missing pinned")?)?;
        }
        id
    };
    tx.commit()?;
    changed();
    Ok(json!({"id":id}))
}

const TOKEN_HASH: &str = "token.sha256";

fn random_hex() -> Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut random = [0u8; 32];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| anyhow::anyhow!("Secure randomness unavailable"))?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

fn rotate(root: &Path) -> Result<Value> {
    let token = format!("tc_mcp_{}", random_hex()?);
    plugins::persist(&root.join(TOKEN_HASH), &Sha256::digest(token.as_bytes()))?;
    Ok(
        json!({"mcpServers":{"trayclip":{"command":binary(root),"args":[],
        "env":{"TRAYCLIP_MCP_TOKEN":token}}}}),
    )
}

fn client_config(root: &Path, refresh: bool) -> Result<Option<Value>> {
    if refresh || !root.join(TOKEN_HASH).try_exists()? {
        return rotate(root).map(Some);
    }
    Ok(None)
}

struct Session {
    address: SocketAddr,
    stopped: Arc<Mutex<bool>>,
    file: PathBuf,
}
impl Drop for Session {
    fn drop(&mut self) {
        *self.stopped.lock() = true;
        let _ = fs::remove_file(&self.file);
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
    }
}
fn serve(
    mut stream: TcpStream,
    handler: &impl Fn(&str, Value, bool, bool) -> Result<Value>,
    nonce: &str,
    hash_path: &Path,
    stopped: &Mutex<bool>,
) -> Result<()> {
    let timeout = Some(Duration::from_secs(2));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    // Prove this is the live listener before the helper sends credentials.
    stream.write_all(nonce.as_bytes())?;
    let mut bytes = Vec::new();
    (&mut stream).take(524289).read_to_end(&mut bytes)?;
    // Serialize side effects with revocation, never with socket reads or writes.
    let inactive = stopped.lock();
    ensure!(bytes.len() <= 524288 && !*inactive, "Inactive session");
    let req: Value = serde_json::from_slice(&bytes)?;
    let token = req["token"].as_str().context("Unauthorized")?;
    let digest = Sha256::digest(token.as_bytes());
    ensure!(
        (req["protocol"] == 1 || req["protocol"] == 2) && fs::read(hash_path)?[..] == digest[..],
        "Unauthorized"
    );
    let name = req["name"].as_str().context("Missing tool")?;
    let v2 = req["protocol"] == 2;
    let args = req["arguments"].clone();
    let result = (move || -> Result<Value> {
        if name == "authenticate" {
            return Ok(Value::Bool(true));
        }
        if v2 && matches!(name, "delete_clip" | "delete_group" | "ocr_image") {
            drop(inactive);
            let prepared = handler(name, args.clone(), true, true)?;
            let inactive = stopped.lock();
            ensure!(
                !*inactive && fs::read(hash_path)?[..] == digest[..],
                "Permission denied"
            );
            if name == "ocr_image" {
                return Ok(prepared);
            }
            return handler(
                name,
                json!({"arguments":args,"confirmed":prepared}),
                true,
                false,
            );
        }
        handler(name, args, v2, false)
    })();
    let response = match result {
        Ok(data) => json!({"data":data}),
        Err(e) if v2 => json!({"error":tools::error_code(&e)}),
        Err(e) => return Err(e),
    };
    let response = serde_json::to_vec(&response)?;
    if !*stopped.lock() && fs::read(hash_path)?[..] == digest[..] {
        stream.write_all(&response)?;
    }
    Ok(())
}
fn start(
    root: &Path,
    handler: impl Fn(&str, Value, bool, bool) -> Result<Value> + Send + 'static,
) -> Result<Session> {
    let hash_path = root.join(TOKEN_HASH);
    ensure!(
        fs::metadata(&hash_path)?.len() == 32,
        "Generate MCP token first"
    );
    let nonce = random_hex()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let stopped = Arc::new(Mutex::new(false));
    let file = root.join("session.json");
    plugins::persist(
        &file,
        &serde_json::to_vec(&json!({"port":address.port(),"nonce":nonce}))?,
    )?;
    let session = Session {
        address,
        stopped: stopped.clone(),
        file,
    };
    std::thread::Builder::new()
        .name("trayclip-mcp".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if *stopped.lock() {
                    break;
                }
                let Ok(stream) = stream else { break };
                let _ = serve(stream, &handler, &nonce, &hash_path, &stopped);
            }
        })?;
    Ok(session)
}
#[derive(Default)]
pub struct Service {
    state: Mutex<(Access, Option<Session>)>,
    install: tokio::sync::Mutex<()>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Action {
    Status,
    Rotate,
    Configure { access: Access },
    Check,
    Install { version: String },
    Uninstall,
}
fn binary(root: &Path) -> PathBuf {
    root.join(format!("trayclip-mcp{}", std::env::consts::EXE_SUFFIX))
}
fn installed(root: &Path) -> Option<String> {
    let item = plugins::active(root, Plugin::Mcp)?;
    let path = binary(root);
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.len() > 16 * 1024 * 1024
        || meta.len() != item.asset["size"].as_u64()?
    {
        return None;
    }
    let hash = format!("{:x}", Sha256::digest(fs::read(path).ok()?));
    (item.asset["sha256"] == hash).then_some(item.version)
}
async fn install(root: &Path, item: plugins::Release, raw: Vec<u8>) -> Result<()> {
    let size = item.asset["size"].as_u64().context("Missing size")?;
    ensure!((1..=16 * 1024 * 1024).contains(&size), "Invalid MCP size");
    let hash = item.asset["sha256"].as_str().context("Missing digest")?;
    let url = format!(
        "https://github.com/{}/releases/download/mcp-v{}/trayclip-mcp-{}.bin",
        env!("TRAYCLIP_GITHUB_REPOSITORY"),
        item.version,
        env!("TRAYCLIP_TARGET")
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()?;
    let temp = tempfile::tempdir_in(root)?;
    let mut tmp = tempfile::NamedTempFile::new_in(temp.path())?;
    let (_tx, mut cancel) = tokio::sync::watch::channel(false);
    plugins::download(&client, &url, &mut tmp, hash, size, |_, _| {}, &mut cancel).await?;
    let staged = binary(temp.path());
    tmp.persist(&staged)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o700))?;
    }
    let root = root.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        plugins::self_test(&staged, size)?;
        replace(&root, temp, &item.version, &raw)
    })
    .await?
}

fn replace(root: &Path, temp: tempfile::TempDir, version: &str, raw: &[u8]) -> Result<()> {
    let exe = binary(root);
    let staged = binary(temp.path());
    let previous = temp.path().join("previous");
    if exe.try_exists()? {
        fs::rename(&exe, &previous).context("Disconnect MCP clients before updating")?;
    }
    let result = plugins::activate_after_test(root, version, raw, || {
        fs::rename(&staged, &exe)?;
        Ok(())
    });
    if result.is_err() {
        if previous.exists() {
            if fs::rename(&previous, &exe).is_err() {
                let saved = temp.keep();
                anyhow::bail!("Restore previous MCP binary from {}", saved.display());
            }
        } else if !staged.exists() {
            let _ = fs::remove_file(exe);
        }
    }
    result
}

#[tauri::command]
pub async fn mcp_action(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    service: tauri::State<'_, Service>,
    action: Action,
) -> Result<Value, String> {
    if window.label() != "main" {
        return Err("Main window only".into());
    }
    let root = window
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("mcp");
    run(&root, &state.pool, &service, action, window.app_handle())
        .await
        .map_err(|e| format!("{e:#}"))
}
pub fn restore(app: &tauri::AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let service = app.state::<Service>();
    let conn = state.pool.get()?;
    let Some(mut access) = db::plugin_config::<Access>(&conn, "mcp")? else {
        return Ok(());
    };
    let root = app.path().app_local_data_dir()?.join("mcp");
    if !access.remember || installed(&root).is_none() || !root.join(TOKEN_HASH).is_file() {
        return Access::default().save(&conn);
    }
    let groups = db::list_groups(&conn)?;
    access
        .groups
        .retain(|id| groups.iter().any(|g| g.id == *id));
    access.enabled = access.auto_start && access.usable();
    drop(conn);
    tauri::async_runtime::block_on(run(
        &root,
        &state.pool,
        &service,
        Action::Configure { access },
        app,
    ))?;
    Ok(())
}

async fn run(
    root: &Path,
    pool: &DbPool,
    service: &Service,
    action: Action,
    app: &tauri::AppHandle,
) -> Result<Value> {
    let _lock = service.install.try_lock().context("MCP busy")?;
    let mut version = installed(root);
    let mut available = None;
    let refresh = matches!(action, Action::Rotate);
    match action {
        Action::Rotate => {
            ensure!(version.is_some(), "Install MCP first");
        }
        Action::Check | Action::Install { .. } => {
            if matches!(action, Action::Install { .. }) {
                ensure!(!service.state.lock().0.enabled, "Disable MCP first");
            }
            fs::create_dir_all(root)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
            }
            let candidate =
                plugins::mcp_release(root, version.as_deref().unwrap_or("0.0.0")).await?;
            if let Action::Install { version: expected } = action {
                let (item, raw) = candidate.context("No compatible MCP release")?;
                ensure!(item.version == expected, "Check again before installing");
                install(root, item, raw).await?;
                version = Some(expected);
            } else {
                available = candidate.map(|(r, _)| r.version);
            }
        }
        Action::Configure { mut access } => {
            access.auto_start &= access.remember;
            ensure!(version.is_some(), "Install MCP first");
            let mut state = service.state.lock();
            let session = if access.enabled {
                ensure!(
                    version.is_some() && access.usable(),
                    "Choose permissions and any required groups"
                );
                let conn = pool.get()?;
                for id in &access.groups {
                    db::get_group(&conn, *id)?;
                }
                state.1.take();
                state.0.enabled = false;
                let app = app.clone();
                let permissions = access.clone();
                Some(start(root, move |name, args, v2, prepare| {
                    let state = app.state::<AppState>();
                    if v2 {
                        if let Some(data) =
                            tools::run(&app, &state, &permissions, name, &args, prepare)?
                        {
                            return Ok(data);
                        }
                    }
                    dispatch(
                        &state.pool,
                        &permissions,
                        name,
                        args,
                        |text| system_clipboard(&state, text),
                        || {
                            let _ = app.emit("clips://updated", ());
                        },
                    )
                })?)
            } else {
                None
            };
            state.1.take();
            state.0.enabled = false;
            let conn = pool.get()?;
            access.save(&conn)?;
            *state = (access, session);
        }
        Action::Uninstall => {
            *service.state.lock() = Default::default();
            let conn = pool.get()?;
            Access::default().save(&conn)?;
            for path in [
                binary(root),
                root.join(plugins::ACTIVE),
                root.join("session.json"),
                root.join(TOKEN_HASH),
            ] {
                if path.try_exists()? {
                    fs::remove_file(path).context("Disconnect MCP clients first")?;
                }
            }
            version = None;
        }
        Action::Status => {}
    }
    let conn = pool.get()?;
    let groups = db::list_groups(&conn)?;
    let mut state = service.state.lock();
    if version.is_none() {
        *state = Default::default();
    }
    state
        .0
        .groups
        .retain(|id| groups.iter().any(|g| g.id == *id));
    if !state.0.usable() {
        state.0.enabled = false;
        state.1.take();
    }
    let _active_request = state
        .1
        .as_ref()
        .filter(|_| refresh)
        .map(|s| s.stopped.lock());
    let config = if version.is_some() {
        client_config(root, refresh)?
    } else {
        None
    };
    Ok(
        json!({"version":version,"available":available,"present":binary(root).exists(),"access":state.0,"groups":groups,"config":config}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provision_once_and_preserve_token_until_refresh() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let config = client_config(dir, false).unwrap().unwrap();
        let token = config["mcpServers"]["trayclip"]["env"]["TRAYCLIP_MCP_TOKEN"]
            .as_str()
            .unwrap();
        let digest = fs::read(dir.join(TOKEN_HASH)).unwrap();
        assert_eq!(digest, Sha256::digest(token.as_bytes()).to_vec());
        assert!(client_config(dir, false).unwrap().is_none());
        assert_eq!(digest, fs::read(dir.join(TOKEN_HASH)).unwrap());
        assert!(client_config(dir, true).unwrap().is_some());
        assert_ne!(digest, fs::read(dir.join(TOKEN_HASH)).unwrap());
    }
    #[test]
    fn protocol_one_session_still_returns_original_array() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = rotate(root).unwrap();
        let session = start(root, |name, _, v2, _| {
            assert!(!v2);
            query(&fixture(), &[1], name, json!({}))
        })
        .unwrap();
        let mut socket = TcpStream::connect(session.address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket.read_exact(&mut [0; 64]).unwrap();
        serde_json::to_writer(&mut socket,&json!({"protocol":1,"token":config["mcpServers"]["trayclip"]["env"]["TRAYCLIP_MCP_TOKEN"],"name":"list_clips","arguments":{}})).unwrap();
        socket.shutdown(std::net::Shutdown::Write).unwrap();
        let result: Value = serde_json::from_reader(socket).unwrap();
        assert_eq!(result["data"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn activation_failure_restores_stable_client_path() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        fs::write(binary(dir), b"old").unwrap();
        let stage = tempfile::tempdir_in(dir).unwrap();
        fs::write(binary(stage.path()), b"new").unwrap();
        fs::create_dir(dir.join(plugins::ACTIVE)).unwrap();
        assert!(replace(dir, stage, "0.1.1", b"index").is_err());
        assert_eq!(fs::read(binary(dir)).unwrap(), b"old");
    }
    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db::initialize_database(&db).unwrap();
        db.execute_batch("INSERT INTO clip_groups(id,name,created_at,updated_at) VALUES(1,'shared','1','1'),(2,'private','2','2');
            WITH samples(id,gid,kind,body,stamp) AS (VALUES(1,1,'plain_text','中文 abc','1'),(2,2,'plain_text','abc secret','2'),(3,NULL,'plain_text','abc secret','3'),(4,1,'image','abc path','4'),(5,1,'file_paths','abc path','5'),(6,1,'rich_text',NULL,'6'),(7,1,'rich_text','plain part','7'))
            INSERT INTO clips(id,group_id,content_type,plain_text,created_at,updated_at,position_updated_at,content_hash,summary)
            SELECT id,gid,kind,body,stamp,stamp,stamp,stamp,'' FROM samples;").unwrap();
        db
    }
    #[test]
    fn writes_require_individual_grants_and_preserve_private_rows() {
        let temp = tempfile::tempdir().unwrap();
        let pool = db::create_pool(&crate::paths::AppPaths {
            db_path: temp.path().join("test.db"),
            images_dir: temp.path().join("images"),
        })
        .unwrap();
        let conn = pool.get().unwrap();
        for group in ["first", "second", "private"] {
            db::save_group(&conn, None, group).unwrap();
        }
        let changed = std::cell::Cell::new(0);
        let clipboard = std::cell::RefCell::new(String::from("before"));
        let call = |access: &Access, name, args| {
            dispatch(
                &pool,
                access,
                name,
                args,
                |write| {
                    if let Some(text) = write {
                        clipboard.replace(text);
                    }
                    Ok(json!(clipboard.borrow().as_str()))
                },
                || changed.set(changed.get() + 1),
            )
        };
        let mut access = Access {
            enabled: true,
            groups: vec![1, 2],
            history: true,
            ..Default::default()
        };
        let create = json!({"group_id":1,"text":"example"});
        assert!(call(&access, "create_clip", create.clone()).is_err());
        assert!(call(&access, "get_clipboard", json!({})).is_err());
        assert!(call(&access, "set_clipboard", json!({"text":"after"})).is_err());
        access.get_clipboard = true;
        assert_eq!(call(&access, "get_clipboard", json!({})).unwrap(), "before");
        access.get_clipboard = false;
        access.set_clipboard = true;
        call(&access, "set_clipboard", json!({"text":"after"})).unwrap();
        assert_eq!(clipboard.borrow().as_str(), "after");
        assert!(call(&access, "get_clipboard", json!({})).is_err());
        access.create_clip = true;
        assert!(call(
            &access,
            "create_clip",
            json!({"group_id":3,"text":"hidden"})
        )
        .is_err());
        assert_eq!(
            call(&access, "create_clip", create.clone()).unwrap()["id"],
            1
        );
        call(
            &access,
            "create_clip",
            json!({"group_id":2,"text":"second"}),
        )
        .unwrap();
        let pin = json!({"id":1,"pinned":true});
        let mov = json!({"id":1,"group_id":2});
        assert!(call(&access, "pin_clip", pin.clone()).is_err());
        assert!(call(&access, "move_clip", mov.clone()).is_err());
        access.pin_clip = true;
        call(&access, "pin_clip", pin.clone()).unwrap();
        let items = call(&access, "list_clips", json!({"pinned":true})).unwrap();
        assert_eq!(items.as_array().unwrap().len(), 1);
        assert_eq!(items[0]["id"], 1);
        assert_eq!(
            call(&access, "get_clips", json!({"ids":[2,1]})).unwrap()[0]["text"],
            "second"
        );
        assert!(call(&access, "get_clips", json!({"ids":[1,1]})).is_err());
        access.move_clip = true;
        assert!(call(&access, "move_clip", json!({"id":1,"group_id":3})).is_err());
        call(&access, "move_clip", mov.clone()).unwrap();
        assert_eq!(changed.get(), 4);
        assert_eq!(db::get_clip_by_id(&conn, 1).unwrap().group_id, Some(2));
        db::move_clip_to_group(&conn, 1, Some(3)).unwrap();
        assert!(call(&access, "pin_clip", pin).is_err());
        assert!(call(&access, "move_clip", mov).is_err());
        assert!(call(&access, "get_clips", json!({"ids":[2,1]})).is_err());
        access.history = false;
        assert!(call(&access, "get_clip", json!({"id":2})).is_err());
        call(&access, "create_clip", create.clone()).unwrap();
        assert_eq!(db::get_clip_by_id(&conn, 1).unwrap().group_id, Some(3));
        conn.execute("UPDATE app_settings SET retention_limit=3", [])
            .unwrap();
        assert!(call(&access, "create_clip", create).is_err());
        assert_eq!(changed.get(), 5);
    }
    #[test]
    fn scopes_every_tool_to_authorized_text() {
        let db = fixture();
        let run = |name, params| query(&db, &[1], name, params).unwrap();
        assert_eq!(
            run("list_groups", json!({})),
            json!([{"id":1,"name":"shared"}])
        );
        assert_eq!(run("list_clips", json!({})).as_array().unwrap().len(), 2);
        assert_eq!(run("list_clips", json!({"group_id":2})), json!([]));
        assert_eq!(run("list_clips", json!({"limit":1,"offset":1}))[0]["id"], 1);
        assert_eq!(
            run("search_clips", json!({"query":"ABC"}))
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(run("get_clip", json!({"id":7}))["text"], "plain part");
        for id in 2..=6 {
            assert!(query(&db, &[1], "get_clip", json!({"id":id})).is_err());
        }
        assert!(query(&db, &[], "get_clip", json!({"id":1})).is_err());
        db.execute("UPDATE clips SET group_id=2 WHERE id=1", [])
            .unwrap();
        assert!(query(&db, &[1], "get_clip", json!({"id":1})).is_err());
        assert!(query(&db, &[1], "delete_clip", json!({"id":1})).is_err());
        assert!(query(&db, &[1], "list_clips", json!({"limit":51})).is_err());
    }
}
#[cfg(test)]
#[test]
#[ignore = "set TRAYCLIP_TEST_MCP_EXE to the compiled server"]
fn stdio_to_database_and_revocation() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pool = db::create_pool(&crate::paths::AppPaths {
        db_path: root.join("test.db"),
        images_dir: root.join("images"),
    })
    .unwrap();
    let conn = pool.get().unwrap();
    db::save_group(&conn, None, "shared").unwrap();
    db::save_group(&conn, None, "private").unwrap();
    conn.execute_batch("INSERT INTO clips(content_type,plain_text,summary,group_id,created_at,updated_at,content_hash,position_updated_at) VALUES('plain_text','example','',1,'1','1','a','1'),('plain_text','private','',2,'1','1','b','1');").unwrap();
    fs::copy(
        std::env::var_os("TRAYCLIP_TEST_MCP_EXE").unwrap(),
        binary(root),
    )
    .unwrap();
    let config = rotate(root).unwrap();
    let token = config["mcpServers"]["trayclip"]["env"]["TRAYCLIP_MCP_TOKEN"]
        .as_str()
        .unwrap();
    let open = |group| {
        let pool = pool.clone();
        let access = Access {
            enabled: true,
            history: true,
            groups: vec![group],
            ..Default::default()
        };
        start(root, move |name, args, _, _| {
            if name == "capabilities" {
                return Ok(json!(access.tools()));
            }
            dispatch(&pool, &access, name, args, |_| panic!(), || panic!())
        })
        .unwrap()
    };
    let session = open(1);
    assert!(!fs::read_to_string(root.join("session.json"))
        .unwrap()
        .contains(token));
    let initialize = |credential: Option<&str>| {
        let mut command = Command::new(binary(root));
        command.env_remove("TRAYCLIP_MCP_TOKEN");
        if let Some(value) = credential {
            command.env("TRAYCLIP_MCP_TOKEN", value);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}})).unwrap();
        serde_json::from_slice::<Value>(&child.wait_with_output().unwrap().stdout).unwrap()
    };
    assert_eq!(initialize(None)["error"]["code"], -32001);
    assert_eq!(initialize(Some("incorrect"))["error"]["code"], -32001);
    let mut child = Command::new(binary(root))
        .env("TRAYCLIP_MCP_TOKEN", token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}})).unwrap();
    assert!(lines.next().unwrap().unwrap().contains("serverInfo"));
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    let mut read = |id| {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_clip","arguments":{"id":id}}})).unwrap();
        serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap()["result"].clone()
    };
    assert!(read(1).to_string().contains("example"));
    assert_eq!(read(2)["isError"], true);
    drop(session);
    assert_eq!(read(1)["isError"], true);
    let _new = open(2);
    assert_eq!(read(1)["isError"], true);
    assert!(read(2).to_string().contains("private"));
    let updated = rotate(root).unwrap();
    assert_eq!(read(2)["isError"], true);
    assert_eq!(initialize(Some(token))["error"]["code"], -32001);
    let new_token = updated["mcpServers"]["trayclip"]["env"]["TRAYCLIP_MCP_TOKEN"].as_str();
    assert!(initialize(new_token)["result"]["serverInfo"].is_object());
    drop(input);
    assert!(child.wait().unwrap().success());
}
