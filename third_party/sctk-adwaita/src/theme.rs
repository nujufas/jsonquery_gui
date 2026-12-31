use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

pub use tiny_skia::Color;
use tiny_skia::{Paint, Shader};

// https://gitlab.gnome.org/GNOME/gtk/-/blob/1bf88f1d81043fd99740e2f91e56ade7ede7303b/gtk/gtkwindow.c#L165
pub(crate) const RESIZE_HANDLE_SIZE: u32 = 12;
// https://gitlab.gnome.org/GNOME/gtk/-/blob/1bf88f1d81043fd99740e2f91e56ade7ede7303b/gtk/gtkwindow.c#L166
pub(crate) const RESIZE_HANDLE_CORNER_SIZE: u32 = 24;
pub(crate) const BORDER_SIZE: u32 = crate::shadow::SHADOW_SIZE + VISIBLE_BORDER_SIZE;
pub(crate) const HEADER_SIZE: u32 = 35;
pub(crate) const CORNER_RADIUS: u32 = 10;
pub(crate) const VISIBLE_BORDER_SIZE: u32 = 1;

// jsonquery: the colours the program gives every frame, and how many times it did.
static OWN: Mutex<Option<ColorTheme>> = Mutex::new(None);
static CHANGES: AtomicU32 = AtomicU32::new(0);

/// jsonquery: draw every frame of the program, those there are and those to come, in these
/// colours, whatever theme it was made with; with `None`, in its theme's again. A frame that
/// is there shows them when its window is next drawn.
pub fn set_own(colors: Option<ColorTheme>) {
    *OWN.lock().unwrap_or_else(PoisonError::into_inner) = colors.map(|colors| ColorTheme {
        active: colors.active.in_the_order_of_the_buffer(),
        inactive: colors.inactive.in_the_order_of_the_buffer(),
    });
    CHANGES.fetch_add(1, Ordering::Release);
}

