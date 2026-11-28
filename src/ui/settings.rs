use eframe::egui;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::Slider;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Disableable, IndexPath, Selectable, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, SharedString, Styled, Window, div, px,
};

use super::{Gain, Screen, SoundboardApp, TestId, keycap, theme};
use crate::audio::devices::{self, DeviceState, find_cable};
use crate::audio::engine::EngineCommand;
use crate::autostart;
use crate::config::{Config, DeviceNames, ThemeChoice};
use crate::hotkeys::{self, HotkeyAction};

pub const NO_CABLE: &str = "VB-Cable wasn't found. vSoundboard needs it to act as a microphone in Discord. Install it free from https://vb-audio.com/Cable/ (restart your PC afterwards), then choose “CABLE Input” above.";
pub const DISCORD_HELP: &str = "In Discord → User Settings → Voice & Video, set Input Device to “CABLE Output (VB-Audio Virtual Cable)”. Turn off Noise Suppression and Automatic Gain Control, and set Input Sensitivity low (or manual) so music isn't cut off.";
pub const PTT_HELP: &str =
    "Using Push to Talk? Sounds only reach the call while you hold your Push to Talk key.";
pub const GO_LIVE_HELP: &str = "Sharing your whole screen with sound? Switch to Go Live mode so viewers hear each sound once. In Go Live mode, friends who aren't watching your stream won't hear sounds.";
pub const VB_CABLE_URL: &str = "https://vb-audio.com/Cable/";

/// "vSoundboard X.Y.Z", so friends can say which version they run.
pub fn version_label() -> String {
    format!("vSoundboard {}", env!("CARGO_PKG_VERSION"))
}

pub fn status_text(s: &DeviceState) -> String {
    match s {
        DeviceState::Open => "Working".into(),
        DeviceState::Missing => "Not found — plugged in?".into(),
        DeviceState::NotSelected => "Not selected".into(),
        DeviceState::Failed(e) => format!("Error: {e}"),
    }
}

/// How a device's status dot looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Error,
    Off,
}

pub fn status_tone(s: &DeviceState) -> Tone {
    match s {
        DeviceState::Open => Tone::Ok,
        DeviceState::Missing => Tone::Warn,
        DeviceState::Failed(_) => Tone::Error,
        DeviceState::NotSelected => Tone::Off,
    }
}

/// The three devices the Devices screen picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceSlot {
    Mic,
    Cable,
    Monitor,
}

const NONE: &str = "(none)";

type DeviceSelect = Entity<SelectState<Vec<SharedString>>>;

/// The Devices screen's three pickers, made each time the screen opens.
pub struct DeviceSelects {
    mic: DeviceSelect,
    cable: DeviceSelect,
    monitor: DeviceSelect,
}

impl SoundboardApp {
    /// Show the Devices screen with fresh device lists (also its ⟳ Refresh).
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Settings;
        let (inputs, outputs) = (devices::list_inputs(), devices::list_outputs());
        self.autostart_on = std::env::current_exe()
            .ok()
            .map(|exe| autostart::is_enabled(&exe));
        let names = self.config.devices.clone();
        let mic = device_select(DeviceSlot::Mic, &inputs, names.mic, window, cx);
        let cable = device_select(DeviceSlot::Cable, &outputs, names.cable, window, cx);
        let monitor = device_select(DeviceSlot::Monitor, &outputs, names.monitor, window, cx);
        self.device_lists = Some((inputs, outputs));
        if let Some(w) = self.widgets.as_mut() {
            w.devices = Some(DeviceSelects {
                mic,
                cable,
                monitor,
            });
        }
        cx.notify();
    }

    /// Back to the board; the device lists are read again next time.
    pub fn close_settings(&mut self) {
        self.screen = Screen::Board;
        self.device_lists = None;
        if let Some(w) = self.widgets.as_mut() {
            w.devices = None;
        }
    }

    /// Use device `name` for `slot` (None = no device); saved and sent to the engine.
    pub fn set_device(&mut self, slot: DeviceSlot, name: Option<String>) {
        let names = &mut self.config.devices;
        match slot {
            DeviceSlot::Mic => names.mic = name,
            DeviceSlot::Cable => names.cable = name,
            DeviceSlot::Monitor => names.monitor = name,
        }
        let names = names.clone();
        self.persist();
        self.engine.send(EngineCommand::SetDevices(names));
    }

    /// Switch to the System / Light / Dark look and remember it.
    pub fn set_theme(&mut self, choice: ThemeChoice, window: &mut Window, cx: &mut App) {
        self.config.theme = choice;
        self.persist();
        theme::apply(choice, window, cx);
    }
}

