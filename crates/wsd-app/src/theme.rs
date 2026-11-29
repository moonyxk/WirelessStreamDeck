use eframe::egui::{self, Color32};

use crate::settings::ThemePreference;

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub window: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub outline: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub overlay: Color32,
    pub shadow: Color32,
}

impl fastframe_theme::Palette for Palette {
    fn base(base: fastframe_theme::Base) -> Self {
        match base {
            fastframe_theme::Base::Dark => Self {
                dark: true,
                window: Color32::from_rgb(11, 15, 23),
                panel: Color32::from_rgb(18, 24, 35),
                surface: Color32::from_rgb(26, 34, 48),
                surface_hover: Color32::from_rgb(34, 44, 62),
                surface_active: Color32::from_rgb(42, 55, 77),
                outline: Color32::from_rgb(61, 74, 97),
                text: Color32::from_rgb(235, 241, 250),
                secondary: Color32::from_rgb(172, 184, 203),
                dim: Color32::from_rgb(112, 126, 148),
                accent: Color32::from_rgb(91, 141, 239),
                accent_hover: Color32::from_rgb(120, 164, 248),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(235, 94, 105),
                warning: Color32::from_rgb(234, 179, 74),
                overlay: Color32::from_black_alpha(170),
                shadow: Color32::from_black_alpha(180),
            },
            fastframe_theme::Base::Light => Self {
                dark: false,
                window: Color32::from_rgb(246, 248, 252),
                panel: Color32::from_rgb(255, 255, 255),
                surface: Color32::from_rgb(237, 241, 248),
                surface_hover: Color32::from_rgb(226, 232, 243),
                surface_active: Color32::from_rgb(215, 224, 238),
                outline: Color32::from_rgb(194, 204, 221),
                text: Color32::from_rgb(26, 35, 49),
                secondary: Color32::from_rgb(76, 88, 108),
                dim: Color32::from_rgb(120, 133, 151),
                accent: Color32::from_rgb(49, 103, 212),
                accent_hover: Color32::from_rgb(37, 86, 186),
                on_accent: Color32::WHITE,
                danger: Color32::from_rgb(190, 50, 62),
                warning: Color32::from_rgb(170, 109, 22),
                overlay: Color32::from_white_alpha(185),
                shadow: Color32::from_black_alpha(90),
            },
        }
    }

    fn set(&mut self, name: &str, color: Color32) -> bool {
        let target = match name {
            "window" => &mut self.window,
            "panel" => &mut self.panel,
            "surface" => &mut self.surface,
            "surface_hover" => &mut self.surface_hover,
            "surface_active" => &mut self.surface_active,
            "outline" => &mut self.outline,
            "text" => &mut self.text,
            "secondary" => &mut self.secondary,
            "dim" => &mut self.dim,
            "accent" => &mut self.accent,
            "accent_hover" => &mut self.accent_hover,
            "on_accent" => &mut self.on_accent,
            "danger" => &mut self.danger,
            "warning" => &mut self.warning,
            "overlay" => &mut self.overlay,
            "shadow" => &mut self.shadow,
            _ => return false,
        };
        *target = color;
        true
    }
}

impl Palette {
    pub fn for_preference(preference: ThemePreference, system_dark: bool) -> Self {
        let dark = match preference {
            ThemePreference::System => system_dark,
            ThemePreference::Light => false,
            ThemePreference::Dark => true,
        };
        <Self as fastframe_theme::Palette>::base(fastframe_theme::Base::from_dark(dark))
    }
}

pub fn apply(ctx: &egui::Context, preference: ThemePreference, system_dark: bool) {
    let palette = Palette::for_preference(preference, system_dark);
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = palette.dark;
    visuals.window_fill = palette.window;
    visuals.panel_fill = palette.panel;
    visuals.override_text_color = Some(palette.text);
    visuals.selection.bg_fill = palette.accent.gamma_multiply(0.55);
    visuals.selection.stroke.color = palette.accent;
    visuals.error_fg_color = palette.danger;
    visuals.warn_fg_color = palette.warning;
    visuals.widgets.noninteractive.bg_fill = palette.surface;
    visuals.widgets.inactive.bg_fill = palette.surface;
    visuals.widgets.inactive.weak_bg_fill = palette.panel;
    visuals.widgets.hovered.bg_fill = palette.surface_hover;
    visuals.widgets.active.bg_fill = palette.surface_active;
    visuals.widgets.inactive.fg_stroke.color = palette.secondary;
    visuals.widgets.hovered.fg_stroke.color = palette.text;
    visuals.widgets.active.fg_stroke.color = palette.on_accent;
    ctx.set_visuals(visuals);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastframe_palette_accepts_base_colors() {
        let mut palette = <Palette as fastframe_theme::Palette>::base(fastframe_theme::Base::Dark);
        assert!(fastframe_theme::Palette::set(
            &mut palette,
            "accent",
            Color32::RED
        ));
        assert_eq!(palette.accent, Color32::RED);
        assert!(!fastframe_theme::Palette::set(
            &mut palette,
            "not-a-color",
            Color32::RED
        ));
    }
}
