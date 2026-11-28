mod board;
mod bottom_bar;
mod capture;
mod groups;
mod settings;
#[cfg(test)]
mod test_support;
pub mod theme;
mod update_dialog;
pub mod window;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use futures::{FutureExt, StreamExt};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Div, Entity, ExternalPaths, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, SharedString, Styled, Window, div, px,
};

use crate::audio::engine::{EngineCommand, EngineEvent, EngineHandle};
use crate::audio::player::PlayerEvent;
use crate::config::{self, Config, RoutingMode, ThemeChoice};
use crate::hotkeys::{HotkeyAction, HotkeyRegistry};
use crate::tray::{self, TrayRequests};
use crate::update::worker::UpdateState;
use update_dialog::{Handoff, UpdateTick};

pub use capture::Capture;
pub use groups::GroupDialog;
pub use settings::first_run_defaults;
pub use update_dialog::{current_version, now_secs};

pub const SUPPORTED_EXTENSIONS: [&str; 4] = ["mp3", "wav", "ogg", "flac"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Board,
    Settings,
}

pub struct SoundboardApp {
    pub config: Config,
    pub config_path: PathBuf,
    pub engine: EngineHandle,
    pub screen: Screen,
    pub playing: Option<u64>,
    pub pad_errors: HashMap<u64, String>,
    pub notice: Option<String>,
    pub capture: Option<Capture>,
    /// Pad being renamed and the text typed so far.
    pub renaming: Option<(u64, String)>,
    /// The open New / Rename / Delete group dialog.
    pub group_dialog: Option<GroupDialog>,
    /// The shortcut warning last put in `notice`, so switching groups can take it down.
    pub hotkey_notice: Option<String>,
    pub hotkeys: Option<HotkeyRegistry>,
    /// (inputs, outputs) shown on the settings screen; refreshed each time it opens.
    pub device_lists: Option<(Vec<String>, Vec<String>)>,
    /// Whether the Start with Windows entry points at this exe; read when settings open.
    pub autostart_on: Option<bool>,
    /// Keeps the tray icon alive; while it exists, closing the window hides it instead.
    pub tray: Option<tray_icon::TrayIcon>,
    pub tray_requests: Arc<TrayRequests>,
    quitting: bool,
    /// `shutdown` has run (it is reached both from closing the window and from quitting).
    shut_down: bool,
    /// Set when the settings file couldn't be read; nothing is saved so it isn't overwritten.
    pub read_only: bool,
    /// Background update checker (None in tests).
    pub updater: Option<crate::update::worker::UpdateWorker>,
    /// True when this is the installed copy, so "Update now" can run the installer.
    pub can_install: bool,
    /// The installer handoff after "Update now", if one is under way or failed.
    pub handoff: Option<update_dialog::Handoff>,
    /// A link shown next to the notice (e.g. the manual download page).
    pub notice_link: Option<String>,
    /// Last frame the download progress was on screen (decides whether to install right away).
    pub download_watched: Option<std::time::Instant>,
    /// The GPUI Kit controls that keep state between frames; None until `init_view`.
    widgets: Option<Widgets>,
    /// The Win32 handle of the GPUI window, once it is open.
    pub hwnd: Option<isize>,
    /// Index of the pad being dragged to a new place, while a drag is under way.
    pub drag_from: Option<usize>,
    /// The GPUI Kit dialog on screen, kept in step with `wanted_dialog`.
    pub open_dialog: Option<DialogKind>,
    /// Whether the window has keyboard focus (the update offer waits for it).
    pub focused: bool,
    /// Whether the window is on screen rather than hidden in the tray.
    pub visible: bool,
}

/// GPUI Kit controls with their own state (sliders, selects, inputs), made once per window.
pub struct Widgets {
    /// Focus for the board itself, so it hears Esc during a pad drag.
    focus: FocusHandle,
    /// Focus for the shortcut capture dialog, so it hears the keys pressed.
    capture_focus: FocusHandle,
    /// The name field of the open Rename sound / group dialog.
    name_input: Option<Entity<InputState>>,
    /// The bottom bar's Sounds and Mic volume sliders.
    sounds: Entity<SliderState>,
    mic: Entity<SliderState>,
    /// The Devices screen's Headphones volume slider.
    monitor: Entity<SliderState>,
    /// The Devices screen's pickers, while it is open.
    devices: Option<settings::DeviceSelects>,
}

/// The volumes a slider sets, besides each pad's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gain {
    Sounds,
    Mic,
    Monitor,
}

/// The dialogs the window can show, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind {
    // Priority order when several are wanted: Capture > Rename > Group > Update.
    Capture,
    Rename,
    Group,
    Update,
}

/// A stable id for UI tests to find an element by; does nothing outside tests.
pub(crate) trait TestId: Sized {
    fn test_id(self, id: impl Into<String>) -> Self;
}

impl<E: InteractiveElement> TestId for E {
    #[cfg(test)]
    fn test_id(self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.debug_selector(move || id)
    }

