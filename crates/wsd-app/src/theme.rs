//! Design tokens for the "Modern Control Center" shell (docs/DESIGN-PLAN.md §3).
//!
//! Colors are named by role, sizes follow the 4 px grid, and `apply` turns
//! them into egui's style once per theme change. New UI code reads tokens
//! from here instead of using literal pixel or color values.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke};

use crate::settings::ThemePreference;

/// Spacing scale on the 4 px grid.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Corner radii: small components, functional groups, deck and modal surfaces.
pub mod radius {
    pub const SMALL: u8 = 6;
    pub const GROUP: u8 = 10;
    pub const SURFACE: u8 = 16;
}

/// Control and shell dimensions.
pub mod size {
    pub const CONTROL: f32 = 32.0;
    pub const CONTROL_LARGE: f32 = 40.0;
    pub const TOUCH: f32 = 44.0;
    pub const NAV_ITEM: f32 = 36.0;
    pub const ICON: f32 = 16.0;
    pub const ICON_LARGE: f32 = 20.0;
    pub const RAIL: f32 = 212.0;
    pub const RAIL_COMPACT: f32 = 64.0;
    /// Below this window width the rail collapses to icons.
    pub const RAIL_COMPACT_BELOW: f32 = 1280.0;
    pub const CONTEXT_BAR: f32 = 56.0;
    pub const ACTIVITY_STRIP: f32 = 32.0;
    pub const PAGES_COLUMN: f32 = 240.0;
    pub const PAGES_COLUMN_COMPACT: f32 = 200.0;
    pub const INSPECTOR: f32 = 356.0;
    pub const INSPECTOR_COMPACT: f32 = 320.0;
    pub const SETTINGS_NAV: f32 = 220.0;
    pub const CONTENT_MAX: f32 = 760.0;
}

/// Typography scale in points.
pub mod text {
    pub const PAGE: f32 = 28.0;
    pub const SECTION: f32 = 18.0;
    pub const BODY: f32 = 14.0;
    pub const META: f32 = 12.0;
    pub const MONO: f32 = 13.0;
}

/// Stroke widths.
pub mod stroke {
    pub const HAIRLINE: f32 = 1.0;
    pub const FOCUS: f32 = 2.0;
    pub const SELECTED: f32 = 2.5;
}

/// Duration of hover, selection, and panel transitions in seconds.
pub const MOTION_SECONDS: f32 = 0.15;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Global background.
    pub canvas: Color32,
    /// Navigation and stable frames.
    pub shell: Color32,
    /// Main work area.
    pub workspace: Color32,
    /// Inputs, inspector groups, menus.
    pub raised: Color32,
    pub raised_hover: Color32,
    pub raised_active: Color32,
    /// Only for real grouping.
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub secondary: Color32,
    /// Placeholders and disabled content.
    pub dim: Color32,
    pub accent: Color32,
    /// Primary button fill; in dark mode darker than `accent` so its label passes AA.
    pub accent_fill: Color32,
    pub accent_hover: Color32,
    /// Background of selected navigation and list rows.
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub connected: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub overlay: Color32,
    pub shadow: Color32,
}

impl fastframe_theme::Palette for Palette {
    fn base(base: fastframe_theme::Base) -> Self {
        match base {
            fastframe_theme::Base::Dark => Self {
                dark: true,
                canvas: hex(0x0B111A),
                shell: hex(0x0F1723),
                workspace: hex(0x131D2B),
                raised: hex(0x1A2636),
                raised_hover: hex(0x223047),
                raised_active: hex(0x2A3A52),
                border: hex(0x29384C),
                border_strong: hex(0x3D5170),
                text: hex(0xEEF4FC),
                secondary: hex(0xA8B7CB),
                dim: hex(0x7A8BA3),
                accent: hex(0x5B8DEF),
                accent_fill: hex(0x3D6FD9),
                accent_hover: hex(0x3563C8),
                accent_soft: hex(0x1E3150),
                on_accent: Color32::WHITE,
                connected: hex(0x35C98A),
                warning: hex(0xE8B24B),
                danger: hex(0xF06A74),
                overlay: Color32::from_black_alpha(170),
                shadow: Color32::from_black_alpha(110),
            },
            fastframe_theme::Base::Light => Self {
                dark: false,
                canvas: hex(0xF4F7FB),
                shell: hex(0xFFFFFF),
                workspace: hex(0xFBFCFE),
                raised: hex(0xEEF3F8),
                raised_hover: hex(0xE3EAF3),
                raised_active: hex(0xD8E2EE),
                border: hex(0xCFD8E5),
                border_strong: hex(0xA9B6C8),
                text: hex(0x152033),
                secondary: hex(0x516079),
                dim: hex(0x7A879B),
                accent: hex(0x3167D4),
                accent_fill: hex(0x3167D4),
                accent_hover: hex(0x2756B5),
                accent_soft: hex(0xDCE7FA),
                on_accent: Color32::WHITE,
                connected: hex(0x127A54),
                warning: hex(0x93600E),
                danger: hex(0xB93442),
                overlay: Color32::from_black_alpha(90),
                shadow: Color32::from_black_alpha(36),
            },
        }
    }

