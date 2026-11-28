use std::sync::{Arc, LazyLock};

use eframe::egui::{self, Color32, DragAndDrop, RichText, Vec2};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Selectable, TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, Image, ImageFormat, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    WeakEntity, Window, div, img, px, relative,
};

use super::{SUPPORTED_EXTENSIONS, Screen, SoundboardApp, TestId, grid_columns, keycap, progress};
use crate::config::Pad;
use crate::hotkeys::{self, HotkeyAction};

const PAD_SIZE: Vec2 = Vec2::new(140.0, 64.0);

static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/logo.png").to_vec(),
    ))
});

/// The window's own title bar: logo, name, the 📌 pin toggle and "⚙ Devices".
pub(super) fn title_bar(app: &SoundboardApp, cx: &mut Context<SoundboardApp>) -> impl IntoElement {
    let pinned = app.config.always_on_top;
    TitleBar::new()
        .child(
            h_flex()
                .gap_2()
                .child(img(LOGO.clone()).size(px(18.)))
                .child("vSoundboard"),
        )
        .child(
            h_flex()
                .gap_1()
                .pr_2()
                .child(
                    Button::new("pin")
                        .ghost()
                        .label("📌")
                        .selected(pinned)
                        .tooltip("Keep vSoundboard above other windows")
                        .test_id("pin")
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.pin_window(!pinned);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("devices")
                        .ghost()
                        .label("⚙ Devices")
                        .test_id("devices")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.screen = Screen::Settings;
                            cx.notify();
                        })),
                ),
        )
}

/// The warning strip under the tabs, while there is a notice.
pub(super) fn notice(
    app: &SoundboardApp,
    cx: &mut Context<SoundboardApp>,
) -> Option<impl IntoElement> {
    let text = app.notice.clone()?;
    let (radius, warning) = (cx.theme().radius, cx.theme().warning);
    Some(
        h_flex()
            .mx_3()
            .mt_2()
            .px_3()
            .py_1()
            .gap_2()
            .rounded(radius)
            .border_l_4()
            .border_color(warning)
            .bg(warning.opacity(0.15))
            .child(div().flex_1().child(text))
            .children(app.notice_link.clone().map(|link| {
                Button::new("notice-open")
                    .link()
                    .label("Open")
                    .on_click(move |_, _, cx| cx.open_url(&link))
            }))
            .child(
                Button::new("notice-close")
                    .ghost()
                    .label("✕")
                    .test_id("notice-close")
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.notice = None;
                        app.notice_link = None;
                        cx.notify();
                    })),
            ),
    )
}

/// What a pad drag carries; also drawn as the card that follows the pointer.
#[derive(Clone)]
pub struct PadDrag {
    pub id: u64,
    pub from: usize,
    pub name: SharedString,
}

impl Render for PadDrag {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .w(px(PAD_SIZE.x))
            .h(px(PAD_SIZE.y))
            .p_2()
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme.radius)
            .bg(theme.primary)
            .text_color(theme.primary_foreground)
            .text_sm()
            .line_clamp(2)
            .child(self.name.clone())
    }
}

/// The pad cards of the selected group, or a hint when it has none.
pub(super) fn grid(
    app: &SoundboardApp,
    window: &Window,
    cx: &mut Context<SoundboardApp>,
) -> AnyElement {
    if app.config.pads().is_empty() {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p_3()
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .test_id("empty-hint")
                    .child("Drop MP3, WAV, OGG or FLAC files here, or click “+ Add sound”."),
            )
            .into_any_element();
    }
    let cols = grid_columns(f32::from(window.viewport_size().width) - 24.0);
    let (radius, accent) = (cx.theme().radius, cx.theme().primary);
    let cards: Vec<AnyElement> = app
        .config
        .pads()
        .iter()
        .enumerate()
        .map(|(index, pad)| pad_card(app, index, pad, cx))
        .collect();
    v_flex()
        .id("pads")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .gap_2()
        .child(div().grid().grid_cols(cols as u16).gap_2().children(cards))
        // Dropping in the space after the last pad moves it to the end.
        .child(
            div()
                .id("pad-end")
                .flex_1()
                .min_h(px(PAD_SIZE.y))
                .rounded(radius)
                .drag_over::<PadDrag>(move |s, _, _, _| s.border_2().border_color(accent))
                .on_drop(cx.listener(|app, d: &PadDrag, _, cx| {
                    app.move_pad(d.id, usize::MAX);
                    cx.notify();
                })),
        )
        .into_any_element()
}

