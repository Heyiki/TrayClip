use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

pub(super) fn error_code(e: &anyhow::Error) -> &'static str {
    if e.downcast_ref::<serde_json::Error>().is_some() {
        return "invalid_arguments";
    }
    if let Some(rusqlite::Error::QueryReturnedNoRows) = e.downcast_ref::<rusqlite::Error>() {
        return "not_found";
    }
    match e.to_string().as_str() {
        "Permission denied" | "Excluded source" => "permission_denied",
        "History full" => "history_full",
        "OCR unavailable" => "ocr_unavailable",
        "Image too large" => "image_too_large",
        "Cancelled" => "cancelled",
        "Changed" => "target_changed",
        "Not found" => "not_found",
        s if s.starts_with("Invalid") || s.starts_with("Missing") => "invalid_arguments",
        _ => "unavailable",
    }
}

const SCOPE: &str = "content_type IN ('plain_text','rich_text','image')";

fn page(conn: &Connection, name: &str, a: Args) -> Result<Value> {
    ensure!(
        matches!(
            a.content_type.as_deref(),
            None | Some("plain_text" | "rich_text" | "image")
        ) && !matches!((a.from,a.to),(Some(f),Some(t)) if f>t),
        "Invalid arguments"
    );
    let tx = conn.unchecked_transaction()?;
    list(&tx, name, a, ListFormat::Paged)
}

pub(super) enum ListFormat {
    Legacy,
    Paged,
}

