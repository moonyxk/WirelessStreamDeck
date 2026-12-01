//! Editor workspace (pages column, deck plate, inspector) and the virtual deck run mode.

use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Vec2,
};
use time::OffsetDateTime;
use wsd_actions::ActionOrigin;
use wsd_core::{
    Action, DeckModel, DeviceId, Dial, Key, KeyState, Page, PageId, Profile, ProfileId, Rev,
    Touchstrip, TouchstripSegment,
};
use wsd_deck::{DeckDevice, DeckEvent, TouchCoordinates};

use super::shell::{age, tone_icon};
use super::{
    ActionEditorContext, WirelessStreamDeckApp, action_kind, action_kind_name, edit_action,
    edit_key_appearance, edit_optional_action, touch_revision,
};
use crate::i18n::text;
use crate::icons::{self, Icon};
use crate::theme::{self, Tone, radius, size, space, stroke};
use crate::widgets::{self, Btn, Field, IconBtn, meta, strong};

const KEY_GAP: f32 = 12.0;
const PLATE_PADDING: f32 = 24.0;
const KEY_RADIUS: u8 = 10;
const KEY_MIN: f32 = 48.0;
const KEY_MAX_EDIT: f32 = 88.0;
const KEY_MAX_RUN: f32 = 112.0;
const SECTION_GAP: f32 = 16.0;
const SWIPE_THRESHOLD: f32 = 12.0;
const FEEDBACK_WINDOW: Duration = Duration::from_secs(30);

/// A Stream Deck + control selected in the editor instead of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlusControl {
    Dial(u8),
    Touchstrip,
}

/// Something the user asked to delete; removed only after confirmation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeleteTarget {
    Profile(ProfileId),
    Page(PageId),
    Key(u8),
    Dial(u8),
    Touchstrip,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlateMode {
    Edit,
    Run,
}

/// Drag-and-drop payload for reordering keys.
struct KeyDrag(u8);

pub(super) const DECK_MODELS: [DeckModel; 6] = [
    DeckModel::Original,
    DeckModel::Mk2,
    DeckModel::Mini,
    DeckModel::Xl,
    DeckModel::Neo,
    DeckModel::Plus,
];

pub(super) fn model_name(model: &DeckModel) -> &'static str {
    match model {
        DeckModel::Original => "Stream Deck",
        DeckModel::Mk2 => "Stream Deck MK.2",
        DeckModel::Mini => "Stream Deck Mini",
        DeckModel::Xl => "Stream Deck XL",
        DeckModel::Neo => "Stream Deck Neo",
        DeckModel::Plus => "Stream Deck +",
    }
}

fn new_rev() -> Rev {
    Rev::new(1, OffsetDateTime::now_utc(), DeviceId::from("local-editor"))
}

fn key_id(index: u8) -> Id {
    Id::unique(("wsd-deck-key", index))
}

/// Plugins, profiles, and pages offered by the action editors.
pub(super) type EditorLists = (
    Vec<wsd_net::RemotePluginDescriptor>,
    Vec<(ProfileId, String)>,
    Vec<(PageId, String)>,
);

/// Pixel geometry of the deck plate for the available width.
struct PlateGeometry {
    columns: u8,
    rows: u8,
    key: f32,
    grid: Vec2,
    strip_height: f32,
    size: Vec2,
}

impl PlateGeometry {
    fn new(
        available: f32,
        columns: u8,
        rows: u8,
        dials: u8,
        touchstrip: bool,
        mode: PlateMode,
    ) -> Self {
        let columns_f = f32::from(columns.max(1));
        let rows_f = f32::from(rows.max(1));
        let max = match mode {
            PlateMode::Edit => KEY_MAX_EDIT,
            PlateMode::Run => KEY_MAX_RUN,
        };
        let key = ((available - 2.0 * PLATE_PADDING - (columns_f - 1.0) * KEY_GAP) / columns_f)
            .clamp(KEY_MIN, max)
            .floor();
        let grid = Vec2::new(
            columns_f * key + (columns_f - 1.0) * KEY_GAP,
            rows_f * key + (rows_f - 1.0) * KEY_GAP,
        );
        let strip_height = if touchstrip {
            (grid.x / 8.0).max(44.0).round()
        } else {
            0.0
        };
        let dial_height = if dials > 0 {
            let diameter = (key * 0.78).round();
            match mode {
                PlateMode::Edit => diameter,
                PlateMode::Run => diameter + space::S + 24.0,
            }
        } else {
            0.0
        };
        let mut height = grid.y + 2.0 * PLATE_PADDING;
        if touchstrip {
            height += SECTION_GAP + strip_height;
        }
        if dials > 0 {
            height += SECTION_GAP + dial_height;
        }
        Self {
            columns,
            rows,
            key,
            grid,
            strip_height,
            size: Vec2::new(grid.x + 2.0 * PLATE_PADDING, height),
        }
    }

    fn key_rect(&self, origin: Pos2, index: u8) -> Rect {
        let column = f32::from(index % self.columns.max(1));
        let row = f32::from(index / self.columns.max(1));
        Rect::from_min_size(
            origin + Vec2::new(column * (self.key + KEY_GAP), row * (self.key + KEY_GAP)),
            Vec2::splat(self.key),
        )
    }

    fn strip_rect(&self, origin: Pos2) -> Rect {
        Rect::from_min_size(
            origin + Vec2::new(0.0, self.grid.y + SECTION_GAP),
            Vec2::new(self.grid.x, self.strip_height),
        )
    }

    /// Centre and radius of a dial knob.
    fn dial(&self, origin: Pos2, index: u8, count: u8) -> (Pos2, f32) {
        let mut top = origin.y + self.grid.y + SECTION_GAP;
        if self.strip_height > 0.0 {
            top += self.strip_height + SECTION_GAP;
        }
        let column = self.grid.x / f32::from(count.max(1));
        let diameter = (self.key * 0.78).round();
        let center = Pos2::new(
            origin.x + column * (f32::from(index) + 0.5),
            top + diameter / 2.0,
        );
        (center, diameter / 2.0)
    }
}

