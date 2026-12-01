//! Global shell: app rail, context bar, workspace, activity strip and the first-run role choice.

use std::time::Duration;

use eframe::egui::{self, Align, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Vec2};

use super::{
    Activity, AppRole, Link, Locale, NetworkWorker, SaveState, Screen, WirelessStreamDeckApp,
};
use crate::icons::{self, Icon};
use crate::theme::{self, Tone, radius, size, space, text};
use crate::widgets::{self, Btn, IconBtn, NavBadge, meta, nav_item, status_badge};

const HISTORY_HEIGHT: f32 = 220.0;

impl Screen {
    fn icon(self) -> Icon {
        match self {
            Self::Editor => Icon::Editor,
            Self::VirtualDeck => Icon::VirtualDeck,
            Self::Connections => Icon::Connections,
            Self::Integrations => Icon::Integrations,
            Self::Plugins => Icon::Plugins,
            Self::Permissions => Icon::Permissions,
            Self::Settings => Icon::Settings,
        }
    }
}

pub(super) fn tone_icon(tone: Tone) -> Icon {
    match tone {
        Tone::Connected => Icon::Success,
        Tone::Warning => Icon::Alert,
        Tone::Danger => Icon::Failure,
        Tone::Accent | Tone::Neutral => Icon::Info,
    }
}

/// Compact relative age such as "now", "42 s" or "3 min".
pub(super) fn age(locale: Locale, activity: &Activity) -> String {
    let seconds = activity.at.elapsed().as_secs();
    match seconds {
        0..5 => crate::i18n::text(locale, "now"),
        5..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h", seconds / 3600),
    }
}

pub(super) fn role_label(role: AppRole) -> &'static str {
    match role {
        AppRole::Host => "Host",
        AppRole::Client => "Client",
        AppRole::User => "User",
    }
}

pub(super) fn role_icon(role: AppRole) -> Icon {
    match role {
        AppRole::Host => Icon::Server,
        AppRole::Client => Icon::VirtualDeck,
        AppRole::User => Icon::Laptop,
    }
}

fn brand_mark(ui: &mut egui::Ui, side: f32) {
    let palette = widgets::palette(ui);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(7),
        palette.raised,
        Stroke::new(1.0, palette.accent),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(side * 0.57)),
        Icon::VirtualDeck,
        palette.accent,
    );
}

fn status_dot(ui: &mut egui::Ui, color: egui::Color32) {
    let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().circle_filled(dot.center(), 4.0, color);
}

