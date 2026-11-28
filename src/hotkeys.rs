use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, RwLock};

use crossbeam_channel::Sender;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::audio::engine::EngineCommand;
use crate::config::{Config, Pad};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    PlayPad(u64),
    Stop,
    ToggleMode,
}

pub fn parse(s: &str) -> Option<HotKey> {
    HotKey::from_str(s).ok()
}

/// Canonical form stored in config, e.g. "control+Digit1".
pub fn to_config_string(hk: HotKey) -> String {
    hk.into_string()
}

/// Human-readable form, e.g. "Ctrl+1", "Ctrl+Shift+F9", "Num 5".
pub fn label(hk: HotKey) -> String {
    let mut out = String::new();
    for (m, name) in [
        (Modifiers::CONTROL, "Ctrl+"),
        (Modifiers::SHIFT, "Shift+"),
        (Modifiers::ALT, "Alt+"),
        (Modifiers::META, "Win+"),
    ] {
        if hk.mods.contains(m) {
            out.push_str(name);
        }
    }
    out.push_str(&key_label(hk.key));
    out
}

fn key_label(code: Code) -> String {
    let name = code.to_string();
    let special = match code {
        Code::NumpadAdd => Some("Num +"),
        Code::NumpadSubtract => Some("Num -"),
        Code::NumpadMultiply => Some("Num *"),
        Code::NumpadDivide => Some("Num /"),
        Code::NumpadDecimal => Some("Num ."),
        Code::NumpadEnter => Some("Num Enter"),
        Code::ArrowUp => Some("Up"),
        Code::ArrowDown => Some("Down"),
        Code::ArrowLeft => Some("Left"),
        Code::ArrowRight => Some("Right"),
        Code::Minus => Some("-"),
        Code::Equal => Some("="),
        Code::Comma => Some(","),
        Code::Period => Some("."),
        Code::Slash => Some("/"),
        Code::Backslash => Some("\\"),
        Code::Semicolon => Some(";"),
        Code::Quote => Some("'"),
        Code::Backquote => Some("`"),
        Code::BracketLeft => Some("["),
        Code::BracketRight => Some("]"),
        _ => None,
    };
    if let Some(s) = special {
        return s.to_string();
    }
    if let Some(rest) = name.strip_prefix("Numpad") {
        return format!("Num {rest}");
    }
    name.strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .unwrap_or(&name)
        .to_string()
}

/// The global shortcuts, live whichever group is selected.
fn global_slots(cfg: &Config) -> [(Option<&str>, HotkeyAction); 2] {
    [
        (cfg.stop_hotkey.as_deref(), HotkeyAction::Stop),
        (cfg.mode_hotkey.as_deref(), HotkeyAction::ToggleMode),
    ]
}

fn pad_slots<'a>(
    pads: impl Iterator<Item = &'a Pad>,
) -> impl Iterator<Item = (Option<&'a str>, HotkeyAction)> {
    pads.map(|p| (p.hotkey.as_deref(), HotkeyAction::PlayPad(p.id)))
}

fn parsed<'a>(
    slots: impl Iterator<Item = (Option<&'a str>, HotkeyAction)>,
) -> Vec<(HotKey, HotkeyAction)> {
    slots
        .filter_map(|(s, action)| Some((parse(s?)?, action)))
        .collect()
}

/// The live bindings: the selected group's pads plus Stop and the Go Live switch. Unset or
/// unparsable entries are skipped.
pub fn bindings(cfg: &Config) -> Vec<(HotKey, HotkeyAction)> {
    parsed(pad_slots(cfg.pads().iter()).chain(global_slots(cfg)))
}