fn dashed_rect(painter: &egui::Painter, rect: Rect, corner: f32, stroke: Stroke) {
    // Straight edges dashed; corners drawn as short arcs so the outline stays rounded.
    let r = corner.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let edges = [
        [
            Pos2::new(rect.left() + r, rect.top()),
            Pos2::new(rect.right() - r, rect.top()),
        ],
        [
            Pos2::new(rect.right(), rect.top() + r),
            Pos2::new(rect.right(), rect.bottom() - r),
        ],
        [
            Pos2::new(rect.right() - r, rect.bottom()),
            Pos2::new(rect.left() + r, rect.bottom()),
        ],
        [
            Pos2::new(rect.left(), rect.bottom() - r),
            Pos2::new(rect.left(), rect.top() + r),
        ],
    ];
    for edge in edges {
        painter.extend(egui::Shape::dashed_line(&edge, stroke, 5.0, 4.0));
    }
    let corners = [
        (Pos2::new(rect.left() + r, rect.top() + r), 180.0_f32),
        (Pos2::new(rect.right() - r, rect.top() + r), 270.0),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (Pos2::new(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    for (center, start) in corners {
        let points = (0..=6)
            .map(|step| {
                let angle = (start + 15.0 * step as f32).to_radians();
                center + r * Vec2::angled(angle)
            })
            .collect::<Vec<_>>();
        painter.add(egui::Shape::line(points, stroke));
    }
}

fn dashed_circle(painter: &egui::Painter, center: Pos2, radius: f32, stroke: Stroke) {
    let segments = 28;
    for segment in 0..segments {
        if segment % 2 == 1 {
            continue;
        }
        let from = segment as f32 / segments as f32 * std::f32::consts::TAU;
        let to = (segment + 1) as f32 / segments as f32 * std::f32::consts::TAU;
        let points = (0..=3)
            .map(|step| {
                let angle = from + (to - from) * step as f32 / 3.0;
                center + radius * Vec2::angled(angle)
            })
            .collect::<Vec<_>>();
        painter.add(egui::Shape::line(points, stroke));
    }
}

impl WirelessStreamDeckApp {
    /// Drops selections that no longer exist on the current page or model.
    fn validate_editor_selection(&mut self) {
        let layout = self.virtual_deck.layout().clone();
        if self.selected_key.is_some_and(|key| key >= layout.key_count) {
            self.selected_key = None;
        }
        self.selected_control = match self.selected_control {
            Some(PlusControl::Dial(index)) if index < layout.dial_count => {
                Some(PlusControl::Dial(index))
            }
            Some(PlusControl::Touchstrip) if layout.has_touchstrip => Some(PlusControl::Touchstrip),
            _ => None,
        };
        if self
            .virtual_pressed
            .is_some_and(|key| key >= layout.key_count)
        {
            self.virtual_pressed = None;
        }
    }

    fn select_page(&mut self, page: PageId) {
        if self.active_page != page {
            self.active_page = page;
            self.selected_key = None;
            self.selected_control = None;
            self.renaming_page = None;
            self.render_dirty = true;
        }
    }

    pub(super) fn show_editor(&mut self, ui: &mut egui::Ui) {
        self.ensure_selection();
        self.validate_editor_selection();
        let palette = widgets::palette(ui);
        let compact = ui.ctx().content_rect().width() < size::RAIL_COMPACT_BELOW;
        egui::Panel::left("wsd-editor-pages")
            .resizable(false)
            .exact_size(if compact {
                size::PAGES_COLUMN_COMPACT
            } else {
                size::PAGES_COLUMN
            })
            .frame(
                egui::Frame::new()
                    .fill(palette.canvas)
                    .inner_margin(egui::Margin::same(space::L as i8)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("wsd-editor-pages-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.show_pages_column(ui));
            });
        egui::Panel::right("wsd-editor-inspector")
            .resizable(false)
            .exact_size(if compact {
                size::INSPECTOR_COMPACT
            } else {
                size::INSPECTOR
            })
            .frame(
                egui::Frame::new()
                    .fill(palette.shell)
                    .inner_margin(egui::Margin::symmetric(18, space::XL as i8)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("wsd-editor-inspector-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.show_inspector(ui));
            });
        let hint = self.t("Drag a key to move it \u{b7} Alt + arrow keys move the selected key \u{b7} Click + to add");
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.workspace)
                    .inner_margin(egui::Margin::same(space::XL as i8)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("wsd-editor-deck-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.show_startup_warning(ui);
                        self.show_deck_header(ui);
                        ui.add_space(space::XL);
                        self.show_plate(ui, PlateMode::Edit);
                        ui.add_space(space::M);
                        ui.vertical_centered(|ui| ui.label(meta(ui, hint)));
                    });
            });
        self.show_delete_confirmation(ui.ctx());
    }

    fn show_pages_column(&mut self, ui: &mut egui::Ui) {
        let palette = widgets::palette(ui);
        ui.spacing_mut().item_spacing.y = space::S;
        ui.label(meta(ui, self.t("PROFILE")));
        let profiles = self
            .config
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect::<Vec<_>>();
        let options_label = self.t("Profile options");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::S;
            let mut active = self.config.active_profile;
            let active_name = profiles
                .iter()
                .find(|(id, _)| *id == active)
                .map(|(_, name)| name.clone())
                .unwrap_or_default();
            egui::ComboBox::from_id_salt("wsd-profile-selector")
                .selected_text(active_name)
                .width(ui.available_width() - size::CONTROL - space::S)
                .truncate()
                .show_ui(ui, |ui| {
                    for (id, name) in &profiles {
                        ui.selectable_value(&mut active, *id, name);
                    }
                });
            if active != self.config.active_profile {
                self.config.active_profile = active;
                self.set_page_from_profile();
            }
            let more = ui.add(IconBtn::new(Icon::More, &options_label));
            egui::Popup::menu(&more).show(|ui| self.profile_menu(ui));
        });

        ui.add_space(space::M);
        let add_page = self.t("Add page");
        ui.horizontal(|ui| {
            ui.label(strong(self.t("Pages")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(IconBtn::new(Icon::Plus, &add_page).small())
                    .clicked()
                {
                    self.add_page();
                }
            });
        });
        let key_count = self.virtual_deck.layout().key_count;
        let pages = self
            .current_profile()
            .map(|profile| {
                profile
                    .pages
                    .iter()
                    .map(|page| {
                        (
                            page.id,
                            page.name.clone(),
                            page.keys.len(),
                            profile.home == page.id,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let keys_label = self.t("keys");
        let home_label = self.t("Home page");
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, (id, name, used, home)) in pages.into_iter().enumerate() {
            let selected = id == self.active_page;
            let summary = format!("{used}/{key_count} {keys_label}");
            let response = widgets::list_row(ui, ("wsd-page-row", index), selected, &name, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(meta(ui, &summary));
                    if home {
                        ui.add(icons::image(ui.ctx(), Icon::Key, 12.0, palette.dim))
                            .on_hover_text(&home_label);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&name).color(palette.text)).truncate(),
                        );
                    });
                });
            });
            if response.clicked() {
                self.select_page(id);
            }
        }
    }

    fn profile_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(220.0);
        let name_label = self.t("Profile name");
        let add_label = self.t("Add profile");
        let delete_label = self.t("Delete profile");
        let can_delete = self.config.profiles.len() > 1;
        let profile_count = self.config.profiles.len();
        let mut renamed = false;
        if let Some(profile) = self.current_profile_mut()
            && widgets::text_field(ui, &name_label, &mut profile.name, "").changed()
        {
            touch_revision(&mut profile.rev);
            renamed = true;
        }
        if renamed {
            self.mark_config_dirty();
        }
        ui.add_space(space::XS);
        if ui
            .add(Btn::quiet(&add_label).icon(Icon::Plus).full_width())
            .clicked()
        {
            let profile = Profile::new(
                format!("{} {}", self.t("Profile"), profile_count + 1),
                DeviceId::from("local-editor"),
            );
            self.config.active_profile = profile.id;
            self.config.profiles.push(profile);
            self.set_page_from_profile();
            self.mark_config_dirty();
            ui.close();
        }
        if ui
            .add_enabled(
                can_delete,
                Btn::quiet(&delete_label).icon(Icon::Trash).full_width(),
            )
            .clicked()
        {
            self.pending_delete = Some(DeleteTarget::Profile(self.config.active_profile));
            ui.close();
        }
    }

    fn add_page(&mut self) {
        let count = self
            .current_profile()
            .map_or(0, |profile| profile.pages.len());
        let page = Page::new(
            format!("{} {}", self.t("Page"), count + 1),
            DeviceId::from("local-editor"),
        );
        let page_id = page.id;
        if let Some(profile) = self.current_profile_mut() {
            profile.pages.push(page);
            touch_revision(&mut profile.rev);
        }
        self.select_page(page_id);
        self.mark_config_dirty();
    }
}