/// A picker with "(none)" first, then `options`; picking one calls `set_device`.
fn device_select(
    slot: DeviceSlot,
    options: &[String],
    current: Option<String>,
    window: &mut Window,
    cx: &mut Context<SoundboardApp>,
) -> DeviceSelect {
    let items: Vec<SharedString> = std::iter::once(NONE.into())
        .chain(options.iter().map(|n| SharedString::from(n.clone())))
        .collect();
    let selected = match current {
        Some(name) => items.iter().position(|i| *i == name),
        None => Some(0),
    };
    let state = cx.new(|cx| SelectState::new(items, selected.map(IndexPath::new), window, cx));
    cx.subscribe(
        &state,
        move |app, _, e: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(value) = e;
            let name = value
                .as_ref()
                .filter(|v| v.as_ref() != NONE)
                .map(|v| v.to_string());
            app.set_device(slot, name);
            cx.notify();
        },
    )
    .detach();
    state
}

/// A titled box on the Devices screen.
fn card(title: &'static str, cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    v_flex()
        .gap_2()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.group_box)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
}

fn device_row(
    label: &'static str,
    select: Option<&DeviceSelect>,
    state: &DeviceState,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    let dot: Hsla = match status_tone(state) {
        Tone::Ok => theme.success,
        Tone::Warn => theme.warning,
        Tone::Error => theme.danger,
        Tone::Off => theme.muted_foreground,
    };
    h_flex()
        .flex_wrap()
        .gap_3()
        .child(div().w(px(170.)).child(label))
        .children(select.map(|s| div().w(px(320.)).child(Select::new(s).placeholder(NONE))))
        .child(
            h_flex()
                .gap_1p5()
                .text_sm()
                .child(div().size(px(8.)).rounded_full().bg(dot))
                .child(status_text(state)),
        )
}

fn hotkey_row(
    label: &'static str,
    current: Option<&str>,
    id: &'static str,
    target: HotkeyAction,
    cx: &mut Context<SoundboardApp>,
) -> impl IntoElement {
    let text = current
        .and_then(hotkeys::parse)
        .map(hotkeys::label)
        .unwrap_or_else(|| "—".into());
    h_flex()
        .gap_3()
        .child(div().w(px(170.)).child(label))
        .child(keycap(text, cx))
        .child(
            Button::new(id)
                .outline()
                .label("Change…")
                .test_id(id)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.start_capture(target);
                    cx.notify();
                })),
        )
}

