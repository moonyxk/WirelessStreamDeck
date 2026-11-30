//! Reusable egui building blocks for the shell. Everything reads its colors
//! and sizes from `theme`, so screens never hard-code pixel or color values.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Galley, Layout, Rect, Response,
    RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
};

use crate::icons::{self, Icon};
use crate::theme::{self, Palette, Tone, radius, size, space, text};

pub fn palette(ui: &Ui) -> Palette {
    theme::palette(ui.ctx())
}

fn body_font() -> FontId {
    FontId::new(text::BODY, FontFamily::Proportional)
}

fn meta_font() -> FontId {
    FontId::new(text::META, FontFamily::Proportional)
}

/// A single-line galley that ends in an ellipsis when wider than `max_width`.
pub fn elided(ui: &Ui, value: &str, font: FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width.max(1.0));
    ui.painter().layout_job(job)
}

pub fn page_title(value: impl Into<String>) -> RichText {
    RichText::new(value).font(theme::semibold(text::PAGE))
}

pub fn section_title(value: impl Into<String>) -> RichText {
    RichText::new(value).font(theme::semibold(text::SECTION))
}

pub fn strong(value: impl Into<String>) -> RichText {
    RichText::new(value).font(theme::semibold(text::BODY))
}

pub fn meta(ui: &Ui, value: impl Into<String>) -> RichText {
    RichText::new(value)
        .font(meta_font())
        .color(palette(ui).secondary)
}

pub fn mono(value: impl Into<String>) -> RichText {
    RichText::new(value).font(FontId::new(text::MONO, FontFamily::Monospace))
}

fn focus_ring(ui: &Ui, response: &Response, rect: Rect, corner: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(corner + 2),
            palette(ui).focus_stroke(),
            StrokeKind::Outside,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Secondary,
    Quiet,
    Danger,
}

/// A text button with optional leading icon in one of four roles.
#[must_use = "add it with `ui.add`"]
pub struct Btn<'a> {
    kind: ButtonKind,
    label: &'a str,
    icon: Option<Icon>,
    large: bool,
    full_width: bool,
    selected: bool,
}

impl<'a> Btn<'a> {
    pub fn new(kind: ButtonKind, label: &'a str) -> Self {
        Self {
            kind,
            label,
            icon: None,
            large: false,
            full_width: false,
            selected: false,
        }
    }

    pub fn primary(label: &'a str) -> Self {
        Self::new(ButtonKind::Primary, label)
    }

    pub fn secondary(label: &'a str) -> Self {
        Self::new(ButtonKind::Secondary, label)
    }

    pub fn quiet(label: &'a str) -> Self {
        Self::new(ButtonKind::Quiet, label)
    }

    pub fn danger(label: &'a str) -> Self {
        Self::new(ButtonKind::Danger, label)
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
}

struct Look {
    fill: Color32,
    stroke: Stroke,
    content: Color32,
}

fn button_look(palette: &Palette, kind: ButtonKind, hovered: bool, pressed: bool) -> Look {
    let hairline = theme::stroke::HAIRLINE;
    match kind {
        ButtonKind::Primary => Look {
            fill: if pressed || hovered {
                palette.accent_hover
            } else {
                palette.accent_fill
            },
            stroke: Stroke::NONE,
            content: palette.on_accent,
        },
        ButtonKind::Secondary => Look {
            fill: if pressed {
                palette.raised_active
            } else if hovered {
                palette.raised_hover
            } else {
                palette.raised
            },
            stroke: Stroke::new(
                hairline,
                if hovered {
                    palette.border_strong
                } else {
                    palette.border
                },
            ),
            content: palette.text,
        },
        ButtonKind::Quiet => Look {
            fill: if pressed {
                palette.raised_active
            } else if hovered {
                palette.raised_hover
            } else {
                Color32::TRANSPARENT
            },
            stroke: Stroke::NONE,
            content: if hovered {
                palette.text
            } else {
                palette.secondary
            },
        },
        ButtonKind::Danger => Look {
            fill: if pressed || hovered {
                theme::mix(palette.workspace, palette.danger, 0.26)
            } else {
                palette.soft(palette.danger)
            },
            stroke: Stroke::new(hairline, palette.soft_border(palette.danger)),
            content: palette.danger,
        },
    }
}

impl egui::Widget for Btn<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let palette = palette(ui);
        let height = if self.large {
            size::CONTROL_LARGE
        } else {
            size::CONTROL
        };
        let padding = if self.large { space::L } else { space::M };
        let icon_width = self.icon.map_or(0.0, |_| size::ICON + space::S);
        let max_text = (ui.available_width() - padding * 2.0 - icon_width).max(24.0);
        let galley = elided(ui, self.label, body_font(), Color32::PLACEHOLDER, max_text);
        let content_width = icon_width + galley.size().x;
        let width = if self.full_width {
            ui.available_width()
        } else {
            content_width + padding * 2.0
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.label)
        });
        if ui.is_rect_visible(rect) {
            let hovered = response.hovered() || self.selected;
            let look = button_look(
                &palette,
                self.kind,
                hovered,
                response.is_pointer_button_down_on(),
            );
            ui.painter().rect(
                rect,
                CornerRadius::same(radius::SMALL),
                look.fill,
                look.stroke,
                StrokeKind::Inside,
            );
            let mut x = rect.center().x - content_width / 2.0;
            if let Some(icon) = self.icon {
                let icon_rect = Rect::from_min_size(
                    egui::pos2(x, rect.center().y - size::ICON / 2.0),
                    Vec2::splat(size::ICON),
                );
                icons::paint(ui.painter(), icon_rect, icon, look.content);
                x += icon_width;
            }
            let text_pos = egui::pos2(x, rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(text_pos, galley.clone(), look.content);
            focus_ring(ui, &response, rect, radius::SMALL);
        }
        if galley.elided {
            response.on_hover_text(self.label)
        } else {
            response
        }
    }
}