    fn set(&mut self, name: &str, color: Color32) -> bool {
        let target = match name {
            "canvas" => &mut self.canvas,
            "shell" => &mut self.shell,
            "workspace" => &mut self.workspace,
            "raised" => &mut self.raised,
            "raised_hover" => &mut self.raised_hover,
            "raised_active" => &mut self.raised_active,
            "border" => &mut self.border,
            "border_strong" => &mut self.border_strong,
            "text" => &mut self.text,
            "secondary" => &mut self.secondary,
            "dim" => &mut self.dim,
            "accent" => &mut self.accent,
            "accent_fill" => &mut self.accent_fill,
            "accent_hover" => &mut self.accent_hover,
            "accent_soft" => &mut self.accent_soft,
            "on_accent" => &mut self.on_accent,
            "connected" => &mut self.connected,
            "warning" => &mut self.warning,
            "danger" => &mut self.danger,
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

    /// A quiet background for a status color, used behind badges and notices.
    pub fn soft(&self, color: Color32) -> Color32 {
        mix(self.workspace, color, if self.dark { 0.16 } else { 0.11 })
    }

    /// Border for a status-colored surface.
    pub fn soft_border(&self, color: Color32) -> Color32 {
        mix(self.workspace, color, if self.dark { 0.34 } else { 0.30 })
    }

    pub fn tone(&self, tone: Tone) -> Color32 {
        match tone {
            Tone::Neutral => self.secondary,
            Tone::Accent => self.accent,
            Tone::Connected => self.connected,
            Tone::Warning => self.warning,
            Tone::Danger => self.danger,
        }
    }

    pub fn soft_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: self.shadow,
        }
    }

    pub fn focus_stroke(&self) -> Stroke {
        Stroke::new(stroke::FOCUS, self.accent)
    }
}

/// Semantic color role for status, notices and badges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Connected,
    Warning,
    Danger,
}