/// The Devices screen: a header row and cards that scroll.
pub(super) fn render(app: &SoundboardApp, cx: &mut Context<SoundboardApp>) -> impl IntoElement {
    let outputs = app
        .device_lists
        .as_ref()
        .map(|(_, o)| o.clone())
        .unwrap_or_default();
    let status = app.engine.status.lock().unwrap().clone();
    let selects = app.widgets.as_ref().and_then(|w| w.devices.as_ref());
    let muted = cx.theme().muted_foreground;

    let header = h_flex()
        .px_3()
        .py_2()
        .gap_3()
        .child(
            Button::new("back")
                .ghost()
                .label("← Back")
                .test_id("back")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.close_settings();
                    cx.notify();
                })),
        )
        .child(div().flex_1().text_lg().child("Devices"))
        .child(
            Button::new("refresh")
                .ghost()
                .label("⟳ Refresh")
                .test_id("refresh")
                .on_click(cx.listener(|app, _, window, cx| app.open_settings(window, cx))),
        );

    let mut audio = card("Audio devices", cx)
        .child(device_row(
            "Microphone",
            selects.map(|s| &s.mic),
            &status.mic,
            cx,
        ))
        .child(device_row(
            "Virtual mic (to Discord)",
            selects.map(|s| &s.cable),
            &status.cable,
            cx,
        ))
        .child(device_row(
            "Headphones",
            selects.map(|s| &s.monitor),
            &status.monitor,
            cx,
        ));
    if find_cable(&outputs).is_none() {
        audio = audio
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().warning)
                    .child(NO_CABLE),
            )
            .child(
                Button::new("vb-cable")
                    .link()
                    .label(VB_CABLE_URL)
                    .on_click(|_, _, cx| cx.open_url(VB_CABLE_URL)),
            );
    }

    let latency = *app.engine.mic_latency.lock().unwrap();
    let headphones = card("Headphones volume", cx)
        .children(
            app.widgets
                .as_ref()
                .map(|w| div().w(px(320.)).child(Slider::new(&w.monitor))),
        )
        .children(latency.map(|lat| {
            div()
                .text_sm()
                .text_color(muted)
                .child(format!("Mic delay added: ~{} ms", lat.as_millis()))
        }));

    let shortcuts = card("Shortcuts", cx)
        .child(hotkey_row(
            "Stop",
            app.config.stop_hotkey.as_deref(),
            "change-stop",
            HotkeyAction::Stop,
            cx,
        ))
        .child(hotkey_row(
            "Go Live switch",
            app.config.mode_hotkey.as_deref(),
            "change-mode",
            HotkeyAction::ToggleMode,
            cx,
        ));

    let theme_choice = app.config.theme;
    let appearance = card("Appearance", cx).child(
        h_flex()
            .gap_3()
            .child(div().w(px(170.)).child("Theme"))
            .child(
                ButtonGroup::new("theme")
                    .outline()
                    .children(
                        [
                            ("theme-system", "System", ThemeChoice::System),
                            ("theme-light", "Light", ThemeChoice::Light),
                            ("theme-dark", "Dark", ThemeChoice::Dark),
                        ]
                        .map(|(id, label, choice)| {
                            Button::new(id)
                                .label(label)
                                .selected(theme_choice == choice)
                                .test_id(id)
                        }),
                    )
                    .on_click(cx.listener(|app, picked: &Vec<usize>, window, cx| {
                        let choice = match picked.first() {
                            Some(1) => ThemeChoice::Light,
                            Some(2) => ThemeChoice::Dark,
                            _ => ThemeChoice::System,
                        };
                        if choice != app.config.theme {
                            app.set_theme(choice, window, cx);
                        }
                        cx.notify();
                    })),
            ),
    );

    let general = card("General", cx)
        .children(app.autostart_on.map(|on| {
            Switch::new("autostart")
                .checked(on)
                .label("Start with Windows (in the tray)")
                .on_click(cx.listener(|app, on: &bool, _, cx| {
                    let Ok(exe) = std::env::current_exe() else {
                        return;
                    };
                    match autostart::set_enabled(&exe, *on) {
                        Ok(()) => app.autostart_on = Some(*on),
                        Err(e) => {
                            app.notice = Some(format!("Couldn't change Start with Windows: {e}"))
                        }
                    }
                    cx.notify();
                }))
        }))
        .children(update_rows(app, cx))
        .child(div().text_sm().text_color(muted).child(version_label()));

    let discord = card("Setting up Discord", cx)
        .children([DISCORD_HELP, PTT_HELP, GO_LIVE_HELP].map(|text| div().text_sm().child(text)));

    v_flex().flex_1().min_h_0().child(header).child(
        div()
            .id("settings-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .p_3()
                    .gap_3()
                    .child(audio)
                    .child(headphones)
                    .child(shortcuts)
                    .child(appearance)
                    .child(general)
                    .child(discord),
            ),
    )
}

