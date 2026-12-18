use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::GlobalShortcutExt;

use crate::{app_state::AppState, clipboard, db, models::{AppSettings, ClipGroup, ConfigPayload, HotkeySetting, ListClipsRequest, ListClipsResponse}};
use crate::managed_images::{canonical_images_root, is_within_canonical_root, remove_managed_images};

#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, KEYEVENTF_KEYUP, VK_CONTROL,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

fn runtime_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(any(target_os = "windows", test))]
fn resolve_hide_window_action(paste_after: bool, previous_hwnd: usize) -> Option<usize> {
    if paste_after && previous_hwnd != 0 {
        return Some(previous_hwnd);
    }
    None
}

fn recopy_clip_impl(state: &State<'_, AppState>, clip_id: i64) -> Result<(), String> {
    let record = {
        let conn = state.pool.get().map_err(runtime_error)?;
        let record = db::get_clip_by_id(&conn, clip_id).map_err(runtime_error)?;
        db::mark_clip_used(&conn, clip_id).map_err(runtime_error)?;
        record
    };
    #[cfg(target_os = "linux")]
    {
        let mut cb = state.clipboard.lock();
        clipboard::write_clipboard_with_state(&record, &mut cb).map_err(runtime_error)
    }
    #[cfg(not(target_os = "linux"))]
    {
        clipboard::write_clipboard(&record).map_err(runtime_error)
    }
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> Result<ConfigPayload, String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    let settings = db::load_settings(&conn).map_err(runtime_error)?;
    let hotkeys = db::list_hotkeys(&conn).map_err(runtime_error)?;
    Ok(ConfigPayload { settings, hotkeys })
}

#[tauri::command]
pub fn list_clips(state: State<'_, AppState>, payload: ListClipsRequest) -> Result<ListClipsResponse, String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::list_clips(&conn, &payload).map_err(runtime_error)
}

#[tauri::command]
pub fn get_clip_text(state: State<'_, AppState>, clip_id: i64) -> Result<String, String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::get_clip_text(&conn, clip_id).map_err(runtime_error)
}

/// Grants the webview read access to one image path and reports whether it can be loaded.
/// Paths inside the managed images directory are already covered by the static asset scope;
/// a path elsewhere is only granted when the user has actually copied it, which keeps this
/// from becoming a general file reader.
#[tauri::command]
pub fn allow_image_preview(app: AppHandle, state: State<'_, AppState>, path: String) -> Result<bool, String> {
    let Ok(canonical) = std::fs::canonicalize(&path) else { return Ok(false) };
    if !canonical.is_file() {
        return Ok(false);
    }
    // A missing images directory simply means this path is not one of our managed images,
    // so the recorded-path check below still gets to decide.
    let images_root = canonical_images_root(&state.paths.images_dir);
    if images_root
        .as_deref()
        .is_some_and(|root| is_within_canonical_root(root, &canonical, false))
    {
        // The static scope already covers this one.
        return Ok(true);
    }

    let conn = state.pool.get().map_err(runtime_error)?;
    if !is_recorded_file_path(&conn, &path)? {
        return Ok(false);
    }

    let scope = app.asset_protocol_scope();
    // The webview resolves the URL built from the original string, which is not always the
    // canonical form, so both spellings are granted.
    let _ = scope.allow_file(std::path::Path::new(&path));
    let _ = scope.allow_file(&canonical);
    Ok(true)
}

fn is_recorded_file_path(conn: &rusqlite::Connection, path: &str) -> Result<bool, String> {
    let mut statement = conn
        .prepare(
            "SELECT 1 FROM clips, json_each(CASE WHEN json_valid(clips.file_paths_json) THEN clips.file_paths_json ELSE '[]' END) AS entry WHERE entry.value = ?1 LIMIT 1",
        )
        .map_err(runtime_error)?;
    let mut rows = statement.query([path]).map_err(runtime_error)?;
    Ok(rows.next().map_err(runtime_error)?.is_some())
}

#[tauri::command]
pub fn list_groups(state: State<'_, AppState>) -> Result<Vec<ClipGroup>, String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::list_groups(&conn).map_err(runtime_error)
}

#[tauri::command]
pub fn recopy_clip(state: State<'_, AppState>, clip_id: i64) -> Result<(), String> {
    recopy_clip_impl(&state, clip_id)
}

