//! Spike for the move to GPUI + GPUI Kit (VSB-2): checks, on real Windows, the things the GPUI docs
//! don't confirm. Each check prints one line starting with its letter (`a:` … `l:`).
//!
//! cargo run --example gpui_spike [-- --hidden]
//!
//! a. With --hidden the window starts hidden and is shown via its HWND 3 s later; "Hide 2 s" hides
//!    it with SW_HIDE and shows it again, and the frame counter proves GPUI keeps painting.
//! b. Reports the window class icon (the exe's resource icon 1, from build.rs).
//! c. A tray icon (Show / Quit) and the global hotkey Ctrl+Alt+Shift+F22 send on a channel that a
//!    GPUI task reads.
//! d. Drop files from Explorer anywhere on the window.
//! e. Arabic text and the ■ ▶ ⚙ 📌 symbols are drawn in the default font.
//! f. Right-click the "Volume" box: the menu hosts a slider.
//! g. Press keys: each logs `key`, `key_char`, the modifiers and any numpad key held.
//! h. Drag a chip, press Esc while still holding the mouse button.
//! i. Drag the slider: Change and Release events are logged.
//! j. FindWindowW finds the window by its title.
//! k. "Close window" closes it; the app quits when the last window closes.
//! l. Switch Windows between light and dark: the appearance change is logged.

use std::time::Duration;

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{ActiveTheme, Theme, TitleBar};
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ADD, VK_DECIMAL, VK_DIVIDE, VK_MULTIPLY, VK_NUMPAD0, VK_SUBTRACT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW, IsWindowVisible, SW_HIDE, SW_SHOW,
    SetForegroundWindow, ShowWindow,
};

const TITLE: &str = "vSoundboard spike";

/// Something that happened outside GPUI (tray, hotkey) and is delivered through the channel.
enum Outside {
    Tray(String),
    Hotkey(String),
}

/// A pad-like chip that can be dragged; the drag preview is this view.
struct Chip(SharedString);

impl Render for Chip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .border_1()
            .border_color(cx.theme().accent)
            .bg(cx.theme().background)
            .child(self.0.clone())
    }
}

struct Spike {
    hwnd: Option<isize>,
    focus: FocusHandle,
    volume: Entity<SliderState>,
    log: Vec<String>,
    frames: u64,
    _tray: Option<TrayIcon>,
    _hotkeys: Option<GlobalHotKeyManager>,
    _subscriptions: Vec<Subscription>,
}

fn report(spike: &mut Spike, line: String) {
    println!("{line}");
    spike.log.push(line);
    if spike.log.len() > 14 {
        spike.log.remove(0);
    }
}

/// Prints the bounds of a row's children once, in physical pixels from the window's top-left, so
/// a script can click them.
fn print_layout(name: &str, bounds: &[Bounds<Pixels>], window: &Window) {
    static PRINTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut printed = PRINTED.lock().expect("layout lock");
    if printed.iter().any(|n| n == name) {
        return;
    }
    printed.push(name.to_string());
    let s = window.scale_factor();
    let boxes: Vec<String> = bounds
        .iter()
        .map(|b| {
            let c = b.center();
            format!(
                "({:.0},{:.0} w {:.0})",
                f32::from(c.x) * s,
                f32::from(c.y) * s,
                f32::from(b.size.width) * s
            )
        })
        .collect();
    println!("layout: {name} scale {s}: {}", boxes.join(" "));
}