    #[cfg(not(test))]
    fn test_id(self, _id: impl Into<String>) -> Self {
        self
    }
}

/// A shortcut label drawn as a small mono keycap ("Ctrl+1", "—").
pub fn keycap(label: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .px_1p5()
        .rounded(theme.radius * 0.5)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .text_color(theme.muted_foreground)
        .font_family(theme.mono_font_family.clone())
        .text_xs()
        .child(label.into())
}

/// The pad table the engine needs: (id, file, volume).
pub fn engine_pads(cfg: &Config) -> Vec<(u64, PathBuf, f32)> {
    cfg.all_pads()
        .map(|p| (p.id, p.path.clone(), p.volume))
        .collect()
}

/// Wakes the UI from another thread (engine, updater, tray); the window's task reads it.
pub type Wake = futures::channel::mpsc::UnboundedSender<()>;
pub type WakeRx = futures::channel::mpsc::UnboundedReceiver<()>;

pub fn wake_channel() -> (Wake, WakeRx) {
    futures::channel::mpsc::unbounded()
}

/// The callback the engine and the updater call to wake the UI.
pub fn waker(wake: &Wake) -> Arc<dyn Fn() + Send + Sync> {
    let wake = wake.clone();
    Arc::new(move || {
        let _ = wake.unbounded_send(());
    })
}

/// How often to refresh without a wake-up; None = only on wake-ups.
pub fn refresh_interval(playing: bool, checking: bool, transferring: bool) -> Option<Duration> {
    if transferring {
        // A download running or the installer handoff waiting.
        Some(Duration::from_millis(100))
    } else if playing || checking {
        Some(Duration::from_millis(200))
    } else {
        None
    }
}

/// What the window's close button does.
#[derive(Debug, PartialEq, Eq)]
pub enum CloseAction {
    /// Hide in the tray; shortcuts keep working.
    Hide,
    Quit,
}

