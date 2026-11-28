//! The update dialog and its rules: it only appears while vSoundboard's window is focused,
//! except right after the friend clicked "Check for updates".

use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme, Disableable, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{App, Entity, ParentElement, Styled, div};
use semver::Version;

use super::{SoundboardApp, TestId};
use crate::update::handoff::{SETUP_MUTEX, launch_installer, wait_for_setup_mutex};
use crate::update::worker::UpdateState;
use crate::update::{RELEASES_PAGE, SNOOZE_SECS, Update, should_prompt};

pub const RESTART_WARNING: &str =
    "Updating restarts vSoundboard, so your voice in Discord drops for a few seconds.";
pub const ONLY_INSTALLED: &str = "Updates are only available in the installed app";
const SETUP_WAIT: Duration = Duration::from_secs(15);

/// Whether the dialog may be on screen now.
pub fn dialog_should_show(
    state: &UpdateState,
    focused: bool,
    visible: bool,
    now: u64,
    snoozed_until: Option<u64>,
) -> bool {
    if !visible {
        return false;
    }
    match state {
        UpdateState::Available { manual: true, .. } => true,
        UpdateState::Available { manual: false, .. } => {
            focused && should_prompt(now, snoozed_until, false)
        }
        UpdateState::Ready { .. } => focused,
        UpdateState::Downloading { .. } | UpdateState::DownloadFailed { .. } => true,
        _ => false,
    }
}

/// "vSoundboard X.Y.Z is available (you have A.B.C)."
pub fn available_text(new: &Version, current: &Version) -> String {
    format!("vSoundboard {new} is available (you have {current}).")
}

/// The settings screen's one-line update status.
pub fn status_text(state: &UpdateState, current: &Version, can_install: bool) -> String {
    match state {
        UpdateState::Checking => "Checking…".into(),
        UpdateState::UpToDate => format!("You're up to date (vSoundboard {current})"),
        UpdateState::Available { update, .. }
        | UpdateState::Downloading { update, .. }
        | UpdateState::Ready { update, .. }
        | UpdateState::DownloadFailed { update, .. } => {
            format!("vSoundboard {} is available", update.version)
        }
        UpdateState::CheckFailed(e) => format!("Couldn't check for updates: {e}"),
        UpdateState::Idle if !can_install => ONLY_INSTALLED.into(),
        UpdateState::Idle => String::new(),
    }
}

/// Where the handoff to the installer stands.
pub enum Handoff {
    /// Waiting for the installer's SetupMutex (result arrives on the channel).
    Waiting(mpsc::Receiver<bool>),
    /// The installer didn't start; shown until the friend closes it.
    Failed { update: Update, reason: String },
}

#[derive(Debug, PartialEq)]
pub enum HandoffStep {
    /// Still waiting for the installer to appear.
    Wait,
    /// The installer is running: quit now.
    Quit,
    /// The installer didn't start: show the failure and keep running.
    Failed,
    /// We're already quitting; nothing more to do (the helper thread has finished).
    Done,
}

/// What to do with the result of waiting for the installer's SetupMutex.
pub fn handoff_step(quitting: bool, recv: Result<bool, mpsc::TryRecvError>) -> HandoffStep {
    if quitting {
        return HandoffStep::Done;
    }
    match recv {
        Ok(true) => HandoffStep::Quit,
        Ok(false) | Err(mpsc::TryRecvError::Disconnected) => HandoffStep::Failed,
        Err(mpsc::TryRecvError::Empty) => HandoffStep::Wait,
    }
}

/// Whether a finished download may go straight to the installer: only if the friend was
/// watching the download (the dialog was on screen moments ago). Otherwise ask first, so a
/// restart never surprises them later, e.g. mid-call.
pub fn auto_install(last_watched: Option<Instant>, now: Instant) -> bool {
    last_watched.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(2))
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("crate version is semver")
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What the friend picked in the update dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateAction {
    Later,
    Install,
    UpdateNow(Update),
    Cancel,
    Retry(Update),
    Close,
    /// Close on "The update couldn't be started".
    CloseHandoff,
}

/// What the app must do after `tick_update`.
#[derive(Debug, PartialEq)]
pub enum UpdateTick {
    Nothing,
    /// The installer is running: quit now.
    Quit,
}

/// Esc or clicking outside counts as Later while it's only an offer; otherwise the dialog
/// can't be closed that way (None).
pub fn dismiss_action(state: &UpdateState, auto: bool) -> Option<UpdateAction> {
    match state {
        UpdateState::Available { .. } => Some(UpdateAction::Later),
        UpdateState::Ready { .. } if !auto => Some(UpdateAction::Later),
        _ => None,
    }
}