impl WirelessStreamDeckApp {
    fn deck_summary(&self) -> String {
        let layout = self.virtual_deck.layout();
        let mut summary = format!(
            "{} \u{b7} {} {} \u{b7} {} \u{d7} {}",
            model_name(&self.virtual_deck.model()),
            layout.key_count,
            self.t("keys"),
            layout.columns,
            layout.rows
        );
        if layout.dial_count > 0 {
            summary.push_str(&format!(
                " \u{b7} {} {}",
                layout.dial_count,
                self.t("dials")
            ));
        }
        if layout.has_touchstrip {
            summary.push_str(&format!(" \u{b7} {}", self.t("touch strip")));
        }
        summary
    }

    fn model_picker(&mut self, ui: &mut egui::Ui) {
        let label = self.t("Deck model");
        let options = DECK_MODELS
            .iter()
            .map(|model| (model.clone(), model_name(model).to_owned()))
            .collect::<Vec<_>>();
        let mut model = self.settings.virtual_model.clone();
        let changed = ui
            .allocate_ui_with_layout(Vec2::new(220.0, 0.0), Layout::top_down(Align::Min), |ui| {
                widgets::select(ui, "wsd-deck-model", &label, &mut model, &options)
            })
            .inner;
        if changed && model != self.settings.virtual_model {
            self.settings.virtual_model = model;
            self.selected_control = None;
            self.virtual_pressed = None;
            self.render_dirty = true;
            self.mark_settings_dirty();
        }
    }