pub fn close_action(has_tray: bool, quitting: bool) -> CloseAction {
    if has_tray && !quitting {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// Pads are at least 140 px wide with 8 px gaps; always at least one column.
pub fn grid_columns(available_width: f32) -> usize {
    const PAD: f32 = 140.0;
    const GAP: f32 = 8.0;
    (((available_width + GAP) / (PAD + GAP)).floor() as usize).max(1)
}

/// How far through the sound playback is, 0..=1; None when its length is unknown.
pub fn progress(elapsed: Duration, total: Option<Duration>) -> Option<f32> {
    let total = total.filter(|t| !t.is_zero())?;
    Some((elapsed.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0))
}

/// "1:05", "12:00", "1:02:03"
pub fn format_time(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

impl SoundboardApp {
    pub fn new(config: Config, config_path: PathBuf, engine: EngineHandle) -> Self {
        Self {
            config,
            config_path,
            engine,
            screen: Screen::Board,
            playing: None,
            pad_errors: HashMap::new(),
            notice: None,
            capture: None,
            renaming: None,
            group_dialog: None,
            hotkey_notice: None,
            hotkeys: None,
            device_lists: None,
            autostart_on: None,
            tray: None,
            tray_requests: Arc::default(),
            quitting: false,
            shut_down: false,
            read_only: false,
            updater: None,
            can_install: false,
            handoff: None,
            notice_link: None,
            download_watched: None,
            widgets: None,
            hwnd: None,
            drag_from: None,
            open_dialog: None,
            focused: true,
            visible: true,
        }
    }

    /// Makes the window's stateful controls; call once when the view is put in a window.
    pub fn init_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let sounds = self.gain_slider(Gain::Sounds, self.config.volumes.sounds, cx);
        let mic = self.gain_slider(Gain::Mic, self.config.volumes.mic, cx);
        let monitor = self.gain_slider(Gain::Monitor, self.config.volumes.monitor, cx);
        self.widgets = Some(Widgets {
            focus,
            capture_focus: cx.focus_handle(),
            name_input: None,
            sounds,
            mic,
            monitor,
            devices: None,
        });
    }

    /// A 0..=1 volume slider: moving it sets `gain`, letting go saves.
    fn gain_slider(&self, gain: Gain, value: f32, cx: &mut Context<Self>) -> Entity<SliderState> {
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(0.01)
                .default_value(value)
        });
        cx.subscribe(&slider, move |app, _, e: &SliderEvent, cx| {
            match e {
                SliderEvent::Change(v) => app.set_gain(gain, v.start()),
                SliderEvent::Release(_) => app.persist(),
            }
            cx.notify();
        })
        .detach();
        slider
    }

    /// The bottom bar's (Sounds, Mic) sliders, once the view is in a window.
    pub(crate) fn gain_sliders(&self) -> Option<(Entity<SliderState>, Entity<SliderState>)> {
        self.widgets
            .as_ref()
            .map(|w| (w.sounds.clone(), w.mic.clone()))
    }

    /// The dialog the state asks for, in priority order Capture > Rename > Group > Update.
    pub fn wanted_dialog(&self) -> Option<DialogKind> {
        if self.capture.is_some() {
            Some(DialogKind::Capture)
        } else if self.renaming.is_some() {
            Some(DialogKind::Rename)
        } else if self.group_dialog.is_some() {
            Some(DialogKind::Group)
        } else if self.update_dialog_wanted(now_secs()) {
            Some(DialogKind::Update)
        } else {
            None
        }
    }

    /// Esc, overlay click or ✕: the same as Cancel / Later.
    pub fn dialog_dismissed(&mut self, kind: DialogKind) {
        match kind {
            DialogKind::Capture => self.cancel_capture(),
            DialogKind::Rename => self.finish_rename(false),
            DialogKind::Group => self.group_dialog = None,
            DialogKind::Update => {
                let Some(worker) = &self.updater else { return };
                // The installer handoff can't be dismissed.
                if self.handoff.is_some() {
                    return;
                }
                let auto = update_dialog::auto_install(self.download_watched, Instant::now());
                if let Some(action) = update_dialog::dismiss_action(&worker.state(), auto) {
                    self.apply_update_action(action);
                }
            }
        }
    }

    /// OK, from the button or Enter in the name field.
    fn dialog_confirmed(&mut self, kind: DialogKind) {
        match kind {
            // The capture dialog saves on a key press, the update dialog on its own buttons.
            DialogKind::Capture | DialogKind::Update => {}
            DialogKind::Rename => self.finish_rename(true),
            DialogKind::Group => match self.group_dialog {
                Some(GroupDialog::Delete { .. }) => self.confirm_delete_group(true),
                Some(_) => self.submit_group_name(),
                None => {}
            },
        }
    }

    /// Open/close GPUI Kit dialogs so that `open_dialog == wanted_dialog()`.
    fn sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.wanted_dialog();
        if wanted == self.open_dialog {
            return;
        }
        if self.open_dialog.take().is_some() {
            window.close_dialog(cx);
        }
        let Some(widgets) = self.widgets.as_mut() else {
            return;
        };
        widgets.name_input = None;
        let Some(kind) = wanted else {
            return;
        };
        let initial = match (kind, &self.group_dialog) {
            (DialogKind::Rename, _) => self.renaming.as_ref().map(|(_, t)| t.clone()),
            (DialogKind::Group, Some(GroupDialog::New { text, .. }))
            | (DialogKind::Group, Some(GroupDialog::Rename { text, .. })) => Some(text.clone()),
            (DialogKind::Group, _) | (DialogKind::Capture, _) | (DialogKind::Update, _) => None,
        };
        let input = initial.map(|text| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
            cx.subscribe_in(&input, window, move |app, input, e: &InputEvent, _, cx| {
                match e {
                    InputEvent::Change => {
                        let value = input.read(cx).value().to_string();
                        match kind {
                            DialogKind::Rename => {
                                if let Some((_, text)) = app.renaming.as_mut() {
                                    *text = value;
                                }
                            }
                            DialogKind::Group => app.set_group_dialog_text(value),
                            DialogKind::Capture | DialogKind::Update => {}
                        }
                    }
                    InputEvent::PressEnter { .. } => app.dialog_confirmed(kind),
                    _ => {}
                }
                cx.notify();
            })
            .detach();
            input
        });
        widgets.name_input = input.clone();

        let capture_focus = widgets.capture_focus.clone();
        let entity = cx.entity();
        let field = input.clone();
        let keys = capture_focus.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            let closed = entity.clone();
            let dialog = dialog
                .w(px(420.))
                // Enter in the field already confirms (InputEvent::PressEnter); the dialog
                // itself closes when the state no longer wants it.
                .on_ok(|_, _, _| false)
                .on_close(move |_, _, cx| {
                    closed.update(cx, |app, cx| {
                        if app.wanted_dialog() == Some(kind) {
                            app.dialog_dismissed(kind);
                        }
                        app.open_dialog = None;
                        cx.notify();
                    })
                });
            match kind {
                DialogKind::Capture => capture::capture_dialog(dialog, &entity, Some(&keys), cx),
                DialogKind::Rename => board::rename_sound_dialog(dialog, &entity, field.as_ref()),
                DialogKind::Group => groups::group_dialog(dialog, &entity, field.as_ref(), cx),
                DialogKind::Update => update_dialog::update_dialog(dialog, &entity, cx),
            }
        });
        if let Some(input) = input {
            input.update(cx, |s, cx| s.focus(window, cx));
        } else if kind == DialogKind::Capture {
            window.focus(&capture_focus, cx);
            capture::poll_while_capturing(window, cx);
        }
        self.open_dialog = Some(kind);
    }

    /// The board's own focus, once the view is in a window.
    pub(crate) fn focus_handle(&self) -> Option<FocusHandle> {
        self.widgets.as_ref().map(|w| w.focus.clone())
    }

    /// Install the tray icon; call on the UI thread.
    pub fn enable_tray(&mut self, wake: Wake) {
        match tray::install(wake, self.engine.tx.clone(), self.tray_requests.clone()) {
            Ok(icon) => self.tray = Some(icon),
            Err(e) => self.notice = Some(format!("Couldn't add the tray icon: {e}")),
        }
    }

    /// Install global shortcuts; call on the UI thread.
    pub fn enable_hotkeys(&mut self) {
        match HotkeyRegistry::new(self.engine.tx.clone()) {
            Ok(reg) => {
                self.hotkeys = Some(reg);
                self.refresh_hotkeys();
            }
            Err(e) => self.notice = Some(format!("Keyboard shortcuts are unavailable: {e}")),
        }
    }

    /// Re-register the live shortcuts, saying which ones Windows refused. A warning left over
    /// from another group's shortcuts goes away; other notices stay.
    pub fn refresh_hotkeys(&mut self) {
        let failures = self.sync_hotkeys();
        let showing_ours = self.hotkey_notice.is_some() && self.notice == self.hotkey_notice;
        if failures.is_empty() {
            if showing_ours {
                self.notice = None;
            }
            self.hotkey_notice = None;
        } else {
            let msgs: Vec<String> = failures.into_iter().map(|(_, m)| m).collect();
            let msg = msgs.join(" ");
            self.notice = Some(msg.clone());
            self.notice_link = None;
            self.hotkey_notice = Some(msg);
        }
    }

    pub fn sync_hotkeys(&mut self) -> Vec<(HotkeyAction, String)> {
        match self.hotkeys.as_mut() {
            Some(reg) => reg.sync(&self.config),
            None => Vec::new(),
        }
    }

    pub fn suspend_hotkeys(&mut self) {
        if let Some(reg) = self.hotkeys.as_mut() {
            reg.suspend();
        }
    }

    /// The window lost focus or is hiding: an open capture would leave every shortcut off.
    pub fn window_focus_lost(&mut self) {
        if self.capture.take().is_some() {
            self.sync_hotkeys();
        }
    }

    pub fn start_capture(&mut self, target: HotkeyAction) {
        self.suspend_hotkeys();
        self.capture = Some(Capture::new(target));
    }

    /// Drag-and-drop: move pad `id` to index `to`, pushing the others along; saved right away.
    pub fn move_pad(&mut self, id: u64, to: usize) {
        if self.config.move_pad(id, to) {
            self.persist();
        }
    }

    /// Pin the window above other windows (or unpin it); remembered between restarts.
    pub fn pin_window(&mut self, on: bool) {
        self.config.always_on_top = on;
        if let Some(h) = self.hwnd {
            window::set_topmost(h, on);
        }
        self.persist();
    }

    /// Show another group's board; its shortcuts become the live ones. A sound that's playing
    /// keeps playing.
    pub fn select_group(&mut self, index: usize) {
        if self.config.select_group(index) {
            self.persist();
            self.refresh_hotkeys();
        }
    }

    /// Add an empty group (the name is already checked) and switch to it.
    pub fn create_group(&mut self, name: String) {
        self.config.add_group(name);
        self.persist();
        self.refresh_hotkeys();
    }

    pub fn rename_group(&mut self, index: usize, name: String) {
        self.config.rename_group(index, name);
        self.persist();
    }

    /// Remove a group and its pads (never the audio files), stopping its sound if one plays.
    pub fn delete_group(&mut self, index: usize) {
        let Some(group) = self.config.groups.get(index) else {
            return;
        };
        let ids: Vec<u64> = group.pads.iter().map(|p| p.id).collect();
        if self.config.delete_group(index).is_none() {
            return;
        }
        if self.playing.is_some_and(|p| ids.contains(&p)) {
            self.engine.send(EngineCommand::Stop);
        }
        for id in &ids {
            self.pad_errors.remove(id);
        }
        self.persist();
        self.refresh_hotkeys();
    }

    /// Change a pad's volume while its slider moves; saving waits for the drag to end.
    pub fn set_pad_volume(&mut self, id: u64, vol: f32) {
        if let Some(p) = self.config.pad_mut(id) {
            p.volume = vol;
        }
        if self.playing == Some(id) {
            self.engine.params.pad_gain.store(vol);
        }
    }

    /// Change a volume while its slider moves; saving waits for the drag to end.
    pub fn set_gain(&mut self, gain: Gain, v: f32) {
        let (setting, param) = match gain {
            Gain::Sounds => (
                &mut self.config.volumes.sounds,
                &self.engine.params.sounds_gain,
            ),
            Gain::Mic => (&mut self.config.volumes.mic, &self.engine.params.mic_gain),
            Gain::Monitor => (
                &mut self.config.volumes.monitor,
                &self.engine.params.monitor_gain,
            ),
        };
        *setting = v;
        param.store(v);
    }

    pub fn remove_pad(&mut self, id: u64) {
        if self.playing == Some(id) {
            self.engine.send(EngineCommand::Stop);
        }
        self.config.remove_pad(id);
        self.pad_errors.remove(&id);
        self.persist();
        self.sync_hotkeys();
    }

    /// Save the config and give the engine the current pad table.
    pub fn persist(&mut self) {
        if self.read_only {
            // Leave the unreadable file alone; the engine still gets the pads.
        } else if let Err(e) = config::save(&self.config_path, &self.config) {
            self.notice = Some(format!("Couldn't save settings: {e}"));
        }
        self.engine
            .send(EngineCommand::SetPads(engine_pads(&self.config)));
    }

    pub fn play(&mut self, id: u64) {
        let Some(pad) = self.config.pad(id) else {
            return;
        };
        if !pad.path.exists() {
            let msg = format!("File not found: {}", pad.path.display());
            self.pad_errors.insert(id, msg);
            return;
        }
        self.pad_errors.remove(&id);
        self.engine.send(EngineCommand::PlayPad(id));
    }

    /// Add pads for supported files; anything else is listed in a notice.
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        let mut skipped = Vec::new();
        for path in paths {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            if ext.is_some_and(|e| SUPPORTED_EXTENSIONS.contains(&e.as_str())) {
                self.config.add_pad(path);
            } else {
                skipped.push(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                );
            }
        }
        if !skipped.is_empty() {
            self.notice = Some(format!(
                "Skipped {} (only MP3, WAV, OGG and FLAC are supported).",
                skipped.join(", ")
            ));
        }
        self.persist();
    }

    /// Re-check which pad files exist (on startup and after adding).
    pub fn check_files(&mut self) {
        for pad in self.config.all_pads() {
            if !pad.path.exists() {
                self.pad_errors
                    .insert(pad.id, format!("File not found: {}", pad.path.display()));
            }
        }
    }

    pub fn set_mode(&mut self, mode: RoutingMode) {
        self.engine.params.go_live.store(
            mode == RoutingMode::GoLive,
            std::sync::atomic::Ordering::Relaxed,
        );
        self.config.mode = mode;
        self.persist();
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.engine.events.try_recv() {
            match ev {
                EngineEvent::Player(PlayerEvent::Started { pad, .. }) => self.playing = Some(pad),
                EngineEvent::Player(
                    PlayerEvent::Finished { pad } | PlayerEvent::Stopped { pad },
                ) => {
                    if self.playing == Some(pad) {
                        self.playing = None;
                    }
                }
                EngineEvent::Player(PlayerEvent::FileError { pad, message }) => {
                    self.pad_errors.insert(pad, message);
                    if self.playing == Some(pad) {
                        self.playing = None;
                    }
                }
                EngineEvent::ModeChanged(mode) => {
                    self.config.mode = mode;
                    self.persist();
                }
                EngineEvent::Devices(_) => {}
            }
        }
    }
}