/// One pad: click plays, drag moves it, a drop on it puts the dragged pad here.
fn pad_card(
    app: &SoundboardApp,
    index: usize,
    pad: &Pad,
    cx: &mut Context<SoundboardApp>,
) -> AnyElement {
    let id = pad.id;
    let name: SharedString = pad.name.clone().into();
    let shortcut = pad
        .hotkey
        .as_deref()
        .and_then(hotkeys::parse)
        .map(hotkeys::label)
        .unwrap_or_else(|| "—".into());
    let error = app.pad_errors.get(&id).cloned();
    let playing = app.playing == Some(id);
    let done = match *app.engine.position.lock().unwrap() {
        Some((p, elapsed, total)) if playing && p == id => progress(elapsed, total),
        _ => None,
    };
    let theme = cx.theme();
    let (accent, warning, group) = (theme.primary, theme.warning, format!("pad-{id}"));
    // The marker shows on the side where the dragged pad would land.
    let marker = app.drag_from.filter(|&from| from != index).map(|from| {
        let line = div().absolute().top_0().bottom_0().w(px(3.)).rounded_sm();
        let line = if marker_after(from, index) {
            line.right(px(-6.))
        } else {
            line.left(px(-6.))
        };
        line.group_drag_over::<PadDrag>(group.clone(), move |s| s.bg(accent))
    });
    let weak = cx.entity().downgrade();
    let menu_app = weak.clone();
    let drag = PadDrag {
        id,
        from: index,
        name: name.clone(),
    };
    div()
        .id(SharedString::from(group.clone()))
        .group(group.clone())
        .test_id(group.clone())
        .relative()
        .min_h(px(PAD_SIZE.y))
        .p_2()
        .flex()
        .flex_col()
        .justify_between()
        .gap_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(if playing { accent } else { theme.border })
        .bg(theme.secondary)
        .hover(|s| s.bg(theme.secondary_hover))
        .cursor_pointer()
        .when(error.is_some(), |s| s.text_color(theme.muted_foreground))
        .when(app.drag_from == Some(index), |s| s.opacity(0.4))
        .child(div().text_sm().line_clamp(2).child(name))
        .child(
            h_flex()
                .justify_end()
                .gap_1()
                .when(error.is_some(), |s| {
                    s.child(Icon::new(IconName::TriangleAlert).text_color(warning))
                })
                .child(keycap(shortcut, cx)),
        )
        .children(done.map(|f| {
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .h(px(3.))
                .w(relative(f))
                .bg(accent)
        }))
        .children(marker)
        .when_some(error, |s, msg| {
            s.tooltip(move |window, cx| Tooltip::new(msg.clone()).build(window, cx))
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.play(id);
            cx.notify();
        }))
        .on_drag(drag, move |d, _, window, cx| {
            // Remember where the drag started (dims the card, places the marker) and take
            // focus so Esc reaches the board.
            let focus = weak
                .update(cx, |app, cx| {
                    app.drag_from = Some(d.from);
                    cx.notify();
                    app.focus_handle()
                })
                .ok()
                .flatten();
            if let Some(focus) = focus {
                window.focus(&focus, cx);
            }
            cx.new(|_| d.clone())
        })
        .on_drop(cx.listener(move |app, d: &PadDrag, _, cx| {
            if d.id != id {
                app.move_pad(d.id, index);
            }
            cx.notify();
        }))
        .context_menu(move |menu, _, cx| pad_menu_gpui(menu, &menu_app, id, cx))
        .into_any_element()
}