fn hwnd_of(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn visible(hwnd: isize) -> bool {
    // SAFETY: IsWindowVisible only reads the state of a window handle.
    unsafe { IsWindowVisible(hwnd as _) != 0 }
}

fn show_and_focus(hwnd: isize) {
    // SAFETY: plain Win32 calls on our own window handle.
    unsafe {
        ShowWindow(hwnd as _, SW_SHOW);
        SetForegroundWindow(hwnd as _);
    }
}

fn hide(hwnd: isize) {
    // SAFETY: plain Win32 call on our own window handle.
    unsafe { ShowWindow(hwnd as _, SW_HIDE) };
}

/// The numpad keys held right now, read from the keyboard state (GPUI's key names have no numpad flag).
fn numpad_held() -> Vec<String> {
    let mut keys: Vec<(u16, String)> = (0..10)
        .map(|i| (VK_NUMPAD0 + i, format!("Numpad{i}")))
        .collect();
    keys.extend([
        (VK_ADD, "NumpadAdd".to_string()),
        (VK_SUBTRACT, "NumpadSubtract".to_string()),
        (VK_MULTIPLY, "NumpadMultiply".to_string()),
        (VK_DIVIDE, "NumpadDivide".to_string()),
        (VK_DECIMAL, "NumpadDecimal".to_string()),
    ]);
    keys.into_iter()
        // SAFETY: GetAsyncKeyState only reads global keyboard state.
        .filter(|(vk, _)| (unsafe { GetAsyncKeyState(*vk as i32) } as u16 & 0x8000) != 0)
        .map(|(_, name)| name)
        .collect()
}

/// e: shapes the texts with the theme font and reports, per text, the fonts used, missing glyphs
/// (glyph id 0) and the visual order. For Arabic it also compares the glyph of "ب" alone with the
/// one inside "البوق": a different glyph means contextual (joined) forms were applied.
fn check_text(window: &Window, cx: &App) {
    let family = cx.theme().font_family.clone();
    let shape = |text: &str| {
        let font = Font {
            family: family.clone(),
            ..window.text_style().font()
        };
        let run = TextRun {
            len: text.len(),
            font,
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .layout_line(text, px(16.), &[run], None)
    };
    let fonts = |layout: &LineLayout| {
        let names: Vec<String> = layout
            .runs
            .iter()
            .map(|r| {
                let missing = r.glyphs.iter().filter(|g| g.id.0 == 0).count();
                let family = window
                    .text_system()
                    .get_font_for_id(r.font_id)
                    .map(|f| f.family);
                format!("{family:?} glyphs {} missing {missing}", r.glyphs.len())
            })
            .collect();
        names.join("; ")
    };
    let glyph_at = |layout: &LineLayout, index: usize| {
        layout
            .runs
            .iter()
            .flat_map(|r| &r.glyphs)
            .find(|g| g.index == index)
            .map(|g| (g.id.0, g.position.x))
    };
    let arabic = "صوت البوق";
    let line = shape(arabic);
    let alone = shape("ب");
    let ba = arabic.find('ب').expect("ب in the text");
    let (joined_id, first_x, last_x) = (
        glyph_at(&line, ba).map(|g| g.0),
        glyph_at(&line, 0).map(|g| g.1),
        glyph_at(&line, arabic.rfind('ق').expect("ق")).map(|g| g.1),
    );
    println!(
        "e: Arabic: {}; ب alone glyph {:?}, in word {:?} (differs = joined); first letter x {:?}, last letter x {:?}, right to left = {}",
        fonts(&line),
        glyph_at(&alone, 0).map(|g| g.0),
        joined_id,
        first_x,
        last_x,
        first_x > last_x
    );
    for symbols in ["■", "▶", "⚙", "📌"] {
        println!("e: {symbols}: {}", fonts(&shape(symbols)));
    }
}

fn install_tray(tx: UnboundedSender<Outside>) -> Result<TrayIcon, String> {
    let show = MenuItem::new("Show", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[&show, &quit])
        .map_err(|e| e.to_string())?;
    let rgba = vsoundboard::icon::icon_rgba(32).ok_or("no 32 px icon")?;
    let tray = TrayIconBuilder::new()
        .with_tooltip(TITLE)
        .with_icon(Icon::from_rgba(rgba, 32, 32).map_err(|e| e.to_string())?)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .map_err(|e| e.to_string())?;
    let (show_id, quit_id) = (show.id().clone(), quit.id().clone());
    let menu_tx = tx.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let name = if e.id == show_id {
            "Show"
        } else if e.id == quit_id {
            "Quit"
        } else {
            "?"
        };
        let _ = menu_tx.unbounded_send(Outside::Tray(format!("menu {name}")));
    }));
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button,
            button_state,
            ..
        } = e
        {
            let _ = tx.unbounded_send(Outside::Tray(format!("click {button:?} {button_state:?}")));
        }
    }));
    Ok(tray)
}