/// The action other than `for_action` that already uses `candidate`, if any. A pad only clashes
/// with its own group and the global shortcuts; Stop and Go Live clash with pads in every group.
pub fn find_conflict(
    cfg: &Config,
    candidate: HotKey,
    for_action: HotkeyAction,
) -> Option<HotkeyAction> {
    let rivals = match for_action {
        HotkeyAction::PlayPad(id) => {
            let group = cfg.group_of(id).unwrap_or(cfg.selected_group);
            let pads = cfg.groups.get(group).map(|g| g.pads.as_slice());
            parsed(pad_slots(pads.unwrap_or_default().iter()).chain(global_slots(cfg)))
        }
        HotkeyAction::Stop | HotkeyAction::ToggleMode => {
            parsed(pad_slots(cfg.all_pads()).chain(global_slots(cfg)))
        }
    };
    rivals
        .into_iter()
        .find(|(hk, action)| {
            *action != for_action && hk.mods == candidate.mods && hk.key == candidate.key
        })
        .map(|(_, action)| action)
}

pub fn conflict_message(cfg: &Config, hk: HotKey, other: HotkeyAction) -> String {
    let owner = match other {
        HotkeyAction::PlayPad(id) => {
            let name = cfg
                .pad(id)
                .map(|p| p.name.as_str())
                .unwrap_or("another sound");
            match cfg.group_of(id).filter(|g| *g != cfg.selected_group) {
                Some(g) => format!("“{name}” in {}", cfg.groups[g].name),
                None => format!("“{name}”"),
            }
        }
        HotkeyAction::Stop => "Stop".to_string(),
        HotkeyAction::ToggleMode => "the Go Live switch".to_string(),
    };
    format!("{} is already used by {owner}.", label(hk))
}

/// Typing keys (letters, top-row digits, punctuation, Space, Enter, Tab, Backspace) that would
/// stop working everywhere if bound on their own.
pub fn needs_modifier(hk: HotKey) -> bool {
    let typing = matches!(
        hk.key,
        Code::KeyA
            | Code::KeyB
            | Code::KeyC
            | Code::KeyD
            | Code::KeyE
            | Code::KeyF
            | Code::KeyG
            | Code::KeyH
            | Code::KeyI
            | Code::KeyJ
            | Code::KeyK
            | Code::KeyL
            | Code::KeyM
            | Code::KeyN
            | Code::KeyO
            | Code::KeyP
            | Code::KeyQ
            | Code::KeyR
            | Code::KeyS
            | Code::KeyT
            | Code::KeyU
            | Code::KeyV
            | Code::KeyW
            | Code::KeyX
            | Code::KeyY
            | Code::KeyZ
            | Code::Digit0
            | Code::Digit1
            | Code::Digit2
            | Code::Digit3
            | Code::Digit4
            | Code::Digit5
            | Code::Digit6
            | Code::Digit7
            | Code::Digit8
            | Code::Digit9
            | Code::Space
            | Code::Enter
            | Code::Tab
            | Code::Backspace
            | Code::Minus
            | Code::Equal
            | Code::Comma
            | Code::Period
            | Code::Slash
            | Code::Backslash
            | Code::Semicolon
            | Code::Quote
            | Code::Backquote
            | Code::BracketLeft
            | Code::BracketRight
    );
    typing
        && !hk
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
}

/// Whether `key` (as GPUI reported it) is currently held on the numeric keypad.
#[cfg(windows)]
pub fn numpad_held(key: &str) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    let vk = match key {
        "0" => VK_NUMPAD0,
        "1" => VK_NUMPAD1,
        "2" => VK_NUMPAD2,
        "3" => VK_NUMPAD3,
        "4" => VK_NUMPAD4,
        "5" => VK_NUMPAD5,
        "6" => VK_NUMPAD6,
        "7" => VK_NUMPAD7,
        "8" => VK_NUMPAD8,
        "9" => VK_NUMPAD9,
        "+" => VK_ADD,
        "-" => VK_SUBTRACT,
        "*" => VK_MULTIPLY,
        "/" => VK_DIVIDE,
        "." => VK_DECIMAL,
        _ => return false,
    };
    // SAFETY: GetAsyncKeyState only reads global keyboard state.
    (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
}