impl SoundboardApp {
    pub fn apply_update_action(&mut self, action: UpdateAction) {
        match action {
            UpdateAction::Later => snooze(self),
            UpdateAction::Install => self.download_watched = Some(Instant::now()),
            UpdateAction::UpdateNow(u) | UpdateAction::Retry(u) => {
                if let Some(w) = &self.updater {
                    w.download(u);
                }
            }
            UpdateAction::Cancel => {
                if let Some(w) = &self.updater {
                    w.cancel();
                }
            }
            UpdateAction::Close => {
                if let Some(w) = &self.updater {
                    w.dismiss();
                }
            }
            UpdateAction::CloseHandoff => {
                self.handoff = None;
                if let Some(w) = &self.updater {
                    w.dismiss();
                }
            }
        }
    }

    /// Move the installer handoff along and note a download being watched; starts the
    /// installer once a watched download is ready.
    pub fn tick_update(&mut self) -> UpdateTick {
        let Some(worker) = &self.updater else {
            return UpdateTick::Nothing;
        };
        let state = worker.state();
        if let Some(Handoff::Waiting(rx)) = &self.handoff {
            match handoff_step(self.quitting, rx.try_recv()) {
                HandoffStep::Quit => {
                    self.quitting = true;
                    return UpdateTick::Quit;
                }
                HandoffStep::Failed => {
                    if let UpdateState::Ready { update, .. } = &state {
                        let reason = "The installer didn't start in time.".to_string();
                        handoff_failed(self, update.clone(), reason);
                    } else {
                        self.handoff = None;
                    }
                }
                HandoffStep::Wait | HandoffStep::Done => {}
            }
            return UpdateTick::Nothing;
        }
        if self.open_dialog == Some(super::DialogKind::Update)
            && matches!(state, UpdateState::Downloading { .. })
        {
            self.download_watched = Some(Instant::now());
        }
        if let UpdateState::Ready { update, path } = &state
            && self.handoff.is_none()
            && auto_install(self.download_watched, Instant::now())
        {
            start_handoff(self, update, path);
        }
        UpdateTick::Nothing
    }

    /// Whether the update dialog should be on screen now.
    pub fn update_dialog_wanted(&self, now: u64) -> bool {
        let Some(worker) = &self.updater else {
            return false;
        };
        self.handoff.is_some()
            || dialog_should_show(
                &worker.state(),
                self.focused,
                self.visible,
                now,
                self.config.updates.snoozed_until,
            )
    }
}

fn snooze(app: &mut SoundboardApp) {
    app.config.updates.snoozed_until = Some(now_secs() + SNOOZE_SECS);
    app.persist();
    if let Some(w) = &app.updater {
        w.dismiss();
    }
}

/// Hand over to the downloaded installer; the app quits once the installer is really running.
fn start_handoff(app: &mut SoundboardApp, update: &Update, path: &std::path::Path) {
    app.config.updates.attempted_version = Some(update.version.to_string());
    app.persist();
    match launch_installer(path) {
        Ok(()) => {
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(wait_for_setup_mutex(SETUP_MUTEX, SETUP_WAIT));
            });
            app.handoff = Some(Handoff::Waiting(rx));
        }
        Err(e) => handoff_failed(app, update.clone(), e),
    }
}

fn handoff_failed(app: &mut SoundboardApp, update: Update, reason: String) {
    app.config.updates.attempted_version = None;
    app.persist();
    app.handoff = Some(Handoff::Failed { update, reason });
}

/// A dialog button that applies `action`.
fn action_button(
    id: &'static str,
    label: &'static str,
    app: &Entity<SoundboardApp>,
    action: UpdateAction,
) -> Button {
    let app = app.clone();
    Button::new(id)
        .label(label)
        .test_id(id)
        .on_click(move |_, _, cx| {
            let action = action.clone();
            app.update(cx, |app, cx| {
                app.apply_update_action(action);
                cx.notify();
            })
        })
}

/// A link-styled button that opens `url` in the browser.
fn link_button(id: &'static str, label: &'static str, url: String) -> Button {
    Button::new(id)
        .link()
        .label(label)
        .test_id(id)
        .on_click(move |_, _, cx| cx.open_url(&url))
}