/// A square icon-only button for established secondary actions; always has a tooltip.
#[must_use = "add it with `ui.add`"]
pub struct IconBtn<'a> {
    icon: Icon,
    tooltip: &'a str,
    kind: ButtonKind,
    selected: bool,
    small: bool,
}

impl<'a> IconBtn<'a> {
    pub fn new(icon: Icon, tooltip: &'a str) -> Self {
        Self {
            icon,
            tooltip,
            kind: ButtonKind::Quiet,
            selected: false,
            small: false,
        }
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
}

impl egui::Widget for IconBtn<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let palette = palette(ui);
        let side = if self.small { 24.0 } else { size::CONTROL };
        let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(Role::Button, ui.is_enabled(), self.selected, self.tooltip)
        });
        if ui.is_rect_visible(rect) {
            let mut look = button_look(
                &palette,
                self.kind,
                response.hovered() || self.selected,
                response.is_pointer_button_down_on(),
            );
            if self.selected {
                look.fill = palette.accent_soft;
                look.content = palette.accent;
            }
            ui.painter().rect(
                rect,
                CornerRadius::same(radius::SMALL),
                look.fill,
                look.stroke,
                StrokeKind::Inside,
            );
            let icon_size = if self.small { 14.0 } else { size::ICON };
            icons::paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(icon_size)),
                self.icon,
                look.content,
            );
            focus_ring(ui, &response, rect, radius::SMALL);
        }
        response.on_hover_text(self.tooltip)
    }
}

/// Small count or state marker next to a navigation entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavBadge {
    pub label: String,
    pub tone: Tone,
}

