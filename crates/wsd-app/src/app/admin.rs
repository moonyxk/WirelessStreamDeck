//! Settings, connections, integrations, plugins and permissions (DESIGN-PLAN §5.4–5.8).

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{
    self, Align, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, Vec2,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use wsd_actions::{
    IntegrationProvider, PackageInfo, PluginDescriptor, SIGN_IN_AGAIN, SignatureStatus,
};
use wsd_core::{AclGrant, DeckModel};
use wsd_net::{PermissionDecision, Role};

use super::{
    AppRole, AutostartStart, AutostartState, INTEGRATION_WAITING, Link, Locale, NetworkWorker,
    PERMISSION_REQUEST_TTL, Screen, ThemePreference, WirelessStreamDeckApp, editor,
    integration_needs_attention, provider_name, short_device_id,
};
use crate::debug::grants::Unlock;
use crate::icons::{self, Icon};
use crate::network::PAIRING_TTL_SECONDS;
use crate::plugin_gallery::PluginAvailability;
use crate::theme::{self, Tone, size, space, text};
use crate::widgets::{
    self, Btn, Decision, Field, IconBtn, Status, meta, mono, status_badge, tone_badge,
};

const PROVIDERS: [IntegrationProvider; 4] = [
    IntegrationProvider::Obs,
    IntegrationProvider::Spotify,
    IntegrationProvider::Twitch,
    IntegrationProvider::Discord,
];
const AUDIT_VISIBLE: usize = 200;
const ROW_HEIGHT: f32 = 44.0;
const CONNECTOR: f32 = 44.0;

fn format_plugin_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes.saturating_add(1023) / 1024).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsCategory {
    #[default]
    General,
    Appearance,
    Network,
    Integrations,
    Plugins,
    Updates,
    Autostart,
    Diagnostics,
}

impl SettingsCategory {
    const ALL: [Self; 8] = [
        Self::General,
        Self::Appearance,
        Self::Network,
        Self::Integrations,
        Self::Plugins,
        Self::Updates,
        Self::Autostart,
        Self::Diagnostics,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance & language",
            Self::Network => "Network",
            Self::Integrations => "Integrations",
            Self::Plugins => "Plugins",
            Self::Updates => "Updates",
            Self::Autostart => "Start at login",
            Self::Diagnostics => "Diagnostics",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::General => "Role of this computer and the virtual deck it shows.",
            Self::Appearance => "Theme and language of the app.",
            Self::Network => "How this computer reaches the encrypted relay.",
            Self::Integrations => "Services that keys can control.",
            Self::Plugins => "Sandboxed extensions that add actions.",
            Self::Updates => "Check, download and install new versions.",
            Self::Autostart => "Start Wireless Stream Deck when you sign in.",
            Self::Diagnostics => "Storage locations and identifiers for support.",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Appearance => Icon::Appearance,
            Self::Network => Icon::Globe,
            Self::Integrations => Icon::Integrations,
            Self::Plugins => Icon::Plugins,
            Self::Updates => Icon::Download,
            Self::Autostart => Icon::Power,
            Self::Diagnostics => Icon::Diagnostics,
        }
    }

    fn allowed(self, role: AppRole) -> bool {
        match self {
            Self::Integrations | Self::Plugins => role == AppRole::Host,
            _ => true,
        }
    }
}

/// View state of the admin screens that is not persisted.
#[derive(Default)]
pub(super) struct AdminUi {
    pub(super) settings_category: SettingsCategory,
    pub(super) pending_role: Option<AppRole>,
    pub(super) pending_block: Option<String>,
    pub(super) pending_permanent: Option<String>,
    pub(super) audit_filter: String,
    pub(super) audit_problems_only: bool,
    pub(super) pending_plugin: Option<PendingPluginInstall>,
    pub(super) plugin_tab: PluginTab,
}

#[derive(Clone)]
pub(super) struct PendingPluginInstall {
    pub(super) path: PathBuf,
    pub(super) info: PackageInfo,
    pub(super) temporary: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PluginTab {
    #[default]
    Gallery,
    Installed,
}

/// What the integration status string means for the card.
struct IntegrationView {
    status: Status,
    label: &'static str,
    error: Option<String>,
    detail: Option<String>,
}

fn integration_view(locale: Locale, status: Option<&str>) -> IntegrationView {
    let idle = IntegrationView {
        status: Status::Neutral,
        label: "Not connected",
        error: None,
        detail: None,
    };
    let Some(status) = status else {
        return idle;
    };
    if status == INTEGRATION_WAITING {
        return IntegrationView {
            status: Status::Waiting,
            label: "Waiting for OBS",
            error: None,
            detail: None,
        };
    }
    if status.starts_with("error") {
        if !integration_needs_attention(status) {
            return idle;
        }
        let error = status
            .trim_start_matches("error")
            .trim_start_matches(':')
            .trim();
        return IntegrationView {
            status: Status::Error,
            label: if error.starts_with(SIGN_IN_AGAIN) {
                "Sign in again"
            } else {
                "Error"
            },
            error: Some(error.to_owned()),
            detail: None,
        };
    }
    if status == "Connecting" || status == crate::i18n::text(locale, "Connecting") {
        return IntegrationView {
            status: Status::Waiting,
            label: "Connecting",
            error: None,
            detail: None,
        };
    }
    IntegrationView {
        status: Status::Connected,
        label: "Connected",
        error: None,
        detail: Some(status.to_owned()),
    }
}

fn provider_icon(provider: IntegrationProvider) -> Icon {
    match provider {
        IntegrationProvider::Obs => Icon::Radio,
        IntegrationProvider::Spotify => Icon::Play,
        IntegrationProvider::Twitch => Icon::Monitor,
        IntegrationProvider::Discord => Icon::Users,
    }
}

fn provider_summary(provider: IntegrationProvider) -> &'static str {
    match provider {
        IntegrationProvider::Obs => "Scenes, sources, audio, streaming and recording.",
        IntegrationProvider::Spotify => "Playback, volume, likes and playlists.",
        IntegrationProvider::Twitch => "Markers, clips, chat and stream info.",
        IntegrationProvider::Discord => "Mute, deafen and voice channels.",
    }
}

fn net_role_label(role: Role) -> &'static str {
    match role {
        Role::Host => "Host",
        Role::Client => "Client",
        Role::User => "User",
    }
}

fn net_role_icon(role: Role) -> Icon {
    match role {
        Role::Host => Icon::Server,
        Role::Client => Icon::VirtualDeck,
        Role::User => Icon::Laptop,
    }
}

/// `482913` → `482 913`, so the code is easy to read aloud.
fn grouped_code(code: &str) -> String {
    if code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()) {
        format!("{} {}", &code[..3], &code[3..])
    } else {
        code.to_owned()
    }
}

fn seconds_until(expires_at: &str) -> Option<i64> {
    let at = OffsetDateTime::parse(expires_at, &Rfc3339).ok()?;
    Some((at - OffsetDateTime::now_utc()).whole_seconds())
}

fn countdown(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn local_time(at: OffsetDateTime) -> OffsetDateTime {
    time::UtcOffset::current_local_offset().map_or(at, |offset| at.to_offset(offset))
}

/// `10:02:03` for today, otherwise `2026-11-29 10:02`.
fn clock_label(at: OffsetDateTime) -> String {
    let at = local_time(at);
    if at.date() == local_time(OffsetDateTime::now_utc()).date() {
        format!("{:02}:{:02}:{:02}", at.hour(), at.minute(), at.second())
    } else {
        format!(
            "{}-{:02}-{:02} {:02}:{:02}",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute()
        )
    }
}

/// Splits a `"{unix seconds} | {event}"` audit line.
pub(super) fn parse_audit(line: &str) -> (Option<OffsetDateTime>, &str) {
    line.split_once(" | ")
        .and_then(|(seconds, event)| {
            let at = OffsetDateTime::from_unix_timestamp(seconds.trim().parse().ok()?).ok()?;
            Some((Some(at), event))
        })
        .unwrap_or((None, line))
}

pub(super) fn audit_tone(event: &str) -> Tone {
    let event = event.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| event.contains(word));
    if has(&[
        "rejected",
        "failed",
        "invalid",
        "blocked",
        "denied",
        "could not",
    ]) {
        Tone::Danger
    } else if has(&["requested", "expired", "kicked", "revoked"]) {
        Tone::Warning
    } else if has(&[
        "granted",
        "accepted",
        "approved",
        "completed",
        "applied",
        "authorized",
        "unblocked",
    ]) {
        Tone::Connected
    } else {
        Tone::Neutral
    }
}

/// Audit lines matching the filter, newest first.
pub(super) fn filter_audit<'a>(
    lines: impl DoubleEndedIterator<Item = &'a String>,
    query: &str,
    problems_only: bool,
) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    lines
        .rev()
        .map(String::as_str)
        .filter(|line| {
            let (_, event) = parse_audit(line);
            (query.is_empty() || event.to_lowercase().contains(&query))
                && (!problems_only || matches!(audit_tone(event), Tone::Danger | Tone::Warning))
        })
        .collect()
}

fn icon_tile(ui: &mut egui::Ui, icon: Icon, tone: Tone) {
    let palette = widgets::palette(ui);
    let color = if tone == Tone::Neutral {
        palette.secondary
    } else {
        palette.tone(tone)
    };
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size::CONTROL), Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(theme::radius::SMALL),
        if tone == Tone::Neutral {
            palette.raised_hover
        } else {
            palette.soft(color)
        },
    );
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(size::ICON)),
        icon,
        color,
    );
}

/// Title and meta line stacked; both truncate to the available width.
fn title_block(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add(egui::Label::new(widgets::strong(title)).truncate());
        if !detail.is_empty() {
            ui.add(egui::Label::new(meta(ui, detail)).truncate());
        }
    });
}