/// The update dialog as it stands now: the offer, the download, the installer handoff.
pub(super) fn update_dialog(dialog: Dialog, app: &Entity<SoundboardApp>, cx: &App) -> Dialog {
    let state = app.read(cx);
    let Some(worker) = &state.updater else {
        return dialog;
    };
    let update_state = worker.state();
    let auto = auto_install(state.download_watched, Instant::now());
    let can_install = state.can_install;
    // Only an offer can be put off with ✕, Esc or a click outside.
    let closable = state.handoff.is_none() && dismiss_action(&update_state, auto).is_some();
    let dialog = dialog
        .close_button(closable)
        .keyboard(closable)
        .overlay_closable(closable);
    let warning = || {
        div()
            .text_sm()
            .text_color(cx.theme().warning)
            .child(RESTART_WARNING)
    };

    match &state.handoff {
        Some(Handoff::Waiting(_)) => return dialog.child("Starting the installer…"),
        Some(Handoff::Failed { update, reason }) => {
            return dialog
                .child(format!("The update couldn't be started. {reason}"))
                .footer(
                    DialogFooter::new()
                        .child(link_button(
                            "update-manual",
                            "Download manually",
                            update.page.clone(),
                        ))
                        .child(action_button(
                            "update-close",
                            "Close",
                            app,
                            UpdateAction::CloseHandoff,
                        )),
                );
        }
        None => {}
    }

    match update_state {
        UpdateState::Available { update, .. } => {
            let page = if update.page.is_empty() {
                RELEASES_PAGE.to_string()
            } else {
                update.page.clone()
            };
            let now = action_button(
                "update-now",
                "Update now",
                app,
                UpdateAction::UpdateNow(update.clone()),
            )
            .primary()
            .disabled(!can_install)
            .when(!can_install, |b| b.tooltip(ONLY_INSTALLED));
            dialog
                .title("Update available")
                .child(
                    v_flex()
                        .gap_2()
                        .child(available_text(&update.version, &current_version()))
                        .child(warning())
                        .child(div().child(link_button("update-whats-new", "What's new", page))),
                )
                .footer(
                    DialogFooter::new()
                        .child(action_button(
                            "update-later",
                            "Later",
                            app,
                            UpdateAction::Later,
                        ))
                        .child(now),
                )
        }
        UpdateState::Downloading { update, done } => {
            let pct = (done * 100).checked_div(update.size).unwrap_or(0).min(100);
            dialog
                .child(
                    v_flex()
                        .gap_2()
                        .child(format!("Downloading… {pct}%"))
                        .child(Progress::new("update-progress").value(pct as f32)),
                )
                .footer(DialogFooter::new().child(action_button(
                    "update-cancel",
                    "Cancel",
                    app,
                    UpdateAction::Cancel,
                )))
        }
        // Finished while the window was hidden: ask before restarting.
        UpdateState::Ready { update, .. } if !auto => dialog
            .title("Update ready")
            .child(
                v_flex()
                    .gap_2()
                    .child(format!(
                        "vSoundboard {} is ready to install.",
                        update.version
                    ))
                    .child(warning()),
            )
            .footer(
                DialogFooter::new()
                    .child(action_button(
                        "update-later",
                        "Later",
                        app,
                        UpdateAction::Later,
                    ))
                    .child(
                        action_button("update-install", "Install now", app, UpdateAction::Install)
                            .primary(),
                    ),
            ),
        UpdateState::Ready { .. } => dialog.child("Starting the installer…"),
        UpdateState::DownloadFailed { update, reason } => dialog
            .child(format!("The update couldn't be downloaded. {reason}"))
            .footer(
                DialogFooter::new()
                    .child(link_button(
                        "update-manual",
                        "Download manually",
                        update.page.clone(),
                    ))
                    .child(action_button(
                        "update-close",
                        "Close",
                        app,
                        UpdateAction::Close,
                    ))
                    .child(
                        action_button(
                            "update-retry",
                            "Try again",
                            app,
                            UpdateAction::Retry(update),
                        )
                        .primary(),
                    ),
            ),
        _ => dialog,
    }
}