    fn show_deck_header(&mut self, ui: &mut egui::Ui) {
        let page_name = self
            .current_page()
            .map(|page| page.name.clone())
            .unwrap_or_default();
        let can_delete = self
            .current_profile()
            .is_some_and(|profile| profile.pages.len() > 1);
        let summary = self.deck_summary();
        let rename_label = self.t("Rename page");
        let delete_label = self.t("Delete page");
        let rename_id = Id::unique("wsd-page-rename");
        let focus_pending = rename_id.with("focus-pending");
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S;
                    if let Some(draft) = self.renaming_page.as_mut() {
                        let response = ui.add(
                            egui::TextEdit::singleline(draft)
                                .id(rename_id)
                                .font(theme::semibold(theme::text::PAGE))
                                .desired_width(320.0),
                        );
                        if ui.data_mut(|data| data.remove_temp::<bool>(focus_pending)) == Some(true)
                        {
                            response.request_focus();
                        } else if response.lost_focus() {
                            let cancelled = ui.input(|input| input.key_pressed(egui::Key::Escape));
                            let draft = self.renaming_page.take().unwrap_or_default();
                            if !cancelled {
                                self.rename_page(&draft);
                            }
                        }
                    } else {
                        ui.add(egui::Label::new(widgets::page_title(&page_name)).truncate());
                        if ui
                            .add(IconBtn::new(Icon::Pencil, &rename_label).small())
                            .clicked()
                        {
                            self.renaming_page = Some(page_name.clone());
                            ui.data_mut(|data| data.insert_temp(focus_pending, true));
                        }
                        if ui
                            .add_enabled(
                                can_delete,
                                IconBtn::new(Icon::Trash, &delete_label).small(),
                            )
                            .clicked()
                        {
                            self.pending_delete = Some(DeleteTarget::Page(self.active_page));
                        }
                    }
                });
                ui.label(meta(ui, &summary));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.model_picker(ui);
            });
        });
    }

    fn rename_page(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let mut changed = false;
        if let Some(page) = self.current_page_mut()
            && page.name != name
        {
            name.clone_into(&mut page.name);
            touch_revision(&mut page.rev);
            changed = true;
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    /// Selects a key, creating it first when `create` is set and the slot is empty.
    fn select_key(&mut self, index: u8, create: bool) {
        let mut created = false;
        if create
            && let Some(page) = self.current_page_mut()
            && !page.keys.contains_key(&index)
        {
            page.keys.insert(
                index,
                Key {
                    rev: new_rev(),
                    ..Key::default()
                },
            );
            touch_revision(&mut page.rev);
            created = true;
        }
        self.selected_key = Some(index);
        self.selected_control = None;
        if created {
            self.mark_config_dirty();
        }
    }

    /// Selects a Stream Deck + control, creating it when the slot is empty.
    fn select_control(&mut self, control: PlusControl) {
        let mut created = false;
        if let Some(page) = self.current_page_mut() {
            match control {
                PlusControl::Dial(index) if !page.dials.contains_key(&index) => {
                    page.dials.insert(
                        index,
                        Dial {
                            rev: new_rev(),
                            ..Dial::default()
                        },
                    );
                    created = true;
                }
                PlusControl::Touchstrip if page.touchstrip.is_none() => {
                    page.touchstrip = Some(Touchstrip {
                        segments: vec![TouchstripSegment::default()],
                        rev: new_rev(),
                        ..Touchstrip::default()
                    });
                    created = true;
                }
                _ => {}
            }
            if created {
                touch_revision(&mut page.rev);
            }
        }
        self.selected_control = Some(control);
        if created {
            self.mark_config_dirty();
        }
    }

    /// Paints the deck plate and handles editing or run-mode input. Returns the plate rect.
    fn show_plate(&mut self, ui: &mut egui::Ui, mode: PlateMode) -> Rect {
        let palette = widgets::palette(ui);
        let layout = self.virtual_deck.layout().clone();
        let geometry = PlateGeometry::new(
            ui.available_width(),
            layout.columns,
            layout.rows,
            layout.dial_count,
            layout.has_touchstrip,
            mode,
        );
        let plate = ui
            .vertical_centered(|ui| ui.allocate_exact_size(geometry.size, Sense::hover()).0)
            .inner;
        ui.painter().rect(
            plate,
            CornerRadius::same(radius::SURFACE),
            palette.shell,
            Stroke::new(stroke::HAIRLINE, palette.border),
            StrokeKind::Inside,
        );
        let origin = plate.min + Vec2::splat(PLATE_PADDING);
        let (titles, dial_titles, strip_configured) = self
            .current_page()
            .map(|page| {
                (
                    page.keys
                        .iter()
                        .map(|(index, key)| (*index, key.appearance.title.clone()))
                        .collect::<std::collections::BTreeMap<_, _>>(),
                    page.dials
                        .iter()
                        .map(|(index, dial)| (*index, dial.appearance.title.clone()))
                        .collect::<std::collections::BTreeMap<_, _>>(),
                    page.touchstrip.is_some(),
                )
            })
            .unwrap_or_default();
        let key_word = self.t("Key");
        let empty_word = self.t("empty");
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let drag_source = egui::DragAndDrop::payload::<KeyDrag>(ui.ctx()).map(|payload| payload.0);
        let editing = mode == PlateMode::Edit;
        let mut drop = None;
        let mut clicked_key = None;
        let mut focused_key = None;
        let mut pressed_now = None;
        let mut run_clicks = Vec::new();

        for index in 0..layout.key_count {
            let rect = geometry.key_rect(origin, index);
            let title = titles.get(&index);
            let configured = title.is_some();
            let sense = if editing && configured {
                Sense::click_and_drag()
            } else {
                Sense::click()
            };
            let response = ui.interact(rect, key_id(index), sense);
            let selected =
                editing && self.selected_control.is_none() && self.selected_key == Some(index);
            let label = match title {
                Some(title) if !title.is_empty() => {
                    format!("{key_word} {} \u{b7} {title}", index + 1)
                }
                Some(_) => format!("{key_word} {}", index + 1),
                None => format!("{key_word} {}, {empty_word}", index + 1),
            };
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label)
            });

            let hovered = response.hovered();
            let pressed = !editing && response.is_pointer_button_down_on();
            if pressed {
                pressed_now = Some(index);
            }
            let face = if pressed { rect.shrink(3.0) } else { rect };
            let painter = ui.painter();
            match (configured, self.textures.get(&index)) {
                (true, Some(texture)) => {
                    let tint = if drag_source == Some(index) {
                        Color32::from_white_alpha(70)
                    } else {
                        Color32::WHITE
                    };
                    painter.add(
                        egui::epaint::RectShape::filled(face, CornerRadius::same(KEY_RADIUS), tint)
                            .with_texture(texture.id(), uv),
                    );
                }
                (true, None) => {
                    painter.rect_filled(face, CornerRadius::same(KEY_RADIUS), palette.raised);
                    let galley = widgets::elided(
                        ui,
                        title.map_or("", String::as_str),
                        FontId::proportional(theme::text::META),
                        palette.secondary,
                        face.width() - space::S,
                    );
                    painter.galley(
                        face.center() - galley.size() / 2.0,
                        galley,
                        palette.secondary,
                    );
                }
                (false, _) if editing => {
                    let color = if hovered {
                        palette.border_strong
                    } else {
                        palette.border
                    };
                    dashed_rect(
                        painter,
                        face.shrink(0.5),
                        f32::from(KEY_RADIUS),
                        Stroke::new(stroke::HAIRLINE, color),
                    );
                    icons::paint(
                        painter,
                        Rect::from_center_size(face.center(), Vec2::splat(size::ICON_LARGE)),
                        Icon::Plus,
                        if hovered {
                            palette.secondary
                        } else {
                            palette.dim
                        },
                    );
                }
                (false, _) => {
                    painter.rect_filled(face, CornerRadius::same(KEY_RADIUS), palette.canvas);
                }
            }
            if pressed {
                painter.rect_filled(
                    face,
                    CornerRadius::same(KEY_RADIUS),
                    Color32::from_white_alpha(28),
                );
            } else if !editing && configured && hovered {
                painter.rect_stroke(
                    face,
                    CornerRadius::same(KEY_RADIUS),
                    Stroke::new(stroke::HAIRLINE, palette.border_strong),
                    StrokeKind::Inside,
                );
            }
            if selected {
                painter.rect_stroke(
                    rect.expand(4.0),
                    CornerRadius::same(KEY_RADIUS + 3),
                    Stroke::new(stroke::SELECTED, palette.accent),
                    StrokeKind::Outside,
                );
            } else if response.has_focus() {
                painter.rect_stroke(
                    rect.expand(4.0),
                    CornerRadius::same(KEY_RADIUS + 3),
                    palette.focus_stroke(),
                    StrokeKind::Outside,
                );
            }

            if editing {
                if configured {
                    response.dnd_set_drag_payload(KeyDrag(index));
                }
                if let Some(payload) = response.dnd_hover_payload::<KeyDrag>()
                    && payload.0 != index
                {
                    painter.rect_filled(
                        rect,
                        CornerRadius::same(KEY_RADIUS),
                        palette.accent.gamma_multiply(0.18),
                    );
                    painter.rect_stroke(
                        rect,
                        CornerRadius::same(KEY_RADIUS),
                        Stroke::new(stroke::FOCUS, palette.accent),
                        StrokeKind::Inside,
                    );
                }
                if let Some(payload) = response.dnd_release_payload::<KeyDrag>()
                    && payload.0 != index
                {
                    drop = Some((payload.0, index));
                }
                if response.clicked() {
                    clicked_key = Some(index);
                } else if response.gained_focus() {
                    focused_key = Some(index);
                }
            } else if response.clicked() && self.virtual_pressed != Some(index) {
                run_clicks.push(index);
            }
        }

        if editing
            && let Some(source) = drag_source
            && let Some(pointer) = ui.input(|input| input.pointer.interact_pos())
        {
            if let Some(texture) = self.textures.get(&source) {
                let rect = Rect::from_center_size(pointer, Vec2::splat(geometry.key));
                let painter = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    Id::unique("wsd-key-drag-preview"),
                ));
                painter.add(
                    palette
                        .soft_shadow()
                        .as_shape(rect, CornerRadius::same(KEY_RADIUS)),
                );
                painter.add(
                    egui::epaint::RectShape::filled(
                        rect,
                        CornerRadius::same(KEY_RADIUS),
                        Color32::WHITE,
                    )
                    .with_texture(texture.id(), uv),
                );
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }

        if layout.has_touchstrip {
            let rect = geometry.strip_rect(origin);
            self.plate_touchstrip(ui, rect, mode, strip_configured);
        }
        for dial in 0..layout.dial_count {
            let (center, radius) = geometry.dial(origin, dial, layout.dial_count);
            self.plate_dial(ui, center, radius, dial, mode, dial_titles.get(&dial));
        }

        if editing {
            if let Some((source, target)) = drop {
                self.reorder_keys(source, target);
                self.selected_control = None;
            }
            if let Some(index) = clicked_key {
                self.select_key(index, true);
                ui.memory_mut(|memory| memory.request_focus(key_id(index)));
            } else if let Some(index) = focused_key {
                self.select_key(index, false);
            }
            self.move_selected_key_with_keyboard(ui, geometry.columns, geometry.rows);
        } else {
            for index in run_clicks {
                self.push_virtual_event(DeckEvent::KeyDown(index));
                self.push_virtual_event(DeckEvent::KeyUp(index));
            }
            if pressed_now != self.virtual_pressed {
                if let Some(previous) = self.virtual_pressed {
                    self.push_virtual_event(DeckEvent::KeyUp(previous));
                }
                if let Some(index) = pressed_now {
                    self.push_virtual_event(DeckEvent::KeyDown(index));
                }
                self.virtual_pressed = pressed_now;
            }
        }
        plate
    }

    /// Alt + arrow keys swap the selected key with its neighbour while the deck has focus.
    fn move_selected_key_with_keyboard(&mut self, ui: &mut egui::Ui, columns: u8, rows: u8) {
        let Some(selected) = self.selected_key else {
            return;
        };
        if self.selected_control.is_some() {
            return;
        }
        let count = columns.saturating_mul(rows);
        let deck_focused = ui
            .memory(|memory| memory.focused())
            .is_none_or(|id| (0..count).any(|index| key_id(index) == id));
        if !deck_focused {
            return;
        }
        let target = ui.input_mut(|input| {
            let alt = egui::Modifiers::ALT;
            if input.consume_key(alt, egui::Key::ArrowLeft) {
                (selected % columns > 0).then(|| selected - 1)
            } else if input.consume_key(alt, egui::Key::ArrowRight) {
                (selected % columns + 1 < columns && selected + 1 < count).then(|| selected + 1)
            } else if input.consume_key(alt, egui::Key::ArrowUp) {
                (selected >= columns).then(|| selected - columns)
            } else if input.consume_key(alt, egui::Key::ArrowDown) {
                (selected + columns < count).then(|| selected + columns)
            } else {
                None
            }
        });
        if let Some(target) = target {
            self.reorder_keys(selected, target);
            ui.memory_mut(|memory| memory.request_focus(key_id(target)));
        }
    }

    fn plate_touchstrip(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        mode: PlateMode,
        configured: bool,
    ) {
        let palette = widgets::palette(ui);
        let editing = mode == PlateMode::Edit;
        let id = Id::unique("wsd-deck-touchstrip");
        let sense = if editing {
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let response = ui.interact(rect, id, sense);
        let selected = editing && self.selected_control == Some(PlusControl::Touchstrip);
        let label = self.t("Touch strip");
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label));
        let painter = ui.painter();
        let corner = CornerRadius::same(KEY_RADIUS);
        match self.touchstrip_texture.as_ref() {
            Some(texture) if configured || !editing => {
                painter.add(
                    egui::epaint::RectShape::filled(rect, corner, Color32::WHITE).with_texture(
                        texture.id(),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    ),
                );
            }
            _ if editing && !configured => {
                let hovered = response.hovered();
                dashed_rect(
                    painter,
                    rect.shrink(0.5),
                    f32::from(KEY_RADIUS),
                    Stroke::new(
                        stroke::HAIRLINE,
                        if hovered {
                            palette.border_strong
                        } else {
                            palette.border
                        },
                    ),
                );
                icons::paint(
                    painter,
                    Rect::from_center_size(rect.center(), Vec2::splat(size::ICON_LARGE)),
                    Icon::Plus,
                    if hovered {
                        palette.secondary
                    } else {
                        palette.dim
                    },
                );
            }
            _ => {
                painter.rect_filled(rect, corner, palette.raised);
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    &label,
                    FontId::proportional(theme::text::META),
                    palette.secondary,
                );
            }
        }
        if selected {
            painter.rect_stroke(
                rect.expand(4.0),
                CornerRadius::same(KEY_RADIUS + 3),
                Stroke::new(stroke::SELECTED, palette.accent),
                StrokeKind::Outside,
            );
        } else if response.has_focus() {
            painter.rect_stroke(
                rect.expand(4.0),
                CornerRadius::same(KEY_RADIUS + 3),
                palette.focus_stroke(),
                StrokeKind::Outside,
            );
        }

        if editing {
            if response.clicked() {
                self.select_control(PlusControl::Touchstrip);
                response.request_focus();
            }
            return;
        }
        let Some((width, height)) = self.virtual_deck.touchstrip_size() else {
            return;
        };
        let map = |position: Pos2| {
            let x = ((position.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let y = ((position.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            TouchCoordinates {
                x: (x * width.saturating_sub(1) as f32).round() as u16,
                y: (y * height.saturating_sub(1) as f32).round() as u16,
            }
        };
        let origin_id = id.with("press-origin");
        if response.drag_started()
            && let Some(start) = ui.input(|input| input.pointer.press_origin())
        {
            ui.data_mut(|data| data.insert_temp(origin_id, start));
        }
        if response.drag_stopped() {
            let start = ui.data_mut(|data| data.remove_temp::<Pos2>(origin_id));
            let end = ui.input(|input| input.pointer.latest_pos());
            if let (Some(start), Some(end)) = (start, end) {
                let event = if (end.x - start.x).abs() >= SWIPE_THRESHOLD {
                    DeckEvent::TouchSwipe {
                        from: map(start),
                        to: map(end),
                    }
                } else {
                    DeckEvent::TouchPress(map(end))
                };
                self.push_virtual_event(event);
            }
        } else if response.clicked() {
            let position = response.interact_pointer_pos().unwrap_or(rect.center());
            self.push_virtual_event(DeckEvent::TouchPress(map(position)));
        } else if response.secondary_clicked() {
            let position = response.interact_pointer_pos().unwrap_or(rect.center());
            self.push_virtual_event(DeckEvent::TouchLongPress(map(position)));
        }
    }

    fn plate_dial(
        &mut self,
        ui: &mut egui::Ui,
        center: Pos2,
        radius: f32,
        index: u8,
        mode: PlateMode,
        title: Option<&String>,
    ) {
        let palette = widgets::palette(ui);
        let editing = mode == PlateMode::Edit;
        let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
        let response = ui.interact(rect, Id::unique(("wsd-deck-dial", index)), Sense::click());
        let selected = editing && self.selected_control == Some(PlusControl::Dial(index));
        let label = format!("{} {}", self.t("Dial"), index + 1);
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label));
        let hovered = response.hovered();
        let painter = ui.painter();
        if title.is_some() || !editing {
            painter.circle_filled(center, radius, palette.raised);
            painter.circle_stroke(
                center,
                radius,
                Stroke::new(
                    stroke::HAIRLINE,
                    if hovered {
                        palette.border_strong
                    } else {
                        palette.border
                    },
                ),
            );
            painter.line_segment(
                [
                    center - Vec2::new(0.0, radius * 0.86),
                    center - Vec2::new(0.0, radius * 0.62),
                ],
                Stroke::new(2.0, palette.secondary),
            );
            let caption = title
                .filter(|title| !title.is_empty())
                .cloned()
                .unwrap_or_else(|| (index + 1).to_string());
            let galley = widgets::elided(
                ui,
                &caption,
                FontId::proportional(theme::text::META),
                palette.secondary,
                radius * 1.5,
            );
            painter.galley(
                center - galley.size() / 2.0 + Vec2::new(0.0, radius * 0.12),
                galley,
                palette.secondary,
            );
        } else {
            dashed_circle(
                painter,
                center,
                radius - 0.5,
                Stroke::new(
                    stroke::HAIRLINE,
                    if hovered {
                        palette.border_strong
                    } else {
                        palette.border
                    },
                ),
            );
            icons::paint(
                painter,
                Rect::from_center_size(center, Vec2::splat(size::ICON_LARGE)),
                Icon::Plus,
                if hovered {
                    palette.secondary
                } else {
                    palette.dim
                },
            );
        }
        if selected {
            painter.circle_stroke(
                center,
                radius + 4.0,
                Stroke::new(stroke::SELECTED, palette.accent),
            );
        } else if response.has_focus() {
            painter.circle_stroke(center, radius + 4.0, palette.focus_stroke());
        }

        if editing {
            if response.clicked() {
                self.select_control(PlusControl::Dial(index));
                response.request_focus();
            }
            return;
        }
        if response.clicked() {
            self.push_virtual_event(DeckEvent::DialDown(index));
            self.push_virtual_event(DeckEvent::DialUp(index));
        }
        if hovered {
            let scroll = ui.input_mut(|input| {
                input.smooth_scroll_delta = Vec2::ZERO;
                input
                    .raw
                    .events
                    .iter()
                    .map(|event| match event {
                        egui::Event::MouseWheel { delta, .. } => delta.y,
                        _ => 0.0,
                    })
                    .sum::<f32>()
            });
            if scroll != 0.0 {
                self.push_virtual_event(DeckEvent::DialRotate {
                    dial: index,
                    delta: if scroll > 0.0 { 1 } else { -1 },
                });
            }
        }
        let turn_left = self.t("Turn left");
        let turn_right = self.t("Turn right");
        let row = center.y + radius + space::S + 12.0;
        let minus = Rect::from_center_size(Pos2::new(center.x - 16.0, row), Vec2::splat(24.0));
        let plus = Rect::from_center_size(Pos2::new(center.x + 16.0, row), Vec2::splat(24.0));
        if ui
            .put(minus, IconBtn::new(Icon::Minus, &turn_left).small())
            .clicked()
        {
            self.push_virtual_event(DeckEvent::DialRotate {
                dial: index,
                delta: -1,
            });
        }
        if ui
            .put(plus, IconBtn::new(Icon::Plus, &turn_right).small())
            .clicked()
        {
            self.push_virtual_event(DeckEvent::DialRotate {
                dial: index,
                delta: 1,
            });
        }
    }
}