/// One navigation entry of the app rail. `compact` shows only the icon.
pub fn nav_item(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    selected: bool,
    badge: Option<&NavBadge>,
    compact: bool,
) -> Response {
    let palette = palette(ui);
    let width = ui.available_width();
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, size::NAV_ITEM), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if selected {
            palette.accent_soft
        } else if response.hovered() {
            palette.raised_hover
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, CornerRadius::same(radius::SMALL), fill);
        if selected {
            let bar = Rect::from_min_size(
                egui::pos2(rect.left(), rect.center().y - 10.0),
                egui::vec2(3.0, 20.0),
            );
            painter.rect_filled(bar, CornerRadius::same(2), palette.accent);
        }
        let content = if selected || response.hovered() {
            palette.text
        } else {
            palette.secondary
        };
        let icon_x = if compact {
            rect.center().x - size::ICON_LARGE / 2.0
        } else {
            rect.left() + space::M + 2.0
        };
        let icon_rect = Rect::from_min_size(
            egui::pos2(icon_x, rect.center().y - size::ICON_LARGE / 2.0),
            Vec2::splat(size::ICON_LARGE),
        );
        icons::paint(
            painter,
            icon_rect,
            icon,
            if selected { palette.accent } else { content },
        );
        if compact {
            if let Some(badge) = badge {
                painter.circle_filled(
                    icon_rect.right_top() + egui::vec2(2.0, 0.0),
                    4.0,
                    palette.tone(badge.tone),
                );
            }
        } else {
            let badge_width = badge.map_or(0.0, |_| 28.0);
            let text_left = icon_rect.right() + space::M;
            let font = if selected {
                theme::semibold(text::BODY)
            } else {
                body_font()
            };
            let galley = elided(
                ui,
                label,
                font,
                content,
                rect.right() - text_left - space::S - badge_width,
            );
            painter.galley(
                egui::pos2(text_left, rect.center().y - galley.size().y / 2.0),
                galley,
                content,
            );
            if let Some(badge) = badge {
                let pill = Rect::from_min_size(
                    egui::pos2(rect.right() - space::S - 24.0, rect.center().y - 9.0),
                    egui::vec2(24.0, 18.0),
                );
                let tone = palette.tone(badge.tone);
                painter.rect(
                    pill,
                    CornerRadius::same(radius::SMALL),
                    palette.soft(tone),
                    Stroke::new(theme::stroke::HAIRLINE, palette.soft_border(tone)),
                    StrokeKind::Inside,
                );
                painter.text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    &badge.label,
                    theme::semibold(11.0),
                    tone,
                );
            }
        }
        focus_ring(ui, &response, rect, radius::SMALL);
    }
    if compact {
        let tip = match badge {
            Some(badge) => format!("{label} ({})", badge.label),
            None => label.to_owned(),
        };
        response.on_hover_text(tip)
    } else {
        response
    }
}

/// Shared status vocabulary: text plus icon plus color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connected,
    Waiting,
    Error,
    Locked,
    Unknown,
    Neutral,
}

impl Status {
    pub fn tone(self) -> Tone {
        match self {
            Self::Connected => Tone::Connected,
            Self::Waiting => Tone::Warning,
            Self::Error | Self::Locked => Tone::Danger,
            Self::Unknown | Self::Neutral => Tone::Neutral,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Connected => Icon::Success,
            Self::Waiting => Icon::Clock,
            Self::Error => Icon::Alert,
            Self::Locked => Icon::Lock,
            Self::Unknown => Icon::Help,
            Self::Neutral => Icon::Info,
        }
    }
}

/// A pill with icon and text expressing a status. Long text is elided with a tooltip.
pub fn status_badge(ui: &mut Ui, status: Status, label: &str) -> Response {
    tone_badge(ui, status.tone(), Some(status.icon()), label)
}

pub fn tone_badge(ui: &mut Ui, tone: Tone, icon: Option<Icon>, label: &str) -> Response {
    let palette = palette(ui);
    let color = palette.tone(tone);
    let text_color = if tone == Tone::Neutral {
        palette.secondary
    } else {
        palette.text
    };
    let icon_width = icon.map_or(0.0, |_| 14.0 + space::XS + 2.0);
    let max_text = (ui.available_width() - icon_width - space::S * 2.0).clamp(24.0, 320.0);
    let galley = elided(ui, label, meta_font(), text_color, max_text);
    let width = galley.size().x + icon_width + space::S * 2.0;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(radius::SMALL),
            palette.soft(color),
            Stroke::new(theme::stroke::HAIRLINE, palette.soft_border(color)),
            StrokeKind::Inside,
        );
        let mut x = rect.left() + space::S;
        if let Some(icon) = icon {
            icons::paint(
                painter,
                Rect::from_min_size(egui::pos2(x, rect.center().y - 7.0), Vec2::splat(14.0)),
                icon,
                color,
            );
            x += icon_width;
        }
        painter.galley(
            egui::pos2(x, rect.center().y - galley.size().y / 2.0),
            galley.clone(),
            text_color,
        );
    }
    if galley.elided {
        response.on_hover_text(label)
    } else {
        response
    }
}

/// Section title followed by its content.
pub fn section<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.label(section_title(title));
    ui.add_space(space::XS);
    add(ui)
}