impl SoundboardApp {
    /// Wires the window's lifecycle: wake-ups and timed refresh, focus, theme, close to tray
    /// and quit. Called once from the `open_window` closure.
    pub fn attach_window(&mut self, wake_rx: WakeRx, window: &mut Window, cx: &mut Context<Self>) {
        self.init_view(window, cx);
        self.hwnd = window::hwnd_of(window);
        if let Some(h) = self.hwnd {
            window::set_topmost(h, self.config.always_on_top);
        }
        theme::apply(self.config.theme, window, cx);
        cx.observe_window_activation(window, |app, window, cx| {
            app.focus_changed(window.is_window_active(), cx)
        })
        .detach();
        cx.observe_window_appearance(window, |app, window, cx| {
            if app.config.theme == ThemeChoice::System {
                theme::apply(app.config.theme, window, cx);
            }
        })
        .detach();
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            this.update(cx, |app, _| {
                let close = app.close_requested();
                if close {
                    // The window and this view go away before the app quits.
                    app.shutdown();
                }
                close
            })
            .unwrap_or(true)
        });
        cx.on_app_quit(|app, _| {
            app.shutdown();
            async {}
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let mut rx = wake_rx;
            loop {
                let Ok(wait) = this.update(cx, |app, _| app.refresh_wait()) else {
                    break;
                };
                let woke = match wait {
                    Some(d) => futures::select_biased! {
                        w = rx.next() => w.is_some(),
                        _ = cx.background_executor().timer(d).fuse() => true,
                    },
                    None => rx.next().await.is_some(),
                };
                if !woke {
                    break;
                }
                while rx.try_recv().is_ok() {}
                if this
                    .update_in(cx, |app, window, cx| app.tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    /// How long the wake task may sleep before the next refresh.
    fn refresh_wait(&self) -> Option<Duration> {
        let state = self.updater.as_ref().map(|w| w.state());
        refresh_interval(
            self.playing.is_some(),
            matches!(state, Some(UpdateState::Checking)),
            matches!(state, Some(UpdateState::Downloading { .. }))
                || matches!(self.handoff, Some(Handoff::Waiting(_))),
        )
    }

    /// Drain engine events, act on tray requests and the update/handoff state, then redraw.
    pub fn tick(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.drain_events();
        if self.tray_requests.show.swap(false, Ordering::Relaxed) {
            if let Some(h) = self.hwnd {
                window::show_and_focus(h);
            }
            self.visible = true;
            self.focused = true;
        }
        if self.tray_requests.quit.swap(false, Ordering::Relaxed) {
            self.quitting = true;
            cx.quit();
        }
        if self.tick_update() == UpdateTick::Quit {
            cx.quit();
        }
        cx.notify();
    }

    /// The close button: with a tray icon the window hides (false), otherwise it closes (true).
    pub fn close_requested(&mut self) -> bool {
        self.close_with_tray(self.tray.is_some())
    }

    /// `close_requested`, with whether there is a tray icon given.
    fn close_with_tray(&mut self, has_tray: bool) -> bool {
        self.window_focus_lost();
        match close_action(has_tray, self.quitting) {
            CloseAction::Hide => {
                if let Some(h) = self.hwnd {
                    window::hide(h);
                }
                self.visible = false;
                false
            }
            CloseAction::Quit => true,
        }
    }

    /// The window gained or lost keyboard focus.
    pub fn focus_changed(&mut self, active: bool, cx: &mut Context<Self>) {
        self.focused = active;
        if active {
            self.visible = true;
        } else {
            self.window_focus_lost();
        }
        cx.notify();
    }

    /// Store the routing mode, save, and stop the engine; runs once, however the app ends.
    pub fn shutdown(&mut self) {
        if std::mem::replace(&mut self.shut_down, true) {
            return;
        }
        self.config.mode = if self.engine.params.go_live() {
            RoutingMode::GoLive
        } else {
            RoutingMode::Normal
        };
        self.persist();
        self.engine.shutdown();
    }
}

impl Render for SoundboardApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.drag_from = None;
        }
        let (bg, fg, ring) = (
            cx.theme().background,
            cx.theme().foreground,
            cx.theme().ring,
        );
        let root = v_flex()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .when_some(self.focus_handle(), |root, focus| root.track_focus(&focus))
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, window, cx| {
                // GPUI keeps a drag going on Esc; drop it without moving anything.
                if e.keystroke.key == "escape" && cx.stop_active_drag(window) {
                    cx.stop_propagation();
                }
            }))
            .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                app.add_files(paths.paths().to_vec());
                cx.notify();
            }))
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.border_2().border_color(ring))
            .child(board::title_bar(self, cx));
        if self.wanted_dialog() != self.open_dialog {
            let e = cx.entity();
            window.defer(cx, move |w, cx| e.update(cx, |a, cx| a.sync_dialog(w, cx)));
        }
        match self.screen {
            Screen::Board => root
                .child(groups::tab_row(self, cx))
                .children(board::notice(self, cx))
                .child(board::grid(self, window, cx))
                .child(bottom_bar::render(self, cx)),
            Screen::Settings => root.child(settings::render(self, cx)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{click, open, tap_engine, test_app as app};
    use super::*;
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn devices_button_opens_settings_and_back_returns(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (view, cx) = open(cx, app(d.path()));
        click(cx, "devices");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.screen, Screen::Settings);
            assert!(app.device_lists.is_some(), "device lists loaded");
        });
        click(cx, "back");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.screen, Screen::Board);
            assert!(app.device_lists.is_none(), "device lists dropped");
        });
    }

    #[gpui_kit::test]
    fn pin_button_toggles_and_saves(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (view, cx) = open(cx, app(d.path()));
        let saved = |cx: &mut gpui_kit::VisualTestContext| {
            let path = cx.update(|_, cx| view.read(cx).config_path.clone());
            config::load(&path).into_config().always_on_top
        };
        click(cx, "pin");
        cx.update(|_, cx| assert!(view.read(cx).config.always_on_top));
        assert!(saved(cx), "saved as pinned");
        click(cx, "pin");
        cx.update(|_, cx| assert!(!view.read(cx).config.always_on_top));
        assert!(!saved(cx), "saved as unpinned");
    }

    #[gpui_kit::test]
    fn notice_close_clears_it(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.notice = Some("Couldn't save settings: disk full".into());
        app.notice_link = Some("https://example.invalid".into());
        let (view, cx) = open(cx, app);
        click(cx, "notice-close");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.notice, None);
            assert_eq!(app.notice_link, None);
        });
    }

    #[gpui_kit::test]
    fn clicking_a_pad_sends_play(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        let file = d.path().join("a.wav");
        std::fs::write(&file, b"").unwrap();
        app.add_files(vec![file]);
        let rx = tap_engine(&mut app);
        let (_view, cx) = open(cx, app);
        click(cx, "pad-1");
        assert!(
            rx.try_iter()
                .any(|c| matches!(c, EngineCommand::PlayPad(1))),
            "the click asked the engine to play pad 1"
        );
    }

    #[gpui_kit::test]
    fn empty_board_shows_hint(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (_view, cx) = open(cx, app(d.path()));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("pad-1").is_none(), "no pad is drawn");
        assert!(cx.debug_bounds("empty-hint").is_some(), "the hint is drawn");
    }

    #[test]
    fn refresh_interval_cases() {
        let ms = Duration::from_millis;
        assert_eq!(refresh_interval(false, false, false), None);
        assert_eq!(refresh_interval(true, false, false), Some(ms(200)));
        assert_eq!(refresh_interval(false, true, false), Some(ms(200)));
        assert_eq!(refresh_interval(true, true, true), Some(ms(100)));
    }

    #[test]
    fn close_action_cases() {
        assert_eq!(close_action(true, false), CloseAction::Hide);
        assert_eq!(close_action(true, true), CloseAction::Quit);
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    #[test]
    fn close_without_tray_allows_close() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.start_capture(HotkeyAction::Stop);
        assert!(app.close_requested(), "no tray: the window really closes");
        assert!(app.capture.is_none(), "the capture was cancelled");
    }

    #[test]
    fn close_with_tray_hides_instead() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.start_capture(HotkeyAction::Stop);
        assert!(!app.close_with_tray(true), "the window stays open");
        assert!(!app.visible, "hidden in the tray");
        assert!(app.capture.is_none(), "the capture was cancelled");
        app.quitting = true;
        assert!(
            app.close_with_tray(true),
            "quitting from the tray closes it"
        );
    }

    #[test]
    fn shutdown_stores_mode() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.engine.params.go_live.store(true, Ordering::Relaxed);
        app.shutdown();
        let saved = config::load(&app.config_path).into_config();
        assert_eq!(saved.mode, RoutingMode::GoLive);
    }

    #[gpui_kit::test]
    fn tray_show_request_marks_window_visible(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.visible = false;
        let requests = app.tray_requests.clone();
        let (view, cx) = open(cx, app);
        requests.show.store(true, Ordering::Relaxed);
        cx.update(|window, cx| view.update(cx, |app, cx| app.tick(window, cx)));
        cx.update(|_, cx| assert!(view.read(cx).visible, "shown again"));
        assert!(!requests.show.load(Ordering::Relaxed), "request handled");
    }

    #[test]
    fn wanted_dialog_priority() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        assert_eq!(app.wanted_dialog(), None);
        app.group_dialog = Some(GroupDialog::New {
            text: String::new(),
            error: None,
        });
        assert_eq!(app.wanted_dialog(), Some(DialogKind::Group));
        app.renaming = Some((1, "a".into()));
        assert_eq!(app.wanted_dialog(), Some(DialogKind::Rename));
        app.start_capture(HotkeyAction::Stop);
        assert_eq!(app.wanted_dialog(), Some(DialogKind::Capture));
    }

    #[test]
    fn wanted_dialog_puts_update_last() {
        use update_dialog::tests::{failed_handoff, idle_worker};
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.updater = Some(idle_worker(d.path()));
        app.handoff = Some(failed_handoff());
        assert_eq!(app.wanted_dialog(), Some(DialogKind::Update));
        app.renaming = Some((1, "a".into()));
        assert_eq!(app.wanted_dialog(), Some(DialogKind::Rename));
    }

    #[test]
    fn set_pad_volume_updates_playing_gain() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        let id = app.config.pads()[0].id;
        app.playing = Some(id);
        app.set_pad_volume(id, 0.25);
        assert_eq!(app.engine.params.pad_gain.load(), 0.25);
        assert_eq!(app.config.pad(id).unwrap().volume, 0.25);
        let saved = config::load(&app.config_path).into_config();
        assert_eq!(saved.pads()[0].volume, 1.0, "not saved until the drag ends");
    }

    #[test]
    fn set_gain_updates_config_and_engine() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.set_gain(Gain::Mic, 0.5);
        assert_eq!(app.config.volumes.mic, 0.5);
        assert_eq!(app.engine.params.mic_gain.load(), 0.5);
        assert!(!app.config_path.exists(), "not saved until the drag ends");
    }

    #[test]
    fn progress_cases() {
        let s = Duration::from_secs;
        assert_eq!(progress(s(1), Some(s(4))), Some(0.25));
        assert_eq!(progress(s(5), Some(s(4))), Some(1.0));
        assert_eq!(progress(s(1), None), None);
        assert_eq!(progress(s(1), Some(s(0))), None);
    }

    #[test]
    fn grid_columns_fit_width() {
        assert_eq!(grid_columns(100.0), 1);
        assert_eq!(grid_columns(0.0), 1);
        assert_eq!(grid_columns(148.0 * 4.0), 4);
        assert_eq!(grid_columns(600.0), 4);
    }

    #[test]
    fn format_time_cases() {
        assert_eq!(format_time(Duration::from_secs(65)), "1:05");
        assert_eq!(format_time(Duration::from_secs(720)), "12:00");
        assert_eq!(format_time(Duration::from_secs(3723)), "1:02:03");
        assert_eq!(format_time(Duration::from_millis(999)), "0:00");
    }

    #[test]
    fn add_files_filters_extensions() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![
            d.path().join("a.MP3"),
            d.path().join("b.txt"),
            d.path().join("c.flac"),
        ]);
        let names: Vec<&str> = app.config.pads().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["a", "c"]);
        let notice = app.notice.clone().unwrap();
        assert!(notice.contains("b.txt"), "{notice}");
        // Saved straight away.
        assert_eq!(config::load(&app.config_path).into_config().pads().len(), 2);
    }

    #[test]
    fn play_marks_missing_files() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("gone.wav")]);
        let id = app.config.pads()[0].id;
        app.play(id);
        let err = app.pad_errors.get(&id).unwrap();
        assert!(err.starts_with("File not found"), "{err}");
    }

    #[test]
    fn focus_loss_cancels_capture() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.start_capture(HotkeyAction::Stop);
        app.window_focus_lost();
        assert!(app.capture.is_none());
    }

    #[test]
    fn read_only_app_never_saves() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.read_only = true;
        app.add_files(vec![d.path().join("a.wav")]);
        assert!(!app.config_path.exists());
    }

    fn sent_stop(rx: &crossbeam_channel::Receiver<EngineCommand>) -> bool {
        rx.try_iter().any(|c| matches!(c, EngineCommand::Stop))
    }

    #[test]
    fn switching_groups_saves_and_keeps_pads_apart() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        app.create_group("Gaming".into());
        app.add_files(vec![d.path().join("b.wav")]);
        app.select_group(0);
        let saved = config::load(&app.config_path).into_config();
        assert_eq!(saved.selected_group, 0);
        assert_eq!(saved.groups[1].name, "Gaming");
        let names: Vec<_> = saved.pads().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a"]);
        app.rename_group(1, "Games".into());
        assert_eq!(
            config::load(&app.config_path).into_config().groups[1].name,
            "Games"
        );
    }

    #[test]
    fn delete_group_stops_its_playing_pad() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.create_group("Gaming".into());
        app.add_files(vec![d.path().join("gone.wav")]);
        let id = app.config.pads()[0].id;
        app.playing = Some(id);
        app.pad_errors.insert(id, "x".into());
        let rx = tap_engine(&mut app);
        app.delete_group(1);
        assert!(sent_stop(&rx));
        assert!(app.pad_errors.is_empty());
        assert_eq!(app.config.groups.len(), 1);
        assert_eq!(config::load(&app.config_path).into_config().groups.len(), 1);
    }

    #[test]
    fn deleting_another_group_leaves_playback_alone() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        app.playing = Some(app.config.pads()[0].id);
        app.create_group("Gaming".into());
        let rx = tap_engine(&mut app);
        app.delete_group(1);
        assert!(!sent_stop(&rx));
    }

    #[test]
    fn switching_does_not_stop_playback() {
        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        let id = app.config.pads()[0].id;
        app.playing = Some(id);
        let rx = tap_engine(&mut app);
        app.create_group("Gaming".into());
        app.select_group(0);
        app.select_group(1);
        assert!(!sent_stop(&rx));
        assert_eq!(app.playing, Some(id));
        assert!(engine_pads(&app.config).iter().any(|(p, _, _)| *p == id));
    }

    #[test]
    fn hotkey_warning_follows_the_group() {
        // Ctrl+Alt+Shift+F22: nothing real uses it. `holder` stands in for another app.
        const COMBO: &str = "shift+control+alt+F22";
        let mut held = Config::default();
        let x = held.add_pad("x.wav".into());
        held.pad_mut(x).unwrap().hotkey = Some(COMBO.into());
        let (tx, _rx) = crossbeam_channel::unbounded();
        let mut holder = crate::hotkeys::HotkeyRegistry::new(tx).unwrap();
        assert!(holder.sync(&held).is_empty());

        let d = tempfile::tempdir().unwrap();
        let mut app = app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        let a = app.config.pads()[0].id;
        app.config.pad_mut(a).unwrap().hotkey = Some(COMBO.into());
        app.create_group("Livestream".into());
        app.enable_hotkeys();
        app.notice = None;

        app.notice_link = Some("https://example.invalid".into());
        app.select_group(0);
        let warning = app.notice.clone().unwrap();
        assert!(warning.contains("already used by another app"), "{warning}");
        assert_eq!(
            app.notice_link, None,
            "no unrelated link on a shortcut warning"
        );

        app.select_group(1);
        assert_eq!(app.notice, None, "the warning was about the other group");

        // A notice that isn't about shortcuts stays put.
        app.notice = Some("Couldn't save settings: disk full".into());
        app.select_group(0);
        app.select_group(1);
        assert_eq!(app.notice, None);
        app.notice = Some("Couldn't save settings: disk full".into());
        app.create_group("Misc".into());
        assert_eq!(
            app.notice.as_deref(),
            Some("Couldn't save settings: disk full")
        );
    }
}