/// Dashed drop target for key images. Returns true when "Remove image" was clicked.
fn image_drop_zone(
    ui: &mut egui::Ui,
    file_name: Option<&str>,
    drop_label: &str,
    remove_label: &str,
) -> bool {
    let palette = widgets::palette(ui);
    let hovering = ui.input(|input| !input.raw.hovered_files.is_empty());
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), Sense::hover());
    let color = if hovering {
        palette.accent
    } else {
        palette.border
    };
    if hovering {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(radius::GROUP),
            palette.accent.gamma_multiply(0.12),
        );
    }
    dashed_rect(
        ui.painter(),
        rect.shrink(0.5),
        f32::from(radius::GROUP),
        Stroke::new(stroke::HAIRLINE, color),
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            rect.center() - Vec2::new(0.0, 10.0),
            Vec2::splat(size::ICON),
        ),
        Icon::Download,
        if hovering {
            palette.accent
        } else {
            palette.secondary
        },
    );
    let galley = widgets::elided(
        ui,
        drop_label,
        FontId::proportional(theme::text::META),
        palette.secondary,
        rect.width() - space::L,
    );
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y + 4.0,
        ),
        galley,
        palette.secondary,
    );
    let mut remove = false;
    if let Some(file_name) = file_name {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                remove = ui.add(Btn::quiet(remove_label).icon(Icon::Trash)).clicked();
                ui.add(egui::Label::new(meta(ui, file_name)).truncate());
            });
        });
    }
    remove
}

