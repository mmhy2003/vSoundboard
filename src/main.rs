#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use vsoundboard::audio::{SharedParams, devices, engine};
use vsoundboard::cli;
use vsoundboard::config::{self, LoadOutcome};
use vsoundboard::single_instance;
use vsoundboard::ui::{self, SoundboardApp};
use vsoundboard::update;

fn main() {
    let args = cli::parse(std::env::args());
    if args.check_vbcable {
        let found = devices::find_cable(&devices::list_outputs()).is_some();
        std::process::exit(if found { 0 } else { 1 });
    }
    let Some(_instance) = single_instance::acquire("vSoundboard") else {
        // A second launch brings the running copy forward, unless it's the hidden autostart one.
        if !args.minimized {
            single_instance::show_existing("vSoundboard");
        }
        return;
    };
    let path = config::config_path();
    let outcome = config::load(&path);
    let notice = match &outcome {
        LoadOutcome::RecoveredFromCorrupt { backup, .. } => Some(format!(
            "Your settings file was damaged, so vSoundboard started fresh. The old file was kept as {}.",
            backup.display()
        )),
        LoadOutcome::Unreadable { error, .. } => Some(format!(
            "Couldn't read your settings ({error}). Changes won't be saved this time; restart vSoundboard to try again."
        )),
        _ => None,
    };
    let read_only = matches!(outcome, LoadOutcome::Unreadable { .. });
    let mut cfg = outcome.into_config();

    // Updates: clean up old downloads, then say whether the last update landed.
    let _ = std::fs::remove_dir_all(update::worker::download_dir());
    let running = ui::current_version();
    let (update_notice, update_link) = match update::startup_notice(
        &running,
        cfg.updates.attempted_version.as_deref(),
        cfg.last_run_version.as_deref(),
    ) {
        update::StartupNotice::Updated(v) => (Some(format!("Updated to vSoundboard {v}.")), None),
        update::StartupNotice::Failed(v) => {
            cfg.updates.snoozed_until = Some(ui::now_secs() + update::SNOOZE_SECS);
            (
                Some(format!(
                    "The update to vSoundboard {v} didn't install. You can download it manually from GitHub."
                )),
                Some(update::RELEASES_PAGE.to_string()),
            )
        }
        update::StartupNotice::None => (None, None),
    };
    cfg.updates.attempted_version = None;
    cfg.last_run_version = Some(running.to_string());
    if !read_only {
        let _ = config::save(&path, &cfg);
    }
    let notice = notice.or(update_notice);
    let can_install = std::env::current_exe()
        .map(|exe| update::is_installed_copy(&exe, update::install_location().as_deref()))
        .unwrap_or(false);
    let feed = args.update_feed.clone();
    if !read_only
        && ui::first_run_defaults(
            &mut cfg,
            &devices::list_outputs(),
            devices::default_input_name(),
            devices::default_output_name(),
        )
    {
        let _ = config::save(&path, &cfg);
    }

    let (wake, wake_rx) = ui::wake_channel();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            let params = Arc::new(SharedParams::from_config(&cfg));
            let eng = engine::start(
                cfg.devices.clone(),
                ui::engine_pads(&cfg),
                params,
                ui::waker(&wake),
            );
            let mut app = SoundboardApp::new(cfg, path, eng);
            app.notice = notice;
            app.read_only = read_only;
            // A hidden start (autostart) stays in the tray until shown.
            app.focused = !args.minimized;
            app.visible = !args.minimized;
            app.check_files();
            app.enable_hotkeys();
            app.enable_tray(wake.clone());
            app.notice_link = update_link;
            app.can_install = can_install;
            app.updater = Some(update::worker::UpdateWorker::start(
                feed.unwrap_or_else(|| update::API_URL.to_string()),
                running,
                can_install && app.config.updates.auto_check,
                ui::waker(&wake),
            ));
            let options = WindowOptions {
                // single_instance::show_existing finds the window by this exact title.
                titlebar: Some(TitlebarOptions {
                    title: Some("vSoundboard".into()),
                    ..TitleBar::title_bar_options()
                }),
                app_owns_titlebar_drag: true,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(680.), px(480.)),
                    cx,
                ))),
                window_min_size: Some(size(px(360.), px(300.))),
                show: !args.minimized,
                focus: !args.minimized,
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    app.attach_window(wake_rx, window, cx);
                    app
                })
            })
            .expect("open the window");
        });
}
