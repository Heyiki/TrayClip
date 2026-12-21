use std::time::Duration;
use anyhow::Context;
use chrono::Utc;
use r2d2::Pool;
use rusqlite::{params, Connection, OptionalExtension, ToSql};
use sha2::{Digest, Sha256};

use crate::app_state::{DbPool, SqliteConnectionManager};
use crate::{models::{AppSettings, ClipContentType, ClipGroup, ClipListItem, ClipRecord, HotkeySetting, ListClipsRequest, ListClipsResponse, NewClipRecord}, paths::AppPaths};

pub const SCHEMA_VERSION: i64 = 1;
/// Retention limit is clamped on read and on write so a malformed value can never
/// wipe the whole history or disable pruning entirely.
pub const MIN_RETENTION_LIMIT: i64 = 5;
pub const MAX_RETENTION_LIMIT: i64 = 10_000;
#[cfg(target_os = "macos")]
pub const DEFAULT_MAIN_WINDOW_HOTKEY: &str = "Ctrl+P";
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_MAIN_WINDOW_HOTKEY: &str = "Ctrl+Shift+V";

/// Every table and index the app needs. `CREATE TABLE IF NOT EXISTS` never alters an
/// existing table, so a column added since a backup was taken is the one thing this
/// script cannot repair on its own.
const SCHEMA_SQL: &str = "
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS plugin_settings (
                plugin_id TEXT PRIMARY KEY,
                config_version INTEGER NOT NULL,
                config TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content_type TEXT NOT NULL,
                plain_text TEXT,
                rich_text TEXT,
                summary TEXT NOT NULL,
                image_path TEXT,
                file_paths_json TEXT NOT NULL DEFAULT '[]',
                source_app TEXT NOT NULL DEFAULT '—',
                is_pinned INTEGER NOT NULL DEFAULT 0,
                is_truncated INTEGER NOT NULL DEFAULT 0,
                group_id INTEGER,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_used_at TEXT,
                content_hash TEXT NOT NULL,
                position_updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS clip_groups (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS app_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                retention_limit INTEGER NOT NULL,
                launch_on_startup INTEGER NOT NULL,
                pause_capture INTEGER NOT NULL,
                locale TEXT NOT NULL,
                accessibility_prompted INTEGER NOT NULL,
                close_behavior TEXT NOT NULL DEFAULT 'hide'
            );
            CREATE TABLE IF NOT EXISTS hotkey_settings (
                action_key TEXT PRIMARY KEY,
                hotkey_value TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_clips_created_at ON clips(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_clips_group_id ON clips(group_id);
            CREATE INDEX IF NOT EXISTS idx_clips_is_pinned ON clips(is_pinned);
            CREATE INDEX IF NOT EXISTS idx_clips_content_hash ON clips(content_hash);
";

pub fn create_pool(paths: &AppPaths) -> anyhow::Result<DbPool> {
    let manager = SqliteConnectionManager::file(&paths.db_path);
    let pool = Pool::builder()
        .max_size(4)
        .connection_timeout(Duration::from_secs(5))
        .build(manager)?;
    // Run migrations on the first connection
    {
        let conn = pool.get()?;
        initialize_database(&conn)?;
    }
    Ok(pool)
}

/// The only way a file becomes a usable database: schema, defaults, version marker, and
/// then the reads the app performs on its first frame.
///
/// `create_pool` runs it on the live file and the restore validation runs this same
/// function on the staged copy, so "passed validation" and "starts up" cannot drift
/// apart as the schema grows.
pub fn initialize_database(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;
    ensure_defaults(conn)?;
    mark_schema_version(conn)?;

    // Preparing is the only check that notices a missing column, and running these reads
    // proves the rows the app deserializes at startup are actually there.
    load_settings(conn)?;
    list_groups(conn)?;
    list_hotkeys(conn)?;
    conn.prepare(&format!("SELECT {CLIP_COLUMNS} FROM clips LIMIT 0"))?;
    Ok(())
}

/// Writes a transactionally consistent copy of the database to `target`.
///
/// A plain copy of the main file is not a database: rows committed since the last
/// checkpoint live in the `-wal` sidecar, and an automatic checkpoint can rewrite the main
/// file while it is being read. `VACUUM INTO` reads through one read transaction, so the
/// copy holds every committed row and cannot be torn by a concurrent writer.
pub fn snapshot_database(conn: &Connection, target: &std::path::Path) -> anyhow::Result<()> {
    // VACUUM INTO refuses to overwrite, and a leftover file would otherwise be packed as
    // if it were a fresh snapshot.
    if target.exists() {
        std::fs::remove_file(target)
            .with_context(|| format!("failed to clear {}", target.display()))?;
    }
    let target = target.to_string_lossy().into_owned();
    conn.execute("VACUUM INTO ?1", [target])
        .context("failed to snapshot the database")?;
    Ok(())
}

fn mark_schema_version(conn: &Connection) -> anyhow::Result<()> {
    let exists: Option<i64> = conn
        .query_row("SELECT version FROM schema_migrations WHERE version = ?1", [SCHEMA_VERSION], |row| row.get(0))
        .optional()?;

    if exists.is_none() {
        conn.execute(
            "INSERT INTO schema_migrations(version, applied_at) VALUES(?1, ?2)",
            params![SCHEMA_VERSION, Utc::now().to_rfc3339()],
        )?;
    }

    Ok(())
}

fn ensure_defaults(conn: &Connection) -> anyhow::Result<()> {
    if conn.prepare("SELECT intercept_win_v FROM app_settings LIMIT 0").is_err() {
        conn.execute("ALTER TABLE app_settings ADD COLUMN intercept_win_v INTEGER NOT NULL DEFAULT 0", [])?;
    }
    if conn.prepare("SELECT excluded_apps FROM app_settings LIMIT 0").is_err() {
        conn.execute("ALTER TABLE app_settings ADD COLUMN excluded_apps TEXT NOT NULL DEFAULT '[]'", [])?;
    }
    if conn.prepare("SELECT source_identity FROM clips LIMIT 0").is_err() {
        conn.execute("ALTER TABLE clips ADD COLUMN source_identity TEXT", [])?;
    }
    // Migration: add close_behavior column if missing
    let has_column: bool = conn
        .prepare("SELECT close_behavior FROM app_settings LIMIT 0")
        .is_ok();
    if !has_column {
        let _ = conn.execute("ALTER TABLE app_settings ADD COLUMN close_behavior TEXT NOT NULL DEFAULT 'hide'", []);
    }

    // Migration: add panel_position column if missing
    let has_panel_pos: bool = conn
        .prepare("SELECT panel_position FROM app_settings LIMIT 0")
        .is_ok();
    if !has_panel_pos {
        let _ = conn.execute("ALTER TABLE app_settings ADD COLUMN panel_position TEXT NOT NULL DEFAULT 'center'", []);
    }

    // Migration: add quick_paste column if missing
    let has_quick_paste: bool = conn
        .prepare("SELECT quick_paste FROM app_settings LIMIT 0")
        .is_ok();
    if !has_quick_paste {
        let _ = conn.execute("ALTER TABLE app_settings ADD COLUMN quick_paste INTEGER NOT NULL DEFAULT 0", []);
    }

    // Migration: add url_toast column if missing
    let has_url_toast: bool = conn
        .prepare("SELECT url_toast FROM app_settings LIMIT 0")
        .is_ok();
    if !has_url_toast {
        let _ = conn.execute("ALTER TABLE app_settings ADD COLUMN url_toast INTEGER NOT NULL DEFAULT 0", []);
    }

    // Migration: add llm_config column if missing
    let has_llm_config: bool = conn
        .prepare("SELECT llm_config FROM app_settings LIMIT 0")
        .is_ok();
    if !has_llm_config {
        let _ = conn.execute("ALTER TABLE app_settings ADD COLUMN llm_config TEXT NOT NULL DEFAULT '{}'", []);
    }

    conn.execute(
        "INSERT OR IGNORE INTO app_settings(id, retention_limit, launch_on_startup, pause_capture, locale, accessibility_prompted, close_behavior, panel_position, quick_paste, url_toast, llm_config)
         VALUES(1, 200, 0, 0, 'zh-CN', 0, 'hide', 'center', 0, 0, '{}')",
        [],
    )?;

    conn.execute(
        "INSERT OR IGNORE INTO hotkey_settings(action_key, hotkey_value) VALUES('open_main_window', ?1)",
        [DEFAULT_MAIN_WINDOW_HOTKEY],
    )?;
    Ok(())
}

pub fn migrate_quick_panel_hotkey_to_main_window(conn: &Connection) -> anyhow::Result<()> {
    let quick_panel_hotkey: Option<String> = conn
        .query_row(
            "SELECT hotkey_value FROM hotkey_settings WHERE action_key = 'open_quick_panel'",
            [],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(hotkey_value) = quick_panel_hotkey {
        conn.execute("DELETE FROM hotkey_settings WHERE action_key = 'open_main_window'", [])?;
        conn.execute(
            "INSERT INTO hotkey_settings(action_key, hotkey_value) VALUES('open_main_window', ?1)",
            [hotkey_value],
        )?;
    } else {
        conn.execute(
            "INSERT OR IGNORE INTO hotkey_settings(action_key, hotkey_value) VALUES('open_main_window', ?1)",
            [DEFAULT_MAIN_WINDOW_HOTKEY],
        )?;
    }

    conn.execute("DELETE FROM hotkey_settings WHERE action_key = 'open_quick_panel'", [])?;
    Ok(())
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct LlmConfigStore {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    api_url: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    ai_translate: bool,
}

pub fn clamp_retention_limit(value: i64) -> i64 {
    value.clamp(MIN_RETENTION_LIMIT, MAX_RETENTION_LIMIT)
}

fn normalize_quick_paste(value: i64) -> i64 {
    match value {
        1 | 2 => value,
        _ => 0,
    }
}

pub fn load_settings(conn: &Connection) -> anyhow::Result<AppSettings> {
    let result = conn.query_row(
        "SELECT retention_limit, launch_on_startup, pause_capture, locale, accessibility_prompted, close_behavior, panel_position, quick_paste, url_toast, llm_config, excluded_apps, intercept_win_v FROM app_settings WHERE id = 1",
        [],
        |row| {
            let llm_json: String = row.get(9)?;
            let llm: LlmConfigStore = serde_json::from_str(&llm_json).unwrap_or_default();
            Ok(AppSettings {
                retention_limit: clamp_retention_limit(row.get(0)?),
                launch_on_startup: row.get::<_, i64>(1)? == 1,
                pause_capture: row.get::<_, i64>(2)? == 1,
                excluded_apps: parse_json_column(row, 10)?,
                intercept_win_v: row.get::<_, bool>(11)?,
                locale: row.get(3)?,
                accessibility_prompted: row.get::<_, i64>(4)? == 1,
                close_behavior: row.get(5)?,
                panel_position: row.get(6)?,
                quick_paste: normalize_quick_paste(row.get::<_, i64>(7)?),
                url_toast: row.get::<_, i64>(8)? == 1,
                llm_enabled: llm.enabled,
                llm_api_url: llm.api_url,
                llm_api_key: llm.api_key,
                llm_model: llm.model,
                llm_ai_translate: llm.ai_translate,
            })
        },
    );
    result.context("failed to load app settings")
}

pub fn save_settings(conn: &Connection, settings: &AppSettings) -> anyhow::Result<(AppSettings, Vec<String>)> {
    crate::source_app::validate_exclusions(&settings.excluded_apps)?;
    let excluded_apps = serde_json::to_string(&settings.excluded_apps)?;
    let llm_config = LlmConfigStore {
        enabled: settings.llm_enabled,
        api_url: settings.llm_api_url.clone(),
        api_key: settings.llm_api_key.clone(),
        model: settings.llm_model.clone(),
        ai_translate: settings.llm_ai_translate,
    };
    let quick_paste = normalize_quick_paste(settings.quick_paste);
    let retention_limit = clamp_retention_limit(settings.retention_limit);
    let llm_json = serde_json::to_string(&llm_config)?;
    conn.execute(
        "UPDATE app_settings SET retention_limit = ?1, launch_on_startup = ?2, pause_capture = ?3, locale = ?4, accessibility_prompted = ?5, close_behavior = ?6, panel_position = ?7, quick_paste = ?8, url_toast = ?9, llm_config = ?10, excluded_apps = ?11, intercept_win_v = ?12 WHERE id = 1",
        params![retention_limit, settings.launch_on_startup as i64, settings.pause_capture as i64, settings.locale, settings.accessibility_prompted as i64, settings.close_behavior, settings.panel_position, quick_paste, settings.url_toast as i64, llm_json, excluded_apps, settings.intercept_win_v],
    )?;
    let removed_images = cleanup_overflow(conn, retention_limit)?;
    Ok((load_settings(conn)?, removed_images))
}

pub fn save_capture_exclusions(conn: &Connection, apps: &[crate::models::SourceApp]) -> anyhow::Result<()> {
    crate::source_app::validate_exclusions(apps)?;
    let json = serde_json::to_string(apps)?;
    conn.execute("UPDATE app_settings SET excluded_apps = ?1 WHERE id = 1", [json])?;
    Ok(())
}

pub fn list_hotkeys(conn: &Connection) -> anyhow::Result<Vec<HotkeySetting>> {
    let mut statement = conn.prepare("SELECT action_key, hotkey_value FROM hotkey_settings ORDER BY action_key ASC")?;
    let rows = statement.query_map([], |row| Ok(HotkeySetting { action_key: row.get(0)?, hotkey_value: row.get(1)? }))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

pub fn save_hotkey(conn: &Connection, action_key: &str, hotkey_value: &str) -> anyhow::Result<HotkeySetting> {
    let conflict: Option<String> = conn
        .query_row(
            "SELECT action_key FROM hotkey_settings WHERE hotkey_value = ?1 AND action_key != ?2",
            params![hotkey_value, action_key],
            |row| row.get(0),
        )
        .optional()?;

    if conflict.is_some() {
        anyhow::bail!("快捷键冲突");
    }

    conn.execute(
        "INSERT INTO hotkey_settings(action_key, hotkey_value) VALUES(?1, ?2)
         ON CONFLICT(action_key) DO UPDATE SET hotkey_value = excluded.hotkey_value",
        params![action_key, hotkey_value],
    )?;

    Ok(HotkeySetting {
        action_key: action_key.to_string(),
        hotkey_value: hotkey_value.to_string(),
    })
}

pub fn list_groups(conn: &Connection) -> anyhow::Result<Vec<ClipGroup>> {
    let mut statement = conn.prepare("SELECT id, name, created_at, updated_at FROM clip_groups ORDER BY id ASC")?;
    let rows = statement.query_map([], |row| {
        Ok(ClipGroup {
            id: row.get(0)?,
            name: row.get(1)?,
            created_at: row.get(2)?,
            updated_at: row.get(3)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

pub fn save_group(conn: &Connection, group_id: Option<i64>, group_name: &str) -> anyhow::Result<ClipGroup> {
    let now = Utc::now().to_rfc3339();
    match group_id {
        Some(id) => {
            conn.execute("UPDATE clip_groups SET name = ?1, updated_at = ?2 WHERE id = ?3", params![group_name, now, id])?;
            get_group(conn, id)
        }
        None => {
            conn.execute("INSERT INTO clip_groups(name, created_at, updated_at) VALUES(?1, ?2, ?2)", params![group_name, now])?;
            get_group(conn, conn.last_insert_rowid())
        }
    }
}

pub fn plugin_config<T: serde::de::DeserializeOwned>(conn: &Connection, id: &str) -> anyhow::Result<Option<T>> {
    let row: Option<(i64, String)> = conn.query_row(
        "SELECT config_version, config FROM plugin_settings WHERE plugin_id=?1", [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let Some((version, json)) = row else { return Ok(None) };
    anyhow::ensure!(version == 1, "Unsupported plugin settings version");
    Ok(Some(serde_json::from_str(&json)?))
}

pub fn save_plugin_config(conn: &Connection, id: &str, value: &impl serde::Serialize) -> anyhow::Result<()> {
    let changed = conn.execute("INSERT INTO plugin_settings(plugin_id,config_version,config,updated_at)
        VALUES(?1,1,?2,?3) ON CONFLICT(plugin_id) DO UPDATE SET config=excluded.config,
        updated_at=excluded.updated_at WHERE plugin_settings.config_version=1",
        params![id, serde_json::to_string(value)?, Utc::now().to_rfc3339()])?;
    anyhow::ensure!(changed == 1, "Unsupported plugin settings version");
    Ok(())
}

pub fn get_group(conn: &Connection, group_id: i64) -> anyhow::Result<ClipGroup> {
    conn.query_row(
        "SELECT id, name, created_at, updated_at FROM clip_groups WHERE id = ?1",
        [group_id],
        |row| {
            Ok(ClipGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                updated_at: row.get(3)?,
            })
        },
    ).context("failed to load group")
}

pub fn delete_group(conn: &Connection, group_id: i64) -> anyhow::Result<()> {
    conn.execute("UPDATE clips SET group_id = NULL WHERE group_id = ?1", [group_id])?;
    conn.execute("DELETE FROM clip_groups WHERE id = ?1", [group_id])?;
    Ok(())
}

pub fn move_clip_to_group(conn: &Connection, clip_id: i64, group_id: Option<i64>) -> anyhow::Result<()> {
    conn.execute("UPDATE clips SET group_id = ?1, updated_at = ?2 WHERE id = ?3", params![group_id, Utc::now().to_rfc3339(), clip_id])?;
    Ok(())
}

pub fn pin_toggle(conn: &Connection, clip_id: i64, pinned: bool) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE clips SET is_pinned = ?1, position_updated_at = ?2, updated_at = ?2 WHERE id = ?3",
        params![pinned as i64, Utc::now().to_rfc3339(), clip_id],
    )?;
    Ok(())
}

/// Text sent with every list row. Enough to render a card, to spot a URL or a JSON head,
/// and to fall back on when the full text is unavailable; small enough that a full page
/// stays in the low kilobytes instead of megabytes.
pub const LIST_PREVIEW_CHARS: usize = 600;

/// Every column of `clips`, in the order `map_clip` consumes. The startup check and the
/// single-row read both build their SQL from this list, so a new column is declared once and
/// the validation can never check a different shape than the code actually reads.
const CLIP_COLUMNS: &str = "id, content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at, source_identity";

fn parse_json_column<T: serde::de::DeserializeOwned>(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<T> {
    let json: Option<String> = row.get(index)?;
    serde_json::from_str(json.as_deref().unwrap_or("null")).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn parse_content_type(raw: &str) -> ClipContentType {
    match raw {
        "rich_text" => ClipContentType::RichText,
        "image" => ClipContentType::Image,
        "file_paths" => ClipContentType::FilePaths,
        _ => ClipContentType::PlainText,
    }
}

fn map_clip(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipRecord> {
    // Reads the leading columns of CLIP_COLUMNS; `content_hash` and `position_updated_at`
    // are selected but not part of a record handed to the UI.
    let raw_type: String = row.get(1)?;
    let content_type = parse_content_type(&raw_type);
    let file_paths_json: String = row.get(6)?;
    let file_paths: Vec<String> = serde_json::from_str(&file_paths_json).unwrap_or_default();

    Ok(ClipRecord {
        id: row.get(0)?,
        content_type,
        plain_text: row.get(2)?,
        rich_text: row.get(3)?,
        summary: row.get(4)?,
        image_path: row.get(5)?,
        file_paths,
        source_app: row.get(7)?,
        source_identity: parse_json_column(row, 16)?,
        is_pinned: row.get::<_, i64>(8)? == 1,
        is_truncated: row.get::<_, i64>(9)? == 1,
        group_id: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        last_used_at: row.get(13)?,
    })
}

fn map_clip_list_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipListItem> {
    let raw_type: String = row.get(1)?;
    let content_type = parse_content_type(&raw_type);
    let file_paths_json: String = row.get(5)?;
    let file_paths: Vec<String> = serde_json::from_str(&file_paths_json).unwrap_or_default();

    // The query fetches one character beyond the limit, so whether the preview was cut is
    // known without a second query.
    let raw_preview: String = row.get(2)?;
    let preview_truncated = raw_preview.chars().count() > LIST_PREVIEW_CHARS;
    let preview = if preview_truncated {
        raw_preview.chars().take(LIST_PREVIEW_CHARS).collect()
    } else {
        raw_preview
    };

    Ok(ClipListItem {
        id: row.get(0)?,
        content_type,
        preview,
        preview_truncated,
        summary: row.get(3)?,
        image_path: row.get(4)?,
        file_paths,
        source_app: row.get(6)?,
        source_identity: parse_json_column(row, 14)?,
        is_pinned: row.get::<_, i64>(7)? == 1,
        is_truncated: row.get::<_, i64>(8)? == 1,
        group_id: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        last_used_at: row.get(12)?,
        // Computed from the stored text, not from the preview: a link past the cut has to
        // keep its menu entry.
        has_url: row.get::<_, i64>(13)? == 1,
    })
}

/// Full text of one clip, for the copy, translate and LLM actions: those must never run on
/// the list preview.
pub fn get_clip_text(conn: &Connection, clip_id: i64) -> anyhow::Result<String> {
    conn.query_row(
        "SELECT COALESCE(plain_text, rich_text, '') FROM clips WHERE id = ?1",
        [clip_id],
        |row| row.get(0),
    )
    .context("failed to load clip text")
}

pub fn merge_clip_text(conn: &Connection, clip_ids: &[i64]) -> anyhow::Result<String> {
    anyhow::ensure!(!clip_ids.is_empty(), "no clips selected");
    let mut seen = std::collections::HashSet::new();
    anyhow::ensure!(clip_ids.iter().all(|id| seen.insert(*id)), "duplicate clip IDs");
    // A refresh/capture may run concurrently; all selected text must come from one snapshot.
    let transaction = conn.unchecked_transaction()?;
    let mut text = String::new();
    {
        let mut statement = transaction.prepare("SELECT content_type, plain_text FROM clips WHERE id = ?1")?;
        for (index, id) in clip_ids.iter().enumerate() {
            let (content_type, plain_text): (String, Option<String>) = statement.query_row(
                [id], |row| Ok((row.get(0)?, row.get(1)?)),
            ).context("failed to load selected clip")?;
            anyhow::ensure!(matches!(content_type.as_str(), "plain_text" | "rich_text"), "selected clip is not text");
            let plain_text = plain_text.context("selected clip has no plain-text representation")?;
            if index > 0 {
                text.push('\n');
            }
            text.push_str(&plain_text);
        }
    }
    transaction.commit()?;
    Ok(text)
}

pub fn get_clip_by_id(conn: &Connection, clip_id: i64) -> anyhow::Result<ClipRecord> {
    conn.query_row(
        &format!("SELECT {CLIP_COLUMNS} FROM clips WHERE id = ?1"),
        [clip_id],
        map_clip,
    ).context("failed to load clip")
}

/// The list variant of `CLIP_COLUMNS`, deliberately different: plain text is cut inside
/// SQLite (one character past the limit, so `map_clip_list_item` can see whether it was cut)
/// and never travels over IPC, while the link flag is computed from the uncut text.
/// Column order is what `map_clip_list_item` reads.
fn clip_list_columns() -> String {
    format!(
        "id, content_type, substr(COALESCE(plain_text, ''), 1, {}), summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, (instr(COALESCE(plain_text, ''), 'http://') > 0 OR instr(COALESCE(plain_text, ''), 'https://') > 0), source_identity",
        LIST_PREVIEW_CHARS + 1
    )
}

/// The filter shared by the count and the page query. `type_count` is how many
/// `content_type` values follow the three fixed filters, so both statements are assembled
/// from one definition and can never disagree about which rows they describe.
fn clip_filter_sql(type_count: usize) -> String {
    let mut sql = String::from(
        "WHERE (?1 = '' OR instr(LOWER(COALESCE(plain_text, '') || ' ' || summary || ' ' || COALESCE(source_app, '') || ' ' || COALESCE(file_paths_json, '')), ?1) > 0) AND (?2 IS NULL OR group_id = ?2) AND (?3 = 0 OR is_pinned = 1)",
    );
    if type_count > 0 {
        let placeholders = (0..type_count)
            .map(|index| format!("?{}", index + 4))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!(" AND content_type IN ({})", placeholders));
    }
    sql
}

/// The stored `content_type` literals, in `content_type_key` spelling. Values outside this
/// list are dropped from a request instead of matched.
const KNOWN_CONTENT_TYPES: [&str; 4] = ["plain_text", "rich_text", "image", "file_paths"];

pub fn list_clips(conn: &Connection, request: &ListClipsRequest) -> anyhow::Result<ListClipsResponse> {
    let page = request.page.max(1);
    let page_size = request.page_size.clamp(1, 100);
    let offset = (page - 1) * page_size;
    let keyword = request.keyword.clone().unwrap_or_default().to_lowercase();
    let group_id = request.group_id;
    let pinned_only = request.pinned_only.unwrap_or(false) as i64;

    // Unknown values are dropped rather than matched: a stale or misspelled type would
    // otherwise read as "nothing matches" instead of "no type filter".
    let content_types: Vec<&str> = request
        .content_types
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .filter(|raw| KNOWN_CONTENT_TYPES.contains(raw))
        .collect();

    let filter = clip_filter_sql(content_types.len());
    let mut values: Vec<&dyn ToSql> = vec![&keyword, &group_id, &pinned_only];
    values.extend(content_types.iter().map(|raw| &*raw as &dyn ToSql));

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM clips {}", filter),
        values.as_slice(),
        |row| row.get(0),
    )?;

    // Plain text is cut inside SQLite and the link flag comes from the stored text, so the
    // full text only leaves the database through `get_clip_text`, on demand.
    let limit_index = 4 + content_types.len();
    let mut statement = conn.prepare(&format!(
        "SELECT {} FROM clips {} ORDER BY is_pinned DESC, position_updated_at DESC, id DESC LIMIT ?{} OFFSET ?{}",
        clip_list_columns(),
        filter,
        limit_index,
        limit_index + 1
    ))?;
    let mut page_values = values.clone();
    page_values.push(&page_size);
    page_values.push(&offset);
    let rows = statement.query_map(page_values.as_slice(), map_clip_list_item)?;
    let items = rows.collect::<Result<Vec<_>, _>>()?;

    Ok(ListClipsResponse {
        has_more: offset + page_size < total,
        items,
        total,
    })
}

pub fn delete_clip(conn: &Connection, clip_id: i64) -> anyhow::Result<Option<String>> {
    let image_path: Option<Option<String>> = conn.query_row("SELECT image_path FROM clips WHERE id = ?1", [clip_id], |row| row.get(0)).optional()?;
    conn.execute("DELETE FROM clips WHERE id = ?1", [clip_id])?;
    Ok(image_path.flatten())
}

pub fn clear_history(conn: &Connection) -> anyhow::Result<Vec<String>> {
    let mut statement = conn.prepare("SELECT image_path FROM clips WHERE is_pinned = 0 AND image_path IS NOT NULL")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    let image_paths = rows.collect::<Result<Vec<_>, _>>()?;
    conn.execute("DELETE FROM clips WHERE is_pinned = 0", [])?;
    Ok(image_paths)
}

pub fn compute_hash(content_type: &ClipContentType, plain_text: &Option<String>, rich_text: &Option<String>, file_paths: &[String], summary: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_string(content_type).unwrap_or_default());
    hasher.update(plain_text.clone().unwrap_or_default());
    hasher.update(rich_text.clone().unwrap_or_default());
    if *content_type != ClipContentType::FilePaths {
        hasher.update(summary);
    }
    hasher.update(file_paths.join("\n"));
    format!("{:x}", hasher.finalize())
}

fn content_type_key(content_type: &ClipContentType) -> &'static str {
    match content_type {
        ClipContentType::PlainText => "plain_text",
        ClipContentType::RichText => "rich_text",
        ClipContentType::Image => "image",
        ClipContentType::FilePaths => "file_paths",
    }
}

pub fn ingest_clip(conn: &Connection, settings: &AppSettings, payload: NewClipRecord) -> anyhow::Result<Vec<String>> {
    let now = Utc::now().to_rfc3339();
    let content_type = content_type_key(&payload.content_type);
    let file_paths_json = serde_json::to_string(&payload.file_paths)?;
    let source_identity = payload.source_identity.as_ref().map(serde_json::to_string).transpose()?;
    let existing_clip_id: Option<i64> = conn
        .query_row(
            // Older path records hashed their display summary; match the actual paths too.
            "SELECT id FROM clips WHERE content_type = ?1 AND (content_hash = ?2 OR (?1 = 'file_paths' AND file_paths_json = ?3)) ORDER BY position_updated_at DESC, id DESC LIMIT 1",
            params![content_type, payload.content_hash, file_paths_json],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(clip_id) = existing_clip_id {
        let source = payload.source_app.trim();
        let source_app = if source.is_empty() || source == "—" || source.eq_ignore_ascii_case("trayclip") {
            None
        } else {
            Some(source)
        };
        conn.execute(
            "UPDATE clips SET plain_text = ?1, rich_text = ?2, summary = ?3, image_path = ?4, file_paths_json = ?5, source_app = COALESCE(?6, source_app), source_identity = CASE WHEN ?6 IS NULL THEN source_identity ELSE ?11 END, is_truncated = ?7, updated_at = ?8, position_updated_at = ?8, content_hash = ?10 WHERE id = ?9",
            params![payload.plain_text, payload.rich_text, payload.summary, payload.image_path, file_paths_json, source_app, payload.is_truncated as i64, now, clip_id, payload.content_hash, source_identity],
        )?;
        conn.execute(
            "DELETE FROM clips WHERE content_type = ?1 AND content_hash = ?2 AND id != ?3",
            params![content_type, payload.content_hash, clip_id],
        )?;
        // UPDATE doesn't increase count, skip overflow check
        return Ok(Vec::new());
    }

    conn.execute(
        "INSERT INTO clips(content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at, source_identity) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, NULL, ?9, ?9, NULL, ?10, ?9, ?11)",
        params![content_type, payload.plain_text, payload.rich_text, payload.summary, payload.image_path, serde_json::to_string(&payload.file_paths)?, payload.source_app, payload.is_truncated as i64, now, payload.content_hash, source_identity],
    )?;
    let images = cleanup_overflow(conn, settings.retention_limit)?;
    Ok(images)
}

pub fn cleanup_overflow(conn: &Connection, retention_limit: i64) -> anyhow::Result<Vec<String>> {
    let retention_limit = clamp_retention_limit(retention_limit);
    let count = conn.query_row("SELECT COUNT(*) FROM clips", [], |row| row.get::<_, i64>(0))?;
    let overflow = count - retention_limit;
    if overflow <= 0 {
        return Ok(Vec::new());
    }

    let mut statement = conn.prepare("SELECT image_path FROM clips WHERE is_pinned = 0 ORDER BY position_updated_at ASC LIMIT ?1")?;
    let image_paths: Vec<String> = statement
        .query_map([overflow], |row| row.get::<_, Option<String>>(0))?
        .filter_map(|r| r.ok().flatten())
        .collect();

    conn.execute(
        "DELETE FROM clips WHERE id IN (SELECT id FROM clips WHERE is_pinned = 0 ORDER BY position_updated_at ASC LIMIT ?1)",
        [overflow],
    )?;

    Ok(image_paths)
}

pub fn mark_clip_used(conn: &Connection, clip_id: i64) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE clips SET last_used_at = ?1, updated_at = ?1, position_updated_at = ?1 WHERE id = ?2",
        params![Utc::now().to_rfc3339(), clip_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_clip_text_preserves_requested_order_full_text_and_whitespace() {
        let conn = setup_app_conn();
        let long_text = format!("  {}\n", "text".repeat(400));
        insert_text_clip(&conn, Some(&long_text), None);
        insert_typed_clip(&conn, 2, "rich_text", "2024-01-01T00:00:01Z");
        conn.execute(
            "UPDATE clips SET plain_text = 'second', rich_text = '<b>second</b>' WHERE id = 2",
            [],
        ).unwrap();

        assert_eq!(merge_clip_text(&conn, &[2, 1]).unwrap(), format!("second\n{long_text}"));
        assert_eq!(merge_clip_text(&conn, &[1]).unwrap(), long_text);
        assert_eq!(get_clip_by_id(&conn, 1).unwrap().last_used_at, None);
    }

    #[test]
    fn merge_clip_text_rejects_empty_duplicate_missing_and_non_text_records() {
        let conn = setup_app_conn();
        insert_text_clip(&conn, Some("first"), None);
        insert_typed_clip(&conn, 2, "image", "2024-01-01T00:00:01Z");
        insert_typed_clip(&conn, 3, "file_paths", "2024-01-01T00:00:02Z");
        for ids in [vec![], vec![1, 1], vec![1, 999], vec![1, 2], vec![3, 1]] {
            assert!(merge_clip_text(&conn, &ids).is_err(), "{ids:?}");
        }
        assert_eq!(get_clip_text(&conn, 1).unwrap(), "first");
    }

    #[test]
    fn merge_clip_text_never_falls_back_to_html_and_keeps_empty_text() {
        let conn = setup_app_conn();
        insert_text_clip(&conn, None, Some("<b>not plain text</b>"));
        conn.execute("UPDATE clips SET content_type = 'rich_text' WHERE id = 1", []).unwrap();
        assert!(merge_clip_text(&conn, &[1]).is_err());
        conn.execute("UPDATE clips SET plain_text = '' WHERE id = 1", []).unwrap();
        assert_eq!(merge_clip_text(&conn, &[1]).unwrap(), "");
    }

    #[test]
    fn saving_capture_exclusions_preserves_other_settings_and_rejects_invalid_rules() {
        let conn = Connection::open_in_memory().unwrap();
        initialize_database(&conn).unwrap();
        let mut original = load_settings(&conn).unwrap();
        original.retention_limit = 350;
        original.llm_model = "keep-model".into();
        save_settings(&conn, &original).unwrap();
        let apps: Vec<crate::models::SourceApp> = serde_json::from_value(serde_json::json!([{
            "platform": "windows", "identifier": "C:\\Apps\\Vault.exe", "name": "Vault"
        }])).unwrap();
        save_capture_exclusions(&conn, &apps).unwrap();
        let saved = load_settings(&conn).unwrap();
        assert_eq!(saved.retention_limit, 350);
        assert_eq!(saved.llm_model, "keep-model");
        assert_eq!(saved.excluded_apps, apps);
        let mut invalid = apps.clone();
        invalid[0].identifier = "Vault.exe".into();
        assert!(save_capture_exclusions(&conn, &invalid).is_err());
        assert_eq!(load_settings(&conn).unwrap().excluded_apps, apps);
    }

    #[test]
    fn capture_exclusions_survive_settings_save_and_database_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");
        let conn = Connection::open(&path).unwrap();
        initialize_database(&conn).unwrap();
        let mut json = serde_json::to_value(load_settings(&conn).unwrap()).unwrap();
        let apps = serde_json::json!([{
            "platform": "windows", "identifier": "C:\\Apps\\Vault.exe", "name": "Vault"
        }]);
        json["excluded_apps"] = apps.clone();
        let settings = serde_json::from_value(json).unwrap();
        save_settings(&conn, &settings).unwrap();
        drop(conn);
        let conn = Connection::open(path).unwrap();
        initialize_database(&conn).unwrap();
        assert_eq!(serde_json::to_value(load_settings(&conn).unwrap()).unwrap()["excluded_apps"], apps);
    }

    #[test]
    fn win_v_defaults_off_on_upgrade_and_persists_on_restart() {
        let conn = setup_app_conn();
        conn.execute("ALTER TABLE app_settings DROP COLUMN intercept_win_v", []).unwrap();
        initialize_database(&conn).unwrap();
        let mut settings = load_settings(&conn).unwrap();
        assert!(!settings.intercept_win_v);
        settings.intercept_win_v = true;
        save_settings(&conn, &settings).unwrap();
        initialize_database(&conn).unwrap();
        assert!(load_settings(&conn).unwrap().intercept_win_v);
    }

    #[test]
    fn old_database_migrates_capture_exclusions_without_deleting_history() {
        let conn = setup_app_conn();
        insert_clip(&conn, 1, None, "2024-01-01T00:00:00Z");
        conn.execute_batch("ALTER TABLE app_settings DROP COLUMN excluded_apps; ALTER TABLE clips DROP COLUMN source_identity;").unwrap();
        initialize_database(&conn).unwrap();
        assert_eq!(serde_json::to_value(load_settings(&conn).unwrap()).unwrap()["excluded_apps"], serde_json::json!([]));
        let identity: Option<String> = conn.query_row("SELECT source_identity FROM clips WHERE id = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(identity, None);
    }

    fn setup_app_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE app_settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                retention_limit INTEGER NOT NULL,
                launch_on_startup INTEGER NOT NULL,
                pause_capture INTEGER NOT NULL,
                excluded_apps TEXT NOT NULL DEFAULT '[]',
                intercept_win_v INTEGER NOT NULL DEFAULT 0,
                locale TEXT NOT NULL,
                accessibility_prompted INTEGER NOT NULL,
                close_behavior TEXT NOT NULL DEFAULT 'hide',
                panel_position TEXT NOT NULL DEFAULT 'center',
                quick_paste INTEGER NOT NULL DEFAULT 0,
                url_toast INTEGER NOT NULL DEFAULT 0,
                llm_config TEXT NOT NULL DEFAULT '{}'
            );
            CREATE TABLE clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content_type TEXT NOT NULL,
                plain_text TEXT,
                rich_text TEXT,
                summary TEXT NOT NULL,
                image_path TEXT,
                file_paths_json TEXT NOT NULL DEFAULT '[]',
                source_app TEXT NOT NULL DEFAULT '—',
                source_identity TEXT,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                is_truncated INTEGER NOT NULL DEFAULT 0,
                group_id INTEGER,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_used_at TEXT,
                content_hash TEXT NOT NULL,
                position_updated_at TEXT NOT NULL
            );
            ",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_settings(id, retention_limit, launch_on_startup, pause_capture, locale, accessibility_prompted, close_behavior, panel_position, quick_paste, url_toast, llm_config)
             VALUES(1, 200, 0, 0, 'zh-CN', 0, 'hide', 'center', 0, 0, '{}')",
            [],
        )
        .unwrap();
        conn
    }

    fn setup_hotkey_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE hotkey_settings (
                action_key TEXT PRIMARY KEY,
                hotkey_value TEXT NOT NULL
            );
            ",
        )
        .unwrap();
        conn
    }

    fn insert_clip(conn: &Connection, id: i64, image_path: Option<&str>, position_updated_at: &str) {
        conn.execute(
            "INSERT INTO clips(id, content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at)
             VALUES(?1, 'image', NULL, NULL, ?2, ?3, '[]', '—', 0, 0, NULL, ?4, ?4, NULL, ?5, ?4)",
            params![id, format!("clip-{id}"), image_path, position_updated_at, format!("hash-{id}")],
        )
        .unwrap();
    }

    #[test]
    fn migrate_quick_panel_hotkey_promotes_value_to_main_window() {
        let conn = setup_hotkey_conn();
        conn.execute(
            "INSERT INTO hotkey_settings(action_key, hotkey_value) VALUES(?1, ?2)",
            params!["open_main_window", "Ctrl+Shift+Space"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO hotkey_settings(action_key, hotkey_value) VALUES(?1, ?2)",
            params!["open_quick_panel", "Ctrl+Shift+V"],
        )
        .unwrap();

        migrate_quick_panel_hotkey_to_main_window(&conn).unwrap();

        let rows = list_hotkeys(&conn).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action_key, "open_main_window");
        assert_eq!(rows[0].hotkey_value, "Ctrl+Shift+V");
    }

    #[test]
    fn migrate_quick_panel_hotkey_keeps_existing_main_when_quick_panel_missing() {
        let conn = setup_hotkey_conn();
        conn.execute(
            "INSERT INTO hotkey_settings(action_key, hotkey_value) VALUES(?1, ?2)",
            params!["open_main_window", "Ctrl+Shift+Space"],
        )
        .unwrap();

        migrate_quick_panel_hotkey_to_main_window(&conn).unwrap();

        let rows = list_hotkeys(&conn).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action_key, "open_main_window");
        assert_eq!(rows[0].hotkey_value, "Ctrl+Shift+Space");
    }

    #[test]
    fn save_settings_prunes_overflow_and_returns_deleted_image_paths() {
        let conn = setup_app_conn();
        insert_clip(&conn, 1, Some("D:/images/oldest.png"), "2024-01-01T00:00:00Z");
        insert_clip(&conn, 2, None, "2024-01-01T00:00:01Z");
        insert_clip(&conn, 3, None, "2024-01-01T00:00:02Z");
        insert_clip(&conn, 4, None, "2024-01-01T00:00:03Z");
        insert_clip(&conn, 5, None, "2024-01-01T00:00:04Z");
        insert_clip(&conn, 6, None, "2024-01-01T00:00:05Z");
        insert_clip(&conn, 7, Some("D:/images/newest.png"), "2024-01-01T00:00:06Z");

        let mut settings = load_settings(&conn).unwrap();
        settings.retention_limit = MIN_RETENTION_LIMIT;

        let (saved, removed_images) = save_settings(&conn, &settings).unwrap();

        assert_eq!(saved.retention_limit, MIN_RETENTION_LIMIT);
        assert_eq!(removed_images, vec!["D:/images/oldest.png".to_string()]);

        let count: i64 = conn.query_row("SELECT COUNT(*) FROM clips", [], |row| row.get(0)).unwrap();
        assert_eq!(count, MIN_RETENTION_LIMIT);

        let remaining_ids: Vec<i64> = conn
            .prepare("SELECT id FROM clips ORDER BY id ASC")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(remaining_ids, vec![3, 4, 5, 6, 7]);
    }

    #[test]
    fn save_settings_clamps_out_of_range_retention_limit() {
        let conn = setup_app_conn();
        let mut settings = load_settings(&conn).unwrap();

        for (requested, expected) in [
            (0, MIN_RETENTION_LIMIT),
            (-42, MIN_RETENTION_LIMIT),
            (4, MIN_RETENTION_LIMIT),
            (1_000_000, MAX_RETENTION_LIMIT),
        ] {
            settings.retention_limit = requested;
            let (saved, _) = save_settings(&conn, &settings).unwrap();
            assert_eq!(saved.retention_limit, expected, "requested {}", requested);
        }
    }

    #[test]
    fn load_settings_preserves_copy_after_behavior_values() {
        let conn = setup_app_conn();

        conn.execute("UPDATE app_settings SET quick_paste = 1 WHERE id = 1", []).unwrap();
        assert_eq!(load_settings(&conn).unwrap().quick_paste, 1);

        conn.execute("UPDATE app_settings SET quick_paste = 2 WHERE id = 1", []).unwrap();
        assert_eq!(load_settings(&conn).unwrap().quick_paste, 2);
    }

    #[test]
    fn list_clips_searches_content_source_and_file_paths() {
        let conn = setup_app_conn();
        conn.execute(
            "INSERT INTO clips(id, content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at)
             VALUES
             (1, 'plain_text', 'alpha', NULL, 'first', NULL, '[]', 'Editor', 0, 0, NULL, '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z', NULL, 'hash-1', '2024-01-01T00:00:00Z'),
             (2, 'file_paths', NULL, NULL, 'second', NULL, '[\"D:/docs/report.txt\"]', 'Explorer', 0, 0, NULL, '2024-01-01T00:00:01Z', '2024-01-01T00:00:01Z', NULL, 'hash-2', '2024-01-01T00:00:01Z'),
             (3, 'plain_text', 'third', NULL, 'third', NULL, '[]', 'Terminal', 0, 0, NULL, '2024-01-01T00:00:02Z', '2024-01-01T00:00:02Z', NULL, 'hash-3', '2024-01-01T00:00:02Z')",
            [],
        )
        .unwrap();

        let source_match = list_clips(&conn, &ListClipsRequest { page: 1, page_size: 100, keyword: Some("explorer".into()), group_id: None, pinned_only: None, content_types: None }).unwrap();
        assert_eq!(source_match.total, 1);
        assert_eq!(source_match.items[0].id, 2);

        let path_match = list_clips(&conn, &ListClipsRequest { page: 1, page_size: 100, keyword: Some("report.txt".into()), group_id: None, pinned_only: None, content_types: None }).unwrap();
        assert_eq!(path_match.total, 1);
        assert_eq!(path_match.items[0].id, 2);
    }

    #[test]
    fn cleanup_overflow_skips_null_image_paths_and_keeps_image_paths_for_deleted_rows() {
        let conn = setup_app_conn();
        insert_clip(&conn, 1, None, "2024-01-01T00:00:00Z");
        insert_clip(&conn, 2, Some("D:/images/second.png"), "2024-01-01T00:00:01Z");
        insert_clip(&conn, 3, None, "2024-01-01T00:00:02Z");
        insert_clip(&conn, 4, None, "2024-01-01T00:00:03Z");
        insert_clip(&conn, 5, None, "2024-01-01T00:00:04Z");
        insert_clip(&conn, 6, None, "2024-01-01T00:00:05Z");
        insert_clip(&conn, 7, Some("D:/images/kept.png"), "2024-01-01T00:00:06Z");

        let removed_images = cleanup_overflow(&conn, MIN_RETENTION_LIMIT).unwrap();

        assert_eq!(removed_images, vec!["D:/images/second.png".to_string()]);

        let remaining_ids: Vec<i64> = conn
            .prepare("SELECT id FROM clips ORDER BY id ASC")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(remaining_ids, vec![3, 4, 5, 6, 7]);
    }

    fn insert_text_clip(conn: &Connection, plain_text: Option<&str>, rich_text: Option<&str>) {
        conn.execute(
            "INSERT INTO clips(id, content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at)
             VALUES (1, 'plain_text', ?1, ?2, 'summary', NULL, '[]', 'Editor', 0, 0, NULL, '2024-01-01T00:00:00Z', '2024-01-01T00:00:00Z', NULL, 'hash-1', '2024-01-01T00:00:00Z')",
            rusqlite::params![plain_text, rich_text],
        )
        .unwrap();
    }

    fn insert_typed_clip(conn: &Connection, id: i64, content_type: &str, position_updated_at: &str) {
        conn.execute(
            "INSERT INTO clips(id, content_type, plain_text, rich_text, summary, image_path, file_paths_json, source_app, is_pinned, is_truncated, group_id, created_at, updated_at, last_used_at, content_hash, position_updated_at)
             VALUES(?1, ?2, NULL, NULL, ?3, NULL, '[]', '—', 0, 0, NULL, ?4, ?4, NULL, ?5, ?4)",
            params![id, content_type, format!("clip-{id}"), position_updated_at, format!("hash-{id}")],
        )
        .unwrap();
    }

    fn typed_request(types: Option<&[&str]>) -> ListClipsRequest {
        ListClipsRequest {
            page: 1,
            page_size: 100,
            keyword: None,
            group_id: None,
            pinned_only: None,
            content_types: types.map(|list| list.iter().map(|raw| raw.to_string()).collect()),
        }
    }

    #[test]
    fn list_clips_filters_by_content_type_and_keeps_total_in_sync_with_items() {
        let conn = setup_app_conn();
        insert_typed_clip(&conn, 1, "plain_text", "2024-01-01T00:00:00Z");
        insert_typed_clip(&conn, 2, "rich_text", "2024-01-01T00:00:01Z");
        insert_typed_clip(&conn, 3, "image", "2024-01-01T00:00:02Z");
        insert_typed_clip(&conn, 4, "file_paths", "2024-01-01T00:00:03Z");

        let images = list_clips(&conn, &typed_request(Some(&["image"]))).unwrap();
        assert_eq!(images.total, 1);
        assert_eq!(images.items.len(), 1);
        assert_eq!(images.items[0].content_type, ClipContentType::Image);
        assert!(!images.has_more);

        // "Text" is two stored types, which is why the request carries a list.
        let text = list_clips(&conn, &typed_request(Some(&["plain_text", "rich_text"]))).unwrap();
        assert_eq!(text.total, 2);
        assert_eq!(text.items.len(), 2);

        // An unknown type must read as "no type filter" rather than "nothing matches".
        let unknown = list_clips(&conn, &typed_request(Some(&["video"]))).unwrap();
        assert_eq!(unknown.total, 4);

        let all = list_clips(&conn, &typed_request(None)).unwrap();
        assert_eq!(all.total, 4);
    }

    fn page_of_one(conn: &Connection) -> crate::models::ClipListItem {
        let page = list_clips(
            conn,
            &ListClipsRequest { page: 1, page_size: 100, keyword: None, group_id: None, pinned_only: None, content_types: None },
        )
        .unwrap();
        page.items.into_iter().next().unwrap()
    }

    #[test]
    fn ingest_preserves_source_when_recopied_without_an_external_owner() {
        let conn = setup_app_conn();
        let settings = load_settings(&conn).unwrap();
        let mut payload = NewClipRecord {
            content_type: ClipContentType::PlainText,
            plain_text: Some("source test".into()),
            rich_text: None,
            summary: "source test".into(),
            image_path: None,
            file_paths: Vec::new(),
            source_app: "WXWork".into(),
            source_identity: Some(crate::models::SourceApp {
                platform: crate::models::AppPlatform::Windows,
                identifier: "C:\\Apps\\WXWork.exe".into(), name: "WXWork".into(),
            }),
            is_truncated: false,
            content_hash: "source-test-hash".into(),
        };
        ingest_clip(&conn, &settings, payload.clone()).unwrap();
        let identity = payload.source_identity.take();
        assert_eq!(page_of_one(&conn).source_identity, identity);
        assert_eq!(get_clip_by_id(&conn, page_of_one(&conn).id).unwrap().source_identity, identity);
        for owner in ["—", "", "  ", "trayclip", "TrayClip"] {
            payload.source_app = owner.into();
            ingest_clip(&conn, &settings, payload.clone()).unwrap();
            assert_eq!(page_of_one(&conn).source_app, "WXWork", "owner: {owner}");
            assert_eq!(page_of_one(&conn).source_identity, identity);
        }
        payload.source_app = "Notepad".into();
        ingest_clip(&conn, &settings, payload).unwrap();
        assert_eq!(page_of_one(&conn).source_app, "Notepad");
        assert_eq!(page_of_one(&conn).source_identity, None);
    }

    #[test]
    fn file_paths_hash_ignores_summary_but_keeps_path_identity() {
        let paths = vec![r"C:\Documents\report.pdf".to_string()];
        let hash = compute_hash(&ClipContentType::FilePaths, &None, &None, &paths, &paths[0]);
        assert_eq!(hash, compute_hash(&ClipContentType::FilePaths, &None, &None, &paths, "文件 report.pdf"));
        let other_paths = vec![r"C:\Documents\other.pdf".to_string()];
        assert_ne!(hash, compute_hash(&ClipContentType::FilePaths, &None, &None, &other_paths, "文件 report.pdf"));
        assert_ne!(
            compute_hash(&ClipContentType::PlainText, &Some("text".into()), &None, &[], "one"),
            compute_hash(&ClipContentType::PlainText, &Some("text".into()), &None, &[], "two"),
        );
    }

    #[test]
    fn file_paths_recopy_reuses_existing_record_despite_summary_changes() {
        let conn = setup_app_conn();
        let settings = load_settings(&conn).unwrap();
        let paths = vec![r"C:\Documents\report.pdf".to_string()];
        let mut payload = NewClipRecord {
            content_type: ClipContentType::FilePaths,
            plain_text: None,
            rich_text: None,
            summary: paths[0].clone(),
            image_path: None,
            file_paths: paths,
            source_app: "Editor".into(),
            source_identity: None,
            is_truncated: false,
            content_hash: "legacy-summary-dependent-hash".into(),
        };
        ingest_clip(&conn, &settings, payload.clone()).unwrap();
        let original = page_of_one(&conn);
        pin_toggle(&conn, original.id, true).unwrap();
        payload.summary = "文件 report.pdf".into();
        payload.content_hash = compute_hash(
            &payload.content_type, &None, &None, &payload.file_paths, &payload.summary,
        );
        ingest_clip(&conn, &settings, payload).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM clips", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 1);
        let recopied = page_of_one(&conn);
        assert_eq!(recopied.id, original.id);
        assert!(recopied.is_pinned);
    }

    #[test]
    fn list_clips_sends_a_bounded_preview_instead_of_the_full_text() {
        let conn = setup_app_conn();
        let long_text = "a".repeat(LIST_PREVIEW_CHARS + 50);
        insert_text_clip(&conn, Some(&long_text), None);

        let item = page_of_one(&conn);
        assert_eq!(item.preview.chars().count(), LIST_PREVIEW_CHARS);
        assert!(item.preview_truncated);

        // The untruncated text is still there, reachable only on demand.
        assert_eq!(get_clip_text(&conn, 1).unwrap().chars().count(), LIST_PREVIEW_CHARS + 50);
    }

    #[test]
    fn list_clips_keeps_short_text_intact() {
        let conn = setup_app_conn();
        insert_text_clip(&conn, Some("short text"), None);

        let item = page_of_one(&conn);
        assert_eq!(item.preview, "short text");
        assert!(!item.preview_truncated);
        assert!(!item.has_url);
    }

    #[test]
    fn list_clips_reports_a_link_that_starts_past_the_preview_cut() {
        let conn = setup_app_conn();
        let text = format!("{} https://example.com/go", "x".repeat(LIST_PREVIEW_CHARS));
        insert_text_clip(&conn, Some(&text), None);

        let item = page_of_one(&conn);
        // The link is invisible in the preview, so only the flag keeps the menu entry alive.
        assert!(item.preview_truncated);
        assert!(!item.preview.contains("https://"));
        assert!(item.has_url);
    }

    #[test]
    fn get_clip_text_falls_back_to_rich_text() {
        let conn = setup_app_conn();
        insert_text_clip(&conn, None, Some("<b>bold</b>"));

        assert_eq!(get_clip_text(&conn, 1).unwrap(), "<b>bold</b>");
    }

    fn count_snapshot_rows(conn: &Connection) -> rusqlite::Result<i64> {
        conn.query_row("SELECT COUNT(*) FROM t", [], |row| row.get(0))
    }

    #[test]
    fn snapshot_database_captures_rows_that_are_still_in_the_wal() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("trayclip.db");
        // The writer stays open for the whole test: closing the last connection checkpoints
        // the WAL back into the main file and hides the behaviour under test.
        let writer = Connection::open(&db_path).unwrap();
        writer.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;").unwrap();
        writer.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, value TEXT NOT NULL);").unwrap();
        writer.execute("INSERT INTO t(id, value) VALUES(1, 'a'), (2, 'b')", []).unwrap();

        // Copying the main file alone is the trap: the rows are committed, but that file is
        // not the database.
        let plain_copy = dir.path().join("plain.db");
        std::fs::copy(&db_path, &plain_copy).unwrap();
        let plain = Connection::open(&plain_copy).unwrap();
        assert!(
            count_snapshot_rows(&plain).unwrap_or(0) < 2,
            "the main file alone must not look like a complete snapshot"
        );

        writer.execute("INSERT INTO t(id, value) VALUES(3, 'c')", []).unwrap();
        let snapshot_path = dir.path().join("snapshot.db");
        snapshot_database(&writer, &snapshot_path).unwrap();

        let snapshot = Connection::open(&snapshot_path).unwrap();
        assert_eq!(count_snapshot_rows(&snapshot).unwrap(), 3);
    }
}