impl WirelessStreamDeckApp {
    pub(super) fn show_shell(&mut self, ui: &mut egui::Ui) {
        let palette = theme::palette(ui.ctx());
        let Some(role) = self.settings.role else {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(palette.canvas)
                        .inner_margin(egui::Margin::same(space::XXL as i8)),
                )
                .show(ui, |ui| self.show_role_wizard(ui));
            return;
        };
        if !self.screen_allowed(self.screen, role) {
            self.screen = Screen::home(role);
        }
        if ui.input_mut(|input| {
            input.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ))
        }) {
            self.save_all();
        }

        let compact = ui.max_rect().width() < size::RAIL_COMPACT_BELOW;
        let bar = egui::Frame::new().fill(palette.shell);
        egui::Panel::left("wsd-rail")
            .resizable(false)
            .exact_size(if compact {
                size::RAIL_COMPACT
            } else {
                size::RAIL
            })
            .frame(bar.inner_margin(egui::Margin::symmetric(space::S as i8, space::L as i8)))
            .show(ui, |ui| self.show_rail(ui, role, compact));
        egui::Panel::top("wsd-context-bar")
            .resizable(false)
            .exact_size(size::CONTEXT_BAR)
            .frame(bar.inner_margin(egui::Margin::symmetric(space::L as i8, 0)))
            .show(ui, |ui| self.show_context_bar(ui, role));
        egui::Panel::bottom("wsd-activity-strip")
            .resizable(false)
            .exact_size(size::ACTIVITY_STRIP)
            .frame(bar.inner_margin(egui::Margin::symmetric(space::L as i8, 0)))
            .show(ui, |ui| self.show_activity_strip(ui, role));
        if self.show_activity {
            egui::Panel::bottom("wsd-activity-history")
                .resizable(false)
                .exact_size(HISTORY_HEIGHT)
                .frame(bar.inner_margin(egui::Margin::symmetric(space::L as i8, space::M as i8)))
                .show(ui, |ui| self.show_activity_history(ui));
        }
        // The editor lays out its own columns edge to edge.
        let margin = if self.screen == Screen::Editor {
            0
        } else {
            space::XL as i8
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.workspace)
                    .inner_margin(egui::Margin::same(margin)),
            )
            .show(ui, |ui| self.show_workspace(ui));
        if self.show_about {
            self.show_about_dialog(&ui.ctx().clone());
        }
    }

    fn nav_badge(&self, screen: Screen) -> Option<NavBadge> {
        let count = match screen {
            Screen::Connections => self.pending_peers.len(),
            Screen::Permissions => self.pending_permissions.len(),
            Screen::Integrations => self
                .integration_status
                .values()
                .filter(|status| super::integration_needs_attention(status))
                .count(),
            Screen::Plugins => {
                let problems = usize::from(self.plugin_error.is_some())
                    + self
                        .plugin_worker
                        .as_ref()
                        .map_or(0, |worker| worker.rejected().len());
                let updates = self
                    .plugin_worker
                    .as_ref()
                    .map(|worker| worker.descriptors())
                    .unwrap_or_default()
                    .iter()
                    .filter(|installed| {
                        self.plugin_gallery.iter().any(|gallery| {
                            gallery.id == installed.id
                                && crate::plugin_gallery::availability(
                                    gallery,
                                    Some(&installed.version),
                                ) == crate::plugin_gallery::PluginAvailability::Update
                        })
                    })
                    .count();
                problems + updates
            }
            _ => 0,
        };
        (count > 0).then(|| NavBadge {
            label: count.min(99).to_string(),
            tone: if matches!(screen, Screen::Integrations)
                || (screen == Screen::Plugins
                    && (self.plugin_error.is_some()
                        || self
                            .plugin_worker
                            .as_ref()
                            .is_some_and(|worker| !worker.rejected().is_empty())))
            {
                Tone::Danger
            } else {
                Tone::Warning
            },
        })
    }

    fn show_rail(&mut self, ui: &mut egui::Ui, role: AppRole, compact: bool) {
        let palette = widgets::palette(ui);
        ui.spacing_mut().item_spacing.y = space::XS;
        ui.horizontal(|ui| {
            if compact {
                ui.add_space((ui.available_width() - 28.0).max(0.0) / 2.0);
            } else {
                ui.add_space(space::S);
            }
            brand_mark(ui, 28.0);
            if !compact {
                ui.spacing_mut().item_spacing.x = space::S;
                ui.add(
                    egui::Label::new(
                        RichText::new(self.t("Wireless Stream Deck"))
                            .font(theme::semibold(text::BODY))
                            .color(palette.text),
                    )
                    .truncate(),
                );
            }
        });
        ui.add_space(space::XL);
        for screen in Screen::ALL {
            if !self.screen_allowed(screen, role) {
                continue;
            }
            let badge = self.nav_badge(screen);
            let label = self.t(screen.label());
            if nav_item(
                ui,
                screen.icon(),
                &label,
                self.screen == screen,
                badge.as_ref(),
                compact,
            )
            .clicked()
            {
                self.screen = screen;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            self.show_rail_footer(ui, role, compact);
        });
    }

    fn show_rail_footer(&mut self, ui: &mut egui::Ui, role: AppRole, compact: bool) {
        let help_label = self.t("Help");
        let help = nav_item(ui, Icon::Help, &help_label, false, None, compact);
        egui::Popup::menu(&help).show(|ui| self.help_menu(ui));
        ui.add_space(space::XS);
        let palette = widgets::palette(ui);
        let link_color = palette.tone(self.link.status().tone());
        let role_name = self.t(role_label(role));
        let link_name = self.t(self.link.label());
        if compact {
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), size::NAV_ITEM),
                Sense::hover(),
            );
            icons::paint(
                ui.painter(),
                Rect::from_center_size(rect.center(), Vec2::splat(size::ICON_LARGE)),
                role_icon(role),
                palette.secondary,
            );
            ui.painter()
                .circle_filled(rect.center() + egui::vec2(9.0, -9.0), 4.0, link_color);
            response.on_hover_text(format!("{role_name} · {link_name}"));
            return;
        }
        ui.add_space(space::XS);
        let devices = self.network_peers.len();
        ui.horizontal(|ui| {
            ui.add_space(space::S);
            ui.label(meta(
                ui,
                format!(
                    "{}: {devices} · v{}",
                    self.t("Devices"),
                    env!("CARGO_PKG_VERSION")
                ),
            ));
        });
        ui.horizontal(|ui| {
            ui.add_space(space::S);
            egui::Frame::new()
                .fill(palette.raised)
                .stroke(Stroke::new(1.0, palette.border))
                .corner_radius(CornerRadius::same(radius::SMALL))
                .inner_margin(egui::Margin::symmetric(space::S as i8, 2))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(&role_name)
                            .font(theme::semibold(text::META))
                            .color(palette.text),
                    );
                });
            status_dot(ui, link_color);
            ui.add(
                egui::Label::new(
                    RichText::new(&link_name)
                        .size(text::META)
                        .color(palette.text),
                )
                .truncate(),
            );
        });
        ui.horizontal(|ui| {
            ui.add_space(space::S);
            ui.label(meta(ui, self.t("Role").to_uppercase()));
        });
        ui.add_space(space::XS);
        widgets::divider(ui);
    }

    /// Prefilled bug report form for this installation.
    pub(super) fn bug_report_url(&self) -> String {
        let role = self.settings.role.map_or("none", role_label);
        crate::help::bug_report_url(env!("CARGO_PKG_VERSION"), &crate::help::platform(), role)
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(180.0);
        if ui
            .add(Btn::quiet(&self.t("Help")).icon(Icon::Globe).full_width())
            .clicked()
        {
            crate::help::open_url(&crate::help::help_url(
                crate::help::HelpTopic::Home,
                self.settings.locale,
            ));
        }
        if ui
            .add(
                Btn::quiet(&self.t("Report a bug"))
                    .icon(Icon::Alert)
                    .full_width(),
            )
            .clicked()
        {
            crate::help::open_url(&self.bug_report_url());
        }
        if ui
            .add(Btn::quiet(&self.t("About")).icon(Icon::Info).full_width())
            .clicked()
        {
            self.show_about = true;
        }
    }

    fn show_about_dialog(&mut self, ctx: &egui::Context) {
        let palette = theme::palette(ctx);
        let frame = egui::Frame::new()
            .fill(palette.shell)
            .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(radius::SURFACE))
            .shadow(palette.soft_shadow())
            .inner_margin(egui::Margin::same(space::XL as i8));
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::NULL.with("wsd-about"))
            .frame(frame)
            .backdrop_color(palette.overlay)
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.horizontal(|ui| {
                    brand_mark(ui, 28.0);
                    ui.label(widgets::section_title(self.t("Wireless Stream Deck")));
                });
                ui.add_space(space::S);
                ui.label(format!(
                    "{} {}",
                    self.t("Version"),
                    env!("CARGO_PKG_VERSION")
                ));
                ui.label(meta(ui, "MIT OR Apache-2.0"));
                ui.hyperlink(crate::help::REPOSITORY_URL);
                ui.add_space(space::XL);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = ui.add(Btn::secondary(&self.t("Close"))).clicked();
                });
            });
        if close || modal.should_close() {
            self.show_about = false;
        }
    }

    fn breadcrumb(&self) -> Vec<String> {
        let mut parts = vec![self.t(self.screen.label())];
        if self.screen == Screen::Editor {
            if let Some(profile) = self.current_profile() {
                parts.push(profile.name.clone());
            }
            if let Some(page) = self.current_page() {
                parts.push(page.name.clone());
                if let Some(index) = self.selected_key {
                    let mut key = format!("{} {}", self.t("Key"), u16::from(index) + 1);
                    if let Some(title) = page
                        .keys
                        .get(&index)
                        .map(|key| key.appearance.title.trim())
                        .filter(|title| !title.is_empty())
                    {
                        key = format!("{key} · {title}");
                    }
                    parts.push(key);
                }
            }
        }
        parts
    }

    fn link_text(&self) -> String {
        let mut label = self.t(self.link.label());
        if self.link == Link::Connected
            && let Some(room) = self.network.as_ref().and_then(NetworkWorker::room)
        {
            let room: String = room.room_id.to_string().chars().take(6).collect();
            label = format!("{label} · {} {room}", self.t("Room"));
        }
        label
    }

    fn show_context_bar(&mut self, ui: &mut egui::Ui, role: AppRole) {
        let palette = widgets::palette(ui);
        ui.horizontal_centered(|ui| {
            let parts = self.breadcrumb();
            let last = parts.len().saturating_sub(1);
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    ui.label(RichText::new("›").color(palette.dim));
                }
                let label = if index == last {
                    RichText::new(part)
                        .font(theme::semibold(text::BODY))
                        .color(palette.text)
                } else {
                    RichText::new(part).color(palette.secondary)
                };
                ui.add(egui::Label::new(label).truncate());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.screen == Screen::Editor
                    && ui
                        .add(Btn::secondary(&self.t("Test deck")).icon(Icon::VirtualDeck))
                        .on_hover_text(self.t("Try the layout on the virtual deck"))
                        .clicked()
                {
                    self.screen = Screen::VirtualDeck;
                }
                let save_tip = format!("{} (Ctrl+S)", self.t("Save now"));
                if ui
                    .add(Btn::secondary(&self.t("Save")).icon(Icon::Save))
                    .on_hover_text(save_tip)
                    .clicked()
                {
                    self.save_all();
                }
                ui.add_space(space::S);
                self.show_save_state(ui);
                ui.add_space(space::M);
                status_badge(ui, self.link.status(), &self.link_text());
                if role != AppRole::Host && self.is_admin {
                    widgets::tone_badge(ui, Tone::Accent, Some(Icon::Key), &self.t("Admin"));
                }
                self.show_system_admin_badge(ui);
            });
        });
    }

    /// Drawn inside a right-to-left layout, so the label is added before its icon.
    fn show_save_state(&mut self, ui: &mut egui::Ui) {
        let palette = widgets::palette(ui);
        match self.save_state() {
            SaveState::Saved => {
                ui.label(meta(ui, self.t("Saved")));
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Check,
                    size::ICON,
                    palette.connected,
                ));
            }
            SaveState::Queued => {
                ui.label(meta(ui, self.t("Unsaved changes")));
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Clock,
                    size::ICON,
                    palette.secondary,
                ));
            }
            SaveState::Saving => {
                ui.label(meta(ui, self.t("Saving…")));
                ui.add(egui::Spinner::new().size(size::ICON));
            }
            SaveState::Failed(error) => {
                if ui
                    .add(Btn::quiet(&self.t("Retry")).icon(Icon::Retry))
                    .clicked()
                {
                    self.save_error = None;
                    self.save_all();
                }
                ui.label(RichText::new(error).size(text::META).color(palette.danger));
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Alert,
                    size::ICON,
                    palette.danger,
                ));
            }
        }
    }

    fn show_activity_strip(&mut self, ui: &mut egui::Ui, role: AppRole) {
        let palette = widgets::palette(ui);
        ui.horizontal_centered(|ui| {
            let history = self.t("Activity history");
            if ui
                .add(
                    IconBtn::new(Icon::History, &history)
                        .small()
                        .selected(self.show_activity),
                )
                .clicked()
            {
                self.show_activity = !self.show_activity;
            }
            if let Some(latest) = self.activity.back() {
                let color = palette.tone(latest.tone);
                ui.add(icons::image(
                    ui.ctx(),
                    tone_icon(latest.tone),
                    size::ICON,
                    color,
                ));
                let width = (ui.available_width() * 0.45).max(120.0);
                let galley = widgets::elided(
                    ui,
                    &latest.text,
                    egui::FontId::proportional(text::META),
                    palette.text,
                    width,
                );
                let response = ui
                    .add(egui::Label::new(galley).sense(Sense::click()))
                    .on_hover_text(&latest.text);
                if response.clicked() {
                    self.show_activity = !self.show_activity;
                }
                ui.label(meta(ui, age(self.settings.locale, latest)));
                if latest.at.elapsed().as_secs() < 60 {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            } else {
                ui.label(meta(ui, self.t("No activity yet")));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.show_strip_actions(ui, role);
            });
        });
    }

    fn show_strip_actions(&mut self, ui: &mut egui::Ui, role: AppRole) {
        let palette = widgets::palette(ui);
        if role == AppRole::Host && self.action_worker.is_running() {
            if ui
                .add(Btn::danger(&self.t("Stop action")).icon(Icon::Close))
                .clicked()
            {
                self.action_worker.cancel_current();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        if self.prepared_update.is_some() {
            if ui
                .add(Btn::quiet(&self.t("Restart to update")).icon(Icon::Download))
                .clicked()
            {
                self.install_prepared_update();
            }
        } else if self.available_update.is_some()
            && ui
                .add(Btn::quiet(&self.t("Update available")).icon(Icon::Download))
                .clicked()
        {
            self.screen = Screen::Settings;
        }
        let review = self.t("Review");
        let mut pending = Vec::new();
        if self.screen_allowed(Screen::Permissions, role) && !self.pending_permissions.is_empty() {
            pending.push((
                Screen::Permissions,
                format!(
                    "{}: {}",
                    self.t("Permission requests"),
                    self.pending_permissions.len()
                ),
            ));
        }
        if !self.pending_peers.is_empty() {
            pending.push((
                Screen::Connections,
                format!(
                    "{}: {}",
                    self.t("Pending devices"),
                    self.pending_peers.len()
                ),
            ));
        }
        for (screen, label) in pending {
            if ui
                .add(Btn::quiet(&review).icon(Icon::ArrowRight))
                .on_hover_text(&label)
                .clicked()
            {
                self.screen = screen;
            }
            ui.label(RichText::new(label).size(text::META).color(palette.text));
            status_dot(ui, palette.warning);
            ui.add_space(space::M);
        }
    }

    fn show_activity_history(&mut self, ui: &mut egui::Ui) {
        let palette = widgets::palette(ui);
        ui.horizontal(|ui| {
            ui.label(widgets::strong(self.t("Activity")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(IconBtn::new(Icon::Close, &self.t("Close")).small())
                    .clicked()
                {
                    self.show_activity = false;
                }
            });
        });
        ui.add_space(space::XS);
        if self.activity.is_empty() {
            ui.label(meta(ui, self.t("No activity yet")));
            return;
        }
        let locale = self.settings.locale;
        egui::ScrollArea::vertical()
            .id_salt("wsd-activity-history")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in self.activity.iter().rev() {
                    ui.horizontal(|ui| {
                        ui.add(icons::image(
                            ui.ctx(),
                            tone_icon(entry.tone),
                            size::ICON,
                            palette.tone(entry.tone),
                        ));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(meta(ui, age(locale, entry)));
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&entry.text)
                                            .size(text::META)
                                            .color(palette.text),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    });
                }
            });
    }

    pub(super) fn show_startup_warning(&mut self, ui: &mut egui::Ui) {
        let Some(warning) = self.startup_warning.clone() else {
            return;
        };
        if widgets::notice(
            ui,
            Tone::Warning,
            &self.t("Needs attention"),
            &warning,
            Some(&self.t("Dismiss")),
        ) {
            self.startup_warning = None;
        }
        ui.add_space(space::L);
    }

    fn show_workspace(&mut self, ui: &mut egui::Ui) {
        if self.screen != Screen::Editor {
            self.show_startup_warning(ui);
        }
        match self.screen {
            Screen::Editor => self.show_editor(ui),
            Screen::VirtualDeck => self.show_virtual_deck(ui),
            screen => {
                egui::ScrollArea::vertical()
                    .id_salt(("wsd-page", screen.label()))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(if screen == Screen::Settings {
                            size::SETTINGS_NAV + space::XL + size::CONTENT_MAX
                        } else {
                            size::CONTENT_MAX
                        });
                        self.show_admin_page(ui, screen);
                    });
                self.show_admin_dialogs(ui.ctx());
            }
        }
    }

    pub(super) fn show_role_wizard(&mut self, ui: &mut egui::Ui) {
        let palette = widgets::palette(ui);
        egui::ScrollArea::vertical()
            .id_salt("wsd-role-wizard")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let margin = ((ui.available_width() - 920.0) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(margin);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - margin);
                        self.show_role_wizard_body(ui, palette);
                    });
                });
            });
    }

    fn show_role_wizard_body(&mut self, ui: &mut egui::Ui, palette: theme::Palette) {
        ui.horizontal(|ui| {
            brand_mark(ui, 32.0);
            ui.label(
                RichText::new(self.t("Wireless Stream Deck"))
                    .font(theme::semibold(text::SECTION))
                    .color(palette.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut locale = self.settings.locale;
                let options = [Locale::English, Locale::German]
                    .map(|value| (value, value.native_name().to_owned()));
                if widgets::segmented(ui, &mut locale, &options) {
                    self.settings.locale = locale;
                    self.refresh_tray_labels();
                    self.mark_settings_dirty();
                }
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Globe,
                    size::ICON,
                    palette.secondary,
                ))
                .on_hover_text(self.t("Language"));
            });
        });
        ui.add_space(space::XXL);
        ui.label(widgets::page_title(self.t("Set up this computer")));
        ui.add_space(space::XS);
        ui.add(
            egui::Label::new(
                RichText::new(self.t(
                    "Every key press travels to one host, which runs the action. Choose what this computer does in that chain.",
                ))
                .color(palette.secondary),
            )
            .wrap(),
        );
        ui.add_space(space::XL);
        self.show_role_chain(ui, palette);
        ui.add_space(space::XL);
        if let Some(warning) = self.startup_warning.clone() {
            widgets::notice(
                ui,
                Tone::Warning,
                &self.t("Needs attention"),
                &warning,
                None,
            );
            ui.add_space(space::L);
        }
        self.show_role_cards(ui, palette);
        let has_layouts = self
            .config
            .profiles
            .iter()
            .any(|profile| profile.pages.iter().any(|page| !page.keys.is_empty()));
        if has_layouts {
            ui.add_space(space::L);
            ui.horizontal(|ui| {
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Info,
                    size::ICON,
                    palette.secondary,
                ));
                ui.label(meta(
                    ui,
                    self.t("Existing layouts on this computer are kept."),
                ));
            });
        }
    }

    /// Deck → Client → Host ← User, so each role is shown by its place in the chain.
    fn show_role_chain(&self, ui: &mut egui::Ui, palette: theme::Palette) {
        let nodes = [
            (Icon::Keyboard, self.t("Stream Deck"), false),
            (Icon::VirtualDeck, self.t("Client"), false),
            (Icon::Server, self.t("Host"), true),
            (Icon::Laptop, self.t("User"), false),
        ];
        let links = [
            ("→", self.t("USB")),
            ("→", self.t("Encrypted relay")),
            ("←", self.t("Edits layouts")),
        ];
        egui::Frame::new()
            .fill(palette.raised)
            .corner_radius(CornerRadius::same(radius::GROUP))
            .inner_margin(egui::Margin::symmetric(space::L as i8, space::M as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    for (index, (icon, label, host)) in nodes.iter().enumerate() {
                        if let Some((arrow, note)) = index.checked_sub(1).map(|link| &links[link]) {
                            ui.add_space(space::S);
                            ui.label(meta(ui, note));
                            ui.label(RichText::new(*arrow).size(text::SECTION).color(palette.dim));
                            ui.add_space(space::S);
                        }
                        let (fill, stroke, color) = if *host {
                            (palette.accent_soft, palette.accent, palette.text)
                        } else {
                            (palette.shell, palette.border, palette.secondary)
                        };
                        egui::Frame::new()
                            .fill(fill)
                            .stroke(Stroke::new(1.0, stroke))
                            .corner_radius(CornerRadius::same(radius::SMALL))
                            .inner_margin(egui::Margin::symmetric(space::M as i8, space::S as i8))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add(icons::image(
                                        ui.ctx(),
                                        *icon,
                                        size::ICON,
                                        if *host { palette.accent } else { color },
                                    ));
                                    ui.label(
                                        RichText::new(label)
                                            .font(theme::semibold(text::BODY))
                                            .color(color),
                                    );
                                });
                            });
                    }
                });
            });
    }

    fn show_role_cards(&mut self, ui: &mut egui::Ui, palette: theme::Palette) {
        let roles = [
            (
                AppRole::Host,
                "Runs every action and owns the authoritative configuration.",
                "Next: create a room, then pair decks and editors.",
                "Use as Host",
            ),
            (
                AppRole::Client,
                "Connects a physical or virtual deck and reports inputs.",
                "Next: enter the pairing code shown on the host.",
                "Use as Client",
            ),
            (
                AppRole::User,
                "Edits layouts remotely without executing actions locally.",
                "Next: pair with the host, then edit its layouts.",
                "Use as User",
            ),
        ];
        let mut chosen = None;
        ui.columns(roles.len(), |columns| {
            for (ui, (role, description, next, action)) in columns.iter_mut().zip(roles) {
                widgets::group_frame(ui)
                    .inner_margin(egui::Margin::same(space::L as i8))
                    .show(ui, |ui| {
                        // Columns are justified; plain top-down keeps wrapped text unstretched.
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.set_width(ui.available_width());
                            ui.set_min_height(220.0);
                            let (rect, _) =
                                ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(radius::GROUP),
                                palette.shell,
                            );
                            icons::paint(
                                ui.painter(),
                                Rect::from_center_size(
                                    rect.center(),
                                    Vec2::splat(size::ICON_LARGE),
                                ),
                                role_icon(role),
                                palette.accent,
                            );
                            ui.add_space(space::S);
                            ui.label(widgets::section_title(self.t(role_label(role))));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(self.t(description)).color(palette.secondary),
                                )
                                .wrap(),
                            );
                            ui.add_space(space::S);
                            ui.add(egui::Label::new(meta(ui, self.t(next))).wrap());
                            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                                if ui.add(Btn::primary(&self.t(action)).full_width()).clicked() {
                                    chosen = Some(role);
                                }
                            });
                        });
                    });
            }
        });
        if let Some(role) = chosen {
            self.choose_role(role);
        }
    }
}
