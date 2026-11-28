use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::{ActiveTheme, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Entity, FocusHandle, InteractiveElement, KeyDownEvent, ParentElement, Styled,
    Window, div,
};

use super::{SoundboardApp, TestId};
use crate::config::Config;
use crate::hotkeys::{self, HotkeyAction};

/// An open "press the keys" dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub target: HotkeyAction,
    /// The combo to save; `None` means clear the shortcut.
    pub pending: Option<HotKey>,
    pub error: Option<String>,
    /// The polled key (see `hotkeys::polled_key_down`) held at the last poll, so holding it
    /// down counts once.
    pub polled_held: Option<Code>,
}

impl Capture {
    pub fn new(target: HotkeyAction) -> Self {
        Self {
            target,
            pending: None,
            error: None,
            polled_held: None,
        }
    }
}

/// How often the open capture dialog polls the keys GPUI doesn't report.
pub const POLL_INTERVAL: Duration = Duration::from_millis(30);

fn slot(cfg: &mut Config, target: HotkeyAction) -> Option<&mut Option<String>> {
    match target {
        HotkeyAction::PlayPad(id) => cfg.pad_mut(id).map(|p| &mut p.hotkey),
        HotkeyAction::Stop => Some(&mut cfg.stop_hotkey),
        HotkeyAction::ToggleMode => Some(&mut cfg.mode_hotkey),
    }
}

/// Store `cap.pending` as the target's shortcut, or explain why it can't be used.
pub fn apply_capture(cfg: &mut Config, cap: &Capture) -> Result<(), String> {
    if let Some(hk) = cap.pending {
        if hotkeys::needs_modifier(hk) {
            return Err(format!(
                "Add Ctrl or Alt: on its own, {} would stop working for typing everywhere.",
                hotkeys::label(hk)
            ));
        }
        if let Some(other) = hotkeys::find_conflict(cfg, hk, cap.target) {
            return Err(hotkeys::conflict_message(cfg, hk, other));
        }
    }
    let value = cap.pending.map(hotkeys::to_config_string);
    match slot(cfg, cap.target) {
        Some(s) => {
            *s = value;
            Ok(())
        }
        None => Err("That sound no longer exists.".into()),
    }
}

/// The target's current shortcut string, for undoing a save Windows rejects.
fn current(cfg: &mut Config, target: HotkeyAction) -> Option<String> {
    slot(cfg, target).and_then(|s| s.clone())
}

/// Who a shortcut belongs to, for dialog titles.
pub fn target_name(cfg: &Config, target: HotkeyAction) -> String {
    match target {
        HotkeyAction::PlayPad(id) => cfg.pad(id).map(|p| p.name.clone()).unwrap_or_default(),
        HotkeyAction::Stop => "Stop".into(),
        HotkeyAction::ToggleMode => "Go Live switch".into(),
    }
}

/// GPUI's held modifiers as a shortcut's; Win is ignored, as shortcuts never use it.
pub fn gpui_mods(m: &gpui_kit::Modifiers) -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, m.control);
    mods.set(Modifiers::SHIFT, m.shift);
    mods.set(Modifiers::ALT, m.alt);
    mods
}

impl SoundboardApp {
    /// Close the capture dialog without changing anything; shortcuts come back on.
    pub fn cancel_capture(&mut self) {
        self.capture = None;
        self.sync_hotkeys();
    }

    /// Store `pending` (None clears it) as the shortcut being captured. A combo that can't be
    /// used keeps the dialog open with the reason.
    pub fn save_capture(&mut self, pending: Option<HotKey>) {
        let Some(cap) = self.capture.clone() else {
            return;
        };
        let attempt = Capture {
            pending,
            error: None,
            ..cap.clone()
        };
        let previous = current(&mut self.config, cap.target);
        match apply_capture(&mut self.config, &attempt) {
            Err(msg) => {
                self.capture = Some(Capture {
                    error: Some(msg),
                    ..cap
                })
            }
            Ok(()) => {
                self.persist();
                let failures = self.sync_hotkeys();
                if let Some((_, msg)) = failures.into_iter().find(|(a, _)| *a == cap.target) {
                    // Windows refused it (another app holds it): put the old one back.
                    if let Some(s) = slot(&mut self.config, cap.target) {
                        *s = previous;
                    }
                    self.persist();
                    self.suspend_hotkeys();
                    self.capture = Some(Capture {
                        error: Some(msg),
                        ..cap
                    });
                } else {
                    self.capture = None;
                }
            }
        }
    }

