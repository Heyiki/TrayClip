use crate::{app_state::AppState, ocr, transfer};
use anyhow::{bail, ensure, Context, Result};
use ring::signature::{UnparsedPublicKey, ED25519};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path, time::Duration};

const TARGET: &str = env!("TRAYCLIP_TARGET");
const REPO: &str = env!("TRAYCLIP_GITHUB_REPOSITORY");
const KEY: Option<&str> = option_env!("TRAYCLIP_PLUGIN_PUBLIC_KEY");
const LIMIT: usize = 1024 * 1024;
const CACHE: &str = "plugin-updates.json";
pub const ACTIVE: &str = "active-plugin";
static JOB: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Plugin {
    Ocr,
    Transfer,
    Mcp,
}

#[derive(Deserialize)]
struct Signed {
    payload: String,
    signature: String,
}
#[derive(Deserialize)]
struct Index {
    repository: String,
    target: String,
    revision: u64,
    expires: i64,
    releases: Vec<Release>,
}
#[derive(Clone, Deserialize)]
pub struct Release {
    pub plugin: Plugin,
    pub version: String,
    min_app: String,
    protocol: u32,
    pub asset: serde_json::Value,
}
#[derive(Serialize)]
pub struct Update {
    plugin: Plugin,
    version: String,
}

fn hex<const N: usize>(text: &str) -> Result<[u8; N]> {
    ensure!(
        text.len() == N * 2 && text.is_ascii(),
        "Invalid signing material"
    );
    let mut bytes = [0; N];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)?;
    }
    Ok(bytes)
}
fn verify(raw: &[u8], key: &str) -> Result<Index> {
    ensure!(raw.len() <= LIMIT, "Plugin index too large");
    let signed: Signed = serde_json::from_slice(raw)?;
    UnparsedPublicKey::new(&ED25519, hex::<32>(key)?)
        .verify(signed.payload.as_bytes(), &hex::<64>(&signed.signature)?)
        .map_err(|_| anyhow::anyhow!("Invalid plugin index signature"))?;
    let index: Index = serde_json::from_str(&signed.payload)?;
    ensure!(
        index.repository == REPO && index.target == TARGET,
        "Wrong plugin distribution"
    );
    Ok(index)
}
fn key() -> Result<&'static str> {
    KEY.filter(|k| !k.is_empty())
        .context("Plugin updates are not configured in this build")
}
fn read_index(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        path.metadata()?.len() <= LIMIT as u64,
        "Plugin index too large"
    );
    Ok(fs::read(path)?)
}
fn stable(value: &str) -> Result<Version> {
    let v = Version::parse(value)?;
    ensure!(
        v.pre.is_empty() && v.build.is_empty(),
        "Expected stable plugin version"
    );
    Ok(v)
}
impl Release {
    fn supported_protocol(&self) -> bool {
        self.protocol == 1 || (self.plugin == Plugin::Mcp && self.protocol == 2)
    }
}
impl Index {
    fn fresh(&self, floor: u64) -> Result<()> {
        ensure!(
            self.revision >= floor && self.expires > chrono::Utc::now().timestamp(),
            "Stale plugin index"
        );
        Ok(())
    }
    fn best(&self, plugin: Plugin, current: &str) -> Result<Option<Release>> {
        let app = Version::parse(env!("CARGO_PKG_VERSION"))?;
        let mut highest = stable(current)?;
        let mut result = None;
        for item in &self.releases {
            if item.plugin != plugin || !item.supported_protocol() || stable(&item.min_app)? > app {
                continue;
            }
            let version = stable(&item.version)?;
            if version > highest {
                highest = version;
                result = Some(item.clone());
            }
        }
        Ok(result)
    }
}

