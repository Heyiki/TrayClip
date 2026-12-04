use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "url-toast";

#[derive(Clone, serde::Serialize)]
pub struct ToastPayload {
    url: String,
    revision: u64,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Absent,
    Creating(u64),
    Ready(u64),
    Closing(u64),
}

#[derive(Debug, PartialEq)]
enum Action {
    None,
    Create(u64),
    Update(u64),
}

#[derive(Default)]
struct Lifecycle {
    phase: Phase,
    generation: u64,
    revision: u64,
    latest: Option<ToastPayload>,
}

impl Lifecycle {
    fn request(&mut self, url: &str) -> Action {
        self.revision += 1;
        self.latest = Some(ToastPayload { url: url.into(), revision: self.revision });
        match self.phase {
            Phase::Absent => {
                self.generation += 1;
                self.phase = Phase::Creating(self.generation);
                Action::Create(self.generation)
            }
            Phase::Ready(generation) => Action::Update(generation),
            _ => Action::None,
        }
    }

    fn ready(&mut self, generation: u64) -> Option<ToastPayload> {
        if self.phase != Phase::Creating(generation) { return None; }
        self.phase = Phase::Ready(generation);
        self.latest.clone()
    }

    fn close(&mut self, generation: u64) -> bool {
        if self.phase != Phase::Creating(generation) && self.phase != Phase::Ready(generation) {
            return false;
        }
        self.phase = Phase::Closing(generation);
        self.latest = None;
        true
    }

    fn destroyed(&mut self, generation: u64) -> Action {
        if generation != self.generation || self.phase == Phase::Absent { return Action::None; }
        let pending = if self.phase == Phase::Closing(generation) { self.latest.take() } else { None };
        self.phase = Phase::Absent;
        self.latest = None;
        if let Some(payload) = pending {
            // Preserve the request revision while assigning a new window generation.
            self.generation += 1;
            self.phase = Phase::Creating(self.generation);
            self.latest = Some(payload);
            Action::Create(self.generation)
        } else {
            Action::None
        }
    }

    fn failed(&mut self, generation: u64) {
        if self.generation == generation {
            self.phase = Phase::Absent;
            self.latest = None;
        }
    }

    fn close_failed(&mut self, generation: u64) {
        if self.phase == Phase::Closing(generation) {
            self.phase = Phase::Ready(generation);
        }
    }
}

#[derive(Default)]
pub struct ToastState {
    lifecycle: Mutex<Lifecycle>,
    startup_timeout: Mutex<Option<(u64, tauri::async_runtime::JoinHandle<()>)>>,
}

impl ToastState {
    fn cancel_startup(&self, generation: u64) {
        let mut timeout = self.startup_timeout.lock();
        if timeout.as_ref().is_some_and(|(current, _)| *current == generation) {
            if let Some((_, task)) = timeout.take() { task.abort(); }
        }
    }
}

pub fn show<R: Runtime>(app: &AppHandle<R>, url: &str) {
    let action = app.state::<ToastState>().lifecycle.lock().request(url);
    dispatch(app, action);
}

fn position<R: Runtime>(window: &WebviewWindow<R>) {
    crate::placement::place(window, "follow_mouse", (220.0, 44.0), (16.0, -50.0));
}

fn dispatch<R: Runtime>(app: &AppHandle<R>, action: Action) {
    match action {
        Action::Create(generation) => {
            let app = app.clone();
            // WebView2 construction must not block a synchronous command or UI event handler.
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(error) = create(&app, generation) {
                    app.state::<ToastState>().lifecycle.lock().failed(generation);
                    eprintln!("[url-toast] create failed: {error}");
                }
            });
        }
        Action::Update(generation) => {
            let handle = app.clone();
            if let Err(error) = app.run_on_main_thread(move || {
                let payload = {
                    let state = handle.state::<ToastState>();
                    let state = state.lifecycle.lock();
                    if state.phase != Phase::Ready(generation) { return; }
                    state.latest.clone()
                };
                if let (Some(window), Some(payload)) = (handle.get_webview_window(LABEL), payload) {
                    position(&window);
                    let _ = window.emit("url-toast://show", payload);
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }) {
                eprintln!("[url-toast] update failed: {error}");
            }
        }
        Action::None => {}
    }
}

fn dismiss<R: Runtime>(app: &AppHandle<R>, generation: u64) {
    let state = app.state::<ToastState>();
    if !state.lifecycle.lock().close(generation) { return; }
    state.cancel_startup(generation);
    if let Some(window) = app.get_webview_window(LABEL) {
        if let Err(error) = window.destroy() {
            state.lifecycle.lock().close_failed(generation);
            eprintln!("[url-toast] destroy failed: {error}");
        }
    }
}