pub(super) fn list(
    conn: &Connection,
    name: &str,
    mut a: Args,
    format: ListFormat,
) -> Result<Value> {
    let limit = a.limit.unwrap_or(20);
    let offset = a.offset.unwrap_or(0);
    let term = a.query.unwrap_or_default();
    ensure!(
        (1..=50).contains(&limit)
            && term.chars().count() <= 256
            && (name != "search_clips" || !term.trim().is_empty()),
        "Invalid arguments"
    );
    let legacy = matches!(format, ListFormat::Legacy);
    let scope = if legacy {
        // Protocol 1 ignores protocol 2 filters and never includes images.
        a.content_type = None;
        a.source_app = None;
        a.from = None;
        a.to = None;
        TEXT_SCOPE
    } else {
        SCOPE
    };
    let filter = format!(
        " FROM clips WHERE {scope} AND (?1 IS NULL OR group_id=?1)
        AND (?2 IS NULL OR is_pinned=?2) AND (?3 IS NULL OR content_type=?3)
        AND (?4 IS NULL OR source_app=?4) AND (?5 IS NULL OR julianday(created_at)>=julianday(?5))
        AND (?6 IS NULL OR julianday(created_at)<=julianday(?6))
        AND (?7='' OR (content_type!='image' AND instr(lower(plain_text),lower(?7))>0))"
    );
    let mut stmt = conn.prepare(&format!(
        "SELECT id,group_id,content_type,is_pinned,created_at,source_app,
        CASE WHEN content_type!='image' THEN substr(plain_text,1,240) END {filter}
        ORDER BY created_at DESC,id DESC LIMIT ?8 OFFSET ?9"
    ))?;
    let from = a.from.map(|v| v.to_rfc3339());
    let to = a.to.map(|v| v.to_rfc3339());
    let args = params![
        a.group_id,
        a.pinned,
        a.content_type,
        a.source_app,
        from,
        to,
        term,
        limit,
        offset
    ];
    let items = stmt
        .query_map(args, |r| {
            let mut item = json!({
                "id":r.get::<_,i64>(0)?, "group_id":r.get::<_,Option<i64>>(1)?,
                "pinned":r.get::<_,bool>(3)?,
                "created_at":r.get::<_,String>(4)?,
                "preview":r.get::<_,Option<String>>(6)?
            });
            if !legacy {
                item["content_type"] = Value::String(r.get(2)?);
                item["source_app"] = Value::String(r.get(5)?);
            }
            Ok(item)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if legacy {
        return Ok(Value::Array(items));
    }
    let total: i64 = conn.query_row(&format!("SELECT count(*) {filter}"), &args[..7], |r| {
        r.get(0)
    })?;
    let has_more = i64::from(offset) + (items.len() as i64) < total;
    Ok(json!({"items":items,"total":total,"has_more":has_more}))
}

fn image_result(bytes: Vec<u8>) -> Result<Value> {
    ensure!(bytes.len() <= 5 * 1024 * 1024, "Image too large");
    ensure!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "Invalid image");
    Ok(json!({"type":"image","mimeType":"image/png","data":STANDARD.encode(bytes)}))
}
fn current_image(state: &AppState) -> Result<Value> {
    let rev = source_app::clipboard_revision();
    let source = source_app::detect();
    ensure!(
        !source_app::is_excluded(source.as_ref(), &state.settings.read().excluded_apps),
        "Excluded source"
    );
    #[cfg(target_os = "linux")]
    let img = state.clipboard.lock().get_image()?;
    #[cfg(not(target_os = "linux"))]
    let img = arboard::Clipboard::new()?.get_image()?;
    ensure!(
        source_app::clipboard_revision() == rev && source_app::detect() == source,
        "Changed"
    );
    clipboard::ensure_image_dimensions(img.width as u32, img.height as u32)?;
    let mut out = std::io::Cursor::new(Vec::new());
    let rgba =
        image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
            .context("Invalid image")?;
    rgba.write_to(&mut out, image::ImageFormat::Png)?;
    image_result(out.into_inner())
}

fn deletion_target(conn: &Connection, name: &str, id: i64) -> Result<Value> {
    if name == "delete_group" {
        let group = db::get_group(conn, id)?;
        return Ok(json!([group.name, group.updated_at]));
    }
    let sql = format!(
        "SELECT substr(summary,1,80), updated_at, group_id, content_hash
        FROM clips WHERE {SCOPE} AND id=?1"
    );
    conn.query_row(&sql, [id], |r| {
        Ok(json!([
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, String>(3)?
        ]))
    })
    .context("Not found")
}

fn confirm(app: &tauri::AppHandle, en: bool, name: &str, id: i64, snapshot: &Value) -> Result<()> {
    let label = match (en, name == "delete_group") {
        (true, true) => "Delete group and keep its clips ungrouped?",
        (true, false) => "Delete this clip permanently?",
        (false, true) => "删除此分组并保留其中的记录为未分组？",
        (false, false) => "永久删除这条记录？",
    };
    let preview = snapshot[0]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect::<String>();
    let (send, recv) = std::sync::mpsc::channel();
    app.dialog()
        .message(format!("{label}\n#{id} · {preview}"))
        .title("TrayClip · MCP")
        .buttons(MessageDialogButtons::OkCancel)
        .show(move |yes| {
            let _ = send.send(yes);
        });
    ensure!(
        recv.recv_timeout(Duration::from_secs(30)) == Ok(true),
        "Cancelled"
    );
    Ok(())
}
fn change(conn: &mut Connection, name: &str, args: &Value) -> Result<(Value, Option<String>)> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let deleting = matches!(name, "delete_group" | "delete_clip");
    let a: Args = serde_json::from_value(if deleting {
        args["arguments"].clone()
    } else {
        args.clone()
    })?;
    let mut remove = None;
    let result = match name {
        "create_group" | "rename_group" => {
            let label = a.name.context("Missing name")?;
            let label = label.trim();
            ensure!(
                !label.is_empty()
                    && label.chars().count() <= 64
                    && !label.chars().any(char::is_control)
                    && !contains_token(label),
                "Invalid name"
            );
            let id = if name == "rename_group" {
                let id = a.group_id.context("Missing group")?;
                Some(id)
            } else {
                None
            };
            let group = db::save_group(&tx, id, label)?;
            json!({"group_id":group.id,"name":group.name})
        }
        "update_clip" => {
            let id = a.id.context("Missing id")?;
            let text = input_text(a)?;
            let summary = clipboard::summarize_text(&text);
            let count = tx.execute("UPDATE clips SET plain_text=?2,summary=?3,is_truncated=0,updated_at=?4,content_hash='mcp:' || hex(randomblob(32)) WHERE id=?1 AND content_type='plain_text'",params![id,text,summary,chrono::Utc::now().to_rfc3339()])?;
            ensure!(count == 1, "Not found");
            json!({"id":id})
        }
        "delete_clip" | "delete_group" => {
            let id = if name == "delete_group" {
                a.group_id
            } else {
                a.id
            }
            .context("Missing id")?;
            ensure!(
                args["confirmed"] == deletion_target(&tx, name, id)?,
                "Changed"
            );
            if name == "delete_group" {
                db::delete_group(&tx, id)?;
            } else {
                remove = db::delete_clip(&tx, id)?;
                if let Some(path) = &remove {
                    if tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM clips WHERE image_path=?1)",
                        [path],
                        |r| r.get::<_, bool>(0),
                    )? {
                        remove = None;
                    }
                }
            }
            json!({"deleted":id})
        }
        _ => anyhow::bail!("Permission denied"),
    };
    tx.commit()?;
    Ok((result, remove))
}

