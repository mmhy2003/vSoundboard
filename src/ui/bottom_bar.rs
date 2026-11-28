use std::time::Duration;

use eframe::egui;
use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{ActiveTheme, Selectable, h_flex, v_flex};
use gpui_kit::{Context, Entity, IntoElement, ParentElement, Styled, div, px, relative};

use super::{Gain, SoundboardApp, TestId, format_time, keycap, progress};
use crate::audio::engine::EngineCommand;
use crate::config::RoutingMode;
use crate::hotkeys;

const GO_LIVE_TIP: &str = "Sharing your whole screen with sound? Go Live sends sounds only to your headphones so viewers hear each sound once.";

/// "Nothing playing", or the playing sound's name with how far it is (and its length).
pub fn now_playing_text(name: Option<&str>, pos: Option<(Duration, Option<Duration>)>) -> String {
    let Some(name) = name else {
        return "Nothing playing".to_string();
    };
    match pos {
        Some((elapsed, Some(total))) => format!(
            "▶ {name}  {} / {}",
            format_time(elapsed),
            format_time(total)
        ),
        Some((elapsed, None)) => format!("▶ {name}  {}", format_time(elapsed)),
        None => format!("▶ {name}"),
    }
}

/// The now-playing text, and how far through the sound is when its length is known.
fn playing_now(app: &SoundboardApp) -> (String, Option<f32>) {
    let pos = *app.engine.position.lock().unwrap();
    let name = app
        .playing
        .map(|id| app.config.pad(id).map(|p| p.name.as_str()).unwrap_or("?"));
    let pos = pos.map(|(_, elapsed, total)| (elapsed, total));
    let done = name.and(pos).and_then(|(e, t)| progress(e, t));
    (now_playing_text(name, pos), done)
}

/// The strip under the board: now playing, Stop, the Sounds and Mic sliders, Normal / Go Live.
pub(super) fn render(app: &SoundboardApp, cx: &mut Context<SoundboardApp>) -> impl IntoElement {
    let (text, done) = playing_now(app);
    let stop_key = app
        .config
        .stop_hotkey
        .as_deref()
        .and_then(hotkeys::parse)
        .map(hotkeys::label)
        .unwrap_or_else(|| "—".into());
    let mode = app.config.mode;
    let (border, accent, track) = (cx.theme().border, cx.theme().primary, cx.theme().muted);
    let now_playing = v_flex()
        .flex_1()
        .min_w(px(140.))
        .gap_1()
        .child(div().text_sm().truncate().child(text))
        .child(
            div().h(px(2.)).w_full().rounded_sm().bg(track).child(
                div()
                    .h_full()
                    .rounded_sm()
                    .bg(accent)
                    .w(relative(done.unwrap_or(0.0))),
            ),
        );
    let sliders = app.gain_sliders().map(|(sounds, mic)| {
        h_flex()
            .gap_3()
            .child(volume("Sounds", &sounds))
            .child(volume("Mic", &mic))
    });
    h_flex()
        .flex_wrap()
        .px_3()
        .py_2()
        .gap_3()
        .border_t_1()
        .border_color(border)
        .child(now_playing)
        .child(
            Button::new("stop")
                .outline()
                .child(h_flex().gap_2().child("■ Stop").child(keycap(stop_key, cx)))
                .test_id("stop")
                .on_click(cx.listener(|app, _, _, _| app.engine.send(EngineCommand::Stop))),
        )
        .children(sliders)
        .child(
            ButtonGroup::new("mode")
                .outline()
                .child(
                    Button::new("mode-normal")
                        .label("Normal")
                        .selected(mode == RoutingMode::Normal)
                        .test_id("mode-normal"),
                )
                .child(
                    Button::new("mode-golive")
                        .label("Go Live")
                        .selected(mode == RoutingMode::GoLive)
                        .tooltip(GO_LIVE_TIP)
                        .test_id("mode-golive"),
                )
                .on_click(cx.listener(|app, picked: &Vec<usize>, _, cx| {
                    let mode = match picked.first() {
                        Some(1) => RoutingMode::GoLive,
                        _ => RoutingMode::Normal,
                    };
                    if mode != app.config.mode {
                        app.set_mode(mode);
                    }
                    cx.notify();
                })),
        )
}