/// jsonquery: what [`set_own`] was last given, as it is drawn.
pub(crate) fn own() -> Option<ColorTheme> {
    OWN.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// jsonquery: it is another number after each [`set_own`].
pub(crate) fn changes() -> u32 {
    CHANGES.load(Ordering::Acquire)
}

/// The color theme to use with the decorations frame.
#[derive(Debug, Clone)]
pub struct ColorTheme {
    pub active: ColorMap,
    pub inactive: ColorMap,
}

impl ColorTheme {
    /// Automatically choose between light & dark themes based on:
    /// * dbus org.freedesktop.portal.Settings
    ///   <https://flatpak.github.io/xdg-desktop-portal/#gdbus-interface-org-freedesktop-portal-Settings>
    pub fn auto() -> Self {
        match crate::config::prefer_dark() {
            true => Self::dark(),
            false => Self::light(),
        }
    }

    /// Predefined light variant, which aims to replecate Adwaita theme.
    pub fn light() -> Self {
        Self {
            active: ColorMap {
                headerbar: Color::from_rgba8(235, 235, 235, 255),
                button_idle: Color::from_rgba8(216, 216, 216, 255),
                button_hover: Color::from_rgba8(207, 207, 207, 255),
                button_icon: Color::from_rgba8(42, 42, 42, 255),
                border_color: Color::from_rgba8(220, 220, 220, 255),
                font_color: Color::from_rgba8(47, 47, 47, 255),
            },
            inactive: ColorMap {
                headerbar: Color::from_rgba8(250, 250, 250, 255),
                button_idle: Color::from_rgba8(240, 240, 240, 255),
                button_hover: Color::from_rgba8(216, 216, 216, 255),
                button_icon: Color::from_rgba8(148, 148, 148, 255),
                border_color: Color::from_rgba8(220, 220, 220, 255),
                font_color: Color::from_rgba8(150, 150, 150, 255),
            },
        }
    }

    /// Predefined dark variant, which aims to replecate Adwaita-dark theme.
    pub fn dark() -> Self {
        Self {
            active: ColorMap {
                headerbar: Color::from_rgba8(48, 48, 48, 255),
                button_idle: Color::from_rgba8(69, 69, 69, 255),
                button_hover: Color::from_rgba8(79, 79, 79, 255),
                button_icon: Color::from_rgba8(255, 255, 255, 255),
                border_color: Color::from_rgba8(58, 58, 58, 255),
                font_color: Color::from_rgba8(255, 255, 255, 255),
            },
            inactive: ColorMap {
                headerbar: Color::from_rgba8(36, 36, 36, 255),
                button_idle: Color::from_rgba8(47, 47, 47, 255),
                button_hover: Color::from_rgba8(57, 57, 57, 255),
                button_icon: Color::from_rgba8(144, 144, 144, 255),
                border_color: Color::from_rgba8(58, 58, 58, 255),
                font_color: Color::from_rgba8(144, 144, 144, 255),
            },
        }
    }

    pub(crate) fn for_state(&self, active: bool) -> &ColorMap {
        if active {
            &self.active
        } else {
            &self.inactive
        }
    }
}

impl Default for ColorTheme {
    fn default() -> Self {
        Self::auto()
    }
}

/// The color map for various decorcation parts.
#[derive(Debug, Clone)]
pub struct ColorMap {
    pub headerbar: Color,
    pub button_idle: Color,
    pub button_hover: Color,
    pub button_icon: Color,
    pub border_color: Color,
    pub font_color: Color,
}

impl ColorMap {
    /// jsonquery: tiny-skia writes red, green, blue, and the buffer (`Argb8888`) is read as
    /// blue, green, red. The greys of the themes here are the same either way; other colours
    /// have to be given the other way round.
    fn in_the_order_of_the_buffer(self) -> Self {
        let swap = |c: Color| {
            Color::from_rgba(c.blue(), c.green(), c.red(), c.alpha()).unwrap_or(c)
        };
        Self {
            headerbar: swap(self.headerbar),
            button_idle: swap(self.button_idle),
            button_hover: swap(self.button_hover),
            button_icon: swap(self.button_icon),
            border_color: swap(self.border_color),
            font_color: swap(self.font_color),
        }
    }

    pub(crate) fn headerbar_paint(&self) -> Paint {
        Paint {
            shader: Shader::SolidColor(self.headerbar),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_idle_paint(&self) -> Paint {
        Paint {
            shader: Shader::SolidColor(self.button_idle),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_hover_paint(&self) -> Paint {
        Paint {
            shader: Shader::SolidColor(self.button_hover),
            anti_alias: true,
            ..Default::default()
        }
    }

    pub(crate) fn button_icon_paint(&self) -> Paint {
        Paint {
            shader: Shader::SolidColor(self.button_icon),
            ..Default::default()
        }
    }

    pub(crate) fn border_paint(&self) -> Paint {
        Paint {
            shader: Shader::SolidColor(self.border_color),
            ..Default::default()
        }
    }
}

// jsonquery: `set_own`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_colors_are_kept_as_the_buffer_has_them_and_every_change_is_counted() {
        let before = changes();
        let mut colors = ColorTheme::dark();
        colors.active.headerbar = Color::from_rgba8(0x2c, 0x2f, 0x36, 255);
        colors.inactive.font_color = Color::from_rgba8(1, 2, 3, 255);
        set_own(Some(colors));
        let kept = own().unwrap();
        assert_eq!(
            kept.active.headerbar,
            Color::from_rgba8(0x36, 0x2f, 0x2c, 255)
        );
        assert_eq!(kept.inactive.font_color, Color::from_rgba8(3, 2, 1, 255));
        // A grey is the same either way.
        assert_eq!(
            kept.active.button_idle,
            ColorTheme::dark().active.button_idle
        );
        assert_eq!(changes(), before + 1);
        set_own(None);
        assert!(own().is_none());
        assert_eq!(changes(), before + 2);
    }
}