/// The pad's right-click menu: Rename, Set shortcut…, a Volume slider, Remove.
fn pad_menu_gpui(
    menu: PopupMenu,
    app: &WeakEntity<SoundboardApp>,
    id: u64,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some((name, volume)) = app
        .read_with(cx, |app, _| {
            app.config.pad(id).map(|p| (p.name.clone(), p.volume))
        })
        .ok()
        .flatten()
    else {
        return menu;
    };
    let slider = cx.new(|_| {
        SliderState::new()
            .min(0.0)
            .max(1.0)
            .step(0.01)
            .default_value(volume)
    });
    // Redraw the menu so the percentage follows the slider.
    cx.observe(&slider, |_, _, cx| cx.notify()).detach();
    let _ = app.update(cx, |_, cx| {
        cx.subscribe(&slider, move |app, _, e: &SliderEvent, cx| {
            match e {
                SliderEvent::Change(v) => app.set_pad_volume(id, v.start()),
                SliderEvent::Release(_) => app.persist(),
            }
            cx.notify();
        })
        .detach();
    });
    let (rename, capture, remove) = (app.clone(), app.clone(), app.clone());
    menu.item(PopupMenuItem::new("Rename").on_click(move |_, _, cx| {
        let name = name.clone();
        let _ = rename.update(cx, |app, cx| {
            app.renaming = Some((id, name));
            cx.notify();
        });
    }))
    .item(
        PopupMenuItem::new("Set shortcut…").on_click(move |_, _, cx| {
            let _ = capture.update(cx, |app, cx| {
                app.start_capture(HotkeyAction::PlayPad(id));
                cx.notify();
            });
        }),
    )
    .item(PopupMenuItem::element(move |_, cx| {
        let percent = format!("{:.0}%", slider.read(cx).value().start() * 100.0);
        h_flex()
            .gap_2()
            // A click on the row would close the menu; keep it open while the slider moves.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child("Volume")
            .child(div().w(px(120.)).child(Slider::new(&slider)))
            .child(div().w(px(36.)).child(percent))
    }))
    .separator()
    .item(PopupMenuItem::new("Remove").on_click(move |_, _, cx| {
        let _ = remove.update(cx, |app, cx| {
            app.remove_pad(id);
            cx.notify();
        });
    }))
}

pub fn show(app: &mut SoundboardApp, ui: &mut egui::Ui) {
    egui::Panel::top("top_bar").show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button("+ Add sound").clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter("Audio", &SUPPORTED_EXTENSIONS)
                    .pick_files()
            {
                app.add_files(files);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⚙ Devices").clicked() {
                    app.screen = Screen::Settings;
                }
                let pinned = app.config.always_on_top;
                if ui
                    .selectable_label(pinned, "📌 Always on top")
                    .on_hover_text("Keep vSoundboard above other windows")
                    .clicked()
                {
                    app.set_always_on_top(ui.ctx(), !pinned);
                }
            });
        });
        super::groups::tabs(app, ui);
        if let Some(notice) = app.notice.clone() {
            ui.horizontal(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, notice);
                if let Some(link) = app.notice_link.clone() {
                    ui.hyperlink_to("Open", link);
                }
                if ui.small_button("✕").clicked() {
                    app.notice = None;
                    app.notice_link = None;
                }
            });
        }
    });

    egui::CentralPanel::default().show(ui, |ui| {
        if app.config.pads().is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label("Drop MP3, WAV, OGG or FLAC files here, or click “+ Add sound”.");
            });
            return;
        }
        // Esc cancels a drag in progress.
        if DragAndDrop::has_any_payload(ui.ctx()) && ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            DragAndDrop::clear_payload(ui.ctx());
            ui.ctx().stop_dragging();
        }
        let dragged = DragAndDrop::payload::<u64>(ui.ctx()).map(|p| *p);
        let dragged_from = dragged.and_then(|d| app.config.pads().iter().position(|p| p.id == d));

        egui::ScrollArea::vertical().show(ui, |ui| {
            let cols = grid_columns(ui.available_width());
            let pads: Vec<_> = app
                .config
                .pads()
                .iter()
                .map(|p| (p.id, p.name.clone(), p.hotkey.clone()))
                .collect();
            for (r, row) in pads.chunks(cols).enumerate() {
                ui.horizontal(|ui| {
                    for (c, (id, name, hotkey)) in row.iter().enumerate() {
                        let index = r * cols + c;
                        pad_button(app, ui, index, *id, name, hotkey.as_deref(), dragged_from);
                    }
                });
                ui.add_space(4.0);
            }
            // Dropping in the empty space after the last pad moves it to the end.
            let rest = ui.allocate_response(
                Vec2::new(ui.available_width(), ui.available_height().max(PAD_SIZE.y)),
                egui::Sense::hover(),
            );
            if dragged.is_some() && rest.contains_pointer() {
                let stroke = egui::Stroke::new(3.0, ui.visuals().selection.bg_fill);
                ui.painter().rect_stroke(
                    rest.rect.shrink(2.0),
                    6.0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(id) = rest.dnd_release_payload::<u64>() {
                app.move_pad(*id, usize::MAX);
            }
        });

        // The pad being dragged follows the pointer.
        if let (Some(id), Some(pos)) = (dragged, ui.ctx().pointer_hover_pos())
            && let Some(pad) = app.config.pad(id)
        {
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("pad-drag"));
            let painter = ui.ctx().layer_painter(layer);
            let rect = egui::Rect::from_center_size(pos, PAD_SIZE);
            let fill = ui.visuals().selection.bg_fill;
            painter.rect_filled(rect, 6.0, fill);
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &pad.name,
                egui::TextStyle::Button.resolve(ui.style()),
                ui.visuals().strong_text_color(),
            );
        }
    });
}

