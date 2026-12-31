//! The four themes of the app, from dark to light: [`Theme::Dark`] and [`Theme::Light`] are
//! egui's own, [`Theme::Dim`] is a slightly lighter dark and [`Theme::Soft`] a slightly darker
//! light. egui knows of two, a dark and a light one: Dim is the colours of its dark one while it
//! is chosen, and Soft of its light one, so what only asks which of the two it is
//! (`Visuals::dark_mode`) is right in all four.

use eframe::egui::{self, Color32, Stroke, Visuals};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    /// The one the app starts in.
    #[default]
    Dark,
    Dim,
    Soft,
    Light,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// What is behind everything: it tells the themes apart too ([`Theme::of`]).
const DIM: Color32 = hex(0x2c_2f_36);
const SOFT: Color32 = hex(0xe8_e5_dd);

impl Theme {
    /// From dark to light, the order the button goes through them.
    pub const ALL: [Self; 4] = [Self::Dark, Self::Dim, Self::Soft, Self::Light];

    /// What it is called: on hover, and (in small letters) in `settings.json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Dim => "Dim",
            Self::Soft => "Soft",
            Self::Light => "Light",
        }
    }

    /// Its picture, on the button that goes to it.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Dark => "🌙",
            Self::Dim => "🌓",
            Self::Soft => "🔅",
            Self::Light => "☀",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|theme| theme.name().eq_ignore_ascii_case(name))
    }

    /// The one after it, going `back` to dark or on to light, and which way it goes from there:
    /// at either end it turns round.
    pub fn next(self, back: bool) -> (Self, bool) {
        match (self, back) {
            (Self::Dark, _) => (Self::Dim, false),
            (Self::Dim, false) => (Self::Soft, false),
            (Self::Soft, false) => (Self::Light, true),
            (Self::Light, _) => (Self::Soft, true),
            (Self::Soft, true) => (Self::Dim, true),
            (Self::Dim, true) => (Self::Dark, false),
        }
    }

    /// Show every window of the app in it.
    pub fn apply(self, ctx: &egui::Context) {
        let visuals = self.visuals();
        let kind = if visuals.dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        sctk_adwaita::theme::set_own(self.title_bar(&visuals));
        ctx.set_visuals_of(kind, visuals);
        ctx.set_theme(kind);
    }

    /// The colours of the title bar on a Wayland desktop that leaves it to the app (GNOME), in
    /// a theme of the app's own: the window's, so that the two are one. `None` is the light or
    /// the dark grey of GNOME's own windows, which go with egui's.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn title_bar(self, visuals: &Visuals) -> Option<sctk_adwaita::theme::ColorTheme> {
        use sctk_adwaita::theme::{Color, ColorMap, ColorTheme};
        if matches!(self, Self::Dark | Self::Light) {
            return None;
        }
        let panel = visuals.panel_fill;
        let widgets = &visuals.widgets;
        // `faded` is how much of the panel is mixed in: a window that is not the one in use has
        // its title and its buttons fainter.
        let colors = |faded: f32| {
            let plain = |color: Color32| Color::from_rgba8(color.r(), color.g(), color.b(), 255);
            let part = |color: Color32| plain(color.lerp_to_gamma(panel, faded));
            ColorMap {
                headerbar: plain(panel),
                button_idle: part(widgets.inactive.weak_bg_fill),
                button_hover: part(widgets.hovered.weak_bg_fill),
                button_icon: part(widgets.active.fg_stroke.color),
                border_color: part(widgets.noninteractive.bg_stroke.color),
                font_color: part(widgets.active.fg_stroke.color),
            }
        };
        Some(ColorTheme {
            active: colors(0.0),
            inactive: colors(0.45),
        })
    }

    /// The theme that has these colours.
    pub fn of(visuals: &Visuals) -> Self {
        match (visuals.dark_mode, visuals.panel_fill) {
            (true, DIM) => Self::Dim,
            (true, _) => Self::Dark,
            (false, SOFT) => Self::Soft,
            (false, _) => Self::Light,
        }
    }

    fn visuals(self) -> Visuals {
        match self {
            Self::Dark => Visuals::dark(),
            Self::Light => Visuals::light(),
            Self::Dim => Shades {
                panel: DIM,
                line: hex(0x49_4e_58),
                text: hex(0xaa_b0_ba),
                button: hex(0x44_49_53),
                button_text: hex(0xce_d3_db),
                hovered: hex(0x50_56_61),
                hovered_line: hex(0xa0_a7_b3),
                pressed: hex(0x3c_40_49),
                opened: hex(0x3a_3e_47),
                strong: hex(0xf4_f6_f8),
                field: hex(0x20_23_29),
                selected: hex(0x1d_64_85),
                selected_text: hex(0xd6_ea_ff),
                link: hex(0x6e_b6_ff),
                error: Self::Dim.error(),
                warning: hex(0xff_a5_30),
            }
            .on(Visuals::dark()),
            Self::Soft => Shades {
                panel: SOFT,
                line: hex(0xbf_b9_ab),
                text: hex(0x4b_48_40),
                button: hex(0xd8_d4_c9),
                button_text: hex(0x38_35_2e),
                hovered: hex(0xcd_c8_bb),
                hovered_line: hex(0x6f_6a_5e),
                pressed: hex(0xb5_af_9f),
                opened: hex(0xcd_c8_bb),
                strong: hex(0x1a_18_14),
                field: hex(0xf5_f3_ed),
                selected: hex(0x94_c4_de),
                selected_text: hex(0x08_3a_54),
                link: hex(0x00_62_aa),
                error: Self::Soft.error(),
                warning: Self::Soft.warning(),
            }
            .on(Visuals::light()),
        }
    }

    /// A string of a document; what is right, in the Tools.
    pub fn string(self) -> Color32 {
        hex(match self {
            Self::Dark => 0x98_c3_79,
            Self::Dim => 0xa5_cc_88,
            Self::Soft => 0x3f_6a_2a,
            Self::Light => 0x50_82_3c,
        })
    }

    /// A number of a document.
    pub fn number(self) -> Color32 {
        hex(match self {
            Self::Dark => 0xd1_9a_66,
            Self::Dim => 0xdb_a8_77,
            Self::Soft => 0x8d_45_0b,
            Self::Light => 0xaa_5a_14,
        })
    }

    /// A `true` or a `false` of a document.
    pub fn literal(self) -> Color32 {
        hex(match self {
            Self::Dark => 0x61_af_ef,
            Self::Dim => 0x7c_bd_f2,
            Self::Soft => 0x1c_4f_9c,
            Self::Light => 0x1e_5a_b4,
        })
    }

    /// An error.
    pub fn error(self) -> Color32 {
        hex(match self {
            Self::Dark | Self::Light => 0xdc_50_50,
            Self::Dim => 0xec_78_78,
            Self::Soft => 0xb2_24_24,
        })
    }

    /// What is to be looked at but is not an error.
    pub fn warning(self) -> Color32 {
        hex(match self {
            Self::Dark | Self::Dim | Self::Light => 0xd2_96_28,
            Self::Soft => 0x8a_57_00,
        })
    }
}