impl WirelessStreamDeckApp {
    pub(super) fn show_virtual_deck(&mut self, ui: &mut egui::Ui) {
        let profile = self
            .current_profile()
            .map(|profile| profile.name.clone())
            .unwrap_or_default();
        let page = self
            .current_page()
            .map(|page| page.name.clone())
            .unwrap_or_default();
        let subtitle = format!(
            "{} \u{b7} {profile} / {page}",
            model_name(&self.virtual_deck.model())
        );
        let title = self.t("Virtual deck");
        widgets::page_header(ui, &title, Some(&subtitle), |ui| self.model_picker(ui));
        let idle = self.t("Press a key to run its action. Results appear here.");
        let locale = self.settings.locale;
        egui::ScrollArea::vertical()
            .id_salt("wsd-virtual-deck-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(space::L);
                let plate = self.show_plate(ui, PlateMode::Run);
                ui.add_space(space::L);
                let palette = widgets::palette(ui);
                let recent = self
                    .activity
                    .back()
                    .filter(|activity| activity.at.elapsed() < FEEDBACK_WINDOW)
                    .cloned();
                ui.horizontal(|ui| {
                    ui.add_space((plate.left() - ui.cursor().left()).max(0.0));
                    widgets::group_frame(ui).show(ui, |ui| {
                        ui.set_width(plate.width() - 2.0 * space::M);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = space::S;
                            match &recent {
                                Some(activity) => {
                                    ui.add(icons::image(
                                        ui.ctx(),
                                        tone_icon(activity.tone),
                                        size::ICON,
                                        palette.tone(activity.tone),
                                    ));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(meta(ui, age(locale, activity)));
                                        ui.with_layout(
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&activity.text)
                                                            .color(palette.text),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    });
                                }
                                None => {
                                    ui.add(icons::image(
                                        ui.ctx(),
                                        Icon::Info,
                                        size::ICON,
                                        palette.dim,
                                    ));
                                    ui.label(meta(ui, &idle));
                                }
                            }
                        });
                    });
                });
                if recent.is_some() {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            });
    }

    pub(super) fn editor_lists(&self) -> EditorLists {
        let plugins = match self.settings.role {
            Some(super::super::settings::AppRole::Host) => {
                super::remote_plugin_catalog(self.plugin_worker.as_deref())
            }
            Some(super::super::settings::AppRole::User) => self.remote_plugin_descriptors.clone(),
            Some(super::super::settings::AppRole::Client) | None => Vec::new(),
        };
        let profiles = self
            .config
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect();
        let pages = self
            .current_profile()
            .map(|profile| {
                profile
                    .pages
                    .iter()
                    .map(|page| (page.id, page.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        (plugins, profiles, pages)
    }

    fn inspector_header(
        &mut self,
        ui: &mut egui::Ui,
        caption: &str,
        title: &str,
        badge: Option<&str>,
        delete: Option<DeleteTarget>,
    ) {
        let delete_label = self.t("Delete");
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if let Some(target) = delete
                && ui.add(IconBtn::new(Icon::Trash, &delete_label)).clicked()
            {
                self.pending_delete = Some(target);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = space::XS;
                ui.label(meta(ui, caption));
                ui.add(egui::Label::new(widgets::section_title(title)).truncate());
                if let Some(badge) = badge {
                    widgets::tone_badge(ui, Tone::Accent, None, badge);
                }
            });
        });
        widgets::divider(ui);
    }

    pub(super) fn show_inspector(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = space::M;
        match self.selected_control {
            Some(PlusControl::Dial(index)) => self.show_dial_inspector(ui, index),
            Some(PlusControl::Touchstrip) => self.show_touchstrip_inspector(ui),
            None => self.show_key_inspector(ui),
        }
    }

    fn show_key_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.selected_key else {
            widgets::empty_state(
                ui,
                Icon::Key,
                &self.t("No key selected"),
                &self.t("Select a key on the deck to edit its appearance and action."),
                None,
            );
            return;
        };
        let locale = self.settings.locale;
        let caption = format!("{} {}", self.t("KEY"), index + 1);
        let Some(key) = self.current_page().and_then(|page| page.keys.get(&index)) else {
            self.inspector_header(ui, &caption, &self.t("Empty key"), None, None);
            if widgets::empty_state(
                ui,
                Icon::Plus,
                &self.t("Nothing on this key yet"),
                &self.t("Add an action to give this key a job."),
                Some(&self.t("Add action")),
            ) {
                self.select_key(index, true);
            }
            return;
        };
        let title = if key.appearance.title.is_empty() {
            self.t("Untitled")
        } else {
            key.appearance.title.clone()
        };
        let badge = text(locale, action_kind_name(action_kind(&key.action)));
        let file_name = key
            .appearance
            .image
            .as_ref()
            .map(|image| image.file_name.clone().unwrap_or_else(|| self.t("Image")));
        let origin = ActionOrigin::Key {
            profile: self.config.active_profile,
            page: self.active_page,
            index,
        };
        let current_value = self.display_states.get(&origin).map_or_else(
            || self.t("Not started"),
            |display| display.text(Instant::now()),
        );
        self.inspector_header(
            ui,
            &caption,
            &title,
            Some(&badge),
            Some(DeleteTarget::Key(index)),
        );

        let appearance_label = self.t("Appearance");
        let action_label = self.t("Action");
        let states_label = self.t("Toggle states");
        let state_label = self.t("State");
        let name_label = self.t("Name");
        let add_state_label = self.t("Add state");
        let remove_state_label = self.t("Remove state");
        let live_label = self.t("Live status");
        let drop_label = self.t("Drop PNG, JPEG, or GIF here");
        let remove_image_label = self.t("Remove image");
        let current_value_label = self.t("Current value");
        let (plugins, profiles, pages) = self.editor_lists();
        let option_ui = Rc::clone(&self.option_ui);
        let context = ActionEditorContext {
            locale,
            plugins: &plugins,
            profiles: &profiles,
            pages: &pages,
            options: &option_ui,
            depth: 0,
        };

        let mut changed = false;
        {
            let Some(key) = self
                .current_page_mut()
                .and_then(|page| page.keys.get_mut(&index))
            else {
                return;
            };
            widgets::collapsible(
                ui,
                "wsd-inspector-appearance",
                &appearance_label,
                true,
                |ui| {
                    changed |= edit_key_appearance(
                        ui,
                        &mut key.appearance,
                        locale,
                        "key-appearance",
                        false,
                    );
                    ui.add_space(space::XS);
                    if image_drop_zone(ui, file_name.as_deref(), &drop_label, &remove_image_label) {
                        key.appearance.image = None;
                        changed = true;
                    }
                },
            );
            widgets::collapsible(ui, "wsd-inspector-action", &action_label, true, |ui| {
                changed |= edit_action(ui, &mut key.action, "key-action", context);
                if matches!(key.action, Action::Display { .. }) {
                    Field::new(&current_value_label)
                        .show(ui, |ui| ui.label(widgets::mono(&current_value)));
                }
            });
            if changed && key.action == Action::Toggle && key.states.is_empty() {
                let appearance = key.appearance.clone();
                key.states = (0..2)
                    .map(|state| KeyState {
                        name: format!("State {}", state + 1),
                        appearance: appearance.clone(),
                        ..KeyState::default()
                    })
                    .collect();
            }
            if key.action == Action::Toggle {
                widgets::collapsible(ui, "wsd-inspector-states", &states_label, true, |ui| {
                    let mut remove = None;
                    let count = key.states.len();
                    for (position, state) in key.states.iter_mut().enumerate() {
                        ui.push_id(("wsd-toggle-state", position), |ui| {
                            widgets::group_frame(ui).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = space::M;
                                ui.horizontal(|ui| {
                                    ui.label(strong(format!("{state_label} {}", position + 1)));
                                    if count > 1 {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        IconBtn::new(
                                                            Icon::Trash,
                                                            &remove_state_label,
                                                        )
                                                        .small(),
                                                    )
                                                    .clicked()
                                                {
                                                    remove = Some(position);
                                                }
                                            },
                                        );
                                    }
                                });
                                changed |=
                                    widgets::text_field(ui, &name_label, &mut state.name, "")
                                        .changed();
                                changed |= edit_key_appearance(
                                    ui,
                                    &mut state.appearance,
                                    locale,
                                    "state-appearance",
                                    true,
                                );
                                changed |=
                                    edit_action(ui, &mut state.action, "state-action", context);
                            });
                        });
                    }
                    if let Some(position) = remove {
                        key.states.remove(position);
                        changed = true;
                    }
                    if ui
                        .add(Btn::secondary(&add_state_label).icon(Icon::Plus))
                        .clicked()
                    {
                        key.states.push(KeyState {
                            name: format!("State {}", key.states.len() + 1),
                            appearance: key.appearance.clone(),
                            ..KeyState::default()
                        });
                        changed = true;
                    }
                });
            }
            widgets::collapsible(ui, "wsd-inspector-live", &live_label, false, |ui| {
                changed |= super::edit_live_status(ui, &mut key.appearance, locale);
            });
            if changed {
                touch_revision(&mut key.rev);
            }
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    fn show_dial_inspector(&mut self, ui: &mut egui::Ui, index: u8) {
        let locale = self.settings.locale;
        let caption = format!("{} {}", self.t("DIAL"), index + 1);
        let Some(dial) = self.current_page().and_then(|page| page.dials.get(&index)) else {
            self.inspector_header(ui, &caption, &self.t("Empty dial"), None, None);
            if widgets::empty_state(
                ui,
                Icon::Plus,
                &self.t("Nothing on this dial yet"),
                &self.t("Add actions for turning and pressing the dial."),
                Some(&self.t("Add dial")),
            ) {
                self.select_control(PlusControl::Dial(index));
            }
            return;
        };
        let title = if dial.appearance.title.is_empty() {
            self.t("Untitled")
        } else {
            dial.appearance.title.clone()
        };
        self.inspector_header(ui, &caption, &title, None, Some(DeleteTarget::Dial(index)));
        let appearance_label = self.t("Appearance");
        let actions_label = self.t("Actions");
        let turn_left = self.t("Turn left");
        let turn_right = self.t("Turn right");
        let press = self.t("Press");
        let (plugins, profiles, pages) = self.editor_lists();
        let option_ui = Rc::clone(&self.option_ui);
        let context = ActionEditorContext {
            locale,
            plugins: &plugins,
            profiles: &profiles,
            pages: &pages,
            options: &option_ui,
            depth: 0,
        };
        let mut changed = false;
        {
            let Some(page) = self.current_page_mut() else {
                return;
            };
            let Some(dial) = page.dials.get_mut(&index) else {
                return;
            };
            widgets::collapsible(
                ui,
                "wsd-inspector-dial-appearance",
                &appearance_label,
                true,
                |ui| {
                    changed |= edit_key_appearance(
                        ui,
                        &mut dial.appearance,
                        locale,
                        "dial-appearance",
                        false,
                    );
                },
            );
            widgets::collapsible(
                ui,
                "wsd-inspector-dial-actions",
                &actions_label,
                true,
                |ui| {
                    changed |= edit_optional_action(
                        ui,
                        &mut dial.turn_left,
                        "dial-left",
                        turn_left,
                        context,
                    );
                    changed |= edit_optional_action(
                        ui,
                        &mut dial.turn_right,
                        "dial-right",
                        turn_right,
                        context,
                    );
                    changed |=
                        edit_optional_action(ui, &mut dial.press, "dial-press", press, context);
                },
            );
            if changed {
                touch_revision(&mut dial.rev);
                touch_revision(&mut page.rev);
            }
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    fn show_touchstrip_inspector(&mut self, ui: &mut egui::Ui) {
        let locale = self.settings.locale;
        let caption = self.t("TOUCH STRIP");
        if self
            .current_page()
            .is_none_or(|page| page.touchstrip.is_none())
        {
            self.inspector_header(ui, &caption, &self.t("Empty touch strip"), None, None);
            if widgets::empty_state(
                ui,
                Icon::Plus,
                &self.t("Nothing on the touch strip yet"),
                &self.t("Add swipe actions and tap segments."),
                Some(&self.t("Add touch strip")),
            ) {
                self.select_control(PlusControl::Touchstrip);
            }
            return;
        }
        self.inspector_header(
            ui,
            &caption,
            &self.t("Touch strip"),
            None,
            Some(DeleteTarget::Touchstrip),
        );
        let gestures_label = self.t("Gestures");
        let swipe_left = self.t("Swipe left");
        let swipe_right = self.t("Swipe right");
        let segment_label = self.t("Segment");
        let remove_segment_label = self.t("Remove segment");
        let tap = self.t("Tap");
        let add_segment = self.t("Add segment");
        let (plugins, profiles, pages) = self.editor_lists();
        let option_ui = Rc::clone(&self.option_ui);
        let context = ActionEditorContext {
            locale,
            plugins: &plugins,
            profiles: &profiles,
            pages: &pages,
            options: &option_ui,
            depth: 0,
        };
        let mut changed = false;
        {
            let Some(page) = self.current_page_mut() else {
                return;
            };
            let Some(strip) = page.touchstrip.as_mut() else {
                return;
            };
            widgets::collapsible(
                ui,
                "wsd-inspector-strip-gestures",
                &gestures_label,
                true,
                |ui| {
                    changed |= edit_optional_action(
                        ui,
                        &mut strip.swipe_left,
                        "strip-swipe-left",
                        swipe_left,
                        context,
                    );
                    changed |= edit_optional_action(
                        ui,
                        &mut strip.swipe_right,
                        "strip-swipe-right",
                        swipe_right,
                        context,
                    );
                },
            );
            let mut remove = None;
            let count = strip.segments.len();
            for (position, segment) in strip.segments.iter_mut().enumerate() {
                let title = format!("{segment_label} {}", position + 1);
                widgets::collapsible(
                    ui,
                    ("wsd-inspector-strip-segment", position),
                    &title,
                    position == 0,
                    |ui| {
                        ui.push_id(("wsd-strip-segment", position), |ui| {
                            changed |= edit_key_appearance(
                                ui,
                                &mut segment.appearance,
                                locale,
                                "segment-appearance",
                                false,
                            );
                            changed |= edit_optional_action(
                                ui,
                                &mut segment.tap,
                                "segment-tap",
                                tap.clone(),
                                context,
                            );
                            if count > 1
                                && ui
                                    .add(Btn::quiet(&remove_segment_label).icon(Icon::Trash))
                                    .clicked()
                            {
                                remove = Some(position);
                            }
                        });
                    },
                );
            }
            if let Some(position) = remove {
                strip.segments.remove(position);
                changed = true;
            }
            if ui
                .add(Btn::secondary(&add_segment).icon(Icon::Plus))
                .clicked()
            {
                strip.segments.push(TouchstripSegment::default());
                changed = true;
            }
            if changed {
                touch_revision(&mut strip.rev);
                touch_revision(&mut page.rev);
            }
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    fn show_delete_confirmation(&mut self, ctx: &egui::Context) {
        let Some(target) = self.pending_delete else {
            return;
        };
        let (title, body) = match target {
            DeleteTarget::Profile(_) => (
                "Delete profile?",
                "The profile and all of its pages and keys are removed. This cannot be undone.",
            ),
            DeleteTarget::Page(_) => (
                "Delete page?",
                "The page and all of its keys are removed. This cannot be undone.",
            ),
            DeleteTarget::Key(_) => (
                "Delete key?",
                "The key's appearance and action are removed. This cannot be undone.",
            ),
            DeleteTarget::Dial(_) => (
                "Delete dial?",
                "The dial's appearance and actions are removed. This cannot be undone.",
            ),
            DeleteTarget::Touchstrip => (
                "Delete touch strip?",
                "The touch strip and all of its segments are removed. This cannot be undone.",
            ),
        };
        let decision = widgets::confirm_dialog(
            ctx,
            "wsd-delete",
            &self.t(title),
            &self.t(body),
            &self.t("Delete"),
            &self.t("Cancel"),
            true,
        );
        match decision {
            Some(widgets::Decision::Confirm) => {
                self.pending_delete = None;
                self.apply_delete(target);
            }
            Some(widgets::Decision::Cancel) => self.pending_delete = None,
            None => {}
        }
    }

    pub(super) fn apply_delete(&mut self, target: DeleteTarget) {
        match target {
            DeleteTarget::Profile(id) => {
                if self.config.profiles.len() <= 1 {
                    return;
                }
                self.config.profiles.retain(|profile| profile.id != id);
                if self.config.active_profile == id {
                    self.config.active_profile = self.config.profiles[0].id;
                    self.set_page_from_profile();
                }
            }
            DeleteTarget::Page(id) => {
                let mut next = None;
                if let Some(profile) = self.current_profile_mut() {
                    if profile.pages.len() <= 1 {
                        return;
                    }
                    let position = profile.pages.iter().position(|page| page.id == id);
                    profile.pages.retain(|page| page.id != id);
                    if profile.home == id {
                        profile.home = profile.pages[0].id;
                    }
                    next = Some(position.map_or(profile.home, |position| {
                        profile.pages[position.min(profile.pages.len() - 1)].id
                    }));
                    touch_revision(&mut profile.rev);
                }
                if self.active_page == id
                    && let Some(next) = next
                {
                    self.select_page(next);
                }
            }
            DeleteTarget::Key(index) => {
                if let Some(page) = self.current_page_mut()
                    && page.keys.remove(&index).is_some()
                {
                    touch_revision(&mut page.rev);
                }
            }
            DeleteTarget::Dial(index) => {
                if let Some(page) = self.current_page_mut()
                    && page.dials.remove(&index).is_some()
                {
                    touch_revision(&mut page.rev);
                }
            }
            DeleteTarget::Touchstrip => {
                if let Some(page) = self.current_page_mut()
                    && page.touchstrip.take().is_some()
                {
                    touch_revision(&mut page.rev);
                }
            }
        }
        self.mark_config_dirty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::editor as test_app;

    fn titled(title: &str) -> Key {
        let mut key = Key {
            rev: new_rev(),
            ..Key::default()
        };
        title.clone_into(&mut key.appearance.title);
        key
    }

    fn title_at(app: &WirelessStreamDeckApp, index: u8) -> Option<String> {
        app.current_page()
            .and_then(|page| page.keys.get(&index))
            .map(|key| key.appearance.title.clone())
    }

    #[test]
    fn alt_arrow_moves_the_selected_key_within_the_grid() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = test_app(&temp);
        let page = app.current_page_mut().unwrap();
        page.keys.insert(0, titled("A"));
        page.keys.insert(1, titled("B"));
        app.selected_key = Some(0);
        let mut harness = egui_kittest::Harness::builder().build_ui_state(
            |ui, app: &mut WirelessStreamDeckApp| {
                app.move_selected_key_with_keyboard(ui, 5, 3);
            },
            app,
        );

        harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowRight);
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(app.selected_key, Some(1));
        assert_eq!(title_at(app, 1).as_deref(), Some("A"));
        assert_eq!(title_at(app, 0).as_deref(), Some("B"));

        harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowUp);
        harness.run_steps(2);
        assert_eq!(harness.state().selected_key, Some(1));

        harness.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowDown);
        harness.run_steps(2);
        let app = harness.state();
        assert_eq!(app.selected_key, Some(6));
        assert_eq!(title_at(app, 6).as_deref(), Some("A"));
        assert_eq!(title_at(app, 1), None);
    }

    #[test]
    fn selecting_an_empty_slot_creates_a_key_only_when_asked() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = test_app(&temp);
        app.selected_control = Some(PlusControl::Touchstrip);

        app.select_key(4, false);
        assert_eq!(app.selected_key, Some(4));
        assert_eq!(app.selected_control, None);
        assert!(!app.current_page().unwrap().keys.contains_key(&4));

        app.select_key(4, true);
        assert!(app.current_page().unwrap().keys.contains_key(&4));
    }

    #[test]
    fn deleting_pages_keeps_one_and_selects_a_neighbour() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = test_app(&temp);
        let first = app.active_page;
        app.add_page();
        let second = app.active_page;
        assert_ne!(first, second);

        app.apply_delete(DeleteTarget::Page(second));
        assert_eq!(app.active_page, first);
        assert_eq!(app.current_profile().unwrap().pages.len(), 1);

        app.apply_delete(DeleteTarget::Page(first));
        assert_eq!(app.current_profile().unwrap().pages.len(), 1);
        assert_eq!(app.active_page, first);
    }
}