/// Where the drop marker goes on the pad under the pointer: moving a pad forward lands it
/// after the target (the others shift back), moving it backward lands it before.
pub fn marker_after(from: usize, to: usize) -> bool {
    from < to
}

fn pad_button(
    app: &mut SoundboardApp,
    ui: &mut egui::Ui,
    index: usize,
    id: u64,
    name: &str,
    hotkey: Option<&str>,
    dragged_from: Option<usize>,
) {
    let shortcut = hotkey
        .and_then(hotkeys::parse)
        .map(hotkeys::label)
        .unwrap_or_else(|| "—".into());
    let error = app.pad_errors.get(&id).cloned();
    let playing = app.playing == Some(id);

    let being_dragged = dragged_from == Some(index);
    let mut text = RichText::new(format!("{name}\n{shortcut}"));
    if error.is_some() || being_dragged {
        text = text.weak();
    }
    let mut button = egui::Button::new(text).min_size(PAD_SIZE).wrap();
    if playing {
        button = button.fill(Color32::from_rgb(46, 125, 88));
    }
    // Click plays; press-and-move starts a drag (egui tells the two apart).
    let mut response = ui.add_sized(PAD_SIZE, button).interact(egui::Sense::drag());
    response.dnd_set_drag_payload(id);
    if let Some(err) = &error {
        response = response.on_hover_text(err);
    }
    if let Some(from) = dragged_from
        && from != index
        && response.contains_pointer()
    {
        let r = response.rect;
        let x = if marker_after(from, index) {
            r.right() + 3.0
        } else {
            r.left() - 3.0
        };
        let stroke = egui::Stroke::new(3.0, ui.visuals().selection.bg_fill);
        ui.painter()
            .line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], stroke);
    }
    if let Some(dropped) = response.dnd_release_payload::<u64>()
        && *dropped != id
    {
        app.move_pad(*dropped, index);
    }
    if response.clicked() {
        app.play(id);
    }
    response.context_menu(|ui| pad_menu(app, ui, id));
}

fn pad_menu(app: &mut SoundboardApp, ui: &mut egui::Ui, id: u64) {
    let Some(pad) = app.config.pad(id) else {
        return;
    };
    let name = pad.name.clone();
    if ui.button("Rename").clicked() {
        app.renaming = Some((id, name));
        ui.close();
    }
    if ui.button("Set shortcut…").clicked() {
        app.start_capture(HotkeyAction::PlayPad(id));
        ui.close();
    }
    ui.horizontal(|ui| {
        ui.label("Volume");
        let mut vol = app.config.pad(id).map(|p| p.volume).unwrap_or(1.0);
        let r = ui.add(
            egui::Slider::new(&mut vol, 0.0..=1.0)
                .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
        );
        if r.changed() {
            app.set_pad_volume(id, vol);
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            app.persist();
        }
    });
    ui.separator();
    if ui.button("Remove").clicked() {
        app.remove_pad(id);
        ui.close();
    }
}