fn install_hotkey(tx: UnboundedSender<Outside>) -> Result<GlobalHotKeyManager, String> {
    let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
    let hotkey = HotKey::new(
        Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT),
        Code::F22,
    );
    manager.register(hotkey).map_err(|e| e.to_string())?;
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            let _ = tx.unbounded_send(Outside::Hotkey(format!("id {}", e.id)));
        }
    }));
    Ok(manager)
}

impl Spike {
    fn new(hidden: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let volume = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(0.01)
                .default_value(0.5)
        });
        let mut subscriptions = vec![cx.subscribe(&volume, |this, _, e: &SliderEvent, _| {
            let line = match e {
                SliderEvent::Change(v) => format!("i: Change {:.2}", v.start()),
                SliderEvent::Release(v) => {
                    format!("i: Release {:.2} (drag end reported)", v.start())
                }
            };
            report(this, line);
        })];
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            report(
                this,
                format!("l: appearance changed -> {:?}", window.appearance()),
            );
            Theme::sync_system_appearance(Some(window), cx);
        }));
        let (tx, mut rx) = unbounded();
        let mut spike = Spike {
            hwnd: hwnd_of(window),
            focus: cx.focus_handle(),
            volume,
            log: Vec::new(),
            frames: 0,
            _tray: None,
            _hotkeys: None,
            _subscriptions: subscriptions,
        };
        let hwnd = spike.hwnd.unwrap_or(0);
        report(
            &mut spike,
            format!(
                "a: hwnd {hwnd:#x}, visible right after open = {} (hidden flag {hidden})",
                visible(hwnd)
            ),
        );
        // SAFETY: GetClassLongPtrW only reads our own window class.
        let (big, small) = unsafe {
            (
                GetClassLongPtrW(hwnd as _, GCLP_HICON),
                GetClassLongPtrW(hwnd as _, GCLP_HICONSM),
            )
        };
        report(
            &mut spike,
            format!("b: class icon {big:#x}, small icon {small:#x} (0 = none)"),
        );
        let title = wide(TITLE);
        // SAFETY: FindWindowW reads a null-terminated UTF-16 string that outlives the call.
        let found = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) } as isize;
        report(
            &mut spike,
            format!(
                "j: FindWindowW(\"{TITLE}\") = {found:#x}, same window = {}",
                found == hwnd
            ),
        );
        report(
            &mut spike,
            format!("l: appearance at start = {:?}", window.appearance()),
        );
        check_text(window, cx);
        match install_tray(tx.clone()) {
            Ok(t) => spike._tray = Some(t),
            Err(e) => report(&mut spike, format!("c: tray failed: {e}")),
        }
        match install_hotkey(tx) {
            Ok(m) => spike._hotkeys = Some(m),
            Err(e) => report(&mut spike, format!("c: hotkey failed: {e}")),
        }
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                let quit = matches!(&event, Outside::Tray(s) if s == "menu Quit");
                let alive = this.update(cx, |this, cx| {
                    let line = match event {
                        Outside::Tray(s) => format!("c: tray event delivered: {s}"),
                        Outside::Hotkey(s) => format!("c: hotkey event delivered: {s}"),
                    };
                    report(this, line);
                    if let Some(h) = this.hwnd.filter(|_| !quit) {
                        show_and_focus(h);
                    }
                    cx.notify();
                });
                if quit {
                    cx.update(|cx| cx.quit());
                }
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        if hidden {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let _ = this.update(cx, |this, cx| {
                    let h = this.hwnd.unwrap_or(0);
                    report(
                        this,
                        format!("a: 3 s later, before show: visible = {}", visible(h)),
                    );
                    show_and_focus(h);
                    report(
                        this,
                        format!("a: after ShowWindow: visible = {}", visible(h)),
                    );
                    cx.notify();
                });
            })
            .detach();
        }
        // A slow ticker so the frame counter shows whether GPUI still paints after a re-show.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        window.focus(&spike.focus, cx);
        spike
    }

    fn hide_for_two_seconds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.hwnd else { return };
        hide(h);
        let before = self.frames;
        report(self, format!("a: SW_HIDE, visible = {}", visible(h)));
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                show_and_focus(h);
                report(
                    this,
                    format!(
                        "a: re-shown, visible = {}, frames while hidden = {}",
                        visible(h),
                        this.frames - before
                    ),
                );
                cx.notify();
            });
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, _| {
                let line = format!("a: frames since re-show request = {}", this.frames - before);
                report(this, line);
            });
        })
        .detach();
    }

    fn key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        report(
            self,
            format!(
                "g: key {:?} key_char {:?} ctrl {} shift {} alt {} platform {} numpad held {:?}",
                k.key,
                k.key_char,
                m.control,
                m.shift,
                m.alt,
                m.platform,
                numpad_held()
            ),
        );
        if k.key == "escape" {
            let during = cx.has_active_drag();
            let stopped = during && cx.stop_active_drag(window);
            report(
                self,
                format!("h: Esc: drag active = {during}, stop_active_drag -> {stopped}"),
            );
        }
    }
}