#[tauri::command]
pub async fn recopy_clips_text(app: AppHandle, clip_ids: Vec<i64>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let text = {
            let conn = state.pool.get().map_err(runtime_error)?;
            db::merge_clip_text(&conn, &clip_ids).map_err(runtime_error)?
        };
        #[cfg(target_os = "linux")]
        {
            let mut cb = state.clipboard.lock();
            clipboard::write_text_with_state(text, &mut cb).map_err(runtime_error)
        }
        #[cfg(not(target_os = "linux"))]
        {
            clipboard::write_text(text).map_err(runtime_error)
        }
    }).await.map_err(runtime_error)?
}

#[tauri::command]
pub fn recopy_image(state: State<'_, AppState>, file_path: String) -> Result<(), String> {
    #[cfg(not(target_os = "linux"))]
    let _ = &state;

    #[cfg(target_os = "linux")]
    {
        let mut cb = state.clipboard.lock();
        clipboard::write_image_path_with_state(&file_path, &mut cb).map_err(runtime_error)
    }
    #[cfg(not(target_os = "linux"))]
    {
        clipboard::write_image_path(&file_path).map_err(runtime_error)
    }
}

#[tauri::command]
pub fn pin_toggle(state: State<'_, AppState>, clip_id: i64, pinned: bool) -> Result<(), String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::pin_toggle(&conn, clip_id, pinned).map_err(runtime_error)
}

#[tauri::command]
pub fn save_group(state: State<'_, AppState>, group_id: Option<i64>, group_name: String) -> Result<ClipGroup, String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::save_group(&conn, group_id, group_name.trim()).map_err(runtime_error)
}

#[tauri::command]
pub fn delete_group(state: State<'_, AppState>, group_id: i64) -> Result<(), String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::delete_group(&conn, group_id).map_err(runtime_error)
}

#[tauri::command]
pub fn move_clip_to_group(state: State<'_, AppState>, clip_id: i64, group_id: Option<i64>) -> Result<(), String> {
    let conn = state.pool.get().map_err(runtime_error)?;
    db::move_clip_to_group(&conn, clip_id, group_id).map_err(runtime_error)
}

#[tauri::command]
pub fn delete_clip(state: State<'_, AppState>, clip_id: i64) -> Result<(), String> {
    let image_path = {
        let conn = state.pool.get().map_err(runtime_error)?;
        db::delete_clip(&conn, clip_id).map_err(runtime_error)?
    };
    if let Some(path) = image_path {
        remove_managed_images(&state, vec![path]);
    }
    Ok(())
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    let images = {
        let conn = state.pool.get().map_err(runtime_error)?;
        db::clear_history(&conn).map_err(runtime_error)?
    };
    remove_managed_images(&state, images);
    Ok(())
}

#[tauri::command]
pub fn update_capture_exclusions(state: State<'_, AppState>, apps: Vec<crate::models::SourceApp>) -> Result<AppSettings, String> {
    let mut settings = state.settings.write();
    let mut next = settings.clone();
    next.excluded_apps = apps;
    let conn = state.pool.get().map_err(runtime_error)?;
    db::save_capture_exclusions(&conn, &next.excluded_apps).map_err(runtime_error)?;
    *settings = next.clone();
    Ok(next)
}

#[tauri::command]
pub fn update_settings(app: AppHandle, state: State<'_, AppState>, payload: AppSettings) -> Result<AppSettings, String> {
    // A stale settings form must not undo a privacy rule saved through its own command.
    let mut current = state.settings.write();
    let mut payload = payload;
    payload.excluded_apps = current.excluded_apps.clone();
    #[cfg(target_os = "windows")]
    let new_hook = if payload.intercept_win_v && !current.intercept_win_v {
        Some(crate::win_v_hook::Hook::start(app.clone()).map_err(runtime_error)?)
    } else {
        None
    };
    let (next_settings, removed_images) = {
        let mut conn = state.pool.get().map_err(runtime_error)?;
        let tx = conn.transaction().map_err(runtime_error)?;
        let result = db::save_settings(&tx, &payload).map_err(runtime_error)?;
        tx.commit().map_err(runtime_error)?;
        result
    };
    #[cfg(target_os = "windows")]
    if current.intercept_win_v != next_settings.intercept_win_v {
        *state.win_v.lock() = new_hook;
    }
    remove_managed_images(&state, removed_images);
    // Sync launch_on_startup to OS autostart
    {
        let launch = app.autolaunch();
        let want = next_settings.launch_on_startup;
        let current = launch.is_enabled().unwrap_or(false);
        if want && !current {
            let _ = launch.enable().map_err(|e| eprintln!("[autostart] enable failed: {}", e));
        } else if !want && current {
            let _ = launch.disable().map_err(|e| eprintln!("[autostart] disable failed: {}", e));
        }
    }
    *current = next_settings.clone();
    Ok(next_settings)
}