/// A section with a clickable chevron header; state persists per `id_salt`.
pub fn collapsible<R>(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    title: &str,
    default_open: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let id = ui.make_persistent_id(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let palette = palette(ui);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, size::CONTROL), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(Role::DisclosureTriangle, true, state.is_open(), title)
    });
    if response.clicked() {
        state.toggle(ui);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if response.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(radius::SMALL),
                palette.raised_hover,
            );
        }
        let chevron = if state.is_open() {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        icons::paint(
            painter,
            Rect::from_min_size(
                egui::pos2(rect.left(), rect.center().y - 8.0),
                Vec2::splat(size::ICON),
            ),
            chevron,
            palette.secondary,
        );
        painter.text(
            egui::pos2(rect.left() + size::ICON + space::S, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            theme::semibold(17.0),
            palette.text,
        );
        focus_ring(ui, &response, rect, radius::SMALL);
    }
    state.store(ui.ctx());
    state
        .show_body_unindented(ui, |ui| {
            ui.add_space(space::XS);
            add(ui)
        })
        .map(|inner| inner.inner)
}

pub fn divider(ui: &mut Ui) {
    ui.add(egui::Separator::default().spacing(space::L));
}

/// Label above a control, with optional hint and error below it.
pub struct Field<'a> {
    label: &'a str,
    hint: Option<&'a str>,
    error: Option<&'a str>,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            hint: None,
            error: None,
        }
    }

    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    pub fn error(mut self, error: Option<&'a str>) -> Self {
        self.error = error;
        self
    }

    /// Shows the field; the control's response is labelled by the field label.
    pub fn show(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> Response) -> Response {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XS;
            let label = ui.label(meta(ui, self.label));
            let response = add(ui).labelled_by(label.id);
            if let Some(error) = self.error {
                inline_error(ui, error);
            } else if let Some(hint) = self.hint {
                ui.label(meta(ui, hint));
            }
            response
        })
        .inner
    }
}

pub fn inline_error(ui: &mut Ui, message: &str) {
    let palette = palette(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        ui.add(icons::image(ui.ctx(), Icon::Alert, 14.0, palette.danger));
        ui.label(
            RichText::new(message)
                .font(meta_font())
                .color(palette.danger),
        );
    });
}

/// A labelled single-line text input that fills the available width.
pub fn text_field(ui: &mut Ui, label: &str, value: &mut String, placeholder: &str) -> Response {
    Field::new(label).show(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(placeholder)
                .desired_width(f32::INFINITY),
        )
    })
}

/// A labelled secret input; the value is never shown in clear text.
pub fn password_field(ui: &mut Ui, label: &str, value: &mut String, placeholder: &str) -> Response {
    Field::new(label).show(ui, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .password(true)
                .hint_text(placeholder)
                .desired_width(f32::INFINITY),
        )
    })
}

/// A labelled combo box choosing one of `options`.
pub fn select<T: PartialEq + Clone>(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    label: &str,
    current: &mut T,
    options: &[(T, String)],
) -> bool {
    let mut changed = false;
    let selected = options
        .iter()
        .find(|(value, _)| value == current)
        .map(|(_, name)| name.clone())
        .unwrap_or_default();
    Field::new(label).show(ui, |ui| {
        let width = ui.available_width();
        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected)
            .width(width)
            .show_ui(ui, |ui| {
                for (value, name) in options {
                    if ui.selectable_label(value == current, name).clicked() && value != current {
                        *current = value.clone();
                        changed = true;
                    }
                }
            })
            .response
    });
    changed
}

/// Segmented control for a small set of exclusive options.
pub fn segmented<T: PartialEq + Clone>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, String)],
) -> bool {
    let palette = palette(ui);
    let mut changed = false;
    let outer = egui::Frame::new()
        .fill(palette.raised)
        .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
        .corner_radius(CornerRadius::same(radius::SMALL))
        .inner_margin(egui::Margin::same(2));
    outer.show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for (value, name) in options {
                let selected = value == current;
                let galley = ui
                    .painter()
                    .layout_no_wrap(name.clone(), body_font(), palette.text);
                let width = galley.size().x + space::M * 2.0;
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(width, size::CONTROL - 4.0), Sense::click());
                response
                    .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, name));
                let fill = if selected {
                    palette.accent_soft
                } else if response.hovered() {
                    palette.raised_hover
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(radius::SMALL - 1), fill);
                let color = if selected {
                    palette.text
                } else {
                    palette.secondary
                };
                ui.painter()
                    .galley(rect.center() - galley.size() / 2.0, galley, color);
                focus_ring(ui, &response, rect, radius::SMALL - 1);
                if response.clicked() && !selected {
                    *current = value.clone();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// A full-width selectable row. Content added in `add` is laid out left to right.
pub fn list_row(
    ui: &mut Ui,
    id_salt: impl egui::AsIdSalt,
    selected: bool,
    label: &str,
    add: impl FnOnce(&mut Ui),
) -> Response {
    let palette = palette(ui);
    let width = ui.available_width();
    let id = ui.make_persistent_id(id_salt);
    let rect = Rect::from_min_size(ui.cursor().min, egui::vec2(width, size::NAV_ITEM));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    let fill = if selected {
        palette.accent_soft
    } else if response.hovered() {
        palette.raised_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius::SMALL), fill);
    if selected {
        ui.painter().rect_filled(
            Rect::from_min_size(
                egui::pos2(rect.left(), rect.center().y - 10.0),
                egui::vec2(3.0, 20.0),
            ),
            CornerRadius::same(2),
            palette.accent,
        );
    }
    let inner = rect.shrink2(egui::vec2(space::M, 0.0));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        add,
    );
    ui.advance_cursor_after_rect(rect);
    focus_ring(ui, &response, rect, radius::SMALL);
    response
}