/// Small dialog for renaming a pad; an empty name keeps the old one.
pub fn rename_dialog(app: &mut SoundboardApp, ctx: &egui::Context) {
    let Some((id, mut text)) = app.renaming.clone() else {
        return;
    };
    let mut done = None;
    let response = egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
        ui.heading("Rename sound");
        let edit = ui.text_edit_singleline(&mut text);
        edit.request_focus();
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            done = Some(true);
        }
        ui.horizontal(|ui| {
            if ui.button("OK").clicked() {
                done = Some(true);
            }
            if ui.button("Cancel").clicked() {
                done = Some(false);
            }
        });
    });
    if response.should_close() && done.is_none() {
        done = Some(false);
    }
    app.renaming = Some((id, text));
    if let Some(save) = done {
        app.finish_rename(save);
    }
}

impl SoundboardApp {
    /// Close the rename dialog; with `save`, a non-empty trimmed name replaces the old one.
    pub fn finish_rename(&mut self, save: bool) {
        let Some((id, text)) = self.renaming.take() else {
            return;
        };
        let trimmed = text.trim();
        if save && !trimmed.is_empty() {
            if let Some(p) = self.config.pad_mut(id) {
                p.name = trimmed.to_string();
            }
            self.persist();
        }
    }
}

/// The Rename sound dialog: the name field, OK and Cancel.
pub(super) fn rename_sound_dialog(
    dialog: Dialog,
    app: &Entity<SoundboardApp>,
    input: Option<&Entity<InputState>>,
) -> Dialog {
    let (ok, cancel) = (app.clone(), app.clone());
    dialog
        .title("Rename sound")
        .children(input.map(Input::new))
        .footer(
            DialogFooter::new()
                .child(
                    Button::new("dialog-cancel")
                        .label("Cancel")
                        .test_id("dialog-cancel")
                        .on_click(move |_, _, cx| {
                            cancel.update(cx, |app, cx| {
                                app.finish_rename(false);
                                cx.notify();
                            })
                        }),
                )
                .child(
                    Button::new("dialog-ok")
                        .primary()
                        .label("OK")
                        .test_id("dialog-ok")
                        .on_click(move |_, _, cx| {
                            ok.update(cx, |app, cx| {
                                app.finish_rename(true);
                                cx.notify();
                            })
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{open, test_app};
    use super::*;
    use gpui_kit::TestAppContext;

    #[test]
    fn finish_rename_trims_and_ignores_empty() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        let id = app.config.pads()[0].id;

        app.renaming = Some((id, "  Horn  ".into()));
        app.finish_rename(true);
        assert_eq!(app.renaming, None);
        assert_eq!(app.config.pad(id).unwrap().name, "Horn");
        let saved = crate::config::load(&app.config_path).into_config();
        assert_eq!(saved.pads()[0].name, "Horn", "saved");

        app.renaming = Some((id, "   ".into()));
        app.finish_rename(true);
        assert_eq!(app.renaming, None);
        assert_eq!(
            app.config.pad(id).unwrap().name,
            "Horn",
            "an empty name keeps the old"
        );
    }

    #[gpui_kit::test]
    fn escape_cancels_rename(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.add_files(vec![d.path().join("a.wav")]);
        let id = app.config.pads()[0].id;
        app.renaming = Some((id, "Horn".into()));
        let (view, cx) = open(cx, app);
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).open_dialog,
                Some(super::super::DialogKind::Rename)
            )
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.renaming, None);
            assert_eq!(app.config.pad(id).unwrap().name, "a");
            assert_eq!(app.open_dialog, None);
        });
    }

    #[test]
    fn drop_marker_side_matches_where_the_pad_lands() {
        // [a,b,c,d]: a (0) onto c (2) lands after c; d (3) onto b (1) lands before b.
        assert!(marker_after(0, 2));
        assert!(!marker_after(3, 1));
    }
}