impl Render for Spike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frames += 1;
        let volume = self.volume.clone();
        let theme = cx.theme();
        div()
            .id("spike")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, _| {
                report(this, format!("d: dropped {:?}", paths.paths()));
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitleBar::new().child(TITLE))
            .child(
                div()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_xl().child("e: صوت البوق  ■ ▶ ⚙ 📌"))
                    .child(format!(
                        "frames {}  appearance {:?}",
                        self.frames,
                        window.appearance()
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .on_children_prepainted(|bounds, window, _| {
                                print_layout("buttons row", &bounds, window)
                            })
                            .child(Button::new("hide").label("Hide 2 s").on_click(cx.listener(
                                |this, _, window, cx| this.hide_for_two_seconds(window, cx),
                            )))
                            .child(
                                Button::new("close")
                                    .danger()
                                    .label("Close window")
                                    .on_click(|_, window, _| window.remove_window()),
                            )
                            .children((0..2usize).map(|i| {
                                let name: SharedString = format!("chip {i}").into();
                                div()
                                    .id(("chip", i))
                                    .px_3()
                                    .py_1()
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(name.clone())
                                    .on_drag(name, |name, _, _, cx| cx.new(|_| Chip(name.clone())))
                            }))
                            .child(
                                div()
                                    .id("volume")
                                    .px_3()
                                    .py_1()
                                    .border_1()
                                    .border_color(theme.border)
                                    .child("f: right-click me")
                                    .context_menu(move |menu, _, _| {
                                        let volume = volume.clone();
                                        menu.item(PopupMenuItem::new("Rename")).separator().item(
                                            PopupMenuItem::element(move |_, _| {
                                                div()
                                                    .on_children_prepainted(|bounds, window, _| {
                                                        print_layout("menu slider", &bounds, window)
                                                    })
                                                    .child(
                                                        div()
                                                            .w(px(160.))
                                                            .child(Slider::new(&volume)),
                                                    )
                                            }),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .on_children_prepainted(|bounds, window, _| {
                                print_layout("slider", &bounds, window)
                            })
                            .child(div().w(px(240.)).child(Slider::new(&self.volume))),
                    )
                    .children(self.log.iter().map(|l| div().text_xs().child(l.clone()))),
            )
    }
}

fn main() {
    let hidden = std::env::args().any(|a| a == "--hidden");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                println!("k: window closed, windows left = {}", cx.windows().len());
            })
            .detach();
            let size = size(px(680.), px(480.));
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..TitleBar::title_bar_options()
                }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
                window_min_size: Some(gpui_kit::size(px(360.), px(300.))),
                show: !hidden,
                focus: !hidden,
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Spike::new(hidden, window, cx))
            })
            .expect("open the spike window");
        });
    println!("k: GPUI run loop returned, the app quit");
}