pub const fn hex(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub fn mix(base: Color32, over: Color32, amount: f32) -> Color32 {
    let blend =
        |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color32::from_rgb(
        blend(base.r(), over.r()),
        blend(base.g(), over.g()),
        blend(base.b(), over.b()),
    )
}

/// Font weight families registered by `install_fonts`.
pub fn font(weight: fastframe_fonts::Weight, size: f32) -> FontId {
    weight.font_id(size)
}

pub fn semibold(size: f32) -> FontId {
    font(fastframe_fonts::Weight::SemiBold, size)
}

pub fn medium(size: f32) -> FontId {
    font(fastframe_fonts::Weight::Medium, size)
}

/// Installs Inter with the weights the shell uses and system fallbacks for other scripts.
pub fn install_fonts(ctx: &egui::Context) {
    fastframe_fonts::FontSetup::default().install(ctx);
}

/// The palette applied to this context by the last `apply` call.
pub fn palette(ctx: &egui::Context) -> Palette {
    ctx.data(|data| data.get_temp::<Palette>(egui::Id::NULL))
        .unwrap_or_else(|| Palette::for_preference(ThemePreference::Dark, true))
}

pub fn apply(ctx: &egui::Context, preference: ThemePreference, system_dark: bool) {
    let palette = Palette::for_preference(preference, system_dark);
    if ctx
        .data(|data| data.get_temp::<Palette>(egui::Id::NULL))
        .as_ref()
        == Some(&palette)
    {
        return;
    }
    ctx.all_styles_mut(|style| configure_style(style, &palette));
    ctx.data_mut(|data| data.insert_temp(egui::Id::NULL, palette));
}

fn configure_style(style: &mut egui::Style, palette: &Palette) {
    use egui::TextStyle;

    style.text_styles = [
        (TextStyle::Heading, semibold(text::PAGE)),
        (
            TextStyle::Body,
            FontId::new(text::BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Button,
            FontId::new(text::BODY, FontFamily::Proportional),
        ),
        (
            TextStyle::Small,
            FontId::new(text::META, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(text::MONO, FontFamily::Monospace),
        ),
    ]
    .into();
    style.animation_time = MOTION_SECONDS;

    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(space::S, space::S);
    spacing.button_padding = egui::vec2(space::M, space::XS + 2.0);
    spacing.interact_size = egui::vec2(size::CONTROL, size::CONTROL);
    spacing.window_margin = Margin::same(space::L as i8);
    spacing.menu_margin = Margin::same(space::XS as i8);
    spacing.indent = space::L;
    spacing.combo_width = 200.0;
    spacing.text_edit_width = 240.0;
    spacing.icon_width = size::ICON;
    spacing.icon_width_inner = 8.0;
    spacing.icon_spacing = space::S;
    spacing.tooltip_width = 320.0;
    spacing.menu_spacing = space::XS;

    let visuals = &mut style.visuals;
    *visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.dark_mode = palette.dark;
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(palette.secondary);
    visuals.hyperlink_color = palette.accent;
    visuals.faint_bg_color = palette.raised;
    visuals.extreme_bg_color = palette.canvas;
    visuals.text_edit_bg_color = Some(palette.raised);
    visuals.code_bg_color = palette.raised;
    visuals.warn_fg_color = palette.warning;
    visuals.error_fg_color = palette.danger;
    visuals.window_fill = palette.shell;
    visuals.panel_fill = palette.workspace;
    visuals.window_stroke = Stroke::new(stroke::HAIRLINE, palette.border);
    visuals.window_corner_radius = CornerRadius::same(radius::GROUP);
    visuals.menu_corner_radius = CornerRadius::same(radius::SMALL);
    visuals.window_shadow = palette.soft_shadow();
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: palette.shadow,
    };
    visuals.selection.bg_fill = palette.accent_soft;
    visuals.selection.stroke = Stroke::new(stroke::FOCUS, palette.accent);
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    visuals.collapsing_header_frame = false;
    visuals.indent_has_left_vline = false;
    visuals.striped = false;
    visuals.disabled_alpha = 0.45;

    let small = CornerRadius::same(radius::SMALL);
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = palette.workspace;
    widgets.noninteractive.weak_bg_fill = palette.workspace;
    widgets.noninteractive.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.border);
    widgets.noninteractive.fg_stroke = Stroke::new(stroke::HAIRLINE, palette.text);
    widgets.noninteractive.corner_radius = small;

    widgets.inactive.bg_fill = palette.raised;
    widgets.inactive.weak_bg_fill = palette.raised;
    widgets.inactive.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.border);
    widgets.inactive.fg_stroke = Stroke::new(stroke::HAIRLINE, palette.text);
    widgets.inactive.corner_radius = small;

    widgets.hovered.bg_fill = palette.raised_hover;
    widgets.hovered.weak_bg_fill = palette.raised_hover;
    widgets.hovered.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.border_strong);
    widgets.hovered.fg_stroke = Stroke::new(stroke::HAIRLINE, palette.text);
    widgets.hovered.corner_radius = small;
    widgets.hovered.expansion = 0.0;

    widgets.active.bg_fill = palette.raised_active;
    widgets.active.weak_bg_fill = palette.raised_active;
    widgets.active.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.accent);
    widgets.active.fg_stroke = Stroke::new(stroke::HAIRLINE, palette.text);
    widgets.active.corner_radius = small;
    widgets.active.expansion = 0.0;

    widgets.open.bg_fill = palette.raised_active;
    widgets.open.weak_bg_fill = palette.raised_active;
    widgets.open.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.border_strong);
    widgets.open.fg_stroke = Stroke::new(stroke::HAIRLINE, palette.text);
    widgets.open.corner_radius = small;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: Color32) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn both() -> [Palette; 2] {
        [
            Palette::for_preference(ThemePreference::Dark, false),
            Palette::for_preference(ThemePreference::Light, true),
        ]
    }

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

    #[test]
    fn system_preference_follows_the_platform() {
        assert!(Palette::for_preference(ThemePreference::System, true).dark);
        assert!(!Palette::for_preference(ThemePreference::System, false).dark);
    }

    #[test]
    fn text_meets_contrast_on_every_surface() {
        for palette in both() {
            for surface in [
                palette.canvas,
                palette.shell,
                palette.workspace,
                palette.raised,
                palette.accent_soft,
            ] {
                assert!(contrast(palette.text, surface) >= 7.0, "{palette:?}");
                assert!(contrast(palette.secondary, surface) >= 4.5, "{palette:?}");
            }
        }
    }

    #[test]
    fn status_colors_are_readable_as_text() {
        for palette in both() {
            for tone in [Tone::Accent, Tone::Connected, Tone::Warning, Tone::Danger] {
                let color = palette.tone(tone);
                for surface in [palette.workspace, palette.raised] {
                    assert!(contrast(color, surface) >= 4.5, "{tone:?} on {surface:?}");
                }
                assert!(
                    contrast(color, palette.soft(color)) >= 3.0,
                    "{tone:?} on its badge"
                );
            }
            // Button labels: primary on its fills, danger on its soft fill.
            assert!(contrast(palette.on_accent, palette.accent_fill) >= 4.5);
            assert!(contrast(palette.on_accent, palette.accent_hover) >= 4.5);
            assert!(contrast(palette.danger, palette.soft(palette.danger)) >= 4.5);
        }
    }

    #[test]
    fn apply_stores_the_palette_and_styles_widgets() {
        let ctx = egui::Context::default();
        apply(&ctx, ThemePreference::Light, true);
        let palette = palette(&ctx);
        assert!(!palette.dark);
        let style = ctx.global_style();
        assert_eq!(style.visuals.panel_fill, palette.workspace);
        assert_eq!(style.spacing.interact_size.y, size::CONTROL);
        apply(&ctx, ThemePreference::Dark, false);
        assert!(super::palette(&ctx).dark);
    }
}