/// The automatic-check switch and "Check for updates"; nothing without an updater.
fn update_rows(app: &SoundboardApp, cx: &mut Context<SoundboardApp>) -> Option<AnyElement> {
    let worker = app.updater.as_ref()?;
    let status = super::update_dialog::status_text(
        &worker.state(),
        &super::update_dialog::current_version(),
        app.can_install,
    );
    Some(
        v_flex()
            .gap_2()
            .child(
                Switch::new("auto-check")
                    .checked(app.config.updates.auto_check)
                    .disabled(!app.can_install)
                    .label("Automatically check for updates")
                    .on_click(cx.listener(|app, on: &bool, _, cx| {
                        app.config.updates.auto_check = *on;
                        if let Some(w) = &app.updater {
                            w.set_auto_check(*on);
                        }
                        app.persist();
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("check-updates")
                            .outline()
                            .label("Check for updates")
                            .test_id("check-updates")
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(w) = &app.updater {
                                    w.check_now();
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().text_sm().child(status)),
            )
            .into_any_element(),
    )
}

/// On a fresh config, pick VB-Cable for the virtual mic and Windows' default mic and speakers
/// for the rest (never the cable itself). Returns true if anything was chosen.
pub fn first_run_defaults(
    cfg: &mut Config,
    outputs: &[String],
    default_in: Option<String>,
    default_out: Option<String>,
) -> bool {
    if cfg.devices != DeviceNames::default() {
        return false;
    }
    let is_cable = |n: &String| n.to_lowercase().contains("vb-audio");
    cfg.devices = DeviceNames {
        mic: default_in.filter(|n| !is_cable(n)),
        cable: find_cable(outputs),
        monitor: default_out.filter(|n| !is_cable(n)),
    };
    cfg.devices != DeviceNames::default()
}

fn device_combo(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut Option<String>,
    options: &[String],
) -> bool {
    let mut changed = false;
    ui.label(label);
    let shown = value.clone().unwrap_or_else(|| "(none)".into());
    egui::ComboBox::from_id_salt(label)
        .width(320.0)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            changed |= ui.selectable_value(value, None, "(none)").changed();
            for name in options {
                changed |= ui
                    .selectable_value(value, Some(name.clone()), name)
                    .changed();
            }
        });
    changed
}

fn shortcut_row(
    app: &mut SoundboardApp,
    ui: &mut egui::Ui,
    label: &str,
    current: Option<String>,
    target: HotkeyAction,
) {
    ui.label(label);
    let text = current
        .as_deref()
        .and_then(hotkeys::parse)
        .map(hotkeys::label)
        .unwrap_or_else(|| "—".into());
    if ui.button(format!("{text}  (change…)")).clicked() {
        app.start_capture(target);
    }
}

pub fn show(app: &mut SoundboardApp, ui: &mut egui::Ui) {
    if app.device_lists.is_none() {
        app.device_lists = Some((devices::list_inputs(), devices::list_outputs()));
        app.autostart_on = std::env::current_exe()
            .ok()
            .map(|exe| autostart::is_enabled(&exe));
    }
    let (inputs, outputs) = app.device_lists.clone().unwrap_or_default();
    let status = app.engine.status.lock().unwrap().clone();

    egui::Panel::top("settings_top").show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button("← Back").clicked() {
                app.screen = Screen::Board;
                app.device_lists = None;
            }
            ui.heading("Devices");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⟳ Refresh").clicked() {
                    app.device_lists = None;
                }
            });
        });
    });

    egui::CentralPanel::default().show(ui, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let mut names = app.config.devices.clone();
            let mut changed = false;
            egui::Grid::new("devices")
                .num_columns(3)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    changed |= device_combo(ui, "Microphone", &mut names.mic, &inputs);
                    ui.label(status_text(&status.mic));
                    ui.end_row();
                    changed |=
                        device_combo(ui, "Virtual mic (to Discord)", &mut names.cable, &outputs);
                    ui.label(status_text(&status.cable));
                    ui.end_row();
                    changed |= device_combo(ui, "Headphones", &mut names.monitor, &outputs);
                    ui.label(status_text(&status.monitor));
                    ui.end_row();
                });
            if changed {
                app.config.devices = names.clone();
                app.persist();
                app.engine.send(EngineCommand::SetDevices(names));
            }

            if find_cable(&outputs).is_none() {
                ui.add_space(8.0);
                ui.colored_label(ui.visuals().warn_fg_color, NO_CABLE);
                ui.hyperlink(VB_CABLE_URL);
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.label("Headphones volume");
                let mut v = app.config.volumes.monitor;
                let r = ui.add(egui::Slider::new(&mut v, 0.0..=1.0).show_value(false));
                if r.changed() {
                    app.set_gain(Gain::Monitor, v);
                }
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    app.persist();
                }
            });
            if let Some(lat) = *app.engine.mic_latency.lock().unwrap() {
                ui.label(format!("Mic delay added: ~{} ms", lat.as_millis()));
            }

            ui.add_space(12.0);
            ui.heading("Shortcuts");
            egui::Grid::new("shortcuts")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    let stop = app.config.stop_hotkey.clone();
                    shortcut_row(app, ui, "Stop", stop, HotkeyAction::Stop);
                    ui.end_row();
                    let mode = app.config.mode_hotkey.clone();
                    shortcut_row(app, ui, "Go Live switch", mode, HotkeyAction::ToggleMode);
                    ui.end_row();
                });

            ui.add_space(12.0);
            if let (Some(mut on), Ok(exe)) = (app.autostart_on, std::env::current_exe())
                && ui
                    .checkbox(&mut on, "Start with Windows (in the tray)")
                    .changed()
            {
                match autostart::set_enabled(&exe, on) {
                    Ok(()) => app.autostart_on = Some(on),
                    Err(e) => app.notice = Some(format!("Couldn't change Start with Windows: {e}")),
                }
            }
            ui.weak(version_label());
            update_settings(app, ui);

            ui.add_space(12.0);
            ui.heading("Setting up Discord");
            for text in [DISCORD_HELP, PTT_HELP, GO_LIVE_HELP] {
                ui.add_space(4.0);
                ui.label(text);
            }
        });
    });
}

