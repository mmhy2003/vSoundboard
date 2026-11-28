//! Helpers for the UI tests: an app on a throwaway engine, and a GPUI window to click it in.

use std::path::Path;
use std::sync::Arc;

use gpui_kit::{
    AppContext, Bounds, Entity, Modifiers, MouseButton, Point, TestAppContext, VisualTestContext,
    WindowBounds, WindowOptions, px, size,
};

use super::SoundboardApp;
use crate::audio::SharedParams;
use crate::audio::engine::{self, EngineCommand};
use crate::config::{Config, DeviceNames};

/// An app with default settings saved to `dir/config.json`.
pub fn test_app(dir: &Path) -> SoundboardApp {
    let eng = engine::start(
        DeviceNames::default(),
        Vec::new(),
        Arc::new(SharedParams::default()),
        Arc::new(|| {}),
    );
    SoundboardApp::new(Config::default(), dir.join("config.json"), eng)
}

/// Swap the engine's command channel for one the test can read.
pub fn tap_engine(app: &mut SoundboardApp) -> crossbeam_channel::Receiver<EngineCommand> {
    let (tx, rx) = crossbeam_channel::unbounded();
    app.engine.tx = tx;
    rx
}

/// Shows `app` in a 680×480 window under GPUI Kit's Root, as the real app does.
pub fn open(
    cx: &mut TestAppContext,
    app: SoundboardApp,
) -> (Entity<SoundboardApp>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(680.), px(480.)),
        })),
        ..Default::default()
    };
    let (window, view) = cx.update(|cx| {
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let mut app = app;
                app.init_view(window, cx);
                app
            })
        })
        .expect("open the test window")
    });
    let cx = VisualTestContext::from_window(window, cx).into_mut();
    cx.run_until_parked();
    (view, cx)
}

/// Clicks the middle of the element with test id `id`.
pub fn click(cx: &mut VisualTestContext, id: &str) {
    let at = center_of(cx, id);
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

/// Right-clicks the middle of the element with test id `id`.
#[allow(dead_code, reason = "the pad and tab menu tests use it")]
pub fn right_click(cx: &mut VisualTestContext, id: &str) {
    let at = center_of(cx, id);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

fn center_of(cx: &mut VisualTestContext, id: &str) -> Point<gpui_kit::Pixels> {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    // debug_bounds wants a 'static key; a few leaked bytes per click are fine in tests.
    let key: &'static str = id.to_string().leak();
    cx.debug_bounds(key)
        .unwrap_or_else(|| panic!("no element with test id {id:?} is drawn"))
        .center()
}
