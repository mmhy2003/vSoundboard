# VSB-2: move the UI from egui to GPUI & GPUI Kit — implementation plan

## Goal
vSoundboard's window is drawn with GPUI + GPUI Kit (`gpui-kit =0.11.0`) in the refreshed look of mockup v3, with a new System / Light / Dark theme setting. eframe/egui are removed, and README, CONTRIBUTING and AGENTS describe the new stack.

## Architecture
`SoundboardApp` stays the single owner of state and actions. It gains `impl Render` (GPUI root view, mounted under GPUI Kit's `Root` by `gpui_kit::open_window`). Stateful GPUI Kit controls (`SliderState`, `SelectState`, `InputState`) live in a `Widgets` struct held as `Option<Widgets>`, so `SoundboardApp::new` still needs no window and the existing tests run as they do now. Window lifecycle (wake channel, refresh timer, close to tray, focus, quit) is wired in `attach_window`. Win32 window calls live only in `src/ui/window.rs`.

**Transition strategy.** Steps 6–13 add the GPUI drawing *next to* the egui drawing: `SoundboardApp` implements both `eframe::App` and `gpui::Render`, and `main.rs` keeps running egui. Logic that both need is pulled out into `SoundboardApp` methods or pure functions once, and the egui code calls them too (no copy-paste). Step 14 switches `main.rs` to GPUI and deletes every line of egui in one go. So every step builds, passes `make check`, and leaves a working app.

## Repo facts (checked at `54153df`)
- One crate, `vsoundboard`: lib (`src/lib.rs`, `pub mod ui` etc.) + bin (`src/main.rs`). Tests are unit tests inside modules. The checks are `make check` = `cargo fmt -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --lib --bins` (same as `.github/workflows/build.yml`). No check needs a container, so there is no megoocolab.toml step.
- egui is used in `src/main.rs`, `src/tray.rs`, `src/hotkeys.rs`, `src/ui/{mod,board,bottom_bar,settings,groups,capture,update_dialog}.rs`, plus `Cargo.toml`, `README.md` ("Built with"), `CONTRIBUTING.md` (layout table).
- `single_instance::show_existing("vSoundboard")` finds the running window with `FindWindowW(null, "vSoundboard")`, so the GPUI window's Win32 title **must** be exactly `vSoundboard`.
- `build.rs` embeds `assets/vsoundboard.ico` with `winresource`. `icon::icon_rgba(size)` is used by the tray (and today by the egui window icon).
- The engine and the updater take a wake callback (`Arc<dyn Fn() …>`, see `engine::start` and `UpdateWorker::start`); these signatures do not change.
- Commit style: `feat(ui): … (VSB-2)`, `refactor(…)`, `docs: … (VSB-2)`, `build: … (VSB-2)`; every commit ends with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Work happens on branch `megoo/VSB-2-migrate-from-egui-to-rune`; the PR targets `develop`. Nothing from `docs/superpowers/` or `.megoocolab/` is touched.

## Conventions for every step
- **Gate** before each commit: `cargo fmt -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --lib --bins`. All must pass.
- **GPUI Kit names** in this plan come from the GPUI Kit docs, not a compiler. Step 1's spike records the real names in `examples/gpui_spike.rs` and in its commit message (`git log --grep "VSB-2 spike" --format=%B`). When a name here differs from the pinned 0.11.0 API, use the real one and keep the behaviour, the method names on `SoundboardApp` and the tests.
- **Test ids.** Every element a test clicks gets `.test_id("…")` (R1). Ids are kebab-case and stable: `pin`, `devices`, `back`, `pad-<id>`, `tab-<index>`, `new-group`, `add-sound`, `stop`, `mode-normal`, `mode-golive`, `theme-system|light|dark`, `dialog-ok`, `dialog-cancel`, `capture-clear`, `notice-close`.
- **Tests never click** `add-sound` (opens the native file dialog) or links.
- A commit touches only the files its step lists (plus `Cargo.lock` when dependencies change).

## File map
| File | Change | Responsibility |
|---|---|---|
| `Cargo.toml`, `Cargo.lock` | modify | add `gpui-kit = "=0.11.0"`, `raw-window-handle = "0.6"`, `futures = "0.3"`; dev `gpui-kit` with `test-support`; `[profile.release] strip = "symbols"`; remove `eframe` (step 14) |
| `.github/workflows/build.yml` | modify | `cmake --version` step |
| `examples/gpui_spike.rs` | new (step 1), deleted (step 15) | proves the Windows risks; reference for real API names |
| `src/hotkeys.rs` | modify | `from_keystroke`, `numpad_held(&str)`; egui functions removed in step 14 |
| `src/config.rs` | modify | `ThemeChoice`, `Config::theme` |
| `src/ui/theme.rs` | new | `mode_for`, `system_is_dark`, `apply` |
| `src/ui/window.rs` | new | `hwnd_of`, `hide`, `show_and_focus`, `set_topmost`, `is_visible` |
| `src/ui/test_support.rs` | new, `#[cfg(test)]` | `test_app`, `tap_engine`, `open`, `click`, `right_click` |
| `src/ui/mod.rs` | modify | `TestId`, `keycap`, `Widgets`, `init_view`, `impl Render`, dialog host, `Gain`/`set_gain`, `pin_window`, `progress`, `refresh_interval`, `close_action`, wake channel, `attach_window`, `tick`, `shutdown` |
| `src/ui/board.rs` | modify | title bar, tabs row, notice, pad cards, empty state, drag/drop, menus, rename dialog |
| `src/ui/bottom_bar.rs` | modify | now playing + progress, Stop, sliders, Normal/Go Live |
| `src/ui/settings.rs` | modify | Devices screen, `status_tone`, theme picker, switches |
| `src/ui/groups.rs` | modify | tab menu, group dialogs, `submit_group_name` |
| `src/ui/capture.rs` | modify | capture dialog, `capture_key`, `save_capture`, `cancel_capture` |
| `src/ui/update_dialog.rs` | modify | update dialog, `UpdateAction`, `apply_update_action`, `tick_update`, `dismiss_action` |
| `src/tray.rs` | modify | takes `Wake` instead of `egui::Context` |
| `src/main.rs` | modify | GPUI application start |
| `README.md`, `CONTRIBUTING.md`, `AGENTS.md`, `docs/images/*.png` | modify | docs and screenshots |

## Screen reference (mockup v3, refreshed look)
Build agents cannot see the mockup; this is the layout to build. Use GPUI Kit stock components and the active theme's colors (no custom palette).
- **Title bar** (`TitleBar`, the window's own title bar): logo (`assets/logo.png`, 18 px), "vSoundboard", spacer, 📌 ghost toggle button (selected look while pinned, tooltip "Keep vSoundboard above other windows"), "⚙ Devices" button. Window controls come from `TitleBar`.
- **Tabs row**: `TabBar` with one tab per group (selected = `config.selected_group`), a "+" ghost button (tooltip "New group") right after the tabs, and a primary "+ Add sound" button on the right.
- **Notice banner** under the tabs when `notice` is set: warning colored strip, text, optional "Open" link (`notice_link`), ✕ (`notice-close`).
- **Pad grid**: cards ≥140×64 px, 8 px gap, 12 px padding, `grid_columns(width)` columns. A card shows the name (wraps, 2 lines max) and, bottom-right, a keycap with the shortcut label or "—". Playing card: accent border plus a 3 px progress line along its bottom edge. Card with an error: muted text, warning icon, tooltip with the message. Card being dragged: 40 % opacity. Drop marker: 3 px accent line on the left or right edge (`marker_after`).
- **Empty state**: centered "Drop MP3, WAV, OGG or FLAC files here, or click “+ Add sound”."
- **Bottom bar**: "▶ name  1:05 / 3:20" (or "Nothing playing") with a thin progress line under it; "■ Stop" button with its keycap; "Sounds" and "Mic" sliders (no value text); segmented Normal / Go Live (`ButtonGroup`, Go Live tooltip = the existing text).
- **Devices screen**: header row "← Back", "Devices", "⟳ Refresh". Cards, scrolling vertically: *Audio devices* (Microphone, Virtual mic (to Discord), Headphones: label, `Select` 320 px with "(none)" first, status dot + `status_text`); `NO_CABLE` warning + `VB_CABLE_URL` link when no cable; *Headphones volume* slider and "Mic delay added: ~N ms"; *Shortcuts* (Stop, Go Live switch: label, keycap, "Change…"); *Appearance* (Theme: segmented System / Light / Dark); *General* (`Switch` "Start with Windows (in the tray)", `Switch` "Automatically check for updates" disabled unless `can_install`, "Check for updates" + `status_text`, `version_label()` muted); *Setting up Discord* (`DISCORD_HELP`, `PTT_HELP`, `GO_LIVE_HELP`).
- **Dialogs** (`Dialog`, 420 px max): Rename sound (Input, OK/Cancel); New group / Rename group (Input, error text in danger color, OK/Cancel); Delete group (prompt, danger "Delete"/Cancel); Shortcut capture (title "Press the keys for “X”", hint "Hold Ctrl, Shift or Alt if you like, then press a key. Esc cancels.", error in danger color, Clear/Cancel); Update (states as in `update_dialog.rs`, download uses `Progress`).
- **Menus** (`context_menu`): pad: Rename, Set shortcut…, Volume (slider in the menu, or "Volume…" opening a popover with the slider — spike decides), separator, Remove. Tab: Rename, Delete (disabled when only one group).

## Reference code
Written against the docs, not compiled. Keep the names, signatures and tests; fix bodies where the compiler disagrees.

### R1. Test ids, keycap, test support
```rust
// src/ui/mod.rs
pub(crate) trait TestId: Sized {
    fn test_id(self, id: impl Into<String>) -> Self;
}
impl<E: gpui::InteractiveElement> TestId for E {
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
pub(crate) fn keycap(label: impl Into<SharedString>, cx: &App) -> Div;

// src/ui/test_support.rs  (#[cfg(test)] mod test_support; in ui/mod.rs)
pub fn test_app(dir: &Path) -> SoundboardApp;        // moved from ui::tests::app
pub fn tap_engine(app: &mut SoundboardApp) -> crossbeam_channel::Receiver<EngineCommand>; // moved
pub fn open(cx: &mut TestAppContext, app: SoundboardApp)
    -> (Entity<SoundboardApp>, &mut VisualTestContext); // gpui_kit::init, window 680x480 under Root, init_view
pub fn click(cx: &mut VisualTestContext, id: &str);       // debug_bounds(id) -> simulate_click(center)
pub fn right_click(cx: &mut VisualTestContext, id: &str); // MouseDown/Up with MouseButton::Right
```

### R2. Key names for `from_keystroke`
Compare `key.to_ascii_lowercase()`:
`"a"…"z"` → `KeyA…KeyZ`; `"0"…"9"` → `Digit0…Digit9` (with `numpad`: `Numpad0…Numpad9`); `"f1"…"f24"` → `F1…F24`; `up/down/left/right` → `Arrow*`; `space, insert, delete, home, end, pageup, pagedown, enter, backspace, tab`; `"-" "=" "," "." "/" "\\" ";" "'" "`" "[" "]"` → `Minus Equal Comma Period Slash Backslash Semicolon Quote Backquote BracketLeft BracketRight`; with `numpad`: `"+"`→`NumpadAdd`, `"-"`→`NumpadSubtract`, `"/"`→`NumpadDivide`, `"."`→`NumpadDecimal`. Pause, Scroll Lock, Print Screen, Media Play/Pause, Media Stop, Media Next, Media Previous use the names the spike logged (step 1). Anything else, including modifier names (`control`, `shift`, `alt`, `platform`) → `None`. Modifiers passed in are `global_hotkey::hotkey::Modifiers` (CONTROL, SHIFT, ALT only; Win is ignored, as today). Escape is not mapped (capture handles it).

### R3. `src/ui/window.rs`
```rust
//! The only place with Win32 calls on vSoundboard's own window.
pub fn hwnd_of(window: &gpui::Window) -> Option<isize>;   // raw_window_handle::HasWindowHandle -> RawWindowHandle::Win32(h) => h.hwnd.get()
pub fn hide(hwnd: isize);                                 // ShowWindow(SW_HIDE)
pub fn show_and_focus(hwnd: isize);                       // ShowWindow(SW_SHOW); if IsIconic: SW_RESTORE; SetForegroundWindow
pub fn set_topmost(hwnd: isize, on: bool);                // SetWindowPos(HWND_TOPMOST | HWND_NOTOPMOST, 0,0,0,0, SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)
pub fn is_visible(hwnd: isize) -> bool;                   // IsWindowVisible
pub fn is_topmost(hwnd: isize) -> bool;                   // GetWindowLongPtrW(GWL_EXSTYLE) & WS_EX_TOPMOST
// Only if the spike found the exe icon missing on the title bar/taskbar:
pub fn set_icon(hwnd: isize);                              // CreateIconFromResourceEx/CreateIcon from icon::icon_rgba(32/64) -> WM_SETICON ICON_SMALL/ICON_BIG
```

### R4. `src/ui/theme.rs`
```rust
use gpui_kit::component::{Theme, ThemeMode};
use crate::config::ThemeChoice;
pub fn mode_for(choice: ThemeChoice, system_dark: bool) -> ThemeMode {
    match choice {
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::System if system_dark => ThemeMode::Dark,
        ThemeChoice::System => ThemeMode::Light,
    }
}
pub fn system_is_dark(window: &Window) -> bool; // matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark)
pub fn apply(choice: ThemeChoice, window: &mut Window, cx: &mut App) {
    Theme::change(mode_for(choice, system_is_dark(window)), Some(window), cx);
}
```

### R5. Lifecycle (step 14)
```rust
// src/ui/mod.rs
pub type Wake = futures::channel::mpsc::UnboundedSender<()>;
pub type WakeRx = futures::channel::mpsc::UnboundedReceiver<()>;
pub fn wake_channel() -> (Wake, WakeRx) { futures::channel::mpsc::unbounded() }
/// The callback the engine and the updater call instead of request_repaint.
pub fn waker(wake: &Wake) -> Arc<dyn Fn() + Send + Sync> { let w = wake.clone(); Arc::new(move || { let _ = w.unbounded_send(()); }) }

/// How often to refresh without a wake-up; None = only on wake-ups.
pub fn refresh_interval(playing: bool, checking: bool, transferring: bool) -> Option<Duration> {
    if transferring { Some(Duration::from_millis(100)) }       // download running or handoff waiting
    else if playing || checking { Some(Duration::from_millis(200)) }
    else { None }
}
#[derive(Debug, PartialEq, Eq)] pub enum CloseAction { Hide, Quit }
pub fn close_action(has_tray: bool, quitting: bool) -> CloseAction {
    if has_tray && !quitting { CloseAction::Hide } else { CloseAction::Quit }
}

impl SoundboardApp {
    /// Called once from the open_window closure.
    pub fn attach_window(&mut self, wake_rx: WakeRx, window: &mut Window, cx: &mut Context<Self>) {
        self.init_view(window, cx);
        self.hwnd = window::hwnd_of(window);
        if let Some(h) = self.hwnd { window::set_topmost(h, self.config.always_on_top); }
        theme::apply(self.config.theme, window, cx);
        cx.observe_window_activation(window, |this, window, cx| this.focus_changed(window.is_window_active(), cx)).detach();
        cx.observe_window_appearance(window, |this, window, cx| if this.config.theme == ThemeChoice::System { theme::apply(this.config.theme, window, cx) }).detach();
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| this.update(cx, |app, _| app.close_requested()).unwrap_or(true));
        cx.on_app_quit(|this, _| { this.shutdown(); async {} }).detach();
        cx.spawn_in(window, async move |this, cx| {   // wake + refresh loop
            let mut rx = wake_rx;
            loop {
                let wait = this.update(cx, |a, _| a.refresh_wait())?;
                let woke = match wait {
                    Some(d) => futures::select_biased! { w = rx.next() => w.is_some(), _ = cx.background_executor().timer(d).fuse() => true },
                    None => rx.next().await.is_some(),
                };
                if !woke { break; }
                while let Ok(Some(())) = rx.try_next() {}
                this.update_in(cx, |a, window, cx| a.tick(window, cx))?;
            }
            anyhow::Ok(())
        }).detach();
    }
    /// Drain engine events, act on tray requests and the update/handoff state, then redraw.
    pub fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>);
    pub fn close_requested(&mut self) -> bool; // window_focus_lost(); Hide => hide hwnd, visible=false, false; Quit => true
    pub fn focus_changed(&mut self, active: bool, cx: &mut Context<Self>); // focused=active; if active {visible=true} else {window_focus_lost()}; notify
    pub fn shutdown(&mut self); // body of today's on_exit
}
```
If closing the last window does not end the GPUI app (spike), `attach_window` also registers `cx.on_window_closed(|cx| if cx.windows().is_empty() { cx.quit() })`.

### R6. Dialog host (step 9; extended in 12 and 13)
```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogKind { Capture, Rename, Group, Update }   // Capture added in step 12, Update in 13
impl SoundboardApp {
    /// The dialog the state asks for, in priority order Capture > Rename > Group > Update.
    pub fn wanted_dialog(&self) -> Option<DialogKind>;
    /// Esc, overlay click or ✕: the same as Cancel / Later.
    pub fn dialog_dismissed(&mut self, kind: DialogKind);
    /// Open/close GPUI Kit dialogs so that `open_dialog == wanted_dialog()`.
    fn sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>);
}
// field: open_dialog: Option<DialogKind>
```
`render` ends with: `if self.wanted_dialog() != self.open_dialog { let e = cx.entity(); window.defer(cx, move |w, cx| e.update(cx, |a, cx| a.sync_dialog(w, cx))); }`. `sync_dialog` closes the open one (`window.close_dialog(cx)`), then opens the wanted one with `window.open_dialog(cx, …)` whose builder reads the entity (`e.read(cx)`) each frame and whose buttons call `e.update(cx, …)`. `on_close` of each dialog: if the app still wants that kind, call `dialog_dismissed(kind)`; always set `open_dialog = None`.

## Steps
1. Spike: add GPUI Kit and prove the Windows risks
2. Hotkeys: `from_keystroke` and `numpad_held(&str)` for GPUI key names
3. Config: add the theme setting
4. Theme module: `ThemeChoice` → GPUI Kit `ThemeMode`
5. Window module: Win32 calls on the HWND
6. GPUI root view: title bar, notice banner, screen switch, test harness
7. Board: pad card grid, empty state, click to play, file drop and drag to reorder
8. Board: group tabs, Add sound, pad and tab context menus
9. Dialog host with the rename-sound and group dialogs
10. Bottom bar on GPUI
11. Devices screen on GPUI with the theme picker
12. Shortcut capture dialog on GPUI
13. Update dialog on GPUI
14. Run the app on GPUI and remove egui
15. Docs, screenshots and the manual checklist

The full detail of each step is in the `steps` list (it goes to that step's build agent).

## Final verification
```
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test --lib --bins
cargo build --release
make installer
rg -n "egui|eframe" src Cargo.toml README.md CONTRIBUTING.md AGENTS.md examples   # no hits
```
Then the manual checklist from step 15 is run on Windows and pasted into the PR, and CI (`build.yml`, including the `cmake --version` step) passes on the PR into `develop`.

## Requirement → step
- GPUI Kit pinned `=0.11.0`, raw-window-handle, strip, CMake in CI: 1
- Spike items (hidden start, HWND hide/show, icon, tray/hotkey events, file drop, Arabic/glyphs, menu custom element, window title for FindWindowW): 1, used in 5, 7, 8, 14
- `from_keystroke`, `numpad_held(&str)`, ported tests: 2, 14
- `ThemeChoice` config + tests: 3; mapping + apply: 4; picker: 11; live Windows switch: 14
- `window.rs` hide/show/topmost/(icon): 5, 14
- Root view, title bar with 📌 and ⚙ Devices, notice: 6
- Pad cards, empty state, drop files, drag reorder with `marker_after`, Esc: 7
- TabBar, "+", "+ Add sound" via rfd, pad/tab menus, pad volume: 8
- Dialogs (rename, group, capture, update with `Progress`): 9, 12, 13
- Bottom bar with progress, keycap, sliders (save on drag end or 300 ms debounce), Normal/Go Live: 10
- Devices screen with Selects, status dots, switches, check for updates: 11
- Wake channel, refresh timer, close to tray, quit handler, focus observer, `--minimized`, tray `Wake`: 14
- GPUI view tests (pad click sends PlayPad, tab selects group, close hides with a tray): 7, 8, 14
- Docs (README text + both screenshots, CONTRIBUTING, AGENTS), manual checklist: 15