fn update_settings(app: &mut SoundboardApp, ui: &mut egui::Ui) {
    if app.updater.is_none() {
        return;
    }
    let mut auto = app.config.updates.auto_check;
    if ui
        .add_enabled(
            app.can_install,
            egui::Checkbox::new(&mut auto, "Automatically check for updates"),
        )
        .changed()
    {
        app.config.updates.auto_check = auto;
        if let Some(w) = &app.updater {
            w.set_auto_check(auto);
        }
        app.persist();
    }
    let Some(worker) = &app.updater else { return };
    let state = worker.state();
    ui.horizontal(|ui| {
        if ui.button("Check for updates").clicked() {
            worker.check_now();
        }
        let current = super::update_dialog::current_version();
        ui.label(super::update_dialog::status_text(
            &state,
            &current,
            app.can_install,
        ));
    });
    if matches!(state, crate::update::worker::UpdateState::Checking) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, open, tap_engine, test_app};
    use super::*;
    use crate::config::{self, ThemeChoice};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{ScrollDelta, ScrollEvent, TestAppContext, point};

    #[test]
    fn status_tones() {
        assert_eq!(status_tone(&DeviceState::Open), Tone::Ok);
        assert_eq!(status_tone(&DeviceState::Missing), Tone::Warn);
        assert_eq!(
            status_tone(&DeviceState::Failed("busy".into())),
            Tone::Error
        );
        assert_eq!(status_tone(&DeviceState::NotSelected), Tone::Off);
    }

    #[test]
    fn set_device_saves_and_tells_engine() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        let rx = tap_engine(&mut app);
        app.set_device(DeviceSlot::Mic, Some("USB Mic".into()));
        assert_eq!(app.config.devices.mic.as_deref(), Some("USB Mic"));
        let saved = config::load(&app.config_path).into_config();
        assert_eq!(saved.devices.mic.as_deref(), Some("USB Mic"), "saved");
        assert!(
            rx.try_iter().any(|c| matches!(
                c,
                EngineCommand::SetDevices(ref n) if n.mic.as_deref() == Some("USB Mic")
            )),
            "the engine got the new devices"
        );
    }

    #[gpui_kit::test]
    fn theme_buttons_change_and_save_theme(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (view, cx) = open(cx, test_app(d.path()));
        click(cx, "devices");
        // The Appearance card is below the fold of the 480 px window: scroll down to it.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_event(ScrollEvent {
            position: point(px(340.), px(300.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..Default::default()
        });
        click(cx, "theme-dark");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.config.theme, ThemeChoice::Dark);
            let saved = config::load(&app.config_path).into_config();
            assert_eq!(saved.theme, ThemeChoice::Dark, "saved");
            assert_eq!(cx.theme().mode, ThemeMode::Dark);
        });
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn first_run_picks_cable_and_windows_defaults() {
        let mut cfg = Config::default();
        let outs = s(&["Speakers (Realtek)", "CABLE Input (VB-Audio Virtual Cable)"]);
        assert!(first_run_defaults(
            &mut cfg,
            &outs,
            Some("USB Mic".into()),
            Some("Speakers (Realtek)".into())
        ));
        assert_eq!(cfg.devices.mic.as_deref(), Some("USB Mic"));
        assert_eq!(
            cfg.devices.cable.as_deref(),
            Some("CABLE Input (VB-Audio Virtual Cable)")
        );
        assert_eq!(cfg.devices.monitor.as_deref(), Some("Speakers (Realtek)"));
    }

    #[test]
    fn first_run_never_picks_the_cable_as_mic_or_headphones() {
        let mut cfg = Config::default();
        let outs = s(&["CABLE Input (VB-Audio Virtual Cable)"]);
        first_run_defaults(
            &mut cfg,
            &outs,
            Some("CABLE Output (VB-Audio Virtual Cable)".into()),
            Some("CABLE Input (VB-Audio Virtual Cable)".into()),
        );
        assert_eq!(cfg.devices.mic, None);
        assert_eq!(cfg.devices.monitor, None);
    }

    #[test]
    fn first_run_leaves_existing_choices_alone() {
        let mut cfg = Config::default();
        cfg.devices.monitor = Some("Headset".into());
        assert!(!first_run_defaults(
            &mut cfg,
            &s(&["CABLE Input"]),
            Some("Mic".into()),
            None
        ));
        assert_eq!(cfg.devices.cable, None);
    }

    #[test]
    fn version_label_uses_cargo_version() {
        assert_eq!(
            version_label(),
            format!("vSoundboard {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn status_texts() {
        assert_eq!(status_text(&DeviceState::Open), "Working");
        assert_eq!(
            status_text(&DeviceState::Missing),
            "Not found — plugged in?"
        );
        assert_eq!(status_text(&DeviceState::NotSelected), "Not selected");
        assert_eq!(
            status_text(&DeviceState::Failed("busy".into())),
            "Error: busy"
        );
    }
}
