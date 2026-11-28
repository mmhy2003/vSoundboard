use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled, WeakEntity, div,
};

use super::{DialogKind, SUPPORTED_EXTENSIONS, SoundboardApp, TestId};
use crate::config::Group;

/// An open New / Rename / Delete dialog for a group.
#[derive(Clone, Debug, PartialEq)]
pub enum GroupDialog {
    New {
        text: String,
        error: Option<String>,
    },
    Rename {
        index: usize,
        text: String,
        error: Option<String>,
    },
    Delete {
        index: usize,
    },
}

/// What to ask before deleting `group`; `None` when it's empty and can go without asking.
pub fn delete_prompt(group: &Group) -> Option<String> {
    let n = group.pads.len();
    if n == 0 {
        return None;
    }
    let sounds = if n == 1 { "sound" } else { "sounds" };
    Some(format!(
        "Delete “{}” and its {n} {sounds}? The audio files stay on your PC.",
        group.name
    ))
}

/// The group tabs under the title bar (right-click for Rename / Delete), "+" for a new
/// group, and "+ Add sound" on the right.
pub(super) fn tab_row(app: &SoundboardApp, cx: &mut Context<SoundboardApp>) -> impl IntoElement {
    let deletable = app.config.groups.len() > 1;
    let tabs = app.config.groups.iter().enumerate().map(|(i, group)| {
        let weak = cx.entity().downgrade();
        let name = group.name.clone();
        // The menu hangs on the label, since a Tab can't take a context menu itself.
        let label = div()
            .id(("tab-label", i))
            .child(name.clone())
            .context_menu(move |menu, _, _| tab_menu(menu, &weak, i, &name, deletable));
        Tab::new().test_id(format!("tab-{i}")).child(label)
    });
    h_flex()
        .px_3()
        .pt_2()
        .gap_2()
        .child(
            TabBar::new("groups")
                .min_w_0()
                .selected_index(app.config.selected_group)
                .on_click(cx.listener(|app, i: &usize, _, cx| {
                    app.select_group(*i);
                    cx.notify();
                }))
                .children(tabs),
        )
        .child(
            Button::new("new-group")
                .ghost()
                .label("+")
                .tooltip("New group")
                .test_id("new-group")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.group_dialog = Some(GroupDialog::New {
                        text: String::new(),
                        error: None,
                    });
                    cx.notify();
                })),
        )
        .child(div().flex_1())
        .child(
            Button::new("add-sound")
                .primary()
                .label("+ Add sound")
                .test_id("add-sound")
                .on_click(cx.listener(|app, _, _, cx| {
                    if let Some(files) = rfd::FileDialog::new()
                        .add_filter("Audio", &SUPPORTED_EXTENSIONS)
                        .pick_files()
                    {
                        app.add_files(files);
                        cx.notify();
                    }
                })),
        )
}

/// A tab's right-click menu: Rename, and Delete unless it's the only group.
fn tab_menu(
    menu: PopupMenu,
    app: &WeakEntity<SoundboardApp>,
    index: usize,
    name: &str,
    deletable: bool,
) -> PopupMenu {
    let (rename, delete) = (app.clone(), app.clone());
    let name = name.to_string();
    menu.item(PopupMenuItem::new("Rename").on_click(move |_, _, cx| {
        let text = name.clone();
        let _ = rename.update(cx, |app, cx| {
            app.group_dialog = Some(GroupDialog::Rename {
                index,
                text,
                error: None,
            });
            cx.notify();
        });
    }))
    .item(
        PopupMenuItem::new("Delete")
            .disabled(!deletable)
            .on_click(move |_, _, cx| {
                let _ = delete.update(cx, |app, cx| {
                    let Some(group) = app.config.groups.get(index) else {
                        return;
                    };
                    match delete_prompt(group) {
                        Some(_) => app.group_dialog = Some(GroupDialog::Delete { index }),
                        None => app.delete_group(index),
                    }
                    cx.notify();
                });
            }),
    )
}

impl SoundboardApp {
    /// OK in the New / Rename group dialog: a bad name keeps the dialog open with the reason;
    /// a good one closes it and creates or renames the group.
    pub fn submit_group_name(&mut self) {
        let (index, text) = match &self.group_dialog {
            Some(GroupDialog::New { text, .. }) => (None, text.clone()),
            Some(GroupDialog::Rename { index, text, .. }) => (Some(*index), text.clone()),
            _ => return,
        };
        match self.config.check_group_name(&text, index) {
            Err(e) => {
                if let Some(GroupDialog::New { error, .. } | GroupDialog::Rename { error, .. }) =
                    &mut self.group_dialog
                {
                    *error = Some(e);
                }
            }
            Ok(name) => {
                self.group_dialog = None;
                match index {
                    Some(i) => self.rename_group(i, name),
                    None => self.create_group(name),
                }
            }
        }
    }

    /// Close the Delete group dialog, deleting the group when `delete`.
    pub fn confirm_delete_group(&mut self, delete: bool) {
        let Some(GroupDialog::Delete { index }) = self.group_dialog else {
            return;
        };
        self.group_dialog = None;
        if delete {
            self.delete_group(index);
        }
    }