#[cfg(not(windows))]
pub fn numpad_held(_key: &str) -> bool {
    false
}

/// Keys GPUI never reports as a key press on Windows, by virtual-key code; the capture dialog
/// polls them instead.
const POLLED_KEYS: [(u16, Code); 7] = {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    [
        (VK_PAUSE, Code::Pause),
        (VK_SCROLL, Code::ScrollLock),
        (VK_SNAPSHOT, Code::PrintScreen),
        (VK_MEDIA_PLAY_PAUSE, Code::MediaPlayPause),
        (VK_MEDIA_STOP, Code::MediaStop),
        (VK_MEDIA_NEXT_TRACK, Code::MediaTrackNext),
        (VK_MEDIA_PREV_TRACK, Code::MediaTrackPrevious),
    ]
};

/// The shortcut key for a polled virtual-key code; None for every other key.
pub fn polled_code(vk: u16) -> Option<Code> {
    POLLED_KEYS.iter().find(|(v, _)| *v == vk).map(|(_, c)| *c)
}

/// The first polled key that is held down right now, if any.
#[cfg(windows)]
pub fn polled_key_down() -> Option<Code> {
    POLLED_KEYS
        .iter()
        .find(|(vk, _)| async_key_down(*vk))
        .map(|(_, c)| *c)
}

#[cfg(not(windows))]
pub fn polled_key_down() -> Option<Code> {
    None
}

/// Ctrl, Shift and Alt as held right now.
#[cfg(windows)]
pub fn held_modifiers() -> Modifiers {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_MENU, VK_SHIFT};
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, async_key_down(VK_CONTROL));
    mods.set(Modifiers::SHIFT, async_key_down(VK_SHIFT));
    mods.set(Modifiers::ALT, async_key_down(VK_MENU));
    mods
}

#[cfg(not(windows))]
pub fn held_modifiers() -> Modifiers {
    Modifiers::empty()
}