/// A fixed-height row; `add` lays out left to right and may right-align with a nested layout.
fn item_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(egui::vec2(width, ROW_HEIGHT));
            add(ui);
        },
    );
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let palette = widgets::palette(ui);
    widgets::group_frame(ui)
        .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn category_header(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    actions: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(widgets::section_title(title));
            ui.label(meta(ui, description));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), actions);
    });
    ui.add_space(space::M);
}

fn labelled(ui: &mut egui::Ui, label: &str, hint: Option<&str>, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = space::XS;
        ui.label(meta(ui, label));
        add(ui);
        if let Some(hint) = hint {
            ui.add(egui::Label::new(meta(ui, hint)).wrap());
        }
    });
}

fn copy_row(ui: &mut egui::Ui, label: &str, value: &str, copy_tooltip: &str) {
    item_row(ui, |ui| {
        ui.add_sized(
            egui::vec2(160.0, ROW_HEIGHT),
            egui::Label::new(meta(ui, label)).truncate(),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(IconBtn::new(Icon::Copy, copy_tooltip).small())
                .clicked()
            {
                ui.ctx().copy_text(value.to_owned());
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(mono(value)).truncate());
            });
        });
    });
}

struct PathNode {
    icon: Icon,
    title: String,
    detail: String,
    tone: Tone,
}

/// This computer → encrypted relay → host or devices, coloured by state.
fn signal_path(ui: &mut egui::Ui, nodes: &[PathNode; 3], summary: &str) {
    let palette = widgets::palette(ui);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 60.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, summary));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let node_width = ((width - CONNECTOR * 2.0) / 3.0).max(80.0);
    let painter = ui.painter();
    let mut previous: Option<Rect> = None;
    for (index, node) in nodes.iter().enumerate() {
        let left = rect.left() + index as f32 * (node_width + CONNECTOR);
        let node_rect = Rect::from_min_size(
            egui::pos2(left, rect.top()),
            egui::vec2(node_width, rect.height()),
        );
        let color = if node.tone == Tone::Neutral {
            palette.secondary
        } else {
            palette.tone(node.tone)
        };
        painter.rect(
            node_rect,
            CornerRadius::same(theme::radius::GROUP),
            palette.raised,
            Stroke::new(
                theme::stroke::HAIRLINE,
                if node.tone == Tone::Neutral {
                    palette.border
                } else {
                    palette.soft_border(color)
                },
            ),
            egui::StrokeKind::Inside,
        );
        let tile = Rect::from_min_size(
            egui::pos2(
                node_rect.left() + space::M,
                node_rect.center().y - size::CONTROL / 2.0,
            ),
            Vec2::splat(size::CONTROL),
        );
        painter.rect_filled(
            tile,
            CornerRadius::same(theme::radius::SMALL),
            if node.tone == Tone::Neutral {
                palette.raised_hover
            } else {
                palette.soft(color)
            },
        );
        icons::paint(
            painter,
            Rect::from_center_size(tile.center(), Vec2::splat(size::ICON)),
            node.icon,
            color,
        );
        let text_left = tile.right() + space::S;
        let text_width = (node_rect.right() - space::M - text_left).max(16.0);
        let title = widgets::elided(
            ui,
            &node.title,
            theme::semibold(text::BODY),
            palette.text,
            text_width,
        );
        let detail = widgets::elided(
            ui,
            &node.detail,
            FontId::proportional(text::META),
            palette.secondary,
            text_width,
        );
        painter.galley(
            egui::pos2(text_left, node_rect.center().y - title.size().y),
            title,
            palette.text,
        );
        painter.galley(
            egui::pos2(text_left, node_rect.center().y + 1.0),
            detail,
            palette.secondary,
        );
        if let Some(previous) = previous {
            let line = match node.tone {
                Tone::Neutral | Tone::Accent => palette.border_strong,
                tone => palette.tone(tone),
            };
            let y = node_rect.center().y;
            let start = egui::pos2(previous.right() + space::S, y);
            let end = egui::pos2(node_rect.left() - space::S, y);
            painter.line_segment([start, end], Stroke::new(2.0, line));
            painter.line_segment([end, end + egui::vec2(-5.0, -5.0)], Stroke::new(2.0, line));
            painter.line_segment([end, end + egui::vec2(-5.0, 5.0)], Stroke::new(2.0, line));
        }
        previous = Some(node_rect);
    }
}

enum PeerAction {
    Approve(String),
    Reject(String),
    Admin(String, bool),
    Kick(String),
    Block(String),
    Unblock(String),
}

impl WirelessStreamDeckApp {
    /// Header plus body of every non-editor workspace page.
    pub(super) fn show_admin_page(&mut self, ui: &mut egui::Ui, screen: Screen) {
        let title = self.t(screen.label());
        let subtitle = self.page_subtitle(screen);
        let action = match screen {
            Screen::Integrations => Some(self.t("Reload integrations")),
            Screen::Plugins => Some(self.t("Reload plugins")),
            _ => None,
        };
        let mut reload = false;
        widgets::page_header(ui, &title, subtitle.as_deref(), |ui| {
            if let Some(action) = action.as_deref() {
                reload = ui.add(Btn::secondary(action).icon(Icon::Refresh)).clicked();
            }
        });
        if reload {
            match screen {
                Screen::Integrations => self.restart_integration_worker(),
                Screen::Plugins => {
                    self.restart_plugin_worker();
                    self.load_plugin_gallery();
                }
                _ => {}
            }
        }
        match screen {
            Screen::Connections => self.show_connections(ui),
            Screen::Integrations => self.integrations_body(ui),
            Screen::Plugins => self.plugins_body(ui),
            Screen::Permissions => self.show_permissions(ui),
            _ => self.show_settings(ui),
        }
    }

    fn page_subtitle(&self, screen: Screen) -> Option<String> {
        let source = match screen {
            Screen::Connections => match self.settings.role {
                Some(AppRole::Host) => "Pair devices and decide who may control this computer.",
                Some(AppRole::Client) => "Pair this deck with a host computer.",
                Some(AppRole::User) | None => {
                    "Pair this computer with a host to edit and use its deck."
                }
            },
            Screen::Integrations => "Connect the services your keys control.",
            Screen::Plugins => "Sandboxed extensions that add actions to keys.",
            Screen::Permissions => "Decide what other devices may run on this computer.",
            _ => return None,
        };
        Some(self.t(source))
    }

    /// Confirmation overlays for role changes, blocking and permanent grants.
    pub(super) fn show_admin_dialogs(&mut self, ctx: &egui::Context) {
        if self.system_admin(Unlock::SkipConfirmations) {
            if let Some(role) = self.admin.pending_role.take() {
                self.choose_role(role);
            }
            if let Some(device) = self.admin.pending_block.take() {
                self.kick_peer(&device, true);
            }
        }

        if let Some(role) = self.admin.pending_role {
            let title = format!(
                "{} {}?",
                self.t("Switch role to"),
                self.t(super::shell::role_label(role))
            );
            match widgets::confirm_dialog(
                ctx,
                "wsd-role",
                &title,
                &self.t("This computer reconnects and shows the screens of the new role. Profiles and keys stay unchanged."),
                &self.t("Switch role"),
                &self.t("Cancel"),
                false,
            ) {
                Some(Decision::Confirm) => {
                    self.admin.pending_role = None;
                    self.choose_role(role);
                }
                Some(Decision::Cancel) => self.admin.pending_role = None,
                None => {}
            }
        }
        if let Some(device) = self.admin.pending_block.clone() {
            let body = format!(
                "{} {}",
                short_device_id(&device),
                self.t("is disconnected and cannot join again until you unblock it.")
            );
            match widgets::confirm_dialog(
                ctx,
                "wsd-block",
                &self.t("Block device?"),
                &body,
                &self.t("Block device"),
                &self.t("Cancel"),
                true,
            ) {
                Some(Decision::Confirm) => {
                    self.admin.pending_block = None;
                    self.kick_peer(&device, true);
                }
                Some(Decision::Cancel) => self.admin.pending_block = None,
                None => {}
            }
        }
        if let Some(request_id) = self.admin.pending_permanent.clone() {
            let Some(request) = self.pending_permissions.get(&request_id) else {
                self.admin.pending_permanent = None;
                return;
            };
            let body = format!(
                "{} {}: {} ({})",
                self.device_label(&request.requester),
                self.t("may run this action at any time until you revoke it"),
                request.description,
                request.scopes.join(", ")
            );
            match widgets::confirm_dialog(
                ctx,
                "wsd-permanent",
                &self.t("Allow permanently?"),
                &body,
                &self.t("Allow permanently"),
                &self.t("Cancel"),
                false,
            ) {
                Some(Decision::Confirm) => {
                    self.admin.pending_permanent = None;
                    self.submit_permission_decision(&request_id, PermissionDecision::Permanent);
                }
                Some(Decision::Cancel) => self.admin.pending_permanent = None,
                None => {}
            }
        }
    }

    pub(super) fn show_plugin_install_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.admin.pending_plugin.clone() else {
            return;
        };
        if !super::plugin_install_allowed(self.settings.role) {
            super::remove_temporary_plugin(&pending.path, pending.temporary);
            self.admin.pending_plugin = None;
            self.notify(
                Tone::Warning,
                self.t("Plugin packages can only be installed on the host."),
            );
            return;
        }