#[tauri::command]
pub fn update_hotkey_setting(handle: AppHandle, state: State<'_, AppState>, action_key: String, hotkey_value: String) -> Result<HotkeySetting, String> {
    if action_key != "open_main_window" {
        return Err("unsupported hotkey action".into());
    }
    let conn = state.pool.get().map_err(runtime_error)?;
    let result = (|| -> anyhow::Result<_> {
        handle.global_shortcut().unregister_all()?;
        crate::register_hotkey(&handle, &hotkey_value)?;
        Ok(db::save_hotkey(&conn, &action_key, &hotkey_value)?)
    })();
    drop(conn);
    if result.is_err() {
        reload_global_shortcuts(handle)?;
    }
    result.map_err(runtime_error)
}

#[tauri::command]
pub fn unregister_all_shortcuts(handle: AppHandle) -> Result<(), String> {
    handle.global_shortcut().unregister_all().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reload_global_shortcuts(handle: AppHandle) -> Result<(), String> {
    // Unregister all existing shortcuts
    handle.global_shortcut().unregister_all().map_err(runtime_error)?;
    // Re-register from DB
    crate::register_global_shortcuts(&handle).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn backup_data(state: State<'_, AppState>, save_path: String) -> Result<String, String> {
    crate::backup::create_backup(&state, save_path)
}

#[tauri::command]
pub fn restore_backup(app: AppHandle, state: State<'_, AppState>, zip_path: String) -> Result<(), String> {
    let marker_dir = app.path().app_data_dir().map_err(runtime_error)?;
    let root_dir = state.paths.db_path.parent().unwrap_or(std::path::Path::new(""));
    crate::backup::stage_restore(zip_path, root_dir, &marker_dir)?;
    app.restart();
}

#[tauri::command]
pub fn hide_window(app: AppHandle, state: State<'_, AppState>, paste_after: Option<bool>) -> Result<(), String> {
    if let Some(window) = app.webview_windows().get("main").cloned() {
        let _ = window.hide();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
        let _ = paste_after;
    }
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = resolve_hide_window_action(paste_after.unwrap_or(false), *state.previous_hwnd.lock()) {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            unsafe { SetForegroundWindow(hwnd as *mut _) };
            std::thread::sleep(std::time::Duration::from_millis(50));
            // Never turn Ctrl+V into Win+Ctrl+V or paste into a newly focused window.
            for _ in 0..50 {
                if !crate::win_v_hook::win_down() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if crate::win_v_hook::win_down()
                || unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as usize != hwnd {
                return;
            }
            let _ = simulate_paste();
        });
    }
    Ok(())
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    #[cfg(target_os = "windows")]
    app.state::<AppState>().win_v.lock().take();
    let _ = app.global_shortcut().unregister_all();
    app.exit(0);

    // Force exit after a short delay to prevent zombie processes on macOS
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(500));
        std::process::exit(0);
    });
}

#[cfg(target_os = "windows")]
pub(crate) fn make_key_input(vk: u16, flags: u32) -> INPUT {
    let mut input: INPUT = unsafe { std::mem::zeroed() };
    input.r#type = INPUT_KEYBOARD;
    input.Anonymous.ki.wVk = vk;
    input.Anonymous.ki.dwFlags = flags;
    input
}

/// Not an IPC command: quick paste drives it from `hide_window`, and the webview has no
/// reason to synthesize Ctrl+V on its own.
#[cfg(target_os = "windows")]
fn simulate_paste() -> Result<(), String> {
    let inputs = [
        make_key_input(VK_CONTROL, 0),
        make_key_input(0x56, 0), // 'V'
        make_key_input(0x56, KEYEVENTF_KEYUP),
        make_key_input(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("SendInput failed".into());
    }
    Ok(())
}

// --- HTTP ---

/// Every outbound request shares one client so the connect/read timeouts apply
/// uniformly — a stalled server must never leave a command pending forever.
const HTTP_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const HTTP_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const HTTP_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

fn http_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(HTTP_CONNECT_TIMEOUT)
                .read_timeout(HTTP_READ_TIMEOUT)
                .timeout(HTTP_REQUEST_TIMEOUT)
                .user_agent(concat!("trayclip/", env!("CARGO_PKG_VERSION")))
                .build()
                .unwrap_or_else(|e| {
                    eprintln!("[http] failed to build client: {} — using defaults", e);
                    reqwest::Client::new()
                })
        })
        .clone()
}

// --- Bing Translate ---

const EDGE_TRANSLATE_URL: &str = "https://edge.microsoft.com/translate/translatetext";

