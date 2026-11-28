# VSB-2: move the UI from egui to GPUI & GPUI Kit

## Goal
vSoundboard's window is drawn with GPUI and GPUI Kit instead of egui/eframe, with the refreshed look in mockup v3. Every feature behaves as it does today, plus one new setting: a System / Light / Dark theme picker. README, CONTRIBUTING and AGENTS describe the new stack.

## Decisions
- **Framework: GPUI & GPUI Kit, not Rune.** The task named Rune; when asked, you chose "GPUI & GPUI Kit instead". That is `gpui-kit` by Longbridge, on crates.io (0.11.0, Apache-2.0). It re-exports GPUI (pinned by the kit to `gpui-pre =0.3.14`), so we list one dependency.
- **Look: B, Refreshed** (you picked it over a faithful port). Mockup v3 is the reference for every screen and dialog.
- **Theme: follow Windows, plus a System / Light / Dark picker on the Devices screen** (your form answer).
- **Docs: living docs only** (README text and both screenshots, CONTRIBUTING, AGENTS). The dated specs and plans in `docs/superpowers/` stay as history.
- **No version bump here.** You release later as usual.
- **Keep `tray-icon`, `global-hotkey` and `rfd`.** GPUI's docs show no tray API, and these already work on a Win32 message loop. Stated in the last question; no objection.
- **Pin `gpui-kit` exactly (`=0.11.0`).** It releases about weekly and each release may pin a different GPUI snapshot, so upgrades are deliberate.
- **Window control through the HWND.** GPUI has no documented hide/show or runtime always-on-top. `Window` gives the Win32 handle through `raw-window-handle`, and the repo already depends on `windows-sys` with `Win32_UI_WindowsAndMessaging`. Rejected: closing and reopening the GPUI window for the tray, because it would drop view state and focus handling for no gain.

## Architecture
The split that exists today stays: `SoundboardApp` holds state and actions with no drawing code, and `src/ui/*` draws it. Only the drawing layer and the entry point change. `src/audio/`, `src/update/`, `src/config.rs` (one field added), `autostart.rs`, `single_instance.rs`, `cli.rs` and `icon.rs` are untouched.

| File | Change |
|---|---|
| `Cargo.toml` | Remove `eframe`. Add `gpui-kit = "=0.11.0"` and `raw-window-handle = "0.6"`. Add `[profile.release] strip = "symbols"` (GPUI binaries are large). |
| `src/main.rs` | Startup logic unchanged up to the window. Then `gpui_kit::application().with_assets(..).run(..)`, `gpui_kit::init(cx)`, apply the theme, `gpui_kit::open_window` with title, 680×480 size, 360×300 minimum, `TitleBar::title_bar_options()`, and `show: false, focus: false` when `--minimized`. The egui font fallback and the off-screen start trick are deleted. |
| `src/ui/mod.rs` | `SoundboardApp` becomes the GPUI root view (`impl Render`). All its action methods and their tests stay. `logic`/`ui`/`on_exit` are replaced by: a wake task, an activation observer, a close handler and an app-quit handler (below). `window_level` is removed. `grid_columns` is removed if the CSS-style grid makes it unused. |
| `src/ui/window.rs` (new) | The only place with window Win32 calls: `hwnd_of(&Window)`, `hide`, `show_and_focus`, `set_topmost(bool)`. |
| `src/ui/theme.rs` (new) | `ThemeChoice` → GPUI Kit `ThemeMode`; applies it at start, on picker change, and when Windows' appearance changes while the choice is System. |
| `src/ui/board.rs` | Title bar (logo, name, 📌 toggle, ⚙ Devices), group `TabBar` with "+" and "+ Add sound", notice banner, pad card grid, empty state, drag and drop, pad context menu, rename dialog. |
| `src/ui/bottom_bar.rs` | Now playing with a progress line, Stop with its keycap, Sounds and Mic sliders, Normal / Go Live segmented switch with the existing tooltip. |
| `src/ui/settings.rs` | Devices screen from mockup v3: three `Select`s with status dots, headphones slider, shortcut rows with keycaps, Theme picker, two switches, Check for updates, Discord tips. Pure functions and their tests stay. |
| `src/ui/groups.rs`, `capture.rs`, `update_dialog.rs` | Same rules and pure functions; dialogs drawn with GPUI Kit `Dialog`, `Input`, `Progress`. |
| `src/hotkeys.rs` | `from_egui`, `egui_mods`, `numpad_held(egui::Key)` are replaced by `from_keystroke(key: &str, mods, numpad: bool) -> Option<HotKey>` and `numpad_held(key: &str)`, covering the same keys. Tests are ported one for one. |
| `src/tray.rs` | Takes a wake `Sender<()>` instead of an `egui::Context`. Otherwise the same. |
| `README.md`, `CONTRIBUTING.md`, `AGENTS.md` | See Docs. |