/// Concrete empty state: what is missing and what to do next.
pub fn empty_state(ui: &mut Ui, icon: Icon, title: &str, body: &str, action: Option<&str>) -> bool {
    let palette = palette(ui);
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(space::XL);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, CornerRadius::same(radius::GROUP), palette.raised);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), Vec2::splat(size::ICON_LARGE)),
            icon,
            palette.secondary,
        );
        ui.add_space(space::S);
        ui.label(strong(title));
        ui.add(egui::Label::new(meta(ui, body)).wrap());
        if let Some(action) = action {
            ui.add_space(space::S);
            clicked = ui.add(Btn::primary(action).icon(Icon::Plus)).clicked();
        }
        ui.add_space(space::XL);
    });
    clicked
}

/// Inline notice with tone, short explanation and an optional recovery action.
pub fn notice(ui: &mut Ui, tone: Tone, title: &str, body: &str, action: Option<&str>) -> bool {
    let palette = palette(ui);
    let color = palette.tone(tone);
    let icon = match tone {
        Tone::Connected => Icon::Success,
        Tone::Warning => Icon::Alert,
        Tone::Danger => Icon::Failure,
        Tone::Neutral | Tone::Accent => Icon::Info,
    };
    let mut clicked = false;
    egui::Frame::new()
        .fill(palette.soft(color))
        .stroke(Stroke::new(
            theme::stroke::HAIRLINE,
            palette.soft_border(color),
        ))
        .corner_radius(CornerRadius::same(radius::GROUP))
        .inner_margin(egui::Margin::same(space::M as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let text = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(strong(title));
                if !body.is_empty() {
                    ui.add(egui::Label::new(meta(ui, body)).wrap());
                }
            };
            ui.horizontal_top(|ui| {
                ui.add(icons::image(ui.ctx(), icon, size::ICON, color));
                match action {
                    // The action is laid out first so long text wraps beside it.
                    Some(action) => {
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            clicked = ui.add(Btn::secondary(action)).clicked();
                            ui.with_layout(Layout::top_down(Align::Min), text);
                        });
                    }
                    None => {
                        ui.vertical(text);
                    }
                }
            });
        });
    clicked
}

/// Page title with optional meta line and right-aligned actions.
pub fn page_header(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    actions: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(page_title(title));
            if let Some(subtitle) = subtitle {
                ui.label(meta(ui, subtitle));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), actions);
    });
    ui.add_space(space::L);
}

/// A quiet raised group for related controls (radius 10).
pub fn group_frame(ui: &Ui) -> egui::Frame {
    let palette = palette(ui);
    egui::Frame::new()
        .fill(palette.raised)
        .corner_radius(CornerRadius::same(radius::GROUP))
        .inner_margin(egui::Margin::same(space::M as i8))
}

/// Result of a confirmation dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Confirm,
    Cancel,
}

