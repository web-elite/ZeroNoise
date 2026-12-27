//! Hotkey labels ("Ctrl+Alt+1"), in-app matching, and OS-global
//! registration on Windows/macOS via `global-hotkey`. On other platforms
//! hotkeys work while the ZeroNoise window is focused (labelled in UI).

use eframe::egui;

/// Build a label from egui input while the user is assigning a hotkey.
/// Returns `None` until a non-modifier key is pressed.
pub fn capture_label(ctx: &egui::Context) -> Option<String> {
    ctx.input(|input| {
        for event in &input.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            {
                if matches!(key, egui::Key::Escape) {
                    return Some(String::new()); // empty = cancel
                }
                let mut parts = Vec::new();
                if modifiers.ctrl {
                    parts.push("Ctrl".to_string());
                }
                if modifiers.alt {
                    parts.push("Alt".to_string());
                }
                if modifiers.shift {
                    parts.push("Shift".to_string());
                }
                if modifiers.mac_cmd {
                    parts.push("Cmd".to_string());
                }
                parts.push(format!("{key:?}").replace("Num", ""));
                return Some(parts.join("+"));
            }
        }
        None
    })
}

/// True when this frame contains the key press described by `label`.
pub fn pressed(ctx: &egui::Context, label: &str) -> bool {
    let Some((want_mods, want_key)) = parse_label(label) else {
        return false;
    };
    ctx.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
                if format!("{key:?}").replace("Num", "") == want_key
                    && modifiers.ctrl == want_mods.0
                    && modifiers.alt == want_mods.1
                    && modifiers.shift == want_mods.2)
        })
    })
}

fn parse_label(label: &str) -> Option<((bool, bool, bool), String)> {
    let mut mods = (false, false, false);
    let mut key = None;
    for part in label.split('+') {
        match part {
            "Ctrl" => mods.0 = true,
            "Alt" => mods.1 = true,
            "Shift" => mods.2 = true,
            "Cmd" => mods.0 = true,
            other => key = Some(other.to_string()),
        }
    }
    key.map(|k| (mods, k))
}

/// OS-global hotkeys (Windows/macOS). Registration failures (combo taken by
/// another app) are reported per sound instead of failing the whole set.
#[cfg(any(windows, target_os = "macos"))]
pub struct GlobalHotkeys {
    manager: global_hotkey::GlobalHotKeyManager,
    registered: Vec<(global_hotkey::hotkey::HotKey, u64)>,
}

#[cfg(any(windows, target_os = "macos"))]
impl GlobalHotkeys {
    pub fn new() -> Option<Self> {
        global_hotkey::GlobalHotKeyManager::new()
            .ok()
            .map(|manager| Self {
                manager,
                registered: Vec::new(),
            })
    }

    /// Re-register the full set; returns labels that could not be registered.
    pub fn sync(&mut self, bindings: &[(u64, String)]) -> Vec<String> {
        use global_hotkey::hotkey::{HotKey, Modifiers};
        for (hotkey, _) in self.registered.drain(..) {
            let _ = self.manager.unregister(hotkey);
        }
        let mut failed = Vec::new();
        for (sound_id, label) in bindings {
            let Some((mods, key)) = parse_label(label) else {
                failed.push(label.clone());
                continue;
            };
            let Some(code) = code_for(&key) else {
                failed.push(label.clone());
                continue;
            };
            let mut modifiers = Modifiers::empty();
            if mods.0 {
                modifiers |= Modifiers::CONTROL;
            }
            if mods.1 {
                modifiers |= Modifiers::ALT;
            }
            if mods.2 {
                modifiers |= Modifiers::SHIFT;
            }
            let hotkey = HotKey::new(
                if modifiers.is_empty() {
                    None
                } else {
                    Some(modifiers)
                },
                code,
            );
            match self.manager.register(hotkey) {
                Ok(()) => self.registered.push((hotkey, *sound_id)),
                Err(_) => failed.push(label.clone()),
            }
        }
        failed
    }

    /// Drain pending global presses, returning sound ids to toggle.
    pub fn poll(&self) -> Vec<u64> {
        let mut pressed_ids = Vec::new();
        while let Ok(event) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == global_hotkey::HotKeyState::Pressed {
                if let Some((_, sound_id)) = self
                    .registered
                    .iter()
                    .find(|(hotkey, _)| hotkey.id() == event.id)
                {
                    pressed_ids.push(*sound_id);
                }
            }
        }
        pressed_ids
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn code_for(key: &str) -> Option<global_hotkey::hotkey::Code> {
    use global_hotkey::hotkey::Code;
    Some(match key {
        "0" => Code::Digit0,
        "1" => Code::Digit1,
        "2" => Code::Digit2,
        "3" => Code::Digit3,
        "4" => Code::Digit4,
        "5" => Code::Digit5,
        "6" => Code::Digit6,
        "7" => Code::Digit7,
        "8" => Code::Digit8,
        "9" => Code::Digit9,
        "A" => Code::KeyA,
        "B" => Code::KeyB,
        "C" => Code::KeyC,
        "D" => Code::KeyD,
        "E" => Code::KeyE,
        "F" => Code::KeyF,
        "G" => Code::KeyG,
        "H" => Code::KeyH,
        "I" => Code::KeyI,
        "J" => Code::KeyJ,
        "K" => Code::KeyK,
        "L" => Code::KeyL,
        "M" => Code::KeyM,
        "N" => Code::KeyN,
        "O" => Code::KeyO,
        "P" => Code::KeyP,
        "Q" => Code::KeyQ,
        "R" => Code::KeyR,
        "S" => Code::KeyS,
        "T" => Code::KeyT,
        "U" => Code::KeyU,
        "V" => Code::KeyV,
        "W" => Code::KeyW,
        "X" => Code::KeyX,
        "Y" => Code::KeyY,
        "Z" => Code::KeyZ,
        "F1" => Code::F1,
        "F2" => Code::F2,
        "F3" => Code::F3,
        "F4" => Code::F4,
        "F5" => Code::F5,
        "F6" => Code::F6,
        "F7" => Code::F7,
        "F8" => Code::F8,
        "F9" => Code::F9,
        "F10" => Code::F10,
        "F11" => Code::F11,
        "F12" => Code::F12,
        "Space" => Code::Space,
        _ => return None,
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct GlobalHotkeys;

#[cfg(not(any(windows, target_os = "macos")))]
impl GlobalHotkeys {
    pub fn new() -> Option<Self> {
        None
    }
    pub fn sync(&mut self, _bindings: &[(u64, String)]) -> Vec<String> {
        Vec::new()
    }
    pub fn poll(&self) -> Vec<u64> {
        Vec::new()
    }
}

/// Whether OS-global hotkeys are available on this platform.
pub const GLOBAL_SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));