#[cfg(windows)]
fn async_key_down(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: GetAsyncKeyState only reads global keyboard state.
    (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
}

/// Map a key press reported by GPUI (`Keystroke::key`, any case) to a global hotkey; None for
/// keys Windows hotkeys can't use. `numpad` says whether the key came from the numeric keypad.
/// GPUI reports Shift+digit and Shift+punctuation as the shifted character with shift cleared
/// ("!" for Shift+1), so those are read back as Shift plus the US-layout key.
pub fn from_keystroke(key: &str, mods: Modifiers, numpad: bool) -> Option<HotKey> {
    let mods = mods & (Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT);
    let key = key.to_ascii_lowercase();
    let pad = match key.as_str() {
        "0" => Some(Code::Numpad0),
        "1" => Some(Code::Numpad1),
        "2" => Some(Code::Numpad2),
        "3" => Some(Code::Numpad3),
        "4" => Some(Code::Numpad4),
        "5" => Some(Code::Numpad5),
        "6" => Some(Code::Numpad6),
        "7" => Some(Code::Numpad7),
        "8" => Some(Code::Numpad8),
        "9" => Some(Code::Numpad9),
        "+" => Some(Code::NumpadAdd),
        "-" => Some(Code::NumpadSubtract),
        "*" => Some(Code::NumpadMultiply),
        "/" => Some(Code::NumpadDivide),
        "." => Some(Code::NumpadDecimal),
        _ => None,
    };
    if numpad && let Some(code) = pad {
        return Some(HotKey::new(Some(mods), code));
    }
    let shifted = match key.as_str() {
        "!" => Some(Code::Digit1),
        "@" => Some(Code::Digit2),
        "#" => Some(Code::Digit3),
        "$" => Some(Code::Digit4),
        "%" => Some(Code::Digit5),
        "^" => Some(Code::Digit6),
        "&" => Some(Code::Digit7),
        "*" => Some(Code::Digit8),
        "(" => Some(Code::Digit9),
        ")" => Some(Code::Digit0),
        "_" => Some(Code::Minus),
        "+" => Some(Code::Equal),
        "<" => Some(Code::Comma),
        ">" => Some(Code::Period),
        "?" => Some(Code::Slash),
        ":" => Some(Code::Semicolon),
        "\"" => Some(Code::Quote),
        "~" => Some(Code::Backquote),
        "{" => Some(Code::BracketLeft),
        "}" => Some(Code::BracketRight),
        "|" => Some(Code::Backslash),
        _ => None,
    };
    if let Some(code) = shifted {
        return Some(HotKey::new(Some(mods | Modifiers::SHIFT), code));
    }
    let code = match key.as_str() {
        "a" => Code::KeyA,
        "b" => Code::KeyB,
        "c" => Code::KeyC,
        "d" => Code::KeyD,
        "e" => Code::KeyE,
        "f" => Code::KeyF,
        "g" => Code::KeyG,
        "h" => Code::KeyH,
        "i" => Code::KeyI,
        "j" => Code::KeyJ,
        "k" => Code::KeyK,
        "l" => Code::KeyL,
        "m" => Code::KeyM,
        "n" => Code::KeyN,
        "o" => Code::KeyO,
        "p" => Code::KeyP,
        "q" => Code::KeyQ,
        "r" => Code::KeyR,
        "s" => Code::KeyS,
        "t" => Code::KeyT,
        "u" => Code::KeyU,
        "v" => Code::KeyV,
        "w" => Code::KeyW,
        "x" => Code::KeyX,
        "y" => Code::KeyY,
        "z" => Code::KeyZ,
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
        "f1" => Code::F1,
        "f2" => Code::F2,
        "f3" => Code::F3,
        "f4" => Code::F4,
        "f5" => Code::F5,
        "f6" => Code::F6,
        "f7" => Code::F7,
        "f8" => Code::F8,
        "f9" => Code::F9,
        "f10" => Code::F10,
        "f11" => Code::F11,
        "f12" => Code::F12,
        "f13" => Code::F13,
        "f14" => Code::F14,
        "f15" => Code::F15,
        "f16" => Code::F16,
        "f17" => Code::F17,
        "f18" => Code::F18,
        "f19" => Code::F19,
        "f20" => Code::F20,
        "f21" => Code::F21,
        "f22" => Code::F22,
        "f23" => Code::F23,
        "f24" => Code::F24,
        "up" => Code::ArrowUp,
        "down" => Code::ArrowDown,
        "left" => Code::ArrowLeft,
        "right" => Code::ArrowRight,
        "space" => Code::Space,
        "insert" => Code::Insert,
        "delete" => Code::Delete,
        "home" => Code::Home,
        "end" => Code::End,
        "pageup" => Code::PageUp,
        "pagedown" => Code::PageDown,
        "enter" => Code::Enter,
        "backspace" => Code::Backspace,
        "tab" => Code::Tab,
        "-" => Code::Minus,
        "=" => Code::Equal,
        "," => Code::Comma,
        "." => Code::Period,
        "/" => Code::Slash,
        "\\" => Code::Backslash,
        ";" => Code::Semicolon,
        "'" => Code::Quote,
        "`" => Code::Backquote,
        "[" => Code::BracketLeft,
        "]" => Code::BracketRight,
        _ => return None,
    };
    Some(HotKey::new(Some(mods), code))
}

/// Registers shortcuts with Windows and sends their actions straight to the engine, so they
/// work while the window is hidden. Must be created on the thread running the window's event loop.
pub struct HotkeyRegistry {
    manager: GlobalHotKeyManager,
    registered: Vec<HotKey>,
    actions: Arc<RwLock<HashMap<u32, HotkeyAction>>>,
}

impl HotkeyRegistry {
    pub fn new(engine_tx: Sender<EngineCommand>) -> Result<Self, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let actions: Arc<RwLock<HashMap<u32, HotkeyAction>>> = Arc::default();
        let lookup = actions.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            let action = lookup.read().ok().and_then(|m| m.get(&e.id).copied());
            let cmd = match action {
                Some(HotkeyAction::PlayPad(id)) => EngineCommand::PlayPad(id),
                Some(HotkeyAction::Stop) => EngineCommand::Stop,
                Some(HotkeyAction::ToggleMode) => EngineCommand::ToggleMode,
                None => return,
            };
            let _ = engine_tx.send(cmd);
        }));
        Ok(Self {
            manager,
            registered: Vec::new(),
            actions,
        })
    }

    /// Unregister all, then register `bindings(cfg)`. Returns failures as (action, user message).
    pub fn sync(&mut self, cfg: &Config) -> Vec<(HotkeyAction, String)> {
        self.suspend();
        let mut failures = Vec::new();
        let mut actions = HashMap::new();
        for (hk, action) in bindings(cfg) {
            match self.manager.register(hk) {
                Ok(()) => {
                    self.registered.push(hk);
                    actions.insert(hk.id(), action);
                }
                Err(global_hotkey::Error::AlreadyRegistered(_)) => {
                    failures.push((
                        action,
                        format!("{} is already used by another app.", label(hk)),
                    ));
                }
                Err(e) => failures.push((action, format!("Couldn't set {}: {e}", label(hk)))),
            }
        }
        if let Ok(mut m) = self.actions.write() {
            *m = actions;
        }
        failures
    }

    /// Unregister everything (while capturing a new shortcut, so existing ones reach the window).
    pub fn suspend(&mut self) {
        let _ = self.manager.unregister_all(&self.registered);
        self.registered.clear();
        if let Ok(mut m) = self.actions.write() {
            m.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn hk(mods: Option<Modifiers>, key: Code) -> HotKey {
        HotKey::new(mods, key)
    }

    fn cfg_with_pad(name: &str, hotkey: &str) -> Config {
        let mut cfg = Config::default();
        let id = cfg.add_pad(PathBuf::from(format!("{name}.wav")));
        cfg.pad_mut(id).unwrap().hotkey = Some(hotkey.to_string());
        cfg.pad_mut(id).unwrap().name = name.to_string();
        cfg
    }

    #[test]
    fn config_string_round_trip() {
        for k in [
            hk(Some(Modifiers::CONTROL), Code::Digit1),
            hk(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F9),
            hk(Some(Modifiers::ALT), Code::NumpadAdd),
            hk(None, Code::F13),
        ] {
            assert_eq!(parse(&to_config_string(k)), Some(k));
        }
    }

    #[test]
    fn parse_rejects_garbage() {
        assert_eq!(parse("ctrl++"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn labels() {
        assert_eq!(label(hk(Some(Modifiers::CONTROL), Code::Digit1)), "Ctrl+1");
        assert_eq!(
            label(hk(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F9)),
            "Ctrl+Shift+F9"
        );
        assert_eq!(label(hk(None, Code::Numpad5)), "Num 5");
        assert_eq!(label(hk(Some(Modifiers::ALT), Code::KeyA)), "Alt+A");
    }

    #[test]
    fn conflict_with_other_pad() {
        let cfg = cfg_with_pad("Airhorn", "control+Digit1");
        let ctrl1 = hk(Some(Modifiers::CONTROL), Code::Digit1);
        assert_eq!(
            find_conflict(&cfg, ctrl1, HotkeyAction::PlayPad(2)),
            Some(HotkeyAction::PlayPad(1))
        );
    }

    #[test]
    fn no_conflict_with_self() {
        let cfg = cfg_with_pad("Airhorn", "control+Digit1");
        let ctrl1 = hk(Some(Modifiers::CONTROL), Code::Digit1);
        assert_eq!(find_conflict(&cfg, ctrl1, HotkeyAction::PlayPad(1)), None);
    }

    #[test]
    fn conflict_with_stop_and_mode() {
        let mut cfg = Config {
            stop_hotkey: Some("control+Digit0".into()),
            mode_hotkey: Some("F9".into()),
            ..Config::default()
        };
        cfg.add_pad("a.wav".into());
        assert_eq!(
            find_conflict(
                &cfg,
                hk(Some(Modifiers::CONTROL), Code::Digit0),
                HotkeyAction::PlayPad(1)
            ),
            Some(HotkeyAction::Stop)
        );
        assert_eq!(
            find_conflict(&cfg, hk(None, Code::F9), HotkeyAction::PlayPad(1)),
            Some(HotkeyAction::ToggleMode)
        );
        assert_eq!(
            find_conflict(&cfg, hk(None, Code::F9), HotkeyAction::ToggleMode),
            None
        );
    }

    #[test]
    fn conflict_message_text() {
        let cfg = cfg_with_pad("Airhorn", "control+Digit1");
        assert_eq!(
            conflict_message(
                &cfg,
                hk(Some(Modifiers::CONTROL), Code::Digit1),
                HotkeyAction::PlayPad(1)
            ),
            "Ctrl+1 is already used by “Airhorn”."
        );
        assert_eq!(
            conflict_message(
                &cfg,
                hk(Some(Modifiers::CONTROL), Code::Digit0),
                HotkeyAction::Stop
            ),
            "Ctrl+0 is already used by Stop."
        );
        assert_eq!(
            conflict_message(&cfg, hk(None, Code::F9), HotkeyAction::ToggleMode),
            "F9 is already used by the Go Live switch."
        );
    }

    fn two_groups_same_key() -> Config {
        // Main has Airhorn (pad 1) on Ctrl+1; Gaming (selected) has GG (pad 2) on Ctrl+1 too.
        let mut cfg = cfg_with_pad("Airhorn", "control+Digit1");
        cfg.add_group("Gaming".into());
        let gg = cfg.add_pad("gg.wav".into());
        cfg.pad_mut(gg).unwrap().hotkey = Some("control+Digit1".into());
        cfg
    }

    #[test]
    fn only_selected_group_is_bound() {
        let cfg = two_groups_same_key();
        let actions: Vec<_> = bindings(&cfg).into_iter().map(|(_, a)| a).collect();
        assert_eq!(actions, vec![HotkeyAction::PlayPad(2)]);
    }

    #[test]
    fn same_key_allowed_in_another_group() {
        let cfg = two_groups_same_key();
        let ctrl1 = hk(Some(Modifiers::CONTROL), Code::Digit1);
        assert_eq!(find_conflict(&cfg, ctrl1, HotkeyAction::PlayPad(2)), None);
        assert_eq!(find_conflict(&cfg, ctrl1, HotkeyAction::PlayPad(1)), None);
    }

    #[test]
    fn stop_conflicts_with_pads_in_every_group() {
        let mut cfg = two_groups_same_key();
        cfg.pad_mut(2).unwrap().hotkey = None;
        let ctrl1 = hk(Some(Modifiers::CONTROL), Code::Digit1);
        let other = find_conflict(&cfg, ctrl1, HotkeyAction::Stop).unwrap();
        assert_eq!(other, HotkeyAction::PlayPad(1));
        assert_eq!(
            conflict_message(&cfg, ctrl1, other),
            "Ctrl+1 is already used by “Airhorn” in Main."
        );
        assert_eq!(
            find_conflict(&cfg, ctrl1, HotkeyAction::ToggleMode),
            Some(HotkeyAction::PlayPad(1))
        );
    }

    #[test]
    fn bindings_follow_selected_group_after_reload() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.json");
        // Gaming (index 1, not the first group) is selected when the app last saved.
        let cfg = two_groups_same_key();
        crate::config::save(&path, &cfg).unwrap();
        let loaded = crate::config::load(&path).into_config();
        let actions: Vec<_> = bindings(&loaded).into_iter().map(|(_, a)| a).collect();
        assert_eq!(actions, vec![HotkeyAction::PlayPad(2)]);
    }

    #[test]
    fn bindings_skip_garbage() {
        let mut cfg = cfg_with_pad("Airhorn", "control+Digit1");
        let bad = cfg.add_pad("bad.wav".into());
        cfg.pad_mut(bad).unwrap().hotkey = Some("ctrl++".into());
        cfg.stop_hotkey = Some("control+Digit0".into());
        let b = bindings(&cfg);
        assert_eq!(b.len(), 2);
        assert!(b.contains(&(
            hk(Some(Modifiers::CONTROL), Code::Digit1),
            HotkeyAction::PlayPad(1)
        )));
        assert!(b.contains(&(
            hk(Some(Modifiers::CONTROL), Code::Digit0),
            HotkeyAction::Stop
        )));
    }

    #[test]
    fn registry_reports_combo_held_elsewhere() {
        // Ctrl+Alt+Shift+F23: nothing real uses it. The first registry stands in for "another app".
        let cfg = cfg_with_pad("Airhorn", "shift+control+alt+F23");
        let (tx, _rx) = crossbeam_channel::unbounded();
        let mut first = HotkeyRegistry::new(tx.clone()).unwrap();
        assert!(first.sync(&cfg).is_empty());

        let mut second = HotkeyRegistry::new(tx).unwrap();
        let failures = second.sync(&cfg);
        assert_eq!(
            failures,
            vec![(
                HotkeyAction::PlayPad(1),
                "Ctrl+Shift+Alt+F23 is already used by another app.".to_string()
            )]
        );

        // Once released, it can be taken.
        first.suspend();
        assert!(second.sync(&cfg).is_empty());
        second.suspend();
    }

    #[test]
    fn from_keystroke_maps() {
        assert_eq!(
            from_keystroke("1", Modifiers::CONTROL, false),
            Some(hk(Some(Modifiers::CONTROL), Code::Digit1))
        );
        assert_eq!(
            from_keystroke("f9", Modifiers::empty(), false),
            Some(hk(None, Code::F9))
        );
        assert_eq!(
            from_keystroke("a", Modifiers::SHIFT | Modifiers::ALT, false),
            Some(hk(Some(Modifiers::SHIFT | Modifiers::ALT), Code::KeyA))
        );
        assert_eq!(
            from_keystroke("A", Modifiers::CONTROL, false),
            Some(hk(Some(Modifiers::CONTROL), Code::KeyA))
        );
        assert_eq!(
            from_keystroke("a", Modifiers::CONTROL | Modifiers::META, false),
            Some(hk(Some(Modifiers::CONTROL), Code::KeyA)),
            "Win is ignored"
        );
        assert_eq!(from_keystroke("control", Modifiers::CONTROL, false), None);
        assert_eq!(from_keystroke("capslock", Modifiers::empty(), false), None);
        assert_eq!(from_keystroke("escape", Modifiers::empty(), false), None);
    }

    #[test]
    fn from_keystroke_shifted_characters() {
        // GPUI reports Shift+1 as "!" with shift cleared; read it back as the US-layout key.
        assert_eq!(
            from_keystroke("!", Modifiers::CONTROL, false),
            Some(hk(
                Some(Modifiers::CONTROL | Modifiers::SHIFT),
                Code::Digit1
            ))
        );
        assert_eq!(
            from_keystroke("+", Modifiers::empty(), false),
            Some(hk(Some(Modifiers::SHIFT), Code::Equal))
        );
        for (key, code) in [
            ("@", Code::Digit2),
            ("#", Code::Digit3),
            ("$", Code::Digit4),
            ("%", Code::Digit5),
            ("^", Code::Digit6),
            ("&", Code::Digit7),
            ("*", Code::Digit8),
            ("(", Code::Digit9),
            (")", Code::Digit0),
            ("_", Code::Minus),
            ("<", Code::Comma),
            (">", Code::Period),
            ("?", Code::Slash),
            (":", Code::Semicolon),
            ("\"", Code::Quote),
            ("~", Code::Backquote),
            ("{", Code::BracketLeft),
            ("}", Code::BracketRight),
            ("|", Code::Backslash),
        ] {
            assert_eq!(
                from_keystroke(key, Modifiers::ALT, false),
                Some(hk(Some(Modifiers::ALT | Modifiers::SHIFT), code)),
                "{key}"
            );
        }
    }

    #[test]
    fn from_keystroke_numpad_keys() {
        assert_eq!(
            from_keystroke("1", Modifiers::CONTROL, true),
            Some(hk(Some(Modifiers::CONTROL), Code::Numpad1))
        );
        assert_eq!(
            from_keystroke("0", Modifiers::empty(), true),
            Some(hk(None, Code::Numpad0))
        );
        for (key, code) in [
            ("+", Code::NumpadAdd),
            ("-", Code::NumpadSubtract),
            ("/", Code::NumpadDivide),
            (".", Code::NumpadDecimal),
            ("*", Code::NumpadMultiply),
        ] {
            assert_eq!(
                from_keystroke(key, Modifiers::empty(), true),
                Some(hk(None, code)),
                "{key}"
            );
        }
        assert_eq!(
            from_keystroke("a", Modifiers::empty(), true),
            Some(hk(None, Code::KeyA))
        );
    }

    #[test]
    fn from_keystroke_covers_named_keys() {
        for (key, code) in [
            ("up", Code::ArrowUp),
            ("pagedown", Code::PageDown),
            ("[", Code::BracketLeft),
            ("\\", Code::Backslash),
            ("`", Code::Backquote),
            ("f24", Code::F24),
            ("space", Code::Space),
        ] {
            assert_eq!(
                from_keystroke(key, Modifiers::empty(), false),
                Some(hk(None, code)),
                "{key}"
            );
        }
    }

    #[test]
    fn polled_code_maps_keys_gpui_never_reports() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        for (vk, code) in [
            (VK_PAUSE, Code::Pause),
            (VK_SCROLL, Code::ScrollLock),
            (VK_SNAPSHOT, Code::PrintScreen),
            (VK_MEDIA_PLAY_PAUSE, Code::MediaPlayPause),
            (VK_MEDIA_STOP, Code::MediaStop),
            (VK_MEDIA_NEXT_TRACK, Code::MediaTrackNext),
            (VK_MEDIA_PREV_TRACK, Code::MediaTrackPrevious),
        ] {
            assert_eq!(polled_code(vk), Some(code), "{code:?}");
        }
        assert_eq!(polled_code(VK_F9), None, "GPUI reports F9 itself");
        assert_eq!(polled_code(VK_A), None);
    }

    #[test]
    fn numpad_held_ignores_other_keys() {
        assert!(!numpad_held("a"));
        assert!(!numpad_held("f9"));
    }

    #[test]
    fn bare_typing_keys_need_a_modifier() {
        assert!(needs_modifier(hk(None, Code::KeyA)));
        assert!(needs_modifier(hk(None, Code::Digit1)));
        assert!(needs_modifier(hk(None, Code::Enter)));
        assert!(needs_modifier(hk(None, Code::Space)));
        assert!(
            needs_modifier(hk(Some(Modifiers::SHIFT), Code::KeyA)),
            "Shift+A types a capital A"
        );
        assert!(!needs_modifier(hk(Some(Modifiers::CONTROL), Code::KeyA)));
        assert!(!needs_modifier(hk(None, Code::F9)));
        assert!(!needs_modifier(hk(None, Code::Numpad5)));
        assert!(!needs_modifier(hk(None, Code::Insert)));
    }
}
