use tauri::{AppHandle, Emitter, Manager, Runtime};

use clipboard_master::{ClipboardHandler, CallbackResult, Master};

use crate::{app_state::AppState, clipboard, db, managed_images, source_app, url_toast};

#[cfg(target_os = "windows")]
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

fn extract_url(text: &str) -> Option<String> {
    let start = text.find("https://").or_else(|| text.find("http://"))?;
    let rest = &text[start..];
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let url = &rest[..end];
    let after_proto = &url[url.find("://").unwrap() + 3..];
    if after_proto.is_empty() { return None; }
    let host = after_proto.split('/').next().unwrap_or("");
    if host.is_empty() || host.starts_with(':') { return None; }
    if host == "localhost" || host.starts_with("localhost:") { return Some(url.to_string()); }
    if host.split(':').next().unwrap_or("").split('.').all(|p| p.parse::<u8>().is_ok()) { return Some(url.to_string()); }
    if host.contains('.') { return Some(url.to_string()); }
    None
}

#[cfg(target_os = "linux")]
fn try_read_clipboard(state: &AppState) -> Option<clipboard::ClipboardCapture> {
    let mut cb = state.clipboard.try_lock()?;
    clipboard::read_clipboard_with_state(&state.paths, &mut cb).ok().flatten()
}

#[cfg(not(target_os = "linux"))]
fn try_read_clipboard(state: &AppState) -> Option<clipboard::ClipboardCapture> {
    clipboard::read_clipboard(&state.paths).ok().flatten()
}

fn peek_signature(state: &AppState) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let mut cb = state.clipboard.try_lock()?;
        clipboard::peek_signature_with_state(&state.paths, &mut cb).ok().flatten()
    }
    #[cfg(not(target_os = "linux"))]
    {
        clipboard::peek_clipboard_signature(&state.paths).ok().flatten()
    }
}

fn read_permitted<T>(
    excluded: bool,
    skipped_signature: &mut Option<Option<String>>,
    peek: impl FnOnce() -> Option<String>,
    read: impl FnOnce() -> Option<T>,
) -> Option<T> {
    if excluded || skipped_signature.is_some() {
        let signature = peek();
        if excluded {
            *skipped_signature = Some(signature);
            return None;
        }
        if skipped_signature == &Some(None) {
            *skipped_signature = Some(signature);
            return None;
        }
        // Focus changes or removing a rule must not capture the skipped clipboard later.
        if signature.is_none() || Some(signature) == *skipped_signature {
            return None;
        }
        *skipped_signature = None;
    }
    read()
}

struct Monitor<R: Runtime> {
    app: AppHandle<R>,
    paused: bool,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    last_toast_seq: u32,
    skipped_signature: Option<Option<String>>,
}