pub fn show(app: &mut SoundboardApp, ctx: &egui::Context) {
    if app.tick_update() == UpdateTick::Quit {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    let Some(worker) = &app.updater else { return };
    let state = worker.state();
    let current = current_version();

    // Installer handoff in progress or failed: that takes over the dialog.
    if let Some(Handoff::Waiting(_)) = &app.handoff {
        egui::Modal::new(egui::Id::unique("update")).show(ctx, |ui| {
            ui.label("Starting the installer…");
        });
        ctx.request_repaint_after(Duration::from_millis(100));
        return;
    }
    if let Some(Handoff::Failed { update, reason }) = &app.handoff {
        let (update, reason) = (update.clone(), reason.clone());
        let mut close = false;
        egui::Modal::new(egui::Id::unique("update")).show(ctx, |ui| {
            ui.label(format!("The update couldn't be started. {reason}"));
            ui.horizontal(|ui| {
                if ui.button("Download manually").clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(&update.page));
                }
                close = ui.button("Close").clicked();
            });
        });
        if close {
            app.apply_update_action(UpdateAction::CloseHandoff);
        }
        return;
    }

    let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
    if !dialog_should_show(
        &state,
        focused,
        true,
        now_secs(),
        app.config.updates.snoozed_until,
    ) {
        return;
    }

    let auto = auto_install(app.download_watched, Instant::now());
    let mut action = None;
    let can_install = app.can_install;
    let response = egui::Modal::new(egui::Id::unique("update")).show(ctx, |ui| {
        ui.set_max_width(420.0);
        match &state {
            UpdateState::Available { update, .. } => {
                ui.heading("Update available");
                ui.label(available_text(&update.version, &current));
                ui.label(RESTART_WARNING);
                let page = if update.page.is_empty() {
                    RELEASES_PAGE
                } else {
                    &update.page
                };
                ui.hyperlink_to("What's new", page);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(can_install, egui::Button::new("Update now"))
                        .on_disabled_hover_text(ONLY_INSTALLED)
                        .clicked()
                    {
                        action = Some(UpdateAction::UpdateNow(update.clone()));
                    }
                    if ui.button("Later").clicked() {
                        action = Some(UpdateAction::Later);
                    }
                });
            }
            UpdateState::Downloading { update, done } => {
                app.download_watched = Some(Instant::now());
                let pct = (*done * 100).checked_div(update.size).unwrap_or(0).min(100);
                ui.label(format!("Downloading… {pct}%"));
                ui.add(egui::ProgressBar::new(pct as f32 / 100.0));
                if ui.button("Cancel").clicked() {
                    action = Some(UpdateAction::Cancel);
                }
            }
            UpdateState::Ready { update, .. } if !auto => {
                // Finished while the window was hidden: ask before restarting.
                ui.heading("Update ready");
                ui.label(format!(
                    "vSoundboard {} is ready to install.",
                    update.version
                ));
                ui.label(RESTART_WARNING);
                ui.horizontal(|ui| {
                    if ui.button("Install now").clicked() {
                        action = Some(UpdateAction::Install);
                    }
                    if ui.button("Later").clicked() {
                        action = Some(UpdateAction::Later);
                    }
                });
            }
            UpdateState::Ready { .. } => {
                ui.label("Starting the installer…");
            }
            UpdateState::DownloadFailed { update, reason } => {
                ui.label(format!("The update couldn't be downloaded. {reason}"));
                ui.horizontal(|ui| {
                    if ui.button("Try again").clicked() {
                        action = Some(UpdateAction::Retry(update.clone()));
                    }
                    if ui.button("Download manually").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(&update.page));
                    }
                    if ui.button("Close").clicked() {
                        action = Some(UpdateAction::Close);
                    }
                });
            }
            _ => {}
        }
    });
    // Esc or clicking outside counts as Later while it's only an offer.
    if response.should_close() && action.is_none() {
        action = dismiss_action(&state, auto);
    }
    if let Some(action) = action {
        app.apply_update_action(action);
        // The next frame's tick starts the installer after "Install now".
        ctx.request_repaint();
    }
    if matches!(state, UpdateState::Downloading { .. }) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::test_support::{click, open, test_app};
    use super::*;
    use crate::update::worker::{Timing, UpdateWorker};
    use gpui_kit::TestAppContext;

    /// A worker that never checks on its own, so its unreachable feed is never asked.
    pub fn idle_worker(dir: &std::path::Path) -> UpdateWorker {
        UpdateWorker::start_with_timing(
            "http://127.0.0.1:9/".into(),
            current_version(),
            false,
            std::sync::Arc::new(|| {}),
            Timing {
                first: Duration::from_secs(3600),
                interval: Duration::from_secs(3600),
                download_dir: dir.join("downloads"),
            },
        )
    }

    pub fn failed_handoff() -> Handoff {
        Handoff::Failed {
            update: Update {
                version: Version::new(9, 0, 0),
                url: String::new(),
                size: 1,
                sha256: String::new(),
                page: String::new(),
            },
            reason: "The installer didn't start in time.".into(),
        }
    }

    #[gpui_kit::test]
    fn failed_handoff_close_clears_it(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.updater = Some(idle_worker(d.path()));
        app.handoff = Some(failed_handoff());
        let (view, cx) = open(cx, app);
        click(cx, "update-close");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.handoff.is_none());
            assert_eq!(app.open_dialog, None, "the dialog went away");
        });
    }

    fn available(manual: bool) -> UpdateState {
        UpdateState::Available {
            update: Update {
                version: Version::new(0, 3, 0),
                url: String::new(),
                size: 1,
                sha256: String::new(),
                page: String::new(),
            },
            manual,
        }
    }

    #[test]
    fn dialog_waits_for_focus() {
        let s = available(false);
        assert!(!dialog_should_show(&s, true, false, 100, None), "hidden");
        assert!(
            !dialog_should_show(&s, false, true, 100, None),
            "not focused"
        );
        assert!(dialog_should_show(&s, true, true, 100, None));
        assert!(
            !dialog_should_show(&s, true, true, 100, Some(200)),
            "snoozed"
        );
        assert!(!dialog_should_show(
            &UpdateState::UpToDate,
            true,
            true,
            100,
            None
        ));
    }

    #[test]
    fn manual_check_shows_without_focus() {
        assert!(dialog_should_show(
            &available(true),
            false,
            true,
            100,
            Some(200)
        ));
    }

    #[test]
    fn available_copy() {
        assert_eq!(
            available_text(&Version::new(0, 3, 0), &Version::new(0, 2, 0)),
            "vSoundboard 0.3.0 is available (you have 0.2.0)."
        );
    }

    #[test]
    fn handoff_never_fails_after_quitting() {
        use mpsc::TryRecvError::{Disconnected, Empty};
        assert_eq!(handoff_step(false, Ok(true)), HandoffStep::Quit);
        assert_eq!(handoff_step(false, Ok(false)), HandoffStep::Failed);
        assert_eq!(handoff_step(false, Err(Disconnected)), HandoffStep::Failed);
        assert_eq!(handoff_step(false, Err(Empty)), HandoffStep::Wait);
        // After the installer was found, the helper thread's channel closes; that must not
        // be read as a failure (it would wipe attempted_version and hide a failed install).
        assert_eq!(handoff_step(true, Err(Disconnected)), HandoffStep::Done);
        assert_eq!(handoff_step(true, Err(Empty)), HandoffStep::Done);
    }

    #[test]
    fn install_only_starts_by_itself_when_watched() {
        let now = Instant::now();
        assert!(auto_install(Some(now - Duration::from_millis(200)), now));
        assert!(
            !auto_install(Some(now - Duration::from_secs(10)), now),
            "window was hidden"
        );
        assert!(!auto_install(None, now));
    }

    #[test]
    fn dismiss_only_for_offers() {
        let update = Update {
            version: Version::new(0, 3, 0),
            url: String::new(),
            size: 10,
            sha256: String::new(),
            page: String::new(),
        };
        let ready = UpdateState::Ready {
            update: update.clone(),
            path: "setup.exe".into(),
        };
        assert_eq!(
            dismiss_action(&available(false), false),
            Some(UpdateAction::Later)
        );
        assert_eq!(dismiss_action(&ready, false), Some(UpdateAction::Later));
        assert_eq!(dismiss_action(&ready, true), None, "installing by itself");
        let downloading = UpdateState::Downloading { update, done: 1 };
        assert_eq!(dismiss_action(&downloading, false), None);
    }

    #[test]
    fn later_snoozes_for_a_day() {
        let d = tempfile::tempdir().unwrap();
        let mut app = test_app(d.path());
        app.apply_update_action(UpdateAction::Later);
        let until = app.config.updates.snoozed_until.unwrap();
        assert!(until >= now_secs() + SNOOZE_SECS - 1, "{until}");
        let saved = crate::config::load(&app.config_path).into_config();
        assert_eq!(saved.updates.snoozed_until, Some(until), "saved");
    }

    #[test]
    fn no_updater_never_wants_dialog() {
        let d = tempfile::tempdir().unwrap();
        let app = test_app(d.path());
        assert!(!app.update_dialog_wanted(now_secs()));
    }

    #[test]
    fn status_lines() {
        let v = Version::new(0, 2, 0);
        assert_eq!(
            status_text(&UpdateState::UpToDate, &v, true),
            "You're up to date (vSoundboard 0.2.0)"
        );
        assert_eq!(status_text(&UpdateState::Idle, &v, false), ONLY_INSTALLED);
        assert_eq!(
            status_text(&available(false), &v, true),
            "vSoundboard 0.3.0 is available"
        );
        assert_eq!(
            status_text(&UpdateState::CheckFailed("HTTP 500".into()), &v, true),
            "Couldn't check for updates: HTTP 500"
        );
    }
}