/// Focused modal for destructive or irreversible decisions. Returns a decision once.
pub fn confirm_dialog(
    ctx: &egui::Context,
    id_salt: impl egui::AsIdSalt,
    title: &str,
    body: &str,
    confirm: &str,
    cancel: &str,
    danger: bool,
) -> Option<Decision> {
    let palette = theme::palette(ctx);
    let frame = egui::Frame::new()
        .fill(palette.shell)
        .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
        .corner_radius(CornerRadius::same(radius::SURFACE))
        .shadow(palette.soft_shadow())
        .inner_margin(egui::Margin::same(space::XL as i8));
    let mut decision = None;
    let modal = egui::Modal::new(egui::Id::NULL.with(("wsd-confirm", id_salt)))
        .frame(frame)
        .backdrop_color(palette.overlay)
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(section_title(title));
            ui.add_space(space::S);
            ui.add(egui::Label::new(RichText::new(body).color(palette.secondary)).wrap());
            ui.add_space(space::XL);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let confirm = if danger {
                    Btn::danger(confirm)
                } else {
                    Btn::primary(confirm)
                };
                let confirm = ui.add(confirm);
                let cancel = ui.add(Btn::secondary(cancel));
                // Keyboard users start on the safe choice; Tab reaches the other.
                let focused = ui.memory(|memory| memory.focused());
                if focused != Some(confirm.id) && focused != Some(cancel.id) {
                    cancel.request_focus();
                }
                if confirm.clicked() {
                    decision = Some(Decision::Confirm);
                }
                if cancel.clicked() {
                    decision = Some(Decision::Cancel);
                }
            });
        });
    if decision.is_none() && modal.should_close() {
        decision = Some(Decision::Cancel);
    }
    decision
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    use super::*;
    use crate::settings::ThemePreference;

    fn harness<'a>(app: impl FnMut(&mut Ui) + 'a) -> Harness<'a> {
        let mut app = app;
        let mut ready = false;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(480.0, 320.0))
            .build_ui(move |ui| {
                // Fonts become active on the pass after they are installed.
                if !ready {
                    theme::install_fonts(ui.ctx());
                    theme::apply(ui.ctx(), ThemePreference::Dark, true);
                    ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                app(ui);
            });
        harness.run();
        harness
    }

    #[test]
    fn buttons_click_by_label_and_expose_their_name() {
        let mut clicks = 0;
        {
            let mut harness = harness(|ui| {
                if ui.add(Btn::primary("Save").icon(Icon::Save)).clicked() {
                    clicks += 1;
                }
                ui.add(IconBtn::new(Icon::Trash, "Delete key").danger());
            });
            harness.get_by_label("Save").click();
            harness.run();
            harness.get_by_label("Delete key");
        }
        assert_eq!(clicks, 1);
    }

    #[test]
    fn segmented_changes_selection() {
        let mut value = 0;
        {
            let mut harness = harness(|ui| {
                segmented(
                    ui,
                    &mut value,
                    &[
                        (0, "Top".into()),
                        (1, "Center".into()),
                        (2, "Bottom".into()),
                    ],
                );
            });
            harness.get_by_label("Bottom").click();
            harness.run();
        }
        assert_eq!(value, 2);
    }

    #[test]
    fn fields_label_their_inputs() {
        let mut name = String::from("Studio");
        let mut harness = harness(|ui| {
            text_field(ui, "Device name", &mut name, "");
        });
        harness.run();
        harness.get_by_label("Device name");
    }

    #[test]
    fn collapsible_sections_toggle() {
        let mut shown = false;
        {
            let mut harness = harness(|ui| {
                shown = collapsible(ui, "appearance", "Appearance", false, |ui| {
                    ui.label("Title");
                })
                .is_some();
            });
            harness.run();
            harness.get_by_label("Appearance").click();
            harness.run();
        }
        assert!(shown);
    }

    #[test]
    fn confirm_dialog_starts_on_cancel_and_answers_the_keyboard() {
        let run = |keys: &[(egui::Modifiers, egui::Key)]| {
            let mut decisions = Vec::new();
            {
                let mut harness = harness(|ui| {
                    if let Some(decision) = confirm_dialog(
                        ui.ctx(),
                        "test",
                        "Delete profile?",
                        "This cannot be undone.",
                        "Delete",
                        "Cancel",
                        true,
                    ) {
                        decisions.push(decision);
                    }
                });
                harness.run();
                for (modifiers, key) in keys {
                    harness.key_press_modifiers(*modifiers, *key);
                    harness.run();
                }
            }
            decisions.first().copied()
        };
        let none = egui::Modifiers::NONE;
        assert_eq!(run(&[(none, egui::Key::Enter)]), Some(Decision::Cancel));
        assert_eq!(run(&[(none, egui::Key::Escape)]), Some(Decision::Cancel));
        assert_eq!(
            run(&[
                (egui::Modifiers::SHIFT, egui::Key::Tab),
                (none, egui::Key::Enter)
            ]),
            Some(Decision::Confirm)
        );
    }
}