const EDGE_TRANSLATE_HEADERS: &[(&str, &str)] = &[
    ("Accept", "application/json, text/plain, */*"),
    ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0"),
    ("pragma", "no-cache"),
    ("priority", "u=1, i"),
    ("x-edge-shopping-flag", "1"),
    ("content-type", "application/json"),
];

#[tauri::command]
pub async fn bing_translate(text: String, from: String, to: String) -> Result<String, String> {
    let client = http_client();
    let mut params = vec![
        ("to", to.as_str()),
        ("isEnterpriseClient", "false"),
    ];
    if !from.is_empty() && from != "auto" {
        params.push(("from", from.as_str()));
    }

    let mut req = client.post(EDGE_TRANSLATE_URL).query(&params);
    for (k, v) in EDGE_TRANSLATE_HEADERS {
        req = req.header(*k, *v);
    }
    let resp = req
        .json(&serde_json::json!([text]))
        .send()
        .await
        .map_err(|e| format!("Bing translate request failed: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("Bing translate failed: {}", resp.status()));
    }

    let data: serde_json::Value = resp.json().await.map_err(|e| format!("Bing translate parse failed: {}", e))?;
    let translated = data[0]["translations"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(translated)
}

#[cfg(test)]
mod tests {
    use super::{resolve_hide_window_action, update_release_url};

    #[test]
    fn resolve_hide_window_action_returns_hide_only_when_paste_disabled() {
        assert_eq!(resolve_hide_window_action(false, 123), None);
    }

    #[test]
    fn resolve_hide_window_action_returns_previous_hwnd_when_paste_enabled() {
        assert_eq!(resolve_hide_window_action(true, 456), Some(456));
    }

    #[test]
    fn update_release_url_uses_distribution_configuration() {
        let config: serde_json::Value = serde_json::from_str(
            include_str!("../../../config/distribution.json")).unwrap();
        let repository = config["github_repository"].as_str().unwrap();
        assert_eq!(update_release_url(),
            format!("https://api.github.com/repos/{repository}/releases/latest"));
    }
}

fn update_release_url() -> String {
    format!("https://api.github.com/repos/{}/releases/latest", env!("TRAYCLIP_GITHUB_REPOSITORY"))
}

#[derive(serde::Serialize)]
pub struct UpdateInfo {
    pub has_update: bool,
    pub latest_version: String,
    pub download_url: String,
    pub body: String,
}

#[tauri::command]
pub async fn check_update(current_version: String, installer_type: String) -> Result<UpdateInfo, String> {
    let url = update_release_url();
    let response = http_client()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Failed to request releases: {}", e))?;

    if !response.status().is_success() {
        return Err(format!("Releases request failed: {}", response.status()));
    }

    let json: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("Failed to parse response: {}", e))?;

    let tag = json["tag_name"].as_str().unwrap_or("").trim_start_matches('v');
    let body = json["body"].as_str().unwrap_or("").to_string();
    let has_update = version_compare(tag, &current_version);

    let assets = json["assets"].as_array().map(|a| a.as_slice()).unwrap_or(&[]);
    let effective_type = if installer_type.is_empty() { "exe" } else { &installer_type };
    let download_url = find_asset_url(assets, effective_type).unwrap_or_else(|| {
        json["html_url"].as_str().unwrap_or("").to_string()
    });

    Ok(UpdateInfo {
        has_update,
        latest_version: tag.to_string(),
        download_url,
        body,
    })
}

fn find_asset_url(assets: &[serde_json::Value], _installer_type: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    let suffixes: &[&str] = if _installer_type == "msi" {
        &[".msi", ".exe"]
    } else {
        &[".exe", ".msi"]
    };

    #[cfg(target_os = "macos")]
    let suffixes: &[&str] = &[".dmg"];

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let suffixes: &[&str] = &[".AppImage"];

    for suffix in suffixes {
        for asset in assets {
            let name = asset["name"].as_str().unwrap_or("");
            let url = asset["browser_download_url"].as_str().unwrap_or("");
            if name.ends_with(suffix) && !url.is_empty() {
                return Some(url.to_string());
            }
        }
    }
    None
}

fn version_compare(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.split('.').filter_map(|p| p.parse().ok()).collect()
    };
    let l = parse(latest);
    let c = parse(current);
    for i in 0..l.len().max(c.len()) {
        let lv = l.get(i).copied().unwrap_or(0);
        let cv = c.get(i).copied().unwrap_or(0);
        if lv > cv { return true; }
        if lv < cv { return false; }
    }
    false
}