// Do not reselect a different release from the installed snapshot after an app upgrade.
// Expiry limits new installs only; installed copies must keep working offline.
pub fn active(root: &Path, plugin: Plugin) -> Option<Release> {
    installed(root, plugin, key().ok()?)
}
fn installed(root: &Path, plugin: Plugin, public_key: &str) -> Option<Release> {
    let path = root.join(ACTIVE);
    if path.metadata().ok()?.len() > LIMIT as u64 + 128 {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let (version, raw) = text.split_once('\n')?;
    let index = verify(raw.as_bytes(), public_key).ok()?;
    let item = index
        .releases
        .into_iter()
        .find(|r| r.plugin == plugin && r.version == version)?;
    stable(&item.version).ok()?;
    (item.supported_protocol()
        && stable(&item.min_app).ok()? <= Version::parse(env!("CARGO_PKG_VERSION")).ok()?)
    .then_some(item)
}
pub fn persist(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn activate_after_test(
    root: &Path,
    version: &str,
    raw: &[u8],
    test: impl FnOnce() -> Result<()>,
) -> Result<()> {
    test()?;
    activate(root, version, raw)
}
fn activate(root: &Path, version: &str, raw: &[u8]) -> Result<()> {
    persist(
        &root.join(ACTIVE),
        &[version.as_bytes(), b"\n", raw].concat(),
    )
}
fn candidate(index: &Index, root: &Path, plugin: Plugin) -> Result<Option<Release>> {
    let current = match plugin {
        Plugin::Ocr => ocr::current_version(&root.join("ocr")),
        Plugin::Mcp => bail!("Use the MCP index"),
        Plugin::Transfer => transfer::current_version(&root.join("transfer")),
    };
    index.best(plugin, current.as_deref().unwrap_or("0.0.0"))
}
async fn fetch(path: &Path, prefix: &str) -> Result<(Index, Vec<u8>)> {
    let key = key()?;
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get(format!(
            "https://raw.githubusercontent.com/{REPO}/HEAD/config/plugins/{prefix}{TARGET}.json"
        ))
        .send()
        .await?
        .error_for_status()?;
    let mut raw = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(raw.len() + chunk.len() <= LIMIT, "Plugin index too large");
        raw.extend_from_slice(&chunk);
    }
    let index = verify(&raw, key)?;
    index.fresh(if path.try_exists()? {
        verify(&read_index(&path)?, key)?.revision
    } else {
        1
    })?;
    persist(path, &raw)?;
    Ok((index, raw))
}
pub async fn mcp_release(root: &Path, current: &str) -> Result<Option<(Release, Vec<u8>)>> {
    let (index, raw) = fetch(&root.join(CACHE), "mcp-").await?;
    Ok(index.best(Plugin::Mcp, current)?.map(|item| (item, raw)))
}
async fn check(root: &Path) -> Result<Vec<Update>> {
    let (index, _) = fetch(&root.join(CACHE), "").await?;
    let mut updates = vec![];
    for plugin in [Plugin::Ocr, Plugin::Transfer] {
        if let Some(item) = candidate(&index, root, plugin)? {
            updates.push(Update {
                plugin,
                version: item.version,
            });
        }
    }
    Ok(updates)
}
#[tauri::command]
pub async fn check_plugin_updates(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<Update>, String> {
    if window.label() != "main" {
        return Err("Main window only".into());
    }
    let _job = JOB.try_lock().map_err(|_| "Plugin update busy")?;
    check(state.paths.db_path.parent().unwrap())
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn update_plugin(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    service: tauri::State<'_, transfer::Service>,
    plugin: Plugin,
    version: String,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Main window only".into());
    }
    let job = JOB.try_lock().map_err(|_| "Plugin update busy")?;
    let root = state.paths.db_path.parent().unwrap().to_owned();
    let raw = read_index(&root.join(CACHE)).map_err(|e| e.to_string())?;
    let select = || -> Result<Release> {
        let index = verify(&raw, key()?)?;
        index.fresh(1)?;
        candidate(&index, &root, plugin)?
            .filter(|r| r.version == version)
            .context("Check for updates again")
    };
    let item = select().map_err(|e| e.to_string())?;
    match plugin {
        Plugin::Ocr => tauri::async_runtime::spawn_blocking(move || {
            let _job = job;
            ocr::update(&root.join("ocr"), item, &raw)
        })
        .await
        .map_err(|e| e.to_string())?,
        Plugin::Mcp => return Err("Use the MCP index".into()),
        Plugin::Transfer => transfer::update(&root.join("transfer"), &service, item, raw).await,
    }
    .map_err(|e| format!("{e:#}"))
}

use sha2::{Digest, Sha256};
pub const CANCELLED: &str = "OCR download cancelled";
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    staged: &mut tempfile::NamedTempFile,
    sha256: &str,
    limit: u64,
    progress: impl Fn(u64, Option<u64>),
    cancel: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    if *cancel.borrow() {
        bail!(CANCELLED);
    }
    let mut response = tokio::select! {
        biased;
        _ = cancel.changed() => bail!(CANCELLED),
        response = client.get(url).send() => response?.error_for_status()?,
    };
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        bail!("Plugin download exceeds size limit");
    }
    let total = response.content_length();
    let mut downloaded = 0;
    progress(downloaded, total);
    let mut hash = Sha256::new();
    let mut last_report = std::time::Instant::now();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.changed() => bail!(CANCELLED),
            chunk = response.chunk() => chunk?,
        };
        let Some(chunk) = chunk else { break };
        downloaded += chunk.len() as u64;
        if downloaded > limit {
            bail!("Plugin download exceeds size limit");
        }
        staged.write_all(&chunk)?;
        hash.update(&chunk);
        if last_report.elapsed() >= Duration::from_millis(100) {
            progress(downloaded, total);
            last_report = std::time::Instant::now();
        }
    }
    staged.flush()?;
    if format!("{:x}", hash.finalize()) != sha256 {
        bail!("Plugin download failed SHA-256 verification");
    }
    progress(downloaded, total);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;
    #[test]
    fn release_signer_matches_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let output = std::process::Command::new("node")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .arg("scripts/plugin-signing-fixture.mjs")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let key = String::from_utf8(output.stdout).unwrap();
        let key = key
            .trim()
            .strip_prefix("TRAYCLIP_PLUGIN_PUBLIC_KEY=")
            .unwrap();
        let raw = read_index(&dir.path().join(format!("{TARGET}.json"))).unwrap();
        let index = verify(&raw, &key).unwrap();
        index.fresh(1).unwrap();
        let item = index.best(Plugin::Transfer, "0.1.0").unwrap().unwrap();
        assert_eq!(item.version, "1.2.3");
        let mcp = read_index(&dir.path().join(format!("mcp-{TARGET}.json"))).unwrap();
        let signed = verify(&mcp, key).unwrap();
        assert_eq!(
            signed.best(Plugin::Mcp, "0.1.0").unwrap().unwrap().version,
            "0.2.0"
        );
        assert!(index.best(Plugin::Mcp, "0.0.0").unwrap().is_none());
        activate(dir.path(), &item.version, &raw).unwrap();
        assert_eq!(
            installed(dir.path(), Plugin::Transfer, &key).unwrap().asset["size"],
            TARGET.len()
        );
    }
    fn sign(payload: serde_json::Value) -> (Vec<u8>, String) {
        let key = Ed25519KeyPair::from_seed_unchecked(&[3; 32]).unwrap();
        let to_hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let payload = payload.to_string();
        let signature = to_hex(key.sign(payload.as_bytes()).as_ref());
        (
            serde_json::to_vec(&json!({"payload":payload,"signature":signature})).unwrap(),
            to_hex(key.public_key().as_ref()),
        )
    }
    fn fixture() -> serde_json::Value {
        json!({"repository": REPO, "target":TARGET, "revision":7, "expires":4102444800i64,"releases":[
            {"plugin":"transfer","version":"1.1.0","min_app":"0.1.0","protocol":1,"asset":{}},
            {"plugin":"ocr","version":"1.10.0","min_app":"0.1.0","protocol":1,"asset":{}},
            {"plugin":"ocr","version":"1.9.0","min_app":"0.1.0","protocol":1,"asset":{}},
            {"plugin":"ocr","version":"2.0.0","min_app":"0.1.0","protocol":2,"asset":{}},
            {"plugin":"ocr","version":"3.0.0","min_app":"99.0.0","protocol":1,"asset":{}}
        ]})
    }
    #[test]
    fn highest_compatible_without_downgrades() {
        let (raw, key) = sign(fixture());
        let index = verify(&raw, &key).unwrap();
        assert_eq!(
            index.best(Plugin::Ocr, "1.8.0").unwrap().unwrap().version,
            "1.10.0"
        );
        assert!(index.best(Plugin::Transfer, "1.2.0").unwrap().is_none());
        assert!(index.best(Plugin::Ocr, "1.10.0").unwrap().is_none());
        assert!(index.fresh(7).is_ok());
        assert!(index.fresh(8).is_err());
    }
    #[test]
    fn rejects_tampering_and_wrong_distribution() {
        let (raw, key) = sign(fixture());
        let changed = String::from_utf8(raw).unwrap().replace("1.10.0", "9.99.9");
        assert!(verify(changed.as_bytes(), &key).is_err());
        for field in ["repository", "target"] {
            let mut value = fixture();
            value[field] = json!("other");
            assert!(verify(&sign(value).0, &key).is_err());
        }
    }
    #[test]
    fn failed_probe_leaves_previous_version_selected() {
        let dir = tempfile::tempdir().unwrap();
        let (raw, key) = sign(fixture());
        activate(dir.path(), "1.9.0", &raw).unwrap();
        assert!(activate_after_test(dir.path(), "1.10.0", &raw, || bail!("probe failed")).is_err());
        assert_eq!(
            installed(dir.path(), Plugin::Ocr, &key).unwrap().version,
            "1.9.0"
        );
    }
    #[test]
    fn expiry_blocks_install_but_not_offline_use() {
        let dir = tempfile::tempdir().unwrap();
        let mut value = fixture();
        value["expires"] = json!(1);
        let (raw, key) = sign(value);
        assert!(verify(&raw, &key).unwrap().fresh(1).is_err());
        activate(dir.path(), "1.9.0", &raw).unwrap();
        assert_eq!(
            installed(dir.path(), Plugin::Ocr, &key).unwrap().version,
            "1.9.0"
        );
        assert!(installed(dir.path(), Plugin::Transfer, &key).is_none());
        activate(dir.path(), "2.0.0", &raw).unwrap();
        assert!(installed(dir.path(), Plugin::Ocr, &key).is_none());
    }
}

pub fn self_test(path: &Path, size: u64) -> Result<()> {
    use std::{
        process::{Command, Stdio},
        thread,
    };
    ensure!(path.metadata()?.len() == size, "Invalid package size");
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg("--self-test")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = std::time::Instant::now();
    loop {
        if let Some(exit) = child.try_wait()? {
            ensure!(exit.success(), "Plugin self-test failed");
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Plugin self-test timeout");
        }
        thread::sleep(Duration::from_millis(20));
    }
}