impl<R: Runtime> ClipboardHandler for Monitor<R> {
    fn on_clipboard_change(&mut self) -> CallbackResult {
        let state = self.app.state::<AppState>();
        let settings = state.settings.read().clone();

        if settings.pause_capture {
            self.paused = true;
            return CallbackResult::Next;
        }

        // First change after resume: just sync signature, skip processing
        if self.paused {
            self.paused = false;
            if let Some(sig) = peek_signature(&state) {
                *state.last_clip_signature.lock() = Some(sig);
            }
            #[cfg(target_os = "windows")]
            { self.last_toast_seq = unsafe { GetClipboardSequenceNumber() }; }
            return CallbackResult::Next;
        }

        let revision = source_app::clipboard_revision();
        let source = source_app::detect();
        let excluded = source_app::is_excluded(source.as_ref(), &settings.excluded_apps);
        let capture = read_permitted(excluded, &mut self.skipped_signature, || peek_signature(&state), || {
            let capture = try_read_clipboard(&state)?;
            // Discard a read if the clipboard or its source changed before it completed.
            // Images stay in memory until this check passes.
            if source_app::clipboard_revision() != revision || source_app::detect() != source {
                return None;
            }
            Some(capture)
        });
        if excluded {
            *state.last_clip_signature.lock() = self.skipped_signature.clone().flatten();
            #[cfg(target_os = "windows")]
            { self.last_toast_seq = unsafe { GetClipboardSequenceNumber() }; }
        }
        let Some(capture) = capture else {
            return CallbackResult::Next;
        };
        // Keep rule updates from crossing persistence of a capture already in flight.
        let current_settings = state.settings.read();
        if source_app::is_excluded(source.as_ref(), &current_settings.excluded_apps) {
            self.skipped_signature = Some(Some(capture.signature.clone()));
            *state.last_clip_signature.lock() = Some(capture.signature);
            return CallbackResult::Next;
        }
        let Ok((signature, mut clip)) = capture.persist(&state.paths) else {
            return CallbackResult::Next;
        };
        // Never archive a copied MCP credential or the client config containing it.
        if clip.plain_text.as_deref().is_some_and(crate::mcp::contains_token) {
            *state.last_clip_signature.lock() = Some(signature);
            return CallbackResult::Next;
        }
        if let Some(source) = source {
            clip.source_app = source.name.clone();
            clip.source_identity = Some(source);
        }

        let mut last_signature = state.last_clip_signature.lock();

        // URL toast — independent of DB dedup
        if settings.url_toast {
            if let Some(url) = clip.plain_text.as_deref().and_then(extract_url) {
                // Windows: sequence number — fires on every copy including identical re-copies
                #[cfg(target_os = "windows")]
                {
                    let seq = unsafe { GetClipboardSequenceNumber() };
                    if seq != self.last_toast_seq {
                        self.last_toast_seq = seq;
                        url_toast::show(&self.app, &url);
                    }
                }
                // Non-Windows: signature — only fires when content changes
                #[cfg(not(target_os = "windows"))]
                {
                    if last_signature.as_ref() != Some(&signature) {
                        url_toast::show(&self.app, &url);
                    }
                }
            }
        }

        // Ingest into DB only when content actually changed
        if last_signature.as_ref() != Some(&signature) {
            let mut ingest_result = Err(anyhow::anyhow!("clipboard ingest did not run"));
            for attempt in 0..3 {
                ingest_result = match state.pool.get() {
                    Ok(conn) => db::ingest_clip(&conn, &settings, clip.clone()),
                    Err(e) => Err(anyhow::anyhow!("failed to get db connection: {}", e)),
                };
                if ingest_result.is_ok() || attempt == 2 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }

            match ingest_result {
                Ok(cleanup_images) => {
                    // Paths come from the database (pruned rows), so deletion goes through
                    // the images-dir allowlist like every other cleanup path - and through the
                    // lock that keeps a running backup from losing files.
                    managed_images::remove_managed_images(&state, cleanup_images);
                    *last_signature = Some(signature);
                    let _ = self.app.emit("clips://updated", ());
                }
                Err(e) => {
                    eprintln!("[clipboard-monitor] failed to ingest clipboard content: {}", e);
                }
            }
        }

        CallbackResult::Next
    }

    fn on_clipboard_error(&mut self, error: std::io::Error) -> CallbackResult {
        eprintln!("[clipboard-monitor] error: {}", error);
        CallbackResult::Next
    }
}

pub fn spawn_clipboard_monitor<R: Runtime>(app: AppHandle<R>) {
    let handler = Monitor {
        app,
        paused: false,
        last_toast_seq: 0,
        skipped_signature: None,
    };

    std::thread::spawn(move || {
        if let Err(e) = Master::new(handler).and_then(|mut master| master.run()) {
            eprintln!("[clipboard-monitor] stopped: {}", e);
        }
    });
}

#[cfg(test)]
mod capture_exclusion_tests {
    use super::read_permitted;

    #[test]
    fn excluded_content_never_reaches_reader_or_persistence() {
        let mut skipped = None;
        let result: Option<()> = read_permitted(true, &mut skipped, || Some("private-image".into()), || {
            panic!("excluded content must not be read or persisted")
        });
        assert_eq!(result, None);
        assert_eq!(skipped, Some(Some("private-image".into())));
    }

    #[test]
    fn skipped_content_is_not_recaptured_after_switching_app_or_removing_rule() {
        let mut skipped = Some(Some("private-text".into()));
        let result: Option<()> = read_permitted(false, &mut skipped, || Some("private-text".into()), || {
            panic!("unchanged skipped content must stay excluded")
        });
        assert_eq!(result, None);
        assert_eq!(read_permitted(false, &mut skipped, || None, || Some("unreadable")), None);
        assert_eq!(read_permitted(false, &mut skipped, || Some("new-copy".into()), || Some("allowed")), Some("allowed"));
        assert_eq!(skipped, None);
    }

    #[test]
    fn allowed_capture_without_skipped_content_uses_existing_reader() {
        let mut skipped = None;
        assert_eq!(read_permitted(false, &mut skipped, || panic!("no extra peek needed"), || Some("allowed")), Some("allowed"));
    }

    #[test]
    fn unreadable_excluded_clipboard_is_not_captured_after_source_changes() {
        let mut skipped = None;
        assert_eq!(read_permitted(true, &mut skipped, || None, || Some("must not read")), None);
        assert_eq!(read_permitted(false, &mut skipped, || Some("private".into()), || Some("must not read")), None);
        assert_eq!(read_permitted(false, &mut skipped, || Some("private".into()), || Some("must not read")), None);
        assert_eq!(read_permitted(false, &mut skipped, || Some("new".into()), || Some("allowed")), Some("allowed"));
    }
}