/// The colour an error is said in, in the theme `ui` is drawn in.
pub fn error_color(ui: &egui::Ui) -> Color32 {
    Theme::of(ui.visuals()).error()
}

/// The colours a theme of the app's own has in place of egui's.
struct Shades {
    panel: Color32,
    /// Between the panes, and around the windows.
    line: Color32,
    text: Color32,
    button: Color32,
    button_text: Color32,
    hovered: Color32,
    hovered_line: Color32,
    pressed: Color32,
    /// A button whose menu is open.
    opened: Color32,
    /// Headings, and what the pointer is on.
    strong: Color32,
    /// Behind what is typed.
    field: Color32,
    selected: Color32,
    selected_text: Color32,
    link: Color32,
    error: Color32,
    warning: Color32,
}

impl Shades {
    /// `visuals` (egui's dark or light) with these colours.
    fn on(self, mut visuals: Visuals) -> Visuals {
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.panel;
        visuals.window_stroke.color = self.line;
        visuals.extreme_bg_color = self.field;
        visuals.code_bg_color = self.button;
        visuals.hyperlink_color = self.link;
        visuals.error_fg_color = self.error;
        visuals.warn_fg_color = self.warning;
        visuals.selection.bg_fill = self.selected;
        visuals.selection.stroke.color = self.selected_text;

        let widgets = &mut visuals.widgets;
        for (widget, fill, line, text) in [
            (
                &mut widgets.noninteractive,
                self.panel,
                Some(self.line),
                self.text,
            ),
            (&mut widgets.inactive, self.button, None, self.button_text),
            (
                &mut widgets.hovered,
                self.hovered,
                Some(self.hovered_line),
                self.strong,
            ),
            (
                &mut widgets.active,
                self.pressed,
                Some(self.strong),
                self.strong,
            ),
            (&mut widgets.open, self.opened, Some(self.line), self.strong),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            if let Some(line) = line {
                widget.bg_stroke = Stroke::new(1.0, line);
            }
            widget.fg_stroke.color = text;
        }
        visuals
    }
}