    /// The text field's contents, kept in the open New / Rename group dialog.
    pub(super) fn set_group_dialog_text(&mut self, value: String) {
        if let Some(GroupDialog::New { text, .. } | GroupDialog::Rename { text, .. }) =
            &mut self.group_dialog
        {
            *text = value;
        }
    }
}

/// The New / Rename / Delete group dialog as it stands now.
pub(super) fn group_dialog(
    dialog: Dialog,
    app: &Entity<SoundboardApp>,
    input: Option<&Entity<InputState>>,
    cx: &App,
) -> Dialog {
    let state = app.read(cx).group_dialog.clone();
    let (ok, cancel) = (app.clone(), app.clone());
    let cancel_button = Button::new("dialog-cancel")
        .label("Cancel")
        .test_id("dialog-cancel")
        .on_click(move |_, _, cx| {
            cancel.update(cx, |app, cx| {
                app.dialog_dismissed(DialogKind::Group);
                cx.notify();
            })
        });
    let renaming = matches!(state, Some(GroupDialog::Rename { .. }));
    match state {
        Some(GroupDialog::Delete { index }) => {
            let prompt = app
                .read(cx)
                .config
                .groups
                .get(index)
                .and_then(delete_prompt)
                .unwrap_or_default();
            dialog.title("Delete group").child(prompt).footer(
                DialogFooter::new().child(cancel_button).child(
                    Button::new("dialog-ok")
                        .danger()
                        .label("Delete")
                        .test_id("dialog-ok")
                        .on_click(move |_, _, cx| {
                            ok.update(cx, |app, cx| {
                                app.confirm_delete_group(true);
                                cx.notify();
                            })
                        }),
                ),
            )
        }
        Some(GroupDialog::New { error, .. } | GroupDialog::Rename { error, .. }) => {
            let title = if renaming {
                "Rename group"
            } else {
                "New group"
            };
            dialog
                .title(title)
                .child(v_flex().gap_2().children(input.map(Input::new)).children(
                    error.map(|e| div().text_sm().text_color(cx.theme().danger).child(e)),
                ))
                .footer(
                    DialogFooter::new().child(cancel_button).child(
                        Button::new("dialog-ok")
                            .primary()
                            .label("OK")
                            .test_id("dialog-ok")
                            .on_click(move |_, _, cx| {
                                ok.update(cx, |app, cx| {
                                    app.submit_group_name();
                                    cx.notify();
                                })
                            }),
                    ),
                )
        }
        None => dialog,
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{click, open, test_app};
    use super::*;
    use crate::config::{self, Pad};
    use gpui_kit::TestAppContext;

    #[gpui_kit::test]
    fn selecting_a_tab_switches_group(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.create_group("Gaming".into());
        app.select_group(0);
        let (view, cx) = open(cx, app);
        click(cx, "tab-1");
        let path = cx.update(|_, cx| {
            assert_eq!(view.read(cx).config.selected_group, 1);
            view.read(cx).config_path.clone()
        });
        assert_eq!(config::load(&path).into_config().selected_group, 1);
    }

    #[gpui_kit::test]
    fn plus_opens_new_group_dialog_state(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let (view, cx) = open(cx, test_app(d.path()));
        click(cx, "new-group");
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx).group_dialog,
                Some(GroupDialog::New {
                    text: String::new(),
                    error: None,
                })
            );
        });
    }

    #[test]
    fn submit_group_name_keeps_dialog_on_error() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.create_group("Gaming".into());
        let taken = app.config.groups[0].name.clone();
        app.group_dialog = Some(GroupDialog::New {
            text: taken.clone(),
            error: None,
        });
        app.submit_group_name();
        match &app.group_dialog {
            Some(GroupDialog::New { text, error }) => {
                assert_eq!(text, &taken);
                assert!(error.is_some(), "the name is taken");
            }
            other => panic!("the dialog stays open: {other:?}"),
        }
        assert_eq!(app.config.groups.len(), 2);

        app.group_dialog = Some(GroupDialog::New {
            text: "Music".into(),
            error: None,
        });
        app.submit_group_name();
        assert_eq!(app.group_dialog, None);
        assert_eq!(app.config.groups.len(), 3);
        assert_eq!(app.config.groups[2].name, "Music");
        assert_eq!(app.config.selected_group, 2, "the new group is selected");
    }

    #[gpui_kit::test]
    fn group_dialog_ok_creates_group(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.group_dialog = Some(GroupDialog::New {
            text: "Gaming".into(),
            error: None,
        });
        let (view, cx) = open(cx, app);
        cx.run_until_parked();
        click(cx, "dialog-ok");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.config.groups.len(), 2);
            assert_eq!(app.config.groups[1].name, "Gaming");
            assert_eq!(app.group_dialog, None);
            assert_eq!(app.open_dialog, None);
        });
    }

    #[test]
    fn delete_prompt_copy() {
        let mut g = Group {
            name: "Gaming".into(),
            pads: vec![],
        };
        assert_eq!(delete_prompt(&g), None);
        g.pads.push(Pad::default());
        assert_eq!(
            delete_prompt(&g).unwrap(),
            "Delete “Gaming” and its 1 sound? The audio files stay on your PC."
        );
        g.pads.push(Pad::default());
        assert_eq!(
            delete_prompt(&g).unwrap(),
            "Delete “Gaming” and its 2 sounds? The audio files stay on your PC."
        );
    }
}