        let (signature_label, signature_tone, signature_icon) = match &pending.info.signature {
            SignatureStatus::Official => ("Official signature", Tone::Connected, Icon::Permissions),
            SignatureStatus::Foreign { .. } => {
                ("Signed by an unknown publisher", Tone::Warning, Icon::Key)
            }
            SignatureStatus::Unsigned => ("Unsigned package", Tone::Warning, Icon::Alert),
        };
        let no_host_access = self.t("Sandboxed, no host access");
        let mut decision = None;
        let palette = theme::palette(ctx);
        let frame = egui::Frame::new()
            .fill(palette.shell)
            .stroke(Stroke::new(theme::stroke::HAIRLINE, palette.border))
            .corner_radius(CornerRadius::same(theme::radius::SURFACE))
            .shadow(palette.soft_shadow())
            .inner_margin(egui::Margin::same(space::XL as i8));
        let modal = egui::Modal::new(egui::Id::NULL.with("wsd-plugin-install"))
            .frame(frame)
            .backdrop_color(palette.overlay)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(widgets::section_title(self.t("Install plugin package?")));
                ui.add_space(space::S);
                ui.label(widgets::strong(&pending.info.name));
                ui.label(meta(
                    ui,
                    format!("{} · v{}", pending.info.id, pending.info.version),
                ));
                ui.add_space(space::M);
                tone_badge(
                    ui,
                    signature_tone,
                    Some(signature_icon),
                    &self.t(signature_label),
                );
                if pending.info.signature != SignatureStatus::Official {
                    ui.add_space(space::S);
                    ui.add(
                        egui::Label::new(meta(
                            ui,
                            self.t("This package is not signed by a publisher configured for this build."),
                        ))
                        .wrap(),
                    );
                }
                ui.add_space(space::L);
                ui.label(widgets::strong(self.t("Capabilities")));
                let capabilities = pending
                    .info
                    .capabilities
                    .iter()
                    .filter(|capability| capability.as_str() != "none")
                    .collect::<Vec<_>>();
                if capabilities.is_empty() {
                    tone_badge(
                        ui,
                        Tone::Connected,
                        Some(Icon::Lock),
                        &no_host_access,
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for capability in capabilities {
                            tone_badge(
                                ui,
                                Tone::Warning,
                                Some(Icon::Key),
                                &self.plugin_capability_description(capability),
                            );
                        }
                    });
                }
                ui.add_space(space::L);
                ui.add(egui::Label::new(mono(pending.path.display().to_string())).wrap());
                ui.add_space(space::XL);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(Btn::primary(&self.t("Install plugin")).icon(Icon::Download))
                        .clicked()
                    {
                        decision = Some(true);
                    }
                    if ui.add(Btn::secondary(&self.t("Cancel"))).clicked() {
                        decision = Some(false);
                    }
                });
            });
        if modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                self.admin.pending_plugin = None;
                self.install_plugin_package(
                    pending.path,
                    pending.info.archive_sha256,
                    pending.temporary,
                );
            }
            Some(false) => {
                super::remove_temporary_plugin(&pending.path, pending.temporary);
                self.admin.pending_plugin = None;
            }
            None => {}
        }
    }

    fn plugin_capability_description(&self, capability: &str) -> String {
        match capability {
            "input" => self.t("May send keyboard input"),
            "storage" => self.t("May store up to 64 KiB of plugin state"),
            value if value.starts_with("net:") => format!(
                "{} {}",
                self.t("May access the host"),
                value
                    .strip_prefix("net:")
                    .expect("the capability prefix was checked")
            ),
            value if value.starts_with("app-bridge:") => format!(
                "{} {}",
                self.t("May control the application"),
                value
                    .strip_prefix("app-bridge:")
                    .expect("the capability prefix was checked")
            ),
            "none" => self.t("Sandboxed, no host access"),
            _ => capability.to_owned(),
        }
    }

    pub(super) fn device_label(&self, device: &str) -> String {
        match self.network_peers.get(device) {
            Some(role) => format!(
                "{} {}",
                self.t(net_role_label(*role)),
                short_device_id(device)
            ),
            None => short_device_id(device),
        }
    }

    // ---------------------------------------------------------------- settings

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        let role = self.settings.role.unwrap_or(AppRole::Host);
        let everything = self.system_admin(Unlock::AllScreens);
        if !everything && !self.admin.settings_category.allowed(role) {
            self.admin.settings_category = SettingsCategory::General;
        }
        let categories = SettingsCategory::ALL
            .into_iter()
            .filter(|category| everything || category.allowed(role))
            .map(|category| (category, self.t(category.label())))
            .collect::<Vec<_>>();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(size::SETTINGS_NAV);
                ui.spacing_mut().item_spacing.y = 2.0;
                let palette = widgets::palette(ui);
                for (category, label) in &categories {
                    let selected = self.admin.settings_category == *category;
                    let color = if selected {
                        palette.text
                    } else {
                        palette.secondary
                    };
                    let response = widgets::list_row(
                        ui,
                        ("wsd-settings-nav", category.label()),
                        selected,
                        label,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = space::S;
                            ui.add(icons::image(
                                ui.ctx(),
                                category.icon(),
                                size::ICON,
                                if selected {
                                    palette.accent
                                } else {
                                    palette.secondary
                                },
                            ));
                            ui.add(
                                egui::Label::new(RichText::new(label).color(color))
                                    .truncate()
                                    .selectable(false),
                            );
                        },
                    );
                    if response.clicked() {
                        self.admin.settings_category = *category;
                    }
                }
            });
            ui.add_space(space::XL);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width().min(size::CONTENT_MAX));
                self.show_settings_category(ui);
            });
        });
    }

    fn show_settings_category(&mut self, ui: &mut egui::Ui) {
        let category = self.admin.settings_category;
        let title = self.t(category.label());
        let description = self.t(category.description());
        let reload = match category {
            SettingsCategory::Integrations => Some(self.t("Reload integrations")),
            SettingsCategory::Plugins => Some(self.t("Reload plugins")),
            _ => None,
        };
        let mut reload_clicked = false;
        category_header(ui, &title, &description, |ui| {
            if let Some(reload) = reload.as_deref() {
                reload_clicked = ui.add(Btn::secondary(reload).icon(Icon::Refresh)).clicked();
            }
        });
        if reload_clicked {
            match category {
                SettingsCategory::Integrations => self.restart_integration_worker(),
                SettingsCategory::Plugins => {
                    self.restart_plugin_worker();
                    self.load_plugin_gallery();
                }
                _ => {}
            }
        }
        match category {
            SettingsCategory::General => self.settings_general(ui),
            SettingsCategory::Appearance => self.settings_appearance(ui),
            SettingsCategory::Network => {
                card(ui, |ui| self.network_fields(ui));
            }
            SettingsCategory::Integrations => self.integrations_body(ui),
            SettingsCategory::Plugins => self.plugins_body(ui),
            SettingsCategory::Updates => self.settings_updates(ui),
            SettingsCategory::Autostart => self.settings_autostart(ui),
            SettingsCategory::Diagnostics => self.settings_diagnostics(ui),
        }
    }

    fn settings_general(&mut self, ui: &mut egui::Ui) {
        let role_label = self.t("Role");
        let role_hint = self.t(
            "Changing the role reconnects this computer and changes which screens are available.",
        );
        let roles = [AppRole::Host, AppRole::Client, AppRole::User]
            .map(|role| (role, self.t(super::shell::role_label(role))));
        let model_label = self.t("Virtual deck model");
        let model_hint = self.t("The deck shown in the editor and on the virtual deck.");
        let models =
            editor::DECK_MODELS.map(|model| (model.clone(), editor::model_name(&model).to_owned()));
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::L;
            labelled(ui, &role_label, Some(&role_hint), |ui| {
                let current = self.settings.role.unwrap_or(AppRole::Host);
                let mut choice = current;
                if widgets::segmented(ui, &mut choice, &roles) && choice != current {
                    self.admin.pending_role = Some(choice);
                }
            });
            let mut model: DeckModel = self.settings.virtual_model.clone();
            if widgets::select(ui, "wsd-virtual-model", &model_label, &mut model, &models) {
                self.settings.virtual_model = model;
                self.render_dirty = true;
                self.mark_settings_dirty();
            }
            ui.label(meta(ui, &model_hint));
        });
    }

    fn settings_appearance(&mut self, ui: &mut egui::Ui) {
        let theme_label = self.t("Theme");
        let themes = [
            (ThemePreference::System, self.t("System")),
            (ThemePreference::Light, self.t("Light")),
            (ThemePreference::Dark, self.t("Dark")),
        ];
        let language_label = self.t("Language");
        let locales = [Locale::English, Locale::German]
            .map(|locale| (locale, locale.native_name().to_owned()));
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::L;
            labelled(ui, &theme_label, None, |ui| {
                if widgets::segmented(ui, &mut self.settings.theme, &themes) {
                    self.mark_settings_dirty();
                }
            });
            labelled(ui, &language_label, None, |ui| {
                if widgets::segmented(ui, &mut self.settings.locale, &locales) {
                    self.refresh_tray_labels();
                    self.mark_settings_dirty();
                }
            });
        });
    }

    /// Endpoint and key fields shared by Settings › Network and Connections.
    fn network_fields(&mut self, ui: &mut egui::Ui) {
        let device_label = self.t("Device name");
        let api_label = self.t("API base URL");
        let supabase_label = self.t("Supabase project URL");
        let key_label = self.t("Supabase anon key");
        let key_hint = self.t("Stored on this computer only and never shown in clear text.");
        let apply_hint = self.t("Changes apply after reconnecting.");
        let reconnect = self.t("Reconnect");
        ui.spacing_mut().item_spacing.y = space::M;
        let network = &mut self.settings.network;
        let mut changed = false;
        changed |= widgets::text_field(ui, &device_label, &mut network.device_name, "").changed();
        changed |=
            widgets::text_field(ui, &api_label, &mut network.api_base_url, "https://").changed();
        changed |= widgets::text_field(ui, &supabase_label, &mut network.supabase_url, "https://")
            .changed();
        changed |= Field::new(&key_label)
            .hint(&key_hint)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut network.anon_key)
                        .password(true)
                        .desired_width(f32::INFINITY),
                )
            })
            .changed();
        if changed {
            self.mark_settings_dirty();
        }
        ui.horizontal(|ui| {
            if ui
                .add(Btn::secondary(&reconnect).icon(Icon::Refresh))
                .clicked()
            {
                self.restart_network();
            }
            ui.label(meta(ui, &apply_hint));
        });
    }

    fn update_badge(&self) -> (Tone, Icon, &'static str) {
        if self.update_failed {
            (Tone::Danger, Icon::Alert, "Update failed")
        } else if self.prepared_update.is_some() {
            (Tone::Connected, Icon::Success, "Ready to install")
        } else if self.update_downloading {
            (Tone::Warning, Icon::Download, "Downloading")
        } else if self.available_update.is_some() {
            (Tone::Accent, Icon::Download, "Update available")
        } else if self.update_status == self.t("Up to date") {
            (Tone::Connected, Icon::Success, "Up to date")
        } else {
            (Tone::Neutral, Icon::Info, "No update pending")
        }
    }

    fn settings_updates(&mut self, ui: &mut egui::Ui) {
        let (tone, icon, label) = self.update_badge();
        let badge = self.t(label);
        let version = format!("{} {}", self.t("Version"), env!("CARGO_PKG_VERSION"));
        let automatic = self.t("Install updates automatically");
        let automatic_hint = self.t("Checks regularly and downloads updates in the background. Installing still waits for a restart.");
        let check = self.t("Check for updates");
        let download = self.t("Download update");
        let restart = self.t("Restart to update");
        let failed_title = self.t("Update failed");
        let release_notes = self.t("Release notes");
        let manual_title = self.t("Install this update with your package manager");
        let copy = self.t("Copy command");
        let can_download = self
            .available_update
            .as_ref()
            .is_some_and(|update| update.installable)
            && self.prepared_update.is_none()
            && !self.update_downloading;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::M;
            ui.horizontal(|ui| {
                tone_badge(ui, tone, Some(icon), &badge);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(meta(ui, &version));
                });
            });
            if self.update_failed {
                // Download and check stay right below, so the notice needs no action.
                widgets::notice(ui, Tone::Danger, &failed_title, &self.update_status, None);
            } else if !self.update_status.is_empty() {
                ui.horizontal(|ui| {
                    if self.update_downloading {
                        ui.add(egui::Spinner::new().size(size::ICON));
                    }
                    ui.add(
                        egui::Label::new(
                            RichText::new(&self.update_status)
                                .color(widgets::palette(ui).secondary),
                        )
                        .wrap(),
                    );
                });
            } else if self.update_downloading {
                ui.add(egui::Spinner::new().size(size::ICON));
            }
            if let Some(update) = self.available_update.as_ref() {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(format!("v{}", update.release.version)));
                    if ui
                        .add(Btn::quiet(&release_notes).icon(Icon::External))
                        .clicked()
                    {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab(update.release.url.to_string()));
                    }
                });
                if !update.installable {
                    let reason = update.reason.clone().unwrap_or_default();
                    widgets::notice(ui, Tone::Warning, &manual_title, &reason, None);
                    if let Some(command) = update.managed_command.as_deref() {
                        copy_row(ui, "", command, &copy);
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                if self.prepared_update.is_some() {
                    if ui.add(Btn::primary(&restart).icon(Icon::Power)).clicked() {
                        self.install_prepared_update();
                    }
                } else if can_download
                    && ui
                        .add(Btn::primary(&download).icon(Icon::Download))
                        .clicked()
                {
                    self.download_available_update();
                }
                if ui
                    .add_enabled(
                        !self.update_downloading,
                        Btn::secondary(&check).icon(Icon::Refresh),
                    )
                    .clicked()
                {
                    self.request_update_check();
                }
            });
            widgets::divider(ui);
            if ui
                .checkbox(&mut self.settings.automatic_updates, &automatic)
                .changed()
            {
                self.mark_settings_dirty();
                if self.settings.automatic_updates {
                    self.request_update_check();
                }
            }
            ui.add(egui::Label::new(meta(ui, &automatic_hint)).wrap());
        });
    }

    fn settings_autostart(&mut self, ui: &mut egui::Ui) {
        let (tone, icon, label) = match self.autostart_state {
            None => (Tone::Neutral, Icon::Clock, "Checking login startup"),
            Some(AutostartState::Unsupported) => (Tone::Neutral, Icon::Info, "Unavailable"),
            Some(AutostartState::Off) => (Tone::Neutral, Icon::Power, "Login startup is off"),
            Some(AutostartState::On(AutostartStart::Window)) => {
                (Tone::Connected, Icon::Success, "Starts with a window")
            }
            Some(AutostartState::On(AutostartStart::Hidden)) => {
                (Tone::Connected, Icon::Success, "Starts hidden in the tray")
            }
            Some(AutostartState::NeedsApproval(_)) => (
                Tone::Warning,
                Icon::Alert,
                "Approval required in system settings",
            ),
        };
        let badge = self.t(label);
        let choice_label = self.t("When you sign in");
        let options = [
            (None, self.t("Don't start")),
            (Some(AutostartStart::Window), self.t("With window")),
            (Some(AutostartStart::Hidden), self.t("Hidden in tray")),
        ];
        let unsupported = self.t("Login startup is unavailable for this installation");
        let approval_body = self.t("Allow Wireless Stream Deck to start at login in the system settings, then return here.");
        let applying = self.t("Applying");
        let close_to_tray = self.t("Closing the window keeps the app running in the tray");
        let permission_notifications =
            self.t("Notify about permission requests while the window is in the background");
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::M;
            tone_badge(ui, tone, Some(icon), &badge);
            match self.autostart_state {
                Some(AutostartState::Unsupported) => {
                    widgets::notice(ui, Tone::Neutral, &unsupported, "", None);
                }
                state => {
                    let current = state.and_then(AutostartState::start);
                    let mut choice = current;
                    let enabled = state.is_some() && !self.autostart_busy;
                    labelled(ui, &choice_label, None, |ui| {
                        ui.horizontal(|ui| {
                            let changed = ui
                                .add_enabled_ui(enabled, |ui| {
                                    widgets::segmented(ui, &mut choice, &options)
                                })
                                .inner;
                            if self.autostart_busy {
                                ui.add(egui::Spinner::new());
                                ui.label(meta(ui, &applying));
                            }
                            if changed && choice != current {
                                self.request_autostart(choice);
                            }
                        });
                    });
                    if matches!(state, Some(AutostartState::NeedsApproval(_))) {
                        widgets::notice(ui, Tone::Warning, &badge, &approval_body, None);
                    }
                }
            }
            if ui
                .checkbox(&mut self.settings.close_to_tray, &close_to_tray)
                .changed()
            {
                self.mark_settings_dirty();
            }
            if ui
                .checkbox(
                    &mut self.settings.permission_notifications,
                    &permission_notifications,
                )
                .changed()
            {
                self.mark_settings_dirty();
            }
        });
    }

    fn settings_diagnostics(&mut self, ui: &mut egui::Ui) {
        let copy = self.t("Copy");
        let rows = [
            (self.t("Mode"), self.paths.mode.clone()),
            (self.t("Version"), env!("CARGO_PKG_VERSION").to_owned()),
            (self.t("Device ID"), self.local_device_id.clone()),
            (
                self.t("Configuration file"),
                self.config_store.path().display().to_string(),
            ),
            (
                self.t("Settings file"),
                self.paths.settings_file().display().to_string(),
            ),
        ];
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, (label, value)) in rows.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                copy_row(ui, label, value, &copy);
            }
        });
    }

    // ------------------------------------------------------------- connections

    fn show_connections(&mut self, ui: &mut egui::Ui) {
        let role = self.settings.role.unwrap_or(AppRole::Host);
        self.connection_summary(ui, role);
        ui.add_space(space::XL);
        match role {
            AppRole::Host => self.host_pairing(ui),
            AppRole::Client | AppRole::User => self.join_pairing(ui),
        }
        if role == AppRole::Host {
            ui.add_space(space::XL);
            self.host_devices(ui);
        }
        ui.add_space(space::XL);
        let title = self.t("Connection settings");
        let open = matches!(self.link, Link::Failed);
        widgets::collapsible(ui, "wsd-connection-settings", &title, open, |ui| {
            card(ui, |ui| self.network_fields(ui));
        });
    }

    fn connection_summary(&mut self, ui: &mut egui::Ui, role: AppRole) {
        let link_tone = match self.link {
            Link::Offline => Tone::Neutral,
            link => link.status().tone(),
        };
        let room = self
            .network
            .as_ref()
            .and_then(NetworkWorker::room)
            .map(|room| room.room_id.to_string());
        let device_name = if self.settings.network.device_name.trim().is_empty() {
            self.t("This computer")
        } else {
            self.settings.network.device_name.clone()
        };
        let peers = self.network_peers.len();
        let connected = self.link == Link::Connected;
        let far = match role {
            AppRole::Host => PathNode {
                icon: Icon::Users,
                title: self.t("Devices"),
                detail: if peers == 0 {
                    self.t("No devices yet")
                } else {
                    format!("{peers} {}", self.t("connected"))
                },
                tone: if peers > 0 && connected {
                    Tone::Connected
                } else {
                    Tone::Neutral
                },
            },
            AppRole::Client | AppRole::User => PathNode {
                icon: Icon::Server,
                title: self.t("Host"),
                detail: if connected {
                    self.t("Paired")
                } else {
                    self.t("Not paired")
                },
                tone: if connected {
                    Tone::Connected
                } else {
                    Tone::Neutral
                },
            },
        };
        let nodes = [
            PathNode {
                icon: super::shell::role_icon(role),
                title: device_name,
                detail: self.t(super::shell::role_label(role)),
                tone: Tone::Accent,
            },
            PathNode {
                icon: Icon::Lock,
                title: self.t("Encrypted relay"),
                detail: room.map_or_else(
                    || self.t(self.link.label()),
                    |room| format!("{} {}", self.t("Room"), short_device_id(&room)),
                ),
                tone: link_tone,
            },
            far,
        ];
        let summary = nodes
            .iter()
            .map(|node| format!("{}: {}", node.title, node.detail))
            .collect::<Vec<_>>()
            .join(" → ");
        let link_label = self.t(self.link.label());
        let reconnect = self.t("Reconnect");
        let recover = matches!(self.link, Link::Failed | Link::Offline);
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::M;
            signal_path(ui, &nodes, &summary);
            ui.horizontal(|ui| {
                status_badge(ui, self.link.status(), &link_label);
                let detail = self
                    .network_status
                    .strip_prefix("error: ")
                    .unwrap_or(&self.network_status);
                if detail != link_label {
                    ui.add(egui::Label::new(meta(ui, detail)).truncate());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let button = if recover {
                        Btn::primary(&reconnect)
                    } else {
                        Btn::secondary(&reconnect)
                    };
                    if ui.add(button.icon(Icon::Refresh)).clicked() {
                        self.restart_network();
                    }
                });
            });
        });
    }

    fn host_pairing(&mut self, ui: &mut egui::Ui) {
        let title = self.t("Pair a device");
        let has_room = self.pairing_code.is_some()
            || self
                .network
                .as_ref()
                .and_then(NetworkWorker::room)
                .is_some();
        let create_room = self.t("Create room");
        let room_hint =
            self.t("Create an encrypted room first. Devices join it with a one-time pairing code.");
        let generate = self.t("Generate pairing code");
        let regenerate = self.t("New code");
        let code_hint =
            self.t("Enter this code on the client or user device. Each code works once.");
        let empty_hint = self.t("Generate a one-time code and enter it on the client or user device. Codes expire after 10 minutes.");
        let copy = self.t("Copy code");
        let expires_in = self.t("Expires in");
        let expired = self.t("Code expired");
        widgets::section(ui, &title, |ui| {
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::M;
                if !has_room {
                    ui.add(egui::Label::new(meta(ui, &room_hint)).wrap());
                    if ui
                        .add(Btn::primary(&create_room).icon(Icon::Plus))
                        .clicked()
                    {
                        self.create_room();
                    }
                    return;
                }
                let Some(code) = self.pairing_code.clone() else {
                    ui.add(egui::Label::new(meta(ui, &empty_hint)).wrap());
                    if ui.add(Btn::primary(&generate).icon(Icon::Key)).clicked() {
                        self.create_pairing_code();
                    }
                    return;
                };
                let remaining = self.pairing_expires_at.as_deref().and_then(seconds_until);
                let palette = widgets::palette(ui);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::M;
                    let live = remaining.is_none_or(|seconds| seconds > 0);
                    ui.label(
                        RichText::new(grouped_code(&code))
                            .font(FontId::monospace(32.0))
                            .color(if live { palette.text } else { palette.dim }),
                    );
                    if ui.add(IconBtn::new(Icon::Copy, &copy)).clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Btn::secondary(&regenerate).icon(Icon::Refresh))
                            .clicked()
                        {
                            self.create_pairing_code();
                        }
                    });
                });
                match remaining {
                    Some(seconds) if seconds > 0 => {
                        let seconds = seconds.unsigned_abs();
                        let fraction = seconds as f32 / f32::from(PAIRING_TTL_SECONDS);
                        ui.horizontal(|ui| {
                            tone_badge(
                                ui,
                                if seconds < 60 {
                                    Tone::Warning
                                } else {
                                    Tone::Neutral
                                },
                                Some(Icon::Clock),
                                &format!("{expires_in} {}", countdown(seconds)),
                            );
                        });
                        expiry_bar(ui, fraction.clamp(0.0, 1.0), seconds < 60);
                        ui.ctx().request_repaint_after(Duration::from_secs(1));
                    }
                    Some(_) => {
                        tone_badge(ui, Tone::Warning, Some(Icon::Clock), &expired);
                    }
                    None => {
                        if let Some(raw) = self.pairing_expires_at.as_deref() {
                            ui.label(meta(ui, format!("{expires_in}: {raw}")));
                        }
                    }
                }
                ui.add(egui::Label::new(meta(ui, &code_hint)).wrap());
            });
        });
    }

    fn join_pairing(&mut self, ui: &mut egui::Ui) {
        let title = self.t("Pair with a host");
        let label = self.t("Pairing code");
        let hint =
            self.t("Enter the six-digit code shown on the host. It expires after 10 minutes.");
        let pair = self.t("Pair");
        widgets::section(ui, &title, |ui| {
            card(ui, |ui| {
                let mut submit = false;
                Field::new(&label).hint(&hint).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.pairing_code_input)
                                .font(FontId::monospace(18.0))
                                .hint_text("000 000")
                                .char_limit(7)
                                .desired_width(140.0),
                        );
                        if response.changed() {
                            self.pairing_code_input.retain(|c| c.is_ascii_digit());
                            self.pairing_code_input.truncate(6);
                        }
                        let ready = self.pairing_code_input.len() == 6;
                        submit |= ready
                            && response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        submit |= ui
                            .add_enabled(ready, Btn::primary(&pair).icon(Icon::Link))
                            .clicked();
                        response
                    })
                    .inner
                });
                if submit {
                    self.pair_with_code();
                }
            });
        });
    }

    fn host_devices(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let pending = self
            .pending_peers
            .iter()
            .map(|(id, peer)| (id.clone(), peer.clone()))
            .collect::<Vec<_>>();
        if !pending.is_empty() {
            let title = self.t("Waiting for approval");
            let allow = self.t("Allow");
            let reject = self.t("Reject");
            widgets::section(ui, &title, |ui| {
                for (device, peer) in &pending {
                    card(ui, |ui| {
                        item_row(ui, |ui| {
                            icon_tile(ui, net_role_icon(peer.role), Tone::Warning);
                            let models = peer
                                .deck_models
                                .iter()
                                .map(editor::model_name)
                                .collect::<Vec<_>>()
                                .join(", ");
                            let detail = [
                                self.t(net_role_label(peer.role)),
                                models,
                                format!("v{}", peer.app_version),
                                short_device_id(device),
                            ]
                            .into_iter()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" · ");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.add(Btn::primary(&allow).icon(Icon::Check)).clicked() {
                                    action = Some(PeerAction::Approve(device.clone()));
                                }
                                if ui.add(Btn::secondary(&reject)).clicked() {
                                    action = Some(PeerAction::Reject(device.clone()));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    title_block(ui, &peer.device_name, &detail);
                                });
                            });
                        });
                    });
                    ui.add_space(space::S);
                }
            });
            ui.add_space(space::L);
        }

        let title = self.t("Devices");
        let peers = self
            .network_peers
            .iter()
            .map(|(device, role)| {
                let admin = self
                    .config
                    .acl
                    .admins
                    .iter()
                    .any(|admin| admin.as_str() == device);
                (device.clone(), *role, admin)
            })
            .collect::<Vec<_>>();
        let make_admin = self.t("Make admin");
        let remove_admin = self.t("Remove admin");
        let admin_badge = self.t("Admin");
        let kick = self.t("Disconnect device");
        let block = self.t("Block device");
        let empty_title = self.t("No devices connected");
        let empty_body = self.t("Generate a pairing code above and enter it on the other device.");
        widgets::section(ui, &title, |ui| {
            card(ui, |ui| {
                if peers.is_empty() {
                    widgets::empty_state(ui, Icon::Users, &empty_title, &empty_body, None);
                    return;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, (device, role, admin)) in peers.iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    item_row(ui, |ui| {
                        icon_tile(ui, net_role_icon(*role), Tone::Neutral);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(IconBtn::new(Icon::Lock, &block).danger()).clicked() {
                                action = Some(PeerAction::Block(device.clone()));
                            }
                            if ui.add(IconBtn::new(Icon::Disconnect, &kick)).clicked() {
                                action = Some(PeerAction::Kick(device.clone()));
                            }
                            if *role == Role::User {
                                let label = if *admin { &remove_admin } else { &make_admin };
                                if ui.add(Btn::quiet(label)).clicked() {
                                    action = Some(PeerAction::Admin(device.clone(), !admin));
                                }
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(mono(short_device_id(device))).truncate());
                                tone_badge(ui, Tone::Neutral, None, &self.t(net_role_label(*role)));
                                if *admin {
                                    tone_badge(ui, Tone::Accent, Some(Icon::Key), &admin_badge);
                                }
                            });
                        });
                    });
                }
            });
        });

        let blocked = self.config.acl.blocked.clone();
        if !blocked.is_empty() {
            ui.add_space(space::L);
            let title = self.t("Blocked devices");
            let unblock = self.t("Unblock");
            widgets::section(ui, &title, |ui| {
                card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (index, device) in blocked.iter().enumerate() {
                        if index > 0 {
                            ui.separator();
                        }
                        item_row(ui, |ui| {
                            icon_tile(ui, Icon::Lock, Tone::Danger);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.add(Btn::secondary(&unblock)).clicked() {
                                    action = Some(PeerAction::Unblock(device.as_str().to_owned()));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(
                                        egui::Label::new(mono(short_device_id(device.as_str())))
                                            .truncate(),
                                    );
                                });
                            });
                        });
                    }
                });
            });
        }

        match action {
            Some(PeerAction::Approve(device)) => self.approve_pending_peer(&device),
            Some(PeerAction::Reject(device)) => self.reject_pending_peer(&device),
            Some(PeerAction::Admin(device, admin)) => self.set_peer_admin(&device, admin),
            Some(PeerAction::Kick(device)) => self.kick_peer(&device, false),
            Some(PeerAction::Block(device)) => self.admin.pending_block = Some(device),
            Some(PeerAction::Unblock(device)) => {
                self.config
                    .acl
                    .blocked
                    .retain(|blocked| blocked.as_str() != device);
                self.mark_config_dirty();
                self.record_audit(format!("unblocked {device}"));
            }
            None => {}
        }
    }

    // ------------------------------------------------------------ integrations

    fn integrations_body(&mut self, ui: &mut egui::Ui) {
        for provider in PROVIDERS {
            self.integration_card(ui, provider);
            ui.add_space(space::M);
        }
    }

    fn integration_card(&mut self, ui: &mut egui::Ui, provider: IntegrationProvider) {
        let locale = self.settings.locale;
        let view = integration_view(
            locale,
            self.integration_status.get(&provider).map(String::as_str),
        );
        let badge = self.t(view.label);
        let summary = self.t(provider_summary(provider));
        let connected = view.status == Status::Connected;
        let connect = if connected {
            self.t("Reconnect")
        } else {
            self.t("Connect")
        };
        let failed = self.t("Connection failed");
        let retry = self.t("Retry");
        let host = self.t("Host");
        let port = self.t("Port");
        let password = self.t("Password");
        let client_id = self.t("Client ID");
        let client_secret = self.t("Client secret");
        let secret_hint = self.t("Saved encrypted on this computer.");
        let keep_hint = self.t("Leave empty to keep the saved password.");
        let saved_password = self.t("Saved ••••");
        let change = self.t("Change");
        let remove = self.t("Remove");
        let forget = self.t("Disconnect and forget");
        let auto_connect_label = self.t("Connect automatically at start");
        let browser_hint = self.t("Opens your browser to sign in.");
        let last_status = self.t("Last status");
        let saved = self
            .integration_worker
            .as_ref()
            .map(|worker| worker.saved())
            .unwrap_or_default();
        let is_saved = saved.contains(provider);
        let has_obs_password = saved.obs.as_ref().is_some_and(|obs| obs.has_password);
        let key = crate::headless::provider_key(provider);
        let mut auto_connect = self.settings.integrations.auto_connects(key);
        let mut connect_clicked = false;
        let mut forget_clicked = false;
        let mut remove_password = false;
        let mut changed = false;
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::M;
            ui.horizontal(|ui| {
                icon_tile(ui, provider_icon(provider), view.status.tone());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    status_badge(ui, view.status, &badge);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        title_block(ui, provider_name(provider), &summary);
                    });
                });
            });
            let integrations = &mut self.settings.integrations;
            match provider {
                IntegrationProvider::Obs => {
                    ui.horizontal_top(|ui| {
                        let width = ui.available_width();
                        ui.allocate_ui(egui::vec2(width - 120.0 - space::M, 64.0), |ui| {
                            widgets::text_field(ui, &host, &mut self.obs_host, "127.0.0.1");
                        });
                        ui.add_space(space::M - ui.spacing().item_spacing.x);
                        ui.allocate_ui(egui::vec2(120.0, 64.0), |ui| {
                            Field::new(&port).show(ui, |ui| {
                                ui.add(egui::DragValue::new(&mut self.obs_port).range(1..=65535))
                            });
                        });
                    });
                    if has_obs_password && !self.obs_password_editing {
                        Field::new(&password).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(&saved_password);
                                if ui.add(Btn::quiet(&change).icon(Icon::Pencil)).clicked() {
                                    self.obs_password_editing = true;
                                }
                                remove_password |=
                                    ui.add(Btn::quiet(&remove).icon(Icon::Trash)).clicked();
                            })
                            .response
                        });
                    } else {
                        let hint = if has_obs_password {
                            &keep_hint
                        } else {
                            &secret_hint
                        };
                        Field::new(&password).hint(hint).show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.obs_password)
                                    .password(true)
                                    .desired_width(f32::INFINITY),
                            )
                        });
                    }
                }
                IntegrationProvider::Spotify => {
                    changed |= Field::new(&client_id)
                        .hint(&browser_hint)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut integrations.spotify_client_id)
                                    .desired_width(f32::INFINITY),
                            )
                        })
                        .changed();
                }
                IntegrationProvider::Twitch => {
                    changed |= Field::new(&client_id)
                        .hint(&browser_hint)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut integrations.twitch_client_id)
                                    .desired_width(f32::INFINITY),
                            )
                        })
                        .changed();
                }
                IntegrationProvider::Discord => {
                    changed |= widgets::text_field(
                        ui,
                        &client_id,
                        &mut integrations.discord_client_id,
                        "",
                    )
                    .changed();
                    Field::new(&client_secret)
                        .hint(&secret_hint)
                        .show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.discord_client_secret)
                                    .password(true)
                                    .desired_width(f32::INFINITY),
                            )
                        });
                }
            }
            if let Some(error) = view.error.as_deref() {
                // Retry reconnects, so the separate connect button would repeat it.
                connect_clicked |= widgets::notice(ui, Tone::Danger, &failed, error, Some(&retry));
            } else {
                if let Some(detail) = view.detail.as_deref() {
                    ui.add(
                        egui::Label::new(meta(ui, format!("{last_status}: {detail}"))).truncate(),
                    );
                }
                let button = if connected {
                    Btn::secondary(&connect)
                } else {
                    Btn::primary(&connect)
                };
                connect_clicked |= ui.add(button.icon(Icon::Link)).clicked();
            }
            if is_saved {
                ui.horizontal(|ui| {
                    changed |= ui
                        .checkbox(&mut auto_connect, &auto_connect_label)
                        .changed();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        forget_clicked |= ui.add(Btn::danger(&forget).icon(Icon::Trash)).clicked();
                    });
                });
            }
        });
        if auto_connect != self.settings.integrations.auto_connects(key) {
            self.settings
                .integrations
                .auto_connect
                .insert(key.to_owned(), auto_connect);
        }
        if changed {
            self.mark_settings_dirty();
        }
        if remove_password {
            self.clear_obs_password();
        }
        if forget_clicked {
            self.forget_integration(provider);
        }
        if connect_clicked {
            self.connect_integration(provider);
        }
    }

    // ----------------------------------------------------------------- plugins

    fn plugins_body(&mut self, ui: &mut egui::Ui) {
        let gallery_label = self.t("Gallery");
        let installed_label = self.t("Installed");
        ui.horizontal(|ui| {
            if self.admin.plugin_tab == PluginTab::Gallery {
                ui.add(Btn::primary(&gallery_label));
            } else if ui.add(Btn::secondary(&gallery_label)).clicked() {
                self.admin.plugin_tab = PluginTab::Gallery;
            }
            if self.admin.plugin_tab == PluginTab::Installed {
                ui.add(Btn::primary(&installed_label));
            } else if ui.add(Btn::secondary(&installed_label)).clicked() {
                self.admin.plugin_tab = PluginTab::Installed;
            }
        });
        ui.add_space(space::XL);
        match self.admin.plugin_tab {
            PluginTab::Gallery => self.plugins_gallery_body(ui),
            PluginTab::Installed => self.plugins_installed_body(ui),
        }
    }

    fn plugins_gallery_body(&mut self, ui: &mut egui::Ui) {
        if !self.plugin_gallery_loaded && !self.plugin_gallery_loading {
            self.load_plugin_gallery();
        }
        if let Some(error) = self.plugin_gallery_error.clone() {
            let retry = self.t("Retry");
            let title = self.t("Plugin gallery could not be loaded");
            if widgets::notice(ui, Tone::Danger, &title, &error, Some(&retry)) {
                self.load_plugin_gallery();
            }
            ui.add_space(space::M);
        }
        if self.plugin_gallery_loading && self.plugin_gallery.is_empty() {
            let title = self.t("Loading plugin gallery");
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(widgets::strong(&title));
                });
            });
            return;
        }
        if let Some((tone, status)) = self.plugin_status.clone() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.plugin_gallery_installing.is_some() || self.plugin_install_busy {
                        ui.add(egui::Spinner::new());
                    }
                    tone_badge(ui, tone, Some(super::shell::tone_icon(tone)), &status);
                });
            });
            ui.add_space(space::M);
        }
        if self.plugin_gallery.is_empty() {
            if self.plugin_gallery_loaded && self.plugin_gallery_error.is_none() {
                let title = self.t("No official plugins published yet");
                let body = self.t(
                    "The gallery index is valid and empty. Published plugins appear here after the next refresh.",
                );
                card(ui, |ui| {
                    widgets::empty_state(ui, Icon::Plugins, &title, &body, None);
                });
            }
            return;
        }

        let installed = self
            .plugin_worker
            .as_ref()
            .map(|worker| worker.descriptors().to_vec())
            .unwrap_or_default();
        let plugins = self.plugin_gallery.clone();
        for plugin in plugins {
            let installed_version = installed
                .iter()
                .find(|installed| installed.id == plugin.id)
                .map(|installed| installed.version.as_str());
            let availability = crate::plugin_gallery::availability(&plugin, installed_version);
            let mut install = false;
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::M;
                ui.horizontal(|ui| {
                    icon_tile(ui, Icon::Plugins, Tone::Accent);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(meta(ui, format!("v{}", plugin.version)));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(egui::Label::new(widgets::strong(&plugin.name)).truncate());
                                ui.add(
                                    egui::Label::new(mono(&plugin.id).size(text::META)).truncate(),
                                );
                            });
                        });
                    });
                });
                if !plugin.description.is_empty() {
                    ui.add(egui::Label::new(&plugin.description).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    match availability {
                        PluginAvailability::Available => {
                            tone_badge(
                                ui,
                                Tone::Neutral,
                                Some(Icon::Download),
                                &self.t("Not installed"),
                            );
                        }
                        PluginAvailability::Installed => {
                            tone_badge(
                                ui,
                                Tone::Connected,
                                Some(Icon::Check),
                                &self.t("Installed"),
                            );
                        }
                        PluginAvailability::Update => {
                            tone_badge(
                                ui,
                                Tone::Warning,
                                Some(Icon::Download),
                                &self.t("Update available"),
                            );
                        }
                    }
                    if plugin.capabilities.is_empty()
                        || plugin.capabilities.iter().any(|item| item == "none")
                    {
                        tone_badge(
                            ui,
                            Tone::Connected,
                            Some(Icon::Lock),
                            &self.t("Sandboxed, no host access"),
                        );
                    } else {
                        for capability in &plugin.capabilities {
                            tone_badge(
                                ui,
                                Tone::Warning,
                                Some(Icon::Key),
                                &self.plugin_capability_description(capability),
                            );
                        }
                    }
                });
                item_row(ui, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let downloading =
                            self.plugin_gallery_installing.as_deref() == Some(&plugin.id);
                        let label = if downloading {
                            self.t("Downloading and verifying plugin")
                        } else {
                            match availability {
                                PluginAvailability::Available => self.t("Install plugin"),
                                PluginAvailability::Installed => self.t("Install again"),
                                PluginAvailability::Update => self.t("Update plugin"),
                            }
                        };
                        install = ui
                            .add_enabled(
                                self.plugin_gallery_installing.is_none()
                                    && !self.plugin_install_busy,
                                Btn::primary(&label).icon(if downloading {
                                    Icon::Refresh
                                } else {
                                    Icon::Download
                                }),
                            )
                            .clicked();
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.label(meta(ui, format_plugin_size(plugin.size)));
                        });
                    });
                });
            });
            ui.add_space(space::M);
            if install {
                self.install_gallery_plugin(plugin);
            }
        }
    }

    fn plugins_installed_body(&mut self, ui: &mut egui::Ui) {
        let retry = self.t("Retry");
        if let Some(error) = self.plugin_error.clone() {
            let title = self.t("Plugins could not be loaded");
            if widgets::notice(ui, Tone::Danger, &title, &error, Some(&retry)) {
                self.restart_plugin_worker();
            }
            ui.add_space(space::M);
        }
        let rejected = self
            .plugin_worker
            .as_ref()
            .map(|worker| worker.rejected().to_vec())
            .unwrap_or_default();
        if !rejected.is_empty() {
            let title = self.t("Some plugins were not loaded");
            if widgets::notice(
                ui,
                Tone::Warning,
                &title,
                &rejected.join("\n"),
                Some(&retry),
            ) {
                self.restart_plugin_worker();
            }
            ui.add_space(space::M);
        }

        let install_title = self.t("Install a plugin");
        let folder = self.t("Plugin package");
        let folder_hint = self.t("A signed or unsigned .wsd package. It is fully verified before the installation dialog opens.");
        let install = self.t("Review package");
        let installing = self.t("Installing plugin");
        widgets::section(ui, &install_title, |ui| {
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = space::M;
                let mut submit = false;
                Field::new(&folder).hint(&folder_hint).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let button_width = 150.0;
                        let response = ui.add_enabled(
                            !self.plugin_install_busy,
                            egui::TextEdit::singleline(&mut self.plugin_install_path)
                                .hint_text("C:\\plugins\\my-plugin.wsd")
                                .desired_width(ui.available_width() - button_width - space::S),
                        );
                        submit |= response.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        let label = if self.plugin_install_busy {
                            &installing
                        } else {
                            &install
                        };
                        submit |= ui
                            .add_enabled(
                                !self.plugin_install_busy
                                    && !self.plugin_install_path.trim().is_empty(),
                                Btn::primary(label).icon(Icon::Download),
                            )
                            .clicked();
                        response
                    })
                    .inner
                });
                if let Some((tone, status)) = self.plugin_status.clone() {
                    ui.horizontal(|ui| {
                        if self.plugin_install_busy {
                            ui.add(egui::Spinner::new());
                        }
                        tone_badge(ui, tone, Some(super::shell::tone_icon(tone)), &status);
                    });
                }
                if submit {
                    self.install_plugin();
                }
            });
        });
        ui.add_space(space::XL);

        let installed = self.t("Installed plugins");
        let plugins = self
            .plugin_worker
            .as_ref()
            .map(|worker| worker.descriptors().to_vec())
            .unwrap_or_default();
        widgets::section(ui, &installed, |ui| {
            if plugins.is_empty() {
                let title = self.t("No plugins installed");
                let body = self.t("Install a .wsd package to add its actions to keys.");
                card(ui, |ui| {
                    widgets::empty_state(ui, Icon::Plugins, &title, &body, None);
                });
                return;
            }
            for plugin in &plugins {
                self.plugin_card(ui, plugin);
                ui.add_space(space::M);
            }
        });
    }

    fn plugin_card(&self, ui: &mut egui::Ui, plugin: &PluginDescriptor) {
        let sandboxed = self.t("Sandboxed, no host access");
        let sensitive = self.t("Sensitive");
        let actions = self.t("Actions");
        let no_actions = self.t("This plugin declares no actions.");
        let sensitive_hint = self.t("Runs only after the host allows it.");
        let capabilities = plugin
            .capabilities
            .iter()
            .filter(|capability| capability.as_str() != "none")
            .collect::<Vec<_>>();
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = space::M;
            ui.horizontal(|ui| {
                icon_tile(ui, Icon::Plugins, Tone::Accent);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(meta(ui, format!("v{}", plugin.version)));
                    if self.plugin_gallery.iter().any(|gallery| {
                        gallery.id == plugin.id
                            && crate::plugin_gallery::availability(gallery, Some(&plugin.version))
                                == PluginAvailability::Update
                    }) {
                        tone_badge(
                            ui,
                            Tone::Warning,
                            Some(Icon::Download),
                            &self.t("Update available"),
                        );
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(widgets::strong(&plugin.name)).truncate());
                            ui.add(egui::Label::new(mono(&plugin.id).size(text::META)).truncate());
                        });
                    });
                });
            });
            ui.horizontal_wrapped(|ui| {
                if capabilities.is_empty() {
                    tone_badge(ui, Tone::Connected, Some(Icon::Lock), &sandboxed);
                } else {
                    for capability in &capabilities {
                        tone_badge(
                            ui,
                            Tone::Warning,
                            Some(Icon::Key),
                            &self.plugin_capability_description(capability),
                        );
                    }
                }
            });
            ui.label(meta(ui, &actions));
            if plugin.actions.is_empty() {
                ui.label(meta(ui, &no_actions));
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, action) in plugin.actions.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                item_row(ui, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        tone_badge(ui, Tone::Warning, Some(Icon::Alert), &sensitive)
                            .on_hover_text(&sensitive_hint);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let detail = if action.description.is_empty() {
                                action.id.clone()
                            } else {
                                action.description.clone()
                            };
                            title_block(ui, &action.name, &detail);
                        });
                    });
                });
            }
        });
    }

    // ------------------------------------------------------------- permissions

    fn show_permissions(&mut self, ui: &mut egui::Ui) {
        self.pending_permission_requests(ui);
        if self.settings.role == Some(AppRole::Host) {
            ui.add_space(space::XL);
            self.active_permissions(ui);
            ui.add_space(space::XL);
            self.audit_timeline(ui);
        }
    }

    fn pending_permission_requests(&mut self, ui: &mut egui::Ui) {
        let title = self.t("Requests");
        let mut requests = self
            .pending_permissions
            .iter()
            .map(|(id, request)| (id.clone(), request.clone()))
            .collect::<Vec<_>>();
        requests.sort_by_key(|(_, request)| request.received_at);
        let empty_title = self.t("No open requests");
        let empty_body =
            self.t("When another device asks to run a protected action, you decide here.");
        let allow_once = self.t("Allow once");
        let custom = self.t("Allow custom time");
        let permanent = self.t("Permanent…");
        let deny = self.t("Deny");
        let from = self.t("From");
        let expires_in = self.t("Expires in");
        let minutes_label = self.t("Minutes");
        let custom_label = self.t("Custom");
        let mut decision = None;
        let mut ask_permanent = None;
        widgets::section(ui, &title, |ui| {
            if requests.is_empty() {
                card(ui, |ui| {
                    widgets::empty_state(ui, Icon::Permissions, &empty_title, &empty_body, None);
                });
                return;
            }
            for (id, request) in &requests {
                let device = self.device_label(&request.requester);
                let left = PERMISSION_REQUEST_TTL
                    .saturating_sub(request.received_at.elapsed())
                    .as_secs();
                card(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = space::M;
                    ui.horizontal(|ui| {
                        icon_tile(ui, Icon::Permissions, Tone::Warning);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            tone_badge(
                                ui,
                                if left < 30 {
                                    Tone::Danger
                                } else {
                                    Tone::Warning
                                },
                                Some(Icon::Clock),
                                &format!("{expires_in} {}", countdown(left)),
                            );
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                title_block(ui, &request.description, &format!("{from} {device}"));
                            });
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        for scope in &request.scopes {
                            tone_badge(ui, Tone::Neutral, Some(Icon::Key), scope);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add(Btn::primary(&allow_once).icon(Icon::Check))
                            .clicked()
                        {
                            decision = Some((id.clone(), PermissionDecision::Once));
                        }
                        for minutes in [15_u64, 30, 60] {
                            if ui.add(Btn::secondary(&format!("{minutes} min"))).clicked() {
                                decision = Some((
                                    id.clone(),
                                    PermissionDecision::Timed {
                                        expires_in_seconds: minutes * 60,
                                    },
                                ));
                            }
                        }
                        ui.separator();
                        ui.label(
                            RichText::new(&custom_label).color(widgets::palette(ui).secondary),
                        );
                        ui.add(
                            egui::DragValue::new(&mut self.permission_minutes)
                                .range(1..=1440)
                                .suffix(" min"),
                        )
                        .on_hover_text(&minutes_label);
                        if ui.add(Btn::secondary(&custom)).clicked() {
                            decision = Some((
                                id.clone(),
                                PermissionDecision::Timed {
                                    expires_in_seconds: self.permission_minutes * 60,
                                },
                            ));
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add(Btn::danger(&deny)).clicked() {
                            decision = Some((id.clone(), PermissionDecision::Deny));
                        }
                        if ui.add(Btn::quiet(&permanent)).clicked() {
                            ask_permanent = Some(id.clone());
                        }
                    });
                });
                ui.add_space(space::M);
            }
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        });
        if let Some((id, decision)) = decision {
            self.submit_permission_decision(&id, decision);
        }
        if ask_permanent.is_some() {
            self.admin.pending_permanent = ask_permanent;
        }
    }

    fn active_permissions(&mut self, ui: &mut egui::Ui) {
        let title = self.t("Active permissions");
        let entries = self.config.acl.entries.clone();
        let revoke = self.t("Revoke");
        let empty = self.t("No active permissions. Granted permissions stay here until they expire or you revoke them.");
        let once = self.t("Once");
        let permanent = self.t("Permanent");
        let denied = self.t("Denied");
        let until = self.t("Until");
        let mut revoked = None;
        widgets::section(ui, &title, |ui| {
            card(ui, |ui| {
                if entries.is_empty() {
                    ui.add(egui::Label::new(meta(ui, &empty)).wrap());
                    return;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                for (index, entry) in entries.iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    let (tone, grant) = match entry.grant {
                        AclGrant::Once => (Tone::Neutral, once.clone()),
                        AclGrant::Timed => (
                            Tone::Warning,
                            entry.expires_at.map_or_else(
                                || until.clone(),
                                |at| format!("{until} {}", clock_label(at)),
                            ),
                        ),
                        AclGrant::Permanent => (Tone::Accent, permanent.clone()),
                        AclGrant::Denied => (Tone::Danger, denied.clone()),
                    };
                    item_row(ui, |ui| {
                        icon_tile(ui, Icon::Key, Tone::Neutral);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add(Btn::secondary(&revoke)).clicked() {
                                revoked =
                                    Some((entry.device.as_str().to_owned(), entry.scope.clone()));
                            }
                            tone_badge(ui, tone, Some(Icon::Clock), &grant);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                title_block(
                                    ui,
                                    &entry.scope,
                                    &self.device_label(entry.device.as_str()),
                                );
                            });
                        });
                    });
                }
            });
        });
        if let Some((device, scope)) = revoked {
            self.revoke_permission(&device, &scope);
        }
    }

    fn audit_timeline(&mut self, ui: &mut egui::Ui) {
        let title = self.t("Audit log");
        let search = self.t("Filter events");
        let all = self.t("All");
        let problems = self.t("Problems");
        let empty = self.t("No matching events.");
        widgets::section(ui, &title, |ui| {
            ui.horizontal(|ui| {
                let palette = widgets::palette(ui);
                ui.add(icons::image(
                    ui.ctx(),
                    Icon::Search,
                    size::ICON,
                    palette.secondary,
                ));
                ui.add(
                    egui::TextEdit::singleline(&mut self.admin.audit_filter)
                        .hint_text(&search)
                        .desired_width(260.0),
                );
                let options = [(false, all.clone()), (true, problems.clone())];
                widgets::segmented(ui, &mut self.admin.audit_problems_only, &options);
            });
            ui.add_space(space::S);
            let lines = filter_audit(
                self.audit_log.iter(),
                &self.admin.audit_filter,
                self.admin.audit_problems_only,
            );
            let shown = lines.len().min(AUDIT_VISIBLE);
            card(ui, |ui| {
                if lines.is_empty() {
                    ui.label(meta(ui, &empty));
                    return;
                }
                ui.spacing_mut().item_spacing.y = space::XS;
                let palette = widgets::palette(ui);
                for line in lines.iter().take(AUDIT_VISIBLE) {
                    let (at, event) = parse_audit(line);
                    let tone = audit_tone(event);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = space::S;
                        let color = if tone == Tone::Neutral {
                            palette.dim
                        } else {
                            palette.tone(tone)
                        };
                        ui.add(icons::image(
                            ui.ctx(),
                            super::shell::tone_icon(tone),
                            14.0,
                            color,
                        ));
                        ui.add_sized(
                            egui::vec2(116.0, 16.0),
                            egui::Label::new(
                                mono(at.map(clock_label).unwrap_or_default())
                                    .size(text::META)
                                    .color(palette.secondary),
                            ),
                        );
                        ui.add(egui::Label::new(RichText::new(event).color(palette.text)).wrap());
                    });
                }
            });
            if lines.len() > shown {
                ui.label(meta(ui, format!("{shown} / {}", lines.len())));
            }
        });
    }
}