    /// A key pressed in the capture dialog: Esc cancels, the first key that maps to a
    /// shortcut is saved with the held modifiers, anything else is ignored.
    pub fn capture_key(&mut self, key: &str, mods: Modifiers, numpad: bool) {
        if key.eq_ignore_ascii_case("escape") {
            self.cancel_capture();
        } else if let Some(hk) = hotkeys::from_keystroke(key, mods, numpad) {
            self.save_capture(Some(hk));
        }
    }

    /// A poll of the keys GPUI doesn't report (Pause, Scroll Lock, Print Screen, media keys):
    /// a key that just went down is saved with the held modifiers. Returns whether anything
    /// shown changed.
    pub fn capture_polled(&mut self, down: Option<Code>, mods: Modifiers) -> bool {
        let Some(cap) = self.capture.as_mut() else {
            return false;
        };
        let was = std::mem::replace(&mut cap.polled_held, down);
        match down {
            Some(code) if was != down => {
                self.save_capture(Some(HotKey::new(Some(mods), code)));
                true
            }
            _ => false,
        }
    }
}

/// Polls the keys GPUI doesn't report while the capture dialog is open; ends with it.
pub(super) fn poll_while_capturing(window: &mut Window, cx: &mut Context<SoundboardApp>) {
    cx.spawn_in(window, async move |this, cx| {
        loop {
            cx.background_executor().timer(POLL_INTERVAL).await;
            let open = this.update(cx, |app, cx| {
                if app.capture.is_none() {
                    return false;
                }
                if app.focused
                    && app.capture_polled(hotkeys::polled_key_down(), hotkeys::held_modifiers())
                {
                    cx.notify();
                }
                true
            });
            if !matches!(open, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

/// The shortcut capture dialog as it stands now.
pub(super) fn capture_dialog(
    dialog: Dialog,
    app: &Entity<SoundboardApp>,
    focus: Option<&FocusHandle>,
    cx: &App,
) -> Dialog {
    let state = app.read(cx);
    let Some(cap) = state.capture.clone() else {
        return dialog;
    };
    let title = format!(
        "Press the keys for “{}”",
        target_name(&state.config, cap.target)
    );
    let (keys, clear, cancel) = (app.clone(), app.clone(), app.clone());
    let content = v_flex()
        .gap_2()
        .when_some(focus, |el, focus| el.track_focus(focus))
        .on_key_down(move |e: &KeyDownEvent, _, cx| {
            if e.is_held {
                return;
            }
            let key = e.keystroke.key.clone();
            let mods = gpui_mods(&e.keystroke.modifiers);
            keys.update(cx, |app, cx| {
                app.capture_key(&key, mods, hotkeys::numpad_held(&key));
                cx.notify();
            });
            cx.stop_propagation();
        })
        .child("Hold Ctrl, Shift or Alt if you like, then press a key. Esc cancels.")
        .children(
            cap.error
                .map(|e| div().text_sm().text_color(cx.theme().danger).child(e)),
        );
    dialog.title(title).child(content).footer(
        DialogFooter::new()
            .child(
                Button::new("capture-clear")
                    .label("Clear")
                    .test_id("capture-clear")
                    .on_click(move |_, _, cx| {
                        clear.update(cx, |app, cx| {
                            app.save_capture(None);
                            cx.notify();
                        })
                    }),
            )
            .child(
                Button::new("dialog-cancel")
                    .label("Cancel")
                    .test_id("dialog-cancel")
                    .on_click(move |_, _, cx| {
                        cancel.update(cx, |app, cx| {
                            app.cancel_capture();
                            cx.notify();
                        })
                    }),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, open, test_app};
    use super::*;
    use crate::config;
    use global_hotkey::hotkey::Code;
    use gpui_kit::TestAppContext;

    fn ctrl(code: Code) -> HotKey {
        HotKey::new(Some(Modifiers::CONTROL), code)
    }

    fn cfg() -> Config {
        let mut c = Config {
            stop_hotkey: Some("control+Digit0".into()),
            ..Config::default()
        };
        c.add_pad("airhorn.wav".into());
        c.add_pad("bruh.wav".into());
        c
    }

    #[test]
    fn saves_to_pad() {
        let mut c = cfg();
        let cap = Capture {
            pending: Some(ctrl(Code::Digit1)),
            ..Capture::new(HotkeyAction::PlayPad(2))
        };
        apply_capture(&mut c, &cap).unwrap();
        assert_eq!(c.pad(2).unwrap().hotkey.as_deref(), Some("control+Digit1"));
    }

    #[test]
    fn saves_to_stop_and_mode() {
        let mut c = cfg();
        let cap = Capture {
            pending: Some(ctrl(Code::KeyS)),
            ..Capture::new(HotkeyAction::Stop)
        };
        apply_capture(&mut c, &cap).unwrap();
        assert_eq!(c.stop_hotkey.as_deref(), Some("control+KeyS"));
        let cap = Capture {
            pending: Some(HotKey::new(None, Code::F9)),
            ..Capture::new(HotkeyAction::ToggleMode)
        };
        apply_capture(&mut c, &cap).unwrap();
        assert_eq!(c.mode_hotkey.as_deref(), Some("F9"));
    }

    #[test]
    fn rejects_combo_used_by_stop() {
        let mut c = cfg();
        let cap = Capture {
            pending: Some(ctrl(Code::Digit0)),
            ..Capture::new(HotkeyAction::PlayPad(1))
        };
        assert_eq!(
            apply_capture(&mut c, &cap),
            Err("Ctrl+0 is already used by Stop.".to_string())
        );
        assert_eq!(c.pad(1).unwrap().hotkey, None);
    }

    #[test]
    fn clear_sets_none() {
        let mut c = cfg();
        c.pad_mut(1).unwrap().hotkey = Some("control+Digit1".into());
        apply_capture(&mut c, &Capture::new(HotkeyAction::PlayPad(1))).unwrap();
        assert_eq!(c.pad(1).unwrap().hotkey, None);
    }

    #[test]
    fn rejects_bare_typing_key() {
        let mut c = cfg();
        let cap = Capture {
            pending: Some(HotKey::new(None, Code::KeyA)),
            ..Capture::new(HotkeyAction::PlayPad(1))
        };
        assert_eq!(
            apply_capture(&mut c, &cap),
            Err(
                "Add Ctrl or Alt: on its own, A would stop working for typing everywhere."
                    .to_string()
            )
        );
        let cap = Capture {
            pending: Some(HotKey::new(None, Code::Numpad1)),
            ..Capture::new(HotkeyAction::PlayPad(1))
        };
        apply_capture(&mut c, &cap).unwrap();
    }

    fn app_with_pad(dir: &std::path::Path) -> SoundboardApp {
        let mut app = test_app(dir);
        app.add_files(vec![dir.join("a.wav")]);
        app
    }

    #[test]
    fn capture_key_escape_cancels() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.start_capture(HotkeyAction::Stop);
        app.capture_key("Escape", Modifiers::empty(), false);
        assert_eq!(app.capture, None);
    }

    #[test]
    fn capture_key_saves_combo() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.start_capture(HotkeyAction::PlayPad(1));
        app.capture_key("1", Modifiers::CONTROL, false);
        assert_eq!(
            app.config.pad(1).unwrap().hotkey.as_deref(),
            Some("control+Digit1")
        );
        assert_eq!(app.capture, None);
        let saved = config::load(&app.config_path).into_config();
        assert_eq!(
            saved.pad(1).unwrap().hotkey.as_deref(),
            Some("control+Digit1")
        );
    }

    #[test]
    fn capture_key_keeps_dialog_on_conflict() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.config.stop_hotkey = Some("control+Digit0".into());
        app.start_capture(HotkeyAction::PlayPad(1));
        app.capture_key("0", Modifiers::CONTROL, false);
        let cap = app.capture.clone().expect("the dialog stays open");
        assert_eq!(
            cap.error.as_deref(),
            Some("Ctrl+0 is already used by Stop.")
        );
        assert_eq!(app.config.pad(1).unwrap().hotkey, None);
    }

    #[test]
    fn capture_key_ignores_unmappable() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.start_capture(HotkeyAction::PlayPad(1));
        let before = app.capture.clone();
        app.capture_key("capslock", Modifiers::empty(), false);
        assert_eq!(app.capture, before);
        assert_eq!(app.capture.unwrap().error, None);
    }

    #[test]
    fn capture_polled_saves_key_gpui_never_reports() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.start_capture(HotkeyAction::PlayPad(1));
        assert!(
            !app.capture_polled(None, Modifiers::empty()),
            "nothing held"
        );
        assert!(app.capture_polled(Some(Code::MediaPlayPause), Modifiers::CONTROL));
        assert_eq!(
            app.config.pad(1).unwrap().hotkey.as_deref(),
            Some("control+MediaPlayPause")
        );
        assert_eq!(app.capture, None);
    }

    #[test]
    fn capture_polled_counts_a_held_key_once() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.config.stop_hotkey = Some("Pause".into());
        app.start_capture(HotkeyAction::PlayPad(1));
        assert!(app.capture_polled(Some(Code::Pause), Modifiers::empty()));
        let cap = app
            .capture
            .clone()
            .expect("the conflict keeps the dialog open");
        assert_eq!(cap.error.as_deref(), Some("Pause is already used by Stop."));
        app.capture.as_mut().unwrap().error = None;
        assert!(
            !app.capture_polled(Some(Code::Pause), Modifiers::empty()),
            "still held: not tried again"
        );
        assert_eq!(app.capture.as_ref().unwrap().error, None);
        assert!(!app.capture_polled(None, Modifiers::empty()), "released");
        assert!(
            app.capture_polled(Some(Code::Pause), Modifiers::empty()),
            "pressed again"
        );
    }

    #[test]
    fn capture_polled_without_dialog_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        assert!(!app.capture_polled(Some(Code::Pause), Modifiers::empty()));
        assert_eq!(app.config.pad(1).unwrap().hotkey, None);
    }

    #[test]
    fn gpui_mods_maps_ctrl_shift_alt() {
        let m = gpui_kit::Modifiers {
            control: true,
            alt: true,
            platform: true,
            ..Default::default()
        };
        assert_eq!(gpui_mods(&m), Modifiers::CONTROL | Modifiers::ALT);
        let m = gpui_kit::Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(gpui_mods(&m), Modifiers::SHIFT);
    }

    #[gpui_kit::test]
    fn capture_dialog_clear_removes_shortcut(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.config.pad_mut(1).unwrap().hotkey = Some("control+Digit1".into());
        app.start_capture(HotkeyAction::PlayPad(1));
        let (view, cx) = open(cx, app);
        cx.run_until_parked();
        click(cx, "capture-clear");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.config.pad(1).unwrap().hotkey, None);
            assert_eq!(app.capture, None);
            assert_eq!(app.open_dialog, None);
        });
    }

    #[gpui_kit::test]
    fn capture_dialog_hears_the_combo(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = app_with_pad(d.path());
        app.start_capture(HotkeyAction::PlayPad(1));
        let (view, cx) = open(cx, app);
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-2");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(
                app.config.pad(1).unwrap().hotkey.as_deref(),
                Some("control+Digit2")
            );
            assert_eq!(app.capture, None);
        });
    }
}
