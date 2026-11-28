//! Light/dark: the theme choice from the config, applied to GPUI Kit's theme.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Window, WindowAppearance};

use crate::config::ThemeChoice;

/// The GPUI Kit mode for `choice`; System follows `system_dark`.
pub fn mode_for(choice: ThemeChoice, system_dark: bool) -> ThemeMode {
    match choice {
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::System if system_dark => ThemeMode::Dark,
        ThemeChoice::System => ThemeMode::Light,
    }
}

/// Whether Windows draws this window dark.
pub fn system_is_dark(window: &Window) -> bool {
    matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Switches GPUI Kit to the mode for `choice`, redrawing every window.
pub fn apply(choice: ThemeChoice, window: &mut Window, cx: &mut App) {
    Theme::change(mode_for(choice, system_is_dark(window)), Some(window), cx);
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ActiveTheme;
    use gpui_kit::{Context, Empty, IntoElement, Render, TestAppContext};

    use super::*;

    #[test]
    fn explicit_choices_ignore_windows() {
        assert_eq!(mode_for(ThemeChoice::Light, true), ThemeMode::Light);
        assert_eq!(mode_for(ThemeChoice::Dark, false), ThemeMode::Dark);
    }

    #[test]
    fn system_follows_windows() {
        assert_eq!(mode_for(ThemeChoice::System, true), ThemeMode::Dark);
        assert_eq!(mode_for(ThemeChoice::System, false), ThemeMode::Light);
    }

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    #[gpui_kit::test]
    fn apply_sets_the_theme(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Blank);

        cx.update(|window, cx| apply(ThemeChoice::Dark, window, cx));
        cx.update(|_, cx| assert_eq!(cx.theme().mode, ThemeMode::Dark));

        cx.update(|window, cx| apply(ThemeChoice::Light, window, cx));
        cx.update(|_, cx| assert_eq!(cx.theme().mode, ThemeMode::Light));
    }
}
