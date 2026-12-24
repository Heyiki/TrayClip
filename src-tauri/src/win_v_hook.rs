use std::{io, ptr::null_mut, sync::mpsc, thread};
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, KEYEVENTF_KEYUP, VK_CONTROL, VK_LSHIFT, VK_LWIN,
            VK_MENU, VK_RMENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        WindowsAndMessaging::{
            CallNextHookEx, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
            UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE,
            WH_KEYBOARD_LL, WM_APP, WM_QUIT,
        },
    },
};

pub struct Hook {
    thread_id: u32,
    worker: Option<thread::JoinHandle<()>>,
}

impl Hook {
    pub fn start(app: tauri::AppHandle) -> io::Result<Self> {
        Self::install(move || {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::show_main_window(&handle));
        })
    }

    fn install(on_win_v: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (ready, installed) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("win-v".into())
            .spawn(move || unsafe {
                // Create the message queue before publishing the thread ID to Drop.
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), null_mut(), 0);
                if hook.is_null() {
                    let _ = ready.send(Err(io::Error::last_os_error()));
                    return;
                }
                if ready.send(Ok(GetCurrentThreadId())).is_ok() {
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == WM_APP {
                            on_win_v();
                        }
                    }
                }
                UnhookWindowsHookEx(hook);
            })?;
        let thread_id = installed.recv().map_err(io::Error::other)??;
        Ok(Self {
            thread_id,
            worker: Some(worker),
        })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if !worker.is_finished()
                && unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) } != 0
            {
                let _ = worker.join();
            }
        }
    }
}

fn down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key.into()) < 0 }
}

pub fn win_down() -> bool {
    down(VK_LWIN) || down(VK_RWIN)
}

// One pending activation per physical Win press. Never retain V state across
// Win releases: V-up can be filtered by another hook or an input method.
#[derive(Default)]
struct Chord {
    left: bool,
    right: bool,
    pending: bool,
    win_time: u32,
    modifiers: u8,
}

#[derive(Debug, PartialEq)]
enum Action {
    Pass,
    Mask,
    Consume,
    Show,
}

impl Chord {
    fn event(&mut self, key: u16, up: bool, extra: bool) -> Action {
        match key {
            VK_LWIN => self.left = !up,
            VK_RWIN => self.right = !up,
            VK_V if self.left || self.right => {
                if self.pending {
                    return Action::Consume;
                }
                if !up && !extra {
                    self.pending = true;
                    return Action::Mask;
                }
                return Action::Pass;
            }
            _ => return Action::Pass,
        }
        if !self.left && !self.right && std::mem::take(&mut self.pending) {
            return Action::Show;
        }
        Action::Pass
    }
}

thread_local! {
    static CHORD: std::cell::RefCell<Chord> = std::cell::RefCell::default();
}