fn stats(conn: &Connection) -> Result<Value> {
    let sql = format!(
        "SELECT count(*), count(*) FILTER(WHERE is_pinned=1),
        count(*) FILTER(WHERE content_type='image') FROM clips WHERE {SCOPE}"
    );
    Ok(conn.query_row(&sql,[],|r| {
        Ok(json!({"total":r.get::<_,i64>(0)?,"pinned":r.get::<_,i64>(1)?,"images":r.get::<_,i64>(2)?}))
    })?)
}

fn managed_image(conn: &Connection, id: i64, root: &Path) -> Result<PathBuf> {
    let sql =
        format!("SELECT image_path FROM clips WHERE {SCOPE} AND id=?1 AND content_type='image'");
    let path: String = conn.query_row(&sql, [id], |r| r.get(0))?;
    let path = fs::canonicalize(path)?;
    ensure!(
        path.starts_with(fs::canonicalize(root)?),
        "Permission denied"
    );
    Ok(path)
}

pub(super) fn run(
    app: &tauri::AppHandle,
    state: &AppState,
    access: &Access,
    name: &str,
    args: &Value,
    prepare: bool,
) -> Result<Option<Value>> {
    ensure!(access.enabled, "Disabled");
    let allowed = access.tools();
    if name == "capabilities" {
        return Ok(Some(json!(allowed)));
    }
    ensure!(allowed.contains(&name), "Permission denied");
    let mut conn = state.pool.get()?;
    let data = match name {
        "list_clips" | "search_clips" => page(&conn, name, serde_json::from_value(args.clone())?)?,
        "get_stats" => stats(&conn)?,
        "get_clipboard_image" => current_image(state)?,
        "get_clip_image" | "ocr_image" => {
            let id = args["id"].as_i64().context("Missing id")?;
            let path = managed_image(&conn, id, &state.paths.images_dir)?;
            drop(conn);
            if name == "ocr_image" {
                let text = crate::ocr::recognize_managed(state, path).context("OCR unavailable")?;
                json!({"text":text})
            } else {
                let mut bytes = Vec::new();
                fs::File::open(path)?
                    .take(5 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                image_result(bytes)?
            }
        }
        "delete_clip" | "delete_group" if prepare => {
            let key = if name == "delete_group" {
                "group_id"
            } else {
                "id"
            };
            let id = args[key].as_i64().context("Missing id")?;
            let snapshot = deletion_target(&conn, name, id)?;
            drop(conn);
            let en = state.settings.read().locale == "en";
            confirm(app, en, name, id, &snapshot)?;
            snapshot
        }
        "create_group" | "rename_group" | "update_clip" | "delete_clip" | "delete_group" => {
            let (result, remove) = change(&mut conn, name, args)?;
            drop(conn);
            if let Some(path) = remove {
                crate::managed_images::remove_managed_images(state, vec![path]);
            }
            if name.ends_with("_group") {
                let _ = app.emit_to("main", "groups://updated", ());
            }
            let _ = app.emit("clips://updated", ());
            result
        }
        _ => return Ok(None),
    };
    Ok(Some(data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Connection, Access) {
        let db = Connection::open_in_memory().unwrap();
        db::initialize_database(&db).unwrap();
        for name in ["shared", "private"] {
            db::save_group(&db, None, name).unwrap();
        }
        db.execute_batch("INSERT INTO clips(content_type,plain_text,summary,source_app,group_id,created_at,updated_at,position_updated_at,content_hash)
         VALUES ('plain_text','shared','shared','Editor',1,'2026-01-01T00:00:00Z','1','1','x'),
         ('image',NULL,'pic','Browser',1,'2026-01-02T00:00:00Z','2','2','y'),
         ('plain_text','private','private','Editor',2,'2026-01-01T00:00:00Z','3','3','z');").unwrap();
        let access = Access {
            history: true,
            remember: true,
            auto_start: true,
            enabled: true,
            ..Default::default()
        };
        (db, access)
    }
    #[test]
    fn image_paths_stay_managed_across_groups_and_ungrouped_history() {
        let (db, _) = setup();
        assert_eq!(
            stats(&db).unwrap(),
            json!({"total":3,"images":1,"pinned":0})
        );
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("images");
        fs::create_dir(&root).unwrap();
        let path = temp.path().join("file.png");
        fs::write(&path, b"outside").unwrap();
        db.execute(
            "UPDATE clips SET image_path=?1 WHERE id=2",
            [path.to_str().unwrap()],
        )
        .unwrap();
        assert!(managed_image(&db, 2, &root).is_err());
        let path = root.join("file.png");
        fs::write(&path, b"inside").unwrap();
        db.execute(
            "UPDATE clips SET image_path=?1 WHERE id=2",
            [path.to_str().unwrap()],
        )
        .unwrap();
        assert!(managed_image(&db, 2, &root).is_ok());
        db::move_clip_to_group(&db, 2, None).unwrap();
        assert!(managed_image(&db, 2, &root).is_ok());
    }
    #[test]
    fn legacy_list_only_returns_text_and_original_fields() {
        let (db, _) = setup();
        let items = query(&db, "list_clips", json!({"group_id":1})).unwrap();
        assert_eq!(
            items,
            json!([{
                "id":1, "group_id":1, "preview":"shared", "pinned":false,
                "created_at":"2026-01-01T00:00:00Z"
            }])
        );
    }
    #[test]
    fn pagination_and_filters_share_the_same_scope() {
        let (db, _) = setup();
        let read =
            |params| page(&db, "list_clips", serde_json::from_value(params).unwrap()).unwrap();
        let out = read(json!({"limit":1}));
        assert_eq!(out["total"], 3);
        assert_eq!(out["has_more"], true);
        assert_eq!(out["items"][0]["content_type"], "image");
        assert!(out["items"][0]["preview"].is_null());
        let out = read(
            json!({"source_app":"Editor","content_type":"plain_text","from":"2025-12-31T20:00:00-04:00","to":"2026-01-01T01:00:00Z"}),
        );
        assert_eq!(out["total"], 2);
        assert_eq!(out["items"][0]["preview"], "private");
        let out = read(json!({"offset":9}));
        assert_eq!(out["total"], 3);
        assert_eq!(out["has_more"], false);
    }
    #[test]
    fn ungrouped_text_remains_readable_editable_and_deletable() {
        let (mut db, _) = setup();
        db::move_clip_to_group(&db, 3, None).unwrap();
        let out = page(
            &db,
            "search_clips",
            serde_json::from_value(json!({"query":"private"})).unwrap(),
        )
        .unwrap();
        assert_eq!(out["total"], 1);
        assert!(out["items"][0]["group_id"].is_null());
        assert_eq!(query(&db, "get_clip", json!({"id":3})).unwrap()["text"], "private");
        change(&mut db, "update_clip", &json!({"id":3,"text":"ungrouped"})).unwrap();
        let snapshot = deletion_target(&db, "delete_clip", 3).unwrap();
        assert!(snapshot[2].is_null());
        change(
            &mut db,
            "delete_clip",
            &json!({"arguments":{"id":3},"confirmed":snapshot}),
        )
        .unwrap();
        assert!(db::get_clip_by_id(&db, 3).is_err());
    }
    #[test]
    fn old_grants_never_expand_on_upgrade() {
        let (db, _) = setup();
        for groups in [vec![], vec![1]] {
            db::save_plugin_config(
                &db,
                "mcp",
                &json!({"groups":groups,"auto_start":true,"remember":true,"history":true}),
            )
            .unwrap();
            assert!(saved_access(&db).unwrap().is_none());
            assert!(db::plugin_config::<Value>(&db, "mcp").unwrap().is_none());
        }
    }
    #[test]
    fn remembered_permissions_include_new_groups_without_extra_grants() {
        let (mut db, mut a) = setup();
        a.save(&db).unwrap();
        let saved = saved_access(&db).unwrap().unwrap();
        assert!(saved.auto_start && !saved.enabled);
        assert!(!saved.tools().contains(&"delete_clip"));
        let (new, _) = change(&mut db, "create_group", &json!({"name":"new"})).unwrap();
        change(
            &mut db,
            "rename_group",
            &json!({"group_id":new["group_id"],"name":"renamed"}),
        )
        .unwrap();
        let groups = query(&db, "list_groups", json!({})).unwrap();
        assert_eq!(groups[2]["name"], "renamed");
        a.remember = false;
        a.save(&db).unwrap();
        assert!(db::plugin_config::<Access>(&db, "mcp").unwrap().is_none());
    }
    #[test]
    fn stale_confirmation_and_image_edits_fail() {
        let (mut db, a) = setup();
        let target = deletion_target(&db, "delete_clip", 1).unwrap();
        assert!(change(&mut db, "update_clip", &json!({"id":2,"text":"edited"})).is_err());
        change(&mut db, "update_clip", &json!({"id":1,"text":"edited"})).unwrap();
        assert!(change(
            &mut db,
            "delete_clip",
            &json!({"arguments":{"id":1},"confirmed":target})
        )
        .is_err());
        assert_eq!(db::get_clip_text(&db, 1).unwrap(), "edited");
        let current = deletion_target(&db, "delete_clip", 1).unwrap();
        change(
            &mut db,
            "delete_clip",
            &json!({"arguments":{"id":1},"confirmed":current}),
        )
        .unwrap();
        assert!(db::get_clip_by_id(&db, 1).is_err());
        a.save(&db).unwrap();
        let group = deletion_target(&db, "delete_group", 1).unwrap();
        change(
            &mut db,
            "delete_group",
            &json!({"arguments":{"group_id":1},"confirmed":group}),
        )
        .unwrap();
        assert!(db::get_clip_by_id(&db, 2).unwrap().group_id.is_none());
        assert!(saved_access(&db).unwrap().unwrap().history);
        let page = page(
            &db,
            "list_clips",
            serde_json::from_value(json!({})).unwrap(),
        )
        .unwrap();
        assert!(page["items"][0]["group_id"].is_null());
        assert!(deletion_target(&db, "delete_clip", 2).unwrap()[2].is_null());
    }
}