fn expiry_bar(ui: &mut egui::Ui, fraction: f32, urgent: bool) {
    let palette = widgets::palette(ui);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 4.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), palette.raised_hover);
    let mut filled = rect;
    filled.set_width(width * fraction);
    ui.painter().rect_filled(
        filled,
        CornerRadius::same(2),
        if urgent {
            palette.warning
        } else {
            palette.accent
        },
    );
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    use super::*;
    use crate::app::tests::editor as test_app;

    fn harness<'a>(
        size: egui::Vec2,
        app: WirelessStreamDeckApp,
        mut show: impl FnMut(&mut WirelessStreamDeckApp, &mut egui::Ui) + 'a,
    ) -> Harness<'a, WirelessStreamDeckApp> {
        let mut ready = false;
        let mut harness = Harness::builder().with_size(size).build_ui_state(
            move |ui, app: &mut WirelessStreamDeckApp| {
                // Fonts become active on the pass after they are installed.
                if !ready {
                    crate::theme::install_fonts(ui.ctx());
                    ready = true;
                    ui.ctx().request_repaint();
                    return;
                }
                show(app, ui);
            },
            app,
        );
        harness.run();
        harness
    }

    #[test]
    fn audit_lines_parse_and_filter_by_text_and_problems() {
        let lines = [
            "1764496692 | accepted Client device c2a5".to_owned(),
            "1764496700 | permission requested by c2a5: shell".to_owned(),
            "1764496710 | rejected invalid config patch from c2a5: bad".to_owned(),
            "legacy line without timestamp".to_owned(),
        ];
        let (at, event) = parse_audit(&lines[0]);
        assert_eq!(at.map(OffsetDateTime::unix_timestamp), Some(1_764_496_692));
        assert_eq!(event, "accepted Client device c2a5");
        assert_eq!(
            parse_audit(&lines[3]),
            (None, "legacy line without timestamp")
        );

        let newest_first = filter_audit(lines.iter(), "", false);
        assert_eq!(newest_first.first(), Some(&lines[3].as_str()));
        assert_eq!(
            filter_audit(lines.iter(), "SHELL", false),
            vec![lines[1].as_str()]
        );
        assert_eq!(
            filter_audit(lines.iter(), "", true),
            vec![lines[2].as_str(), lines[1].as_str()]
        );
    }

    #[test]
    fn integration_status_maps_to_one_vocabulary() {
        let view = integration_view(Locale::English, None);
        assert_eq!(view.status, Status::Neutral);
        let view = integration_view(Locale::English, Some("error: integration is not connected"));
        assert_eq!(view.status, Status::Neutral);
        let view = integration_view(Locale::English, Some("error: token expired"));
        assert_eq!(view.status, Status::Error);
        assert_eq!(view.error.as_deref(), Some("token expired"));
        let view = integration_view(Locale::English, Some("Connecting"));
        assert_eq!(view.status, Status::Waiting);
        let view = integration_view(Locale::English, Some("OBS 31.0"));
        assert_eq!(view.status, Status::Connected);
    }

    #[test]
    fn permanent_grant_waits_for_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = test_app(&temp);
        app.pending_permissions.insert(
            "req-1".into(),
            super::super::PendingPermission {
                requester: "device".into(),
                scopes: vec!["shell".into()],
                description: "Run shell command".into(),
                received_at: std::time::Instant::now(),
                deferred: None,
            },
        );
        let mut harness = harness(egui::vec2(900.0, 700.0), app, |app, ui| {
            app.pending_permission_requests(ui)
        });
        harness.get_by_label("Permanent…").click();
        harness.run();
        assert_eq!(
            harness.state().admin.pending_permanent.as_deref(),
            Some("req-1")
        );
        assert!(harness.state().pending_permissions.contains_key("req-1"));
    }

    #[test]
    fn settings_show_only_the_selected_category() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = test_app(&temp);
        app.admin.settings_category = SettingsCategory::Network;
        let mut harness = harness(egui::vec2(1100.0, 800.0), app, |app, ui| {
            app.show_settings(ui)
        });
        assert!(harness.query_by_label("Supabase anon key").is_some());
        assert!(
            harness
                .query_by_label("Install updates automatically")
                .is_none()
        );
        harness.get_all_by_label("Updates").next().unwrap().click();
        harness.run();
        assert_eq!(
            harness.state().admin.settings_category,
            SettingsCategory::Updates
        );
        assert!(harness.query_by_label("Supabase anon key").is_none());
    }
}
