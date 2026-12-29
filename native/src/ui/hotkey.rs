//! The OS registration lives on the GPUI event loop, never on the Matrix thread.
use super::*;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{CMD_OR_CTRL, Code, HotKey, Modifiers},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
pub(super) const NAME: &str = "⌘ ⇧ S";
#[cfg(target_os = "windows")]
pub(super) const NAME: &str = "Ctrl + Shift + S";

fn accelerator() -> HotKey {
    HotKey::new(Some(CMD_OR_CTRL | Modifiers::SHIFT), Code::KeyS)
}

#[derive(Default)]
pub(super) struct Shortcut {
    manager: Option<GlobalHotKeyManager>,
    registered: Option<Instant>,
    last_press: Option<Instant>,
}

impl Shortcut {
    pub(super) fn listen(window: &Window, cx: &mut Context<Desktop>) {
        if cfg!(test) {
            return;
        }
        let (notify, events) = async_channel::bounded(4);
        let key = accelerator().id();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.id == key && event.state == HotKeyState::Pressed {
                let _ = notify.try_send(Instant::now());
            }
        }));
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(time) = events.recv().await {
                if view
                    .update_in(cx, |this, w, cx| {
                        if this.hotkey.accept(time) {
                            toggle(w, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.on_app_quit(|this, _| {
            let _ = this.hotkey.enable(false);
            std::future::ready(())
        })
        .detach();
    }

    pub(super) fn enabled(&self) -> bool {
        self.registered.is_some()
    }

    pub(super) fn enable(&mut self, enabled: bool) -> Result<(), &'static str> {
        // A test process must never claim a shortcut on the host desktop.
        if cfg!(test) {
            self.registered = enabled.then(Instant::now);
            self.last_press = None;
            return Ok(());
        }
        if enabled == self.enabled() {
            return Ok(());
        }
        if enabled {
            if self.manager.is_none() {
                self.manager =
                    Some(GlobalHotKeyManager::new().map_err(|_| "系统快捷键服务不可用")?);
            }
            self.manager
                .as_ref()
                .unwrap()
                .register(accelerator())
                .map_err(|_| "无法注册快捷键，请检查是否已被其他应用占用。")?;
            self.registered = Some(Instant::now());
        } else if let Some(manager) = self.manager.as_ref() {
            manager
                .unregister(accelerator())
                .map_err(|_| "系统未能释放快捷键，请重试。")?;
            self.registered = None;
        }
        self.last_press = None;
        Ok(())
    }

    fn accept(&mut self, time: Instant) -> bool {
        if self.registered.is_none_or(|start| time < start) {
            return false;
        }
        self.last_press
            .replace(time)
            .is_none_or(|last| time.saturating_duration_since(last) >= Duration::from_millis(250))
    }
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        let _ = self.enable(false);
    }
}

#[cfg(target_os = "macos")]
fn toggle(window: &mut Window, cx: &mut App) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI lends the live NSView for this handle on the main thread.
    // Retain its NSWindow for the duration of the visibility transition.
    let view = unsafe { raw.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    let Some(native) = view.window() else { return };
    if native.isVisible() && native.isKeyWindow() && !native.isMiniaturized() {
        cx.hide();
    } else {
        cx.activate(true);
        if native.isMiniaturized() {
            native.deminiaturize(None);
        }
        window.activate_window();
    }
}

#[cfg(target_os = "windows")]
fn toggle(window: &mut Window, _: &mut App) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOW,
        SetForegroundWindow, ShowWindow,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let hwnd = raw.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // SAFETY: the HWND is borrowed from the current window on its UI thread.
    // GPUI's Windows App::hide is a no-op. Only change this window's visibility.
    unsafe {
        let minimized = IsIconic(hwnd) != 0;
        if !minimized && IsWindowVisible(hwnd) != 0 && GetForegroundWindow() == hwnd {
            ShowWindow(hwnd, SW_HIDE);
        } else {
            ShowWindow(hwnd, if minimized { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CMD_OR_CTRL, Code, Duration, Instant, Modifiers, Shortcut, accelerator};

    #[test]
    fn shortcut_uses_the_platform_accelerator_and_rejects_old_and_repeated_presses() {
        let key = accelerator();
        assert_eq!(key.key, Code::KeyS);
        assert_eq!(key.mods, CMD_OR_CTRL | Modifiers::SHIFT);
        let now = Instant::now();
        let mut binding = Shortcut::default();
        assert!(!binding.accept(now));
        binding.registered = Some(now);
        assert!(!binding.accept(now - Duration::from_secs(1)));
        assert!(binding.accept(now));
        assert!(!binding.accept(now + Duration::from_millis(100)));
        assert!(binding.accept(now + Duration::from_millis(350)));
    }
}