**How the pieces connect**
- **Waking the UI.** Today the engine, the updater and the tray call `ctx.request_repaint()`. They get a closure that sends on one channel. A task started with `cx.spawn` awaits it, then drains engine events, reads tray requests and calls `cx.notify()`. The engine and updater signatures (`Arc<dyn Fn()>`) do not change.
- **Timed refresh.** While a sound plays, an update check runs, a download runs or the installer handoff waits, a foreground timer notifies every 100–200 ms, as the `request_repaint_after` calls do now.
- **Close to tray.** `on_window_should_close` returns `false` and hides the window when the tray icon exists and we are not quitting. Quit (tray menu, installer handoff) sets `quitting` and calls `cx.quit()`. The app-quit handler does what `on_exit` does: store the mode, persist, shut the engine down.
- **Focus.** `observe_window_activation` replaces the egui focus input. It cancels an open shortcut capture on focus loss and feeds `dialog_should_show(focused, ..)`.
- **Always on top.** The 📌 button calls `set_topmost` and persists. It is applied once after the window opens.
- **Sliders.** Each slider is a `SliderState` entity. `SliderEvent::Change` updates the config and the engine gain. Saving happens when the drag ends; if GPUI Kit gives no drag-end event, a 300 ms debounce after the last change saves instead.
- **Pad menu volume.** The mockup shows a slider inside the right-click menu. If the menu cannot host a custom element, it becomes a "Volume…" item that opens a small popover with the same slider. The spike decides.
- **Dropped files.** `on_drop::<ExternalPaths>` on the root element calls `add_files`. Pad reordering uses `on_drag` / `drag_over` / `on_drop` with a pad-id payload and keeps `marker_after`.
- **Shortcut capture.** The dialog takes focus and reads `on_key_down`. Esc cancels. Because GPUI reports a key name with no numpad flag, `numpad_held` keeps using `GetAsyncKeyState`, as today.
- **Add sound.** Stays on `rfd` with the Audio filter. Links open with GPUI's `open_url`.

**Build order.** Step 1 is a short spike on the items GPUI's docs don't confirm for Windows: start hidden with `show: false` and no flash; hide and show through the HWND; the exe icon from `build.rs` on the title bar and taskbar; `tray-icon` and `global-hotkey` events arriving on GPUI's message loop; external file drop; Arabic and symbol text in pad names; a custom element in a context menu. Each has the fallback named in this design or in Edge cases. Then: app shell and window lifecycle, board, bottom bar, Devices, dialogs, docs.

## Data and interfaces
- `Config` gains `theme: ThemeChoice` (`System` default, `Light`, `Dark`; serialized lowercase). The struct is already `#[serde(default)]`, so old files load unchanged and no migration is needed. An older vSoundboard reading a newer file ignores the field.
- No other config, CLI, installer or update-feed change.
- CI: GPUI needs CMake on PATH. `windows-latest` has it; `build.yml` gets a `cmake --version` step so a missing tool fails clearly.

## Error handling and edge cases
- **Tray icon fails to install:** as today, a notice is shown and the close button really quits.
- **`--minimized`:** the window is created hidden; the first tray "Show" or a second launch shows and focuses it. `parked_offscreen` and `hide_frames` are removed.
- **Icon:** if GPUI ignores the exe resource icon, `window.rs` sets it with `WM_SETICON` from `icon::icon_rgba`.
- **Fonts:** GPUI uses the system UI font through DirectWrite, which should cover Arabic and symbols. The spike checks a pad named in Arabic and the ■ ▶ ⚙ 📌 glyphs. If a glyph is missing, it is replaced by a GPUI Kit icon; if Arabic shaping is wrong, that is reported back before continuing, since it would be a regression.
- **Update dialog rules** (focus, snooze, auto-install only when watched) are pure functions and do not change.
- **Read-only config, missing files, hotkey conflicts, device errors:** state and messages unchanged; only their drawing changes.
- **Theme = System:** changes when Windows switches light/dark while the app runs.

## Testing
- Existing unit tests in `ui/mod.rs`, `settings.rs`, `groups.rs`, `capture.rs`, `update_dialog.rs`, `board.rs` keep passing. `SoundboardApp::new` must stay constructible without a window so they need no GPUI context.
- `hotkeys.rs`: `from_egui_*` tests are rewritten for `from_keystroke` with the same cases (Ctrl+1, bare F9, Shift+Alt+A, modifier-only → None, unsupported key → None, numpad digits and operators).
- New: `ThemeChoice` default and round trip in `config.rs`; `ThemeChoice` → `ThemeMode` mapping.
- A few GPUI view tests with `#[gpui_kit::test]` (`test-support` as a dev feature): clicking a pad sends `PlayPad`; selecting a tab switches group; the close handler hides instead of closing when a tray exists.
- Manual checklist on Windows, recorded in the PR: start hidden from autostart, tray show/quit, second launch brings the window forward, close to tray, always on top, file drop, pad drag with Esc, shortcut capture including numpad, theme picker and a live Windows theme switch, update dialog with `--update-feed`, installer build with `make installer`.
- `make check` (fmt, clippy `-D warnings`, tests) passes.

## Docs
- **README:** "Built with" names GPUI and GPUI Kit. "Using it" and "Setup" follow the new layout (📌 and ⚙ Devices in the title bar, Stop button, theme picker, switches). Both screenshots (`docs/images/main-window.png`, `devices.png`) are retaken. "Building from source" adds CMake and "Desktop development with C++".
- **CONTRIBUTING:** prerequisites add CMake; the layout table says "The GPUI window"; one short paragraph on how the UI is structured (state and actions in `SoundboardApp`, Win32 window calls only in `ui/window.rs`). The stale pointer to `CLAUDE.md` for release steps becomes `AGENTS.md`.
- **AGENTS.md:** a short "UI" section: GPUI Kit is pinned exactly and bumped on purpose; no egui.

## Out of scope
- Rune.
- New features beyond the theme picker; custom themes or accent colors.
- Replacing `tray-icon`, `global-hotkey` or `rfd`.
- Rewriting the dated specs and plans in `docs/superpowers/`.
- A version bump or release.
- Platforms other than Windows.