/// How much one colour stands out from another, from 1 to 21 (as the WCAG has it: 4.5 is
/// enough to read a text).
#[cfg(test)]
pub fn contrast(one: Color32, other: Color32) -> f32 {
    fn lightness(color: Color32) -> f32 {
        let part = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b())
    }
    let (one, other) = (lightness(one), lightness(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_goes_to_light_and_back_to_dark_again_and_again() {
        let (mut theme, mut back) = (Theme::default(), false);
        let mut seen = vec![theme.name()];
        for _ in 0..7 {
            (theme, back) = theme.next(back);
            seen.push(theme.name());
        }
        assert_eq!(
            seen,
            ["Dark", "Dim", "Soft", "Light", "Soft", "Dim", "Dark", "Dim"]
        );
    }

    #[test]
    fn a_theme_is_known_by_its_name_and_by_its_colours() {
        for theme in Theme::ALL {
            assert_eq!(Theme::named(theme.name()), Some(theme));
            assert_eq!(Theme::named(&theme.name().to_uppercase()), Some(theme));
            assert_eq!(Theme::of(&theme.visuals()), theme);
        }
        assert_eq!(Theme::named("purple"), None);
    }

    #[test]
    fn dark_and_light_are_egui_s_own() {
        assert_eq!(Theme::Dark.visuals(), Visuals::dark());
        assert_eq!(Theme::Light.visuals(), Visuals::light());
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn the_title_bar_is_the_window_s_own_colour_in_the_themes_that_are_the_app_s_own() {
        let bytes = |c: sctk_adwaita::theme::Color| {
            let c = c.to_color_u8();
            Color32::from_rgb(c.red(), c.green(), c.blue())
        };
        for theme in [Theme::Dim, Theme::Soft] {
            let visuals = theme.visuals();
            let bar = theme.title_bar(&visuals).expect("colours of its own");
            for (state, colors, least) in
                [("in use", bar.active, 4.5), ("behind", bar.inactive, 3.0)]
            {
                let name = theme.name();
                assert_eq!(
                    bytes(colors.headerbar),
                    visuals.panel_fill,
                    "{name}, {state}"
                );
                let title = contrast(bytes(colors.font_color), bytes(colors.headerbar));
                assert!(title >= least, "title in {name}, {state}: {title:.1} to 1");
                let icon = contrast(bytes(colors.button_icon), bytes(colors.button_idle));
                assert!(icon >= least, "button in {name}, {state}: {icon:.1} to 1");
            }
        }
        for theme in [Theme::Dark, Theme::Light] {
            assert!(theme.title_bar(&theme.visuals()).is_none());
        }
    }

    #[test]
    fn each_is_lighter_than_the_one_before() {
        let fill = Theme::ALL.map(|theme| theme.visuals().panel_fill);
        let light = fill.map(|c| u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b()));
        assert!(light.is_sorted(), "{light:?}");
    }

    #[test]
    fn what_is_written_can_be_read_in_the_themes_that_are_the_app_s_own() {
        for theme in [Theme::Dim, Theme::Soft] {
            let v = theme.visuals();
            let (panel, field) = (v.panel_fill, v.extreme_bg_color);
            for (what, text, behind) in [
                ("text", v.widgets.noninteractive.fg_stroke.color, panel),
                ("a heading", v.widgets.active.fg_stroke.color, panel),
                ("a link", v.hyperlink_color, panel),
                ("a string", theme.string(), panel),
                ("a number", theme.number(), panel),
                ("a literal", theme.literal(), panel),
                ("a warning", theme.warning(), panel),
                ("a warning of egui's", v.warn_fg_color, panel),
                ("an error", theme.error(), panel),
                ("an error of egui's", v.error_fg_color, panel),
                ("what is typed", v.widgets.inactive.fg_stroke.color, field),
                (
                    "what is picked",
                    v.selection.stroke.color,
                    v.selection.bg_fill,
                ),
            ] {
                let is = contrast(text, behind);
                assert!(is >= 4.5, "{what} in {}: {is:.1} to 1", theme.name());
            }
            for widget in [
                &v.widgets.inactive,
                &v.widgets.hovered,
                &v.widgets.active,
                &v.widgets.open,
            ] {
                let is = contrast(widget.fg_stroke.color, widget.weak_bg_fill);
                assert!(is >= 4.5, "a button in {}: {is:.1} to 1", theme.name());
            }
        }
    }
}