/// A labelled volume slider with no value text.
fn volume(label: &'static str, state: &Entity<SliderState>) -> impl IntoElement {
    h_flex()
        .gap_2()
        .text_sm()
        .child(label)
        .child(div().w(px(90.)).child(Slider::new(state)))
}

pub fn show(app: &mut SoundboardApp, ui: &mut egui::Ui) {
    egui::Panel::bottom("bottom_bar").show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            now_playing(app, ui);
            ui.separator();

            let stop_label = match app.config.stop_hotkey.as_deref().and_then(hotkeys::parse) {
                Some(hk) => format!("■ Stop ({})", hotkeys::label(hk)),
                None => "■ Stop".to_string(),
            };
            if ui.button(stop_label).clicked() {
                app.engine.send(EngineCommand::Stop);
            }
            ui.separator();

            let mut sounds = app.config.volumes.sounds;
            let (changed, done) = volume_slider(ui, "Sounds", &mut sounds);
            if changed {
                app.set_gain(Gain::Sounds, sounds);
            }
            if done {
                app.persist();
            }
            let mut mic = app.config.volumes.mic;
            let (changed, done) = volume_slider(ui, "Mic", &mut mic);
            if changed {
                app.set_gain(Gain::Mic, mic);
            }
            if done {
                app.persist();
            }
            ui.separator();

            let mut mode = app.config.mode;
            ui.selectable_value(&mut mode, RoutingMode::Normal, "Normal");
            ui.selectable_value(&mut mode, RoutingMode::GoLive, "Go Live")
                .on_hover_text(GO_LIVE_TIP);
            if mode != app.config.mode {
                app.set_mode(mode);
            }
        });
        ui.add_space(4.0);
    });
}

fn now_playing(app: &SoundboardApp, ui: &mut egui::Ui) {
    ui.label(playing_now(app).0);
}

/// Returns (changed, finished): finished is true when a drag ends or a click/keyboard change lands.
fn volume_slider(ui: &mut egui::Ui, label: &str, value: &mut f32) -> (bool, bool) {
    ui.label(label);
    let r = ui.add(egui::Slider::new(value, 0.0..=1.0).show_value(false));
    (
        r.changed(),
        r.drag_stopped() || (r.changed() && !r.dragged()),
    )
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, open, tap_engine, test_app};
    use super::*;
    use crate::config;
    use gpui_kit::TestAppContext;

    #[test]
    fn now_playing_texts() {
        let s = Duration::from_secs;
        assert_eq!(
            now_playing_text(None, Some((s(1), None))),
            "Nothing playing"
        );
        assert_eq!(
            now_playing_text(Some("Horn"), Some((s(65), Some(s(200))))),
            "▶ Horn  1:05 / 3:20"
        );
        assert_eq!(
            now_playing_text(Some("Horn"), Some((s(65), None))),
            "▶ Horn  1:05"
        );
        assert_eq!(now_playing_text(Some("Horn"), None), "▶ Horn");
    }

    #[gpui_kit::test]
    fn stop_button_sends_stop(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        let rx = tap_engine(&mut app);
        let (_view, cx) = open(cx, app);
        click(cx, "stop");
        assert!(rx.try_iter().any(|c| matches!(c, EngineCommand::Stop)));
    }

    #[gpui_kit::test]
    fn go_live_button_sets_mode(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (view, cx) = open(cx, test_app(d.path()));
        click(cx, "mode-golive");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.config.mode, RoutingMode::GoLive);
            assert!(app.engine.params.go_live());
            let saved = config::load(&app.config_path).into_config();
            assert_eq!(saved.mode, RoutingMode::GoLive, "saved");
        });
        click(cx, "mode-normal");
        cx.update(|_, cx| assert_eq!(view.read(cx).config.mode, RoutingMode::Normal));
    }
}