fn create<R: Runtime>(app: &AppHandle<R>, generation: u64) -> tauri::Result<()> {
    let mut config = app.config().app.windows.iter().find(|config| config.label == LABEL)
        .expect("url-toast window template is required").clone();
    config.url = tauri::WebviewUrl::App(format!("index.html?toastGeneration={generation}").into());
    let window = WebviewWindowBuilder::from_config(app, &config)?.build()?;
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            dismiss(&handle, generation);
        }
        WindowEvent::Focused(false) => {
            if handle.get_webview_window(LABEL).is_some_and(|window| window.is_visible().unwrap_or(false)) {
                dismiss(&handle, generation);
            }
        }
        WindowEvent::Destroyed => {
            let state = handle.state::<ToastState>();
            state.cancel_startup(generation);
            let action = state.lifecycle.lock().destroyed(generation);
            dispatch(&handle, action);
        }
        _ => {}
    });
    let state = app.state::<ToastState>();
    let lifecycle = state.lifecycle.lock();
    if lifecycle.phase == Phase::Creating(generation) {
        let handle = app.clone();
        let task = tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            let creating = handle.state::<ToastState>().lifecycle.lock().phase == Phase::Creating(generation);
            if creating {
                eprintln!("[url-toast] frontend initialization timed out");
                dismiss(&handle, generation);
            }
        });
        if let Some((_, previous)) = state.startup_timeout.lock().replace((generation, task)) {
            previous.abort();
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn url_toast_ready(
    app: AppHandle,
    window: WebviewWindow,
    generation: u64,
) -> Result<ToastPayload, String> {
    if window.label() != LABEL { return Err("only the URL toast can initialize itself".into()); }
    let state = app.state::<ToastState>();
    let payload = state.lifecycle.lock().ready(generation)
        .ok_or("URL toast is no longer active")?;
    state.cancel_startup(generation);
    position(&window);
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_requests_until_frontend_is_ready() {
        let mut state = Lifecycle::default();
        assert_eq!(state.request("https://example.com/first"), Action::Create(1));
        assert_eq!(state.request("https://example.com/latest"), Action::None);
        let payload = state.ready(1).unwrap();
        assert_eq!(payload.url, "https://example.com/latest");
        assert_eq!(payload.revision, 2);
        assert_eq!(state.request("https://example.com/visible"), Action::Update(1));
    }

    #[test]
    fn closing_discards_old_link_but_preserves_a_new_request() {
        let mut state = Lifecycle::default();
        state.request("https://example.com/old");
        state.ready(1);
        assert!(state.close(1));
        assert_eq!(state.request("https://example.com/new"), Action::None);
        assert_eq!(state.destroyed(1), Action::Create(2));
        assert_eq!(state.ready(2).unwrap().url, "https://example.com/new");
    }

    #[test]
    fn dismissing_without_another_request_leaves_no_window_or_payload() {
        let mut state = Lifecycle::default();
        state.request("https://example.com");
        state.ready(1);
        assert!(state.close(1));
        assert!(!state.close(1));
        assert_eq!(state.destroyed(1), Action::None);
        assert!(state.latest.is_none());
        assert_eq!(state.request("https://example.com/again"), Action::Create(2));
    }

    #[test]
    fn stale_callbacks_cannot_close_or_initialize_a_new_instance() {
        let mut state = Lifecycle::default();
        state.request("https://example.com/old");
        state.close(1);
        state.destroyed(1);
        state.request("https://example.com/new");
        assert!(!state.close(1));
        assert!(state.ready(1).is_none());
        assert_eq!(state.destroyed(1), Action::None);
        state.failed(1);
        assert_eq!(state.ready(2).unwrap().url, "https://example.com/new");
    }

    #[test]
    fn creation_failure_does_not_leave_a_permanent_creating_state() {
        let mut state = Lifecycle::default();
        state.request("https://example.com/failed");
        state.failed(1);
        assert!(state.latest.is_none());
        assert_eq!(state.request("https://example.com/retry"), Action::Create(2));
    }

    #[test]
    fn failed_close_allows_the_existing_window_to_receive_new_requests() {
        let mut state = Lifecycle::default();
        state.request("https://example.com/old");
        state.ready(1);
        state.close(1);
        state.close_failed(1);
        assert_eq!(state.request("https://example.com/new"), Action::Update(1));
        assert_eq!(state.latest.as_ref().unwrap().url, "https://example.com/new");
        assert!(state.close(1));
        assert_eq!(state.destroyed(1), Action::None);
    }
}