fn mask_start_menu() {
    const MASK: u16 = 0xE8; // unassigned virtual key
    let inputs = [
        crate::commands::make_key_input(MASK, 0),
        crate::commands::make_key_input(MASK, KEYEVENTF_KEYUP),
    ];
    unsafe { SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

fn process(
    event: &KBDLLHOOKSTRUCT,
    pressed: impl Fn(u16) -> bool,
    mask: impl FnOnce(),
    show: impl FnOnce(),
) -> bool {
    if event.flags & LLKHF_INJECTED != 0 {
        return false;
    }
    let key = event.vkCode as u16;
    if !matches!(key, VK_V | VK_LWIN | VK_RWIN | VK_LSHIFT..=VK_RMENU) {
        return false;
    }
    let up = event.flags & LLKHF_UP != 0;
    let action = CHORD.with(|state| {
        let mut chord = state.borrow_mut();
        // Left/right Shift, Ctrl and Alt occupy six consecutive virtual keys.
        if (VK_LSHIFT..=VK_RMENU).contains(&key) {
            let bit = 1 << (key - VK_LSHIFT);
            if up {
                chord.modifiers &= !bit;
            } else {
                chord.modifiers |= bit;
            }
            return Action::Pass;
        }
        if !up && matches!(key, VK_LWIN | VK_RWIN) {
            chord.win_time = event.time;
        }
        let mut extra = false;
        if key == VK_V && !up && (chord.left || chord.right) {
            // Elevated foreground apps can make every async query return zero.
            // Trust recent physical Win-downs, but expire an unconfirmed hold
            // after a missed release (e.g. a desktop switch).
            const UNCONFIRMED_HOLD_MS: u32 = 3000;
            let confirmed = pressed(VK_LWIN) || pressed(VK_RWIN);
            if !confirmed && event.time.wrapping_sub(chord.win_time) > UNCONFIRMED_HOLD_MS {
                *chord = Chord::default();
                return Action::Pass;
            }
            extra = (!confirmed && chord.modifiers != 0)
                || pressed(VK_CONTROL)
                || pressed(VK_MENU)
                || pressed(VK_SHIFT)
                || pressed(VK_V);
        }
        chord.event(key, up, extra)
    });
    match action {
        Action::Pass => false,
        Action::Consume => true,
        Action::Mask => {
            mask();
            true
        }
        Action::Show => {
            // Deliver the real Win-up before the hook thread processes WM_APP.
            // Focus stays put throughout the chord, including the menu mask.
            show();
            false
        }
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: usize, lp: isize) -> isize {
    if code == 0
        && process(
            unsafe { &*(lp as *const KBDLLHOOKSTRUCT) },
            down,
            mask_start_menu,
            || unsafe {
                PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0);
            },
        )
    {
        return 1;
    }
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows desktop; briefly installs the real Win+V hook"]
    fn native_hook_restarts_and_dispatches() {
        for _ in 0..2 {
            let (tx, rx) = mpsc::channel();
            let hook = Hook::install(move || {
                let _ = tx.send(());
            })
            .unwrap();
            assert_ne!(
                unsafe { PostThreadMessageW(hook.thread_id, WM_APP, 0, 0) },
                0
            );
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
            drop(hook);
            assert!(matches!(
                rx.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ));
        }
    }

    #[test]
    fn unreadable_async_state_uses_hook_events_and_keeps_other_shortcuts() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LCONTROL;
        let mut shows = 0;
        let mut send = |key: u16, flags, time| {
            let event = KBDLLHOOKSTRUCT {
                vkCode: key.into(),
                flags,
                time,
                ..Default::default()
            };
            process(&event, |_| false, || {}, || shows += 1)
        };
        for win in [VK_LWIN, VK_RWIN] {
            assert!(!send(win, 0, 10));
            assert!(send(VK_V, 0, 60));
            assert!(send(VK_V, LLKHF_UP, 80));
            assert!(!send(win, LLKHF_UP, 100));
            assert!(!send(VK_V, 0, 110));
            assert!(!send(VK_V, LLKHF_UP, 120));
        }
        for modifier in [VK_LCONTROL, VK_RMENU, VK_LSHIFT] {
            assert!(!send(modifier, 0, 130));
            assert!(!send(VK_LWIN, 0, 140));
            assert!(!send(VK_V, 0, 150));
            assert!(!send(VK_V, LLKHF_UP, 160));
            assert!(!send(VK_LWIN, LLKHF_UP, 170));
            assert!(!send(modifier, LLKHF_UP, 180));
        }
        assert!(!send(VK_LWIN, 0, 200));
        assert!(!send(VK_V, 0, 10_200)); // stale Win after a missed release
        assert_eq!(shows, 2);
    }

    #[test]
    fn repeated_escape_and_reopen_never_consume_plain_v_or_win() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
        let mut masks = 0;
        let mut shows = 0;
        let mut held = None;
        let mut send = |key: u16, flags: u32| {
            let event = KBDLLHOOKSTRUCT {
                vkCode: key.into(),
                flags,
                ..Default::default()
            };
            let consumed = process(&event, |vk| held == Some(vk), || masks += 1, || shows += 1);
            if matches!(key, VK_LWIN | VK_RWIN) {
                held = (flags == 0).then_some(key);
            }
            consumed
        };
        for i in 0..100 {
            let win = if i % 2 == 0 { VK_LWIN } else { VK_RWIN };
            assert!(!send(win, 0));
            assert!(send(VK_V, 0));
            assert!(send(VK_V, 0)); // auto-repeat
            if i % 3 == 0 {
                assert!(send(VK_V, LLKHF_UP));
            }
            assert!(!send(win, LLKHF_UP));
            if i % 3 == 1 {
                assert!(!send(VK_V, LLKHF_UP));
            }
            // Every third iteration loses V-up entirely.
            assert!(!send(VK_ESCAPE, 0));
            assert!(!send(VK_ESCAPE, LLKHF_UP));
            if i % 2 == 0 {
                assert!(!send(VK_V, 0));
                assert!(!send(VK_V, LLKHF_UP));
            }
        }
        assert_eq!((masks, shows), (100, 100));
    }

    #[test]
    fn standalone_win_and_extra_modifiers_pass() {
        let mut chord = Chord::default();
        assert_eq!(chord.event(VK_LWIN, false, false), Action::Pass);
        assert_eq!(chord.event(VK_LWIN, true, false), Action::Pass);
        assert_eq!(chord.event(VK_RWIN, false, false), Action::Pass);
        assert_eq!(chord.event(VK_V, false, true), Action::Pass);
        assert_eq!(chord.event(VK_V, true, true), Action::Pass);
        assert_eq!(chord.event(VK_RWIN, true, false), Action::Pass);
    }

    #[test]
    fn both_win_keys_must_be_released_before_showing() {
        let mut chord = Chord::default();
        assert_eq!(chord.event(VK_LWIN, false, false), Action::Pass);
        assert_eq!(chord.event(VK_RWIN, false, false), Action::Pass);
        assert_eq!(chord.event(VK_V, false, false), Action::Mask);
        assert_eq!(chord.event(VK_LWIN, true, false), Action::Pass);
        assert_eq!(chord.event(VK_RWIN, true, false), Action::Show);
        assert_eq!(chord.event(VK_V, false, false), Action::Pass);
    }
}
