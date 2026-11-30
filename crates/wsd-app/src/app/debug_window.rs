//! The F8 debug window: a website login first, then logs, diagnostics and the
//! local System-Admin tools of this app instance.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ed25519_dalek::VerifyingKey;
use eframe::egui::{self, Align, Layout, RichText};
use log::{Level, LevelFilter};
use time::OffsetDateTime;
use wsd_core::Config;
use wsd_deck::{DeckHotplugEvent, DeckRegistry};
use wsd_net::{PermissionDecision, Role};

use super::{AppRole, Screen, WirelessStreamDeckApp, short_device_id};
use crate::debug::auth::{self, AdminClaims, Login};
use crate::debug::bundle;
use crate::debug::grants::{Grants, Keep, Unlock};
use crate::debug::logs::{self, LogFilter, LogTail};
use crate::icons::Icon;
use crate::theme::{Tone, space};
use crate::widgets::{self, Btn, meta, mono, strong};

const AUDIT_LINES: usize = 200;
const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("wsd-debug")
}

fn open_in_browser(url: &str) {
    if let Err(error) = open::that_detached(url) {
        log::warn!("could not open the browser for the debug login: {error}");
    }
}

fn open_folder(path: &std::path::Path) {
    if let Err(error) = open::that_detached(path) {
        log::warn!("could not open {}: {error}", path.display());
    }
}

pub(super) enum Phase {
    Idle,
    /// The build has no admin public key, so nobody can log in.
    Unconfigured,
    Waiting(Login),
    Failed(String),
    Ready {
        admin: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Logs,
    Info,
    Actions,
    Admin,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Logs, Self::Info, Self::Actions, Self::Admin];

    fn label(self) -> &'static str {
        match self {
            Self::Logs => "Logs",
            Self::Info => "Info",
            Self::Actions => "Actions",
            Self::Admin => "Admin tools",
        }
    }
}

pub(super) struct DebugUi {
    pub(super) open: bool,
    pub(super) phase: Phase,
    pub(super) tab: Tab,
    pub(super) grants: Grants,
    key: Option<VerifyingKey>,
    auth_url: String,
    open_browser: fn(&str),
    tail: Option<LogTail>,
    filter: LogFilter,
    follow: bool,
    keep_selected: BTreeSet<Unlock>,
    keep_for: Keep,
    health: Option<Receiver<(Tone, String)>>,
    health_result: Option<(Tone, String)>,
    decks: Option<Receiver<Result<Vec<String>, String>>>,
    deck_result: Option<Result<Vec<String>, String>>,
    config_text: Option<String>,
    config_error: Option<String>,
    status: Option<(Tone, String)>,
}

impl Default for DebugUi {
    fn default() -> Self {
        Self {
            open: false,
            phase: Phase::Idle,
            tab: Tab::Logs,
            grants: Grants::default(),
            key: auth::admin_public_key(),
            auth_url: auth::AUTH_URL.to_owned(),
            open_browser: open_in_browser,
            tail: None,
            filter: LogFilter::default(),
            follow: true,
            keep_selected: BTreeSet::new(),
            keep_for: Keep::OneHour,
            health: None,
            health_result: None,
            decks: None,
            deck_result: None,
            config_text: None,
            config_error: None,
            status: None,
        }
    }
}

enum LoginAction {
    Retry,
    OpenAgain(String),
    Cancel,
}

enum AdminAction {
    Role(AppRole),
    ResetPairing,
    SetAdmin(String, bool),
    Kick(String),
    Block(String),
    Unblock(String),
    Approve(String),
    Reject(String),
    Decide(String, PermissionDecision),
    Revoke(String, String),
    LoadConfig,
    ApplyConfig,
    DiscardConfig,
}

impl WirelessStreamDeckApp {
    /// Role check for screens, widened while the System-Admin unlocked them.
    pub(super) fn screen_allowed(&self, screen: Screen, role: AppRole) -> bool {
        screen.allowed(role, self.is_admin) || self.system_admin(Unlock::AllScreens)
    }

    pub(super) fn system_admin(&self, unlock: Unlock) -> bool {
        self.debug.grants.active(unlock, Instant::now())
    }

    /// Context-bar badge while any System-Admin right is active.
    pub(super) fn show_system_admin_badge(&mut self, ui: &mut egui::Ui) {
        if !self.debug.grants.any_active(Instant::now()) {
            return;
        }
        if !self.debug.grants.session()
            && ui
                .add(widgets::IconBtn::new(Icon::Close, &self.t("End System-Admin rights")).small())
                .clicked()
        {
            self.end_system_admin();
        }
        widgets::tone_badge(ui, Tone::Warning, Some(Icon::Key), &self.t("System admin"))
            .on_hover_text(self.t("Debug unlocks are active on this computer."));
    }

    /// F8 handling plus the debug window itself; call once per frame.
    pub(super) fn show_debug(&mut self, ui: &mut egui::Ui) {
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F8)) {
            self.open_debug(ui.ctx());
        }
        let ctx = ui.ctx().clone();
        self.show_debug_window(&ctx);
    }

    fn open_debug(&mut self, ctx: &egui::Context) {
        if self.debug.open && matches!(self.debug.phase, Phase::Waiting(_) | Phase::Ready { .. }) {
            ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
            return;
        }
        self.debug.open = true;
        self.start_debug_login();
    }

    fn start_debug_login(&mut self) {
        self.debug.grants.end_session();
        let Some(key) = self.debug.key else {
            log::warn!("debug mode requested, but this build has no admin public key");
            self.debug.phase = Phase::Unconfigured;
            return;
        };
        self.debug.phase = match Login::start(key, &self.debug.auth_url) {
            Ok(login) => {
                log::info!("debug login started in the browser");
                (self.debug.open_browser)(&login.url);
                Phase::Waiting(login)
            }
            Err(error) => {
                log::warn!("could not start the debug login: {error}");
                Phase::Failed(error.to_string())
            }
        };
    }

    fn debug_login_succeeded(&mut self, claims: &AdminClaims) {
        log::info!("debug login verified for {}", claims.sub);
        self.record_audit(format!("system admin login as {}", claims.sub));
        self.debug.grants.start_session();
        self.debug.status = None;
        self.debug.phase = Phase::Ready {
            admin: claims.sub.clone(),
        };
    }

    /// Ends the window's session; unlocks chosen with "Keep" stay.
    pub(super) fn close_debug(&mut self) {
        if matches!(self.debug.phase, Phase::Ready { .. }) {
            self.record_audit("system admin session ended");
        }
        self.debug.open = false;
        self.debug.phase = Phase::Idle;
        self.debug.grants.end_session();
        self.debug.tail = None;
        self.debug.config_text = None;
        self.debug.config_error = None;
        if !self.system_admin(Unlock::VerboseLogging) {
            logs::set_level(logs::DEFAULT_LEVEL);
        }
    }

    /// Drops every System-Admin right at once, including kept ones.
    pub(super) fn end_system_admin(&mut self) {
        if self.debug.open {
            self.close_debug();
        }
        self.debug.grants.revoke_all();
        logs::set_level(logs::DEFAULT_LEVEL);
        self.record_audit("system admin rights ended");
    }

    /// Login polling, grant expiry and background jobs; runs every frame.
    pub(super) fn process_debug(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let expired = self.debug.grants.expire(now);
        if !expired.is_empty() {
            if expired.contains(&Unlock::VerboseLogging) && !self.debug.grants.session() {
                logs::set_level(logs::DEFAULT_LEVEL);
            }
            self.record_audit("kept system admin rights expired");
        }
        if let Some(next) = self.debug.grants.kept().values().flatten().min() {
            ctx.request_repaint_after(next.saturating_duration_since(now));
        }

        let outcome = match &self.debug.phase {
            Phase::Waiting(login) => {
                ctx.request_repaint_after(Duration::from_millis(250));
                login.poll()
            }
            _ => None,
        };
        match outcome {
            Some(Ok(claims)) => self.debug_login_succeeded(&claims),
            Some(Err(error)) => {
                log::warn!("debug login failed: {error}");
                self.debug.phase = Phase::Failed(error.to_string());
            }
            None => {}
        }

        if self.debug.open && matches!(self.debug.phase, Phase::Ready { .. }) {
            let path = self.paths.log_file();
            self.debug
                .tail
                .get_or_insert_with(|| LogTail::new(path))
                .poll();
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if let Some(result) = poll_job(&mut self.debug.health, ctx) {
            self.debug.health_result = Some(result);
        }
        if let Some(result) = poll_job(&mut self.debug.decks, ctx) {
            self.debug.deck_result = Some(result);
        }
    }

    fn show_debug_window(&mut self, ctx: &egui::Context) {
        if !self.debug.open {
            return;
        }
        let builder = egui::ViewportBuilder::default()
            .with_title(self.t("Wireless Stream Deck debug mode"))
            .with_inner_size([980.0, 680.0])
            .with_min_inner_size([640.0, 420.0]);
        let mut close = false;
        ctx.show_viewport_immediate(viewport_id(), builder, |ui, class| {
            if ui.input(|input| input.viewport().close_requested()) {
                close = true;
            }
            if class == egui::ViewportClass::EmbeddedWindow {
                ui.set_min_size(egui::vec2(760.0, 520.0));
                close |= self.debug_contents(ui);
            } else {
                let palette = widgets::palette(ui);
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(palette.workspace)
                            .inner_margin(egui::Margin::same(space::L as i8)),
                    )
                    .show(ui, |ui| close |= self.debug_contents(ui));
            }
        });
        if close {
            self.close_debug();
        }
    }

    /// Returns whether the window should close.
    fn debug_contents(&mut self, ui: &mut egui::Ui) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(widgets::page_title(self.t("Debug mode")));
            if let Phase::Ready { admin } = &self.debug.phase {
                let label = format!("{} · {admin}", self.t("System admin"));
                widgets::tone_badge(ui, Tone::Warning, Some(Icon::Key), &label);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(Btn::secondary(&self.t("Close")).icon(Icon::Close))
                    .clicked()
                {
                    close = true;
                }
            });
        });
        ui.add_space(space::M);
        if !matches!(self.debug.phase, Phase::Ready { .. }) {
            close |= self.debug_login_view(ui);
            return close;
        }

        let tabs = Tab::ALL
            .into_iter()
            .map(|tab| (tab, self.t(tab.label())))
            .collect::<Vec<_>>();
        widgets::segmented(ui, &mut self.debug.tab, &tabs);
        ui.add_space(space::S);
        if let Some((tone, text)) = self.debug.status.clone() {
            widgets::notice(ui, tone, &text, "", None);
            ui.add_space(space::S);
        }
        egui::Panel::bottom("wsd-debug-keep")
            .resizable(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, space::S as i8)))
            .show(ui, |ui| self.debug_keep_bar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new())
            .show(ui, |ui| match self.debug.tab {
                Tab::Logs => self.debug_logs(ui),
                tab => {
                    egui::ScrollArea::vertical()
                        .id_salt(("wsd-debug-tab", tab.label()))
                        .auto_shrink([false, false])
                        .show(ui, |ui| match tab {
                            Tab::Info => self.debug_info(ui),
                            Tab::Actions => self.debug_actions(ui),
                            _ => self.debug_admin(ui),
                        });
                }
            });
        close
    }

    fn debug_login_view(&mut self, ui: &mut egui::Ui) -> bool {
        let mut action = None;
        match &self.debug.phase {
            Phase::Unconfigured => {
                widgets::notice(
                    ui,
                    Tone::Warning,
                    &self.t("Debug mode is not configured in this build"),
                    &self.t("This build has no admin public key. Set WSD_ADMIN_PUBKEY when building the app."),
                    None,
                );
            }
            Phase::Waiting(login) => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(strong(self.t("Waiting for the browser login")));
                });
                ui.add_space(space::XS);
                ui.add(
                    egui::Label::new(meta(
                        ui,
                        self.t("Sign in with the admin account in your browser. This window unlocks after the login."),
                    ))
                    .wrap(),
                );
                ui.add_space(space::S);
                ui.add(egui::Label::new(mono(&login.url)).truncate());
                ui.add_space(space::M);
                ui.horizontal(|ui| {
                    if ui
                        .add(Btn::primary(&self.t("Open browser again")).icon(Icon::External))
                        .clicked()
                    {
                        action = Some(LoginAction::OpenAgain(login.url.clone()));
                    }
                    if ui
                        .add(Btn::secondary(&self.t("Copy link")).icon(Icon::Copy))
                        .clicked()
                    {
                        ui.ctx().copy_text(login.url.clone());
                    }
                    if ui
                        .add(Btn::quiet(&self.t("Cancel")).icon(Icon::Close))
                        .clicked()
                    {
                        action = Some(LoginAction::Cancel);
                    }
                });
            }
            Phase::Failed(error) => {
                if widgets::notice(
                    ui,
                    Tone::Danger,
                    &self.t("Login failed"),
                    error,
                    Some(&self.t("Try again")),
                ) {
                    action = Some(LoginAction::Retry);
                }
            }
            Phase::Idle | Phase::Ready { .. } => {}
        }
        match action {
            Some(LoginAction::Retry) => self.start_debug_login(),
            Some(LoginAction::OpenAgain(url)) => (self.debug.open_browser)(&url),
            Some(LoginAction::Cancel) => return true,
            None => {}
        }
        false
    }

    fn debug_keep_bar(&mut self, ui: &mut egui::Ui) {
        widgets::divider(ui);
        ui.add_space(space::S);
        ui.horizontal_wrapped(|ui| {
            ui.label(strong(self.t("Keep after closing")));
            for unlock in Unlock::ALL {
                let mut on = self.debug.keep_selected.contains(&unlock);
                if ui.checkbox(&mut on, self.t(unlock.label())).changed() {
                    if on {
                        self.debug.keep_selected.insert(unlock);
                    } else {
                        self.debug.keep_selected.remove(&unlock);
                    }
                }
            }
            egui::ComboBox::from_id_salt("wsd-debug-keep-for")
                .selected_text(self.t(self.debug.keep_for.label()))
                .show_ui(ui, |ui| {
                    for keep in Keep::ALL {
                        let label = self.t(keep.label());
                        ui.selectable_value(&mut self.debug.keep_for, keep, label);
                    }
                });
            if ui
                .add(Btn::primary(&self.t("Keep")).icon(Icon::Lock))
                .clicked()
            {
                let unlocks = self.debug.keep_selected.iter().copied().collect::<Vec<_>>();
                self.debug
                    .grants
                    .keep(&unlocks, self.debug.keep_for, Instant::now());
                let names = unlocks
                    .iter()
                    .map(|unlock| unlock.label())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.record_audit(format!(
                    "system admin kept [{names}] {}",
                    self.debug.keep_for.label().to_lowercase()
                ));
            }
        });
        let now = Instant::now();
        let kept = self
            .debug
            .grants
            .kept()
            .iter()
            .map(|(unlock, until)| {
                let until = match until {
                    Some(until) => format!(
                        "{} min",
                        until.saturating_duration_since(now).as_secs().div_ceil(60)
                    ),
                    None => self.t("until restart"),
                };
                format!("{} ({until})", self.t(unlock.label()))
            })
            .collect::<Vec<_>>();
        let summary = if kept.is_empty() {
            self.t("Nothing is kept: all rights end when this window closes.")
        } else {
            format!("{}: {}", self.t("Kept"), kept.join(", "))
        };
        ui.add(egui::Label::new(meta(ui, summary)).wrap());
    }

    // ------------------------------------------------------------------ logs

    fn debug_logs(&mut self, ui: &mut egui::Ui) {
        let mut copy = false;
        ui.horizontal_wrapped(|ui| {
            let mut level = logs::current_level();
            egui::ComboBox::from_id_salt("wsd-debug-log-level")
                .selected_text(format!("{}: {level}", self.t("Log level")))
                .show_ui(ui, |ui| {
                    for option in [
                        LevelFilter::Error,
                        LevelFilter::Warn,
                        LevelFilter::Info,
                        LevelFilter::Debug,
                        LevelFilter::Trace,
                    ] {
                        ui.selectable_value(&mut level, option, option.as_str());
                    }
                });
            if level != logs::current_level() {
                logs::set_level(level);
                log::info!("debug log level set to {level}");
            }
            egui::ComboBox::from_id_salt("wsd-debug-log-show")
                .selected_text(format!("{}: {}", self.t("Show"), self.debug.filter.level))
                .show_ui(ui, |ui| {
                    for option in [
                        Level::Error,
                        Level::Warn,
                        Level::Info,
                        Level::Debug,
                        Level::Trace,
                    ] {
                        ui.selectable_value(&mut self.debug.filter.level, option, option.as_str());
                    }
                });
            let search = self.t("Search");
            ui.add(
                egui::TextEdit::singleline(&mut self.debug.filter.text)
                    .hint_text(search)
                    .desired_width(180.0),
            );
            let follow = self.t("Follow");
            ui.checkbox(&mut self.debug.follow, follow);
            copy = ui
                .add(Btn::quiet(&self.t("Copy")).icon(Icon::Copy))
                .clicked();
            if ui
                .add(Btn::quiet(&self.t("Clear")).icon(Icon::Trash))
                .clicked()
                && let Some(tail) = self.debug.tail.as_mut()
            {
                tail.clear();
            }
            if ui
                .add(Btn::quiet(&self.t("Open log folder")).icon(Icon::Folder))
                .clicked()
            {
                open_folder(&self.paths.dirs.state);
            }
        });
        if std::env::var_os("RUST_LOG").is_some() {
            ui.label(meta(
                ui,
                self.t("RUST_LOG is set and overrides the log level."),
            ));
        }
        let Some(tail) = self.debug.tail.as_ref() else {
            ui.label(meta(ui, self.t("Loading…")));
            return;
        };
        if let Some(error) = &tail.error {
            widgets::inline_error(ui, error);
        }
        let lines = tail
            .lines()
            .iter()
            .filter(|line| self.debug.filter.matches(line))
            .collect::<Vec<_>>();
        if copy {
            let text = lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            ui.ctx().copy_text(text);
        }
        ui.add_space(space::S);
        let palette = widgets::palette(ui);
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt("wsd-debug-log-lines")
            .auto_shrink([false, false])
            .stick_to_bottom(self.debug.follow)
            .show_rows(ui, row_height, lines.len(), |ui, range| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for line in &lines[range] {
                    let color = match line.level {
                        Some(Level::Error) => palette.tone(Tone::Danger),
                        Some(Level::Warn) => palette.tone(Tone::Warning),
                        Some(Level::Debug | Level::Trace) => palette.secondary,
                        Some(Level::Info) | None => palette.text,
                    };
                    ui.label(RichText::new(&line.text).monospace().color(color));
                }
            });
    }

    // ------------------------------------------------------------------ info

    /// Everything the info tab and the diagnostics bundle report.
    fn debug_facts(&self) -> Vec<(&'static str, String)> {
        let yes_no = |value: bool| if value { "yes" } else { "no" }.to_owned();
        let role = self
            .settings
            .role
            .map_or("none", super::shell::role_label)
            .to_owned();
        let admin = match &self.debug.phase {
            Phase::Ready { admin } => admin.clone(),
            _ => "-".to_owned(),
        };
        let room = self
            .network
            .as_ref()
            .and_then(|network| network.room())
            .map_or_else(|| "-".to_owned(), |room| room.room_id.to_string());
        let plugins = match (&self.plugin_worker, &self.plugin_error) {
            (_, Some(error)) => format!("error: {error}"),
            (Some(worker), None) => format!("running, {} rejected", worker.rejected().len()),
            (None, None) => "not running".to_owned(),
        };
        let integrations = if self.integration_status.is_empty() {
            "-".to_owned()
        } else {
            self.integration_status
                .iter()
                .map(|(provider, status)| format!("{provider:?}: {status}"))
                .collect::<Vec<_>>()
                .join("; ")
        };
        vec![
            ("Version", env!("CARGO_PKG_VERSION").to_owned()),
            (
                "Platform",
                format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            ),
            ("Install mode", self.paths.mode.clone()),
            (
                "Config folder",
                self.paths.dirs.config.display().to_string(),
            ),
            ("State folder", self.paths.dirs.state.display().to_string()),
            ("Log file", self.paths.log_file().display().to_string()),
            ("Log level", logs::current_level().to_string()),
            ("Role", role),
            ("Device ID", self.local_device_id.clone()),
            ("Admin level", yes_no(self.is_admin)),
            ("System admin", admin),
            (
                "Connection",
                format!("{:?} – {}", self.link, self.network_status),
            ),
            ("Room", room),
            ("Connected devices", self.network_peers.len().to_string()),
            ("Pending devices", self.pending_peers.len().to_string()),
            (
                "Permission requests",
                self.pending_permissions.len().to_string(),
            ),
            ("Config revision", self.network_revision.to_string()),
            ("Profiles", self.config.profiles.len().to_string()),
            ("API base URL", self.settings.network.api_base_url.clone()),
            ("Login page", self.debug.auth_url.clone()),
            ("Plugins", plugins),
            ("Integrations", integrations),
        ]
    }

    fn debug_summary(&self) -> String {
        self.debug_facts()
            .into_iter()
            .map(|(label, value)| format!("{label}: {value}\n"))
            .collect()
    }

    fn debug_info(&mut self, ui: &mut egui::Ui) {
        let facts = self.debug_facts();
        ui.horizontal(|ui| {
            ui.label(widgets::section_title(self.t("System")));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(Btn::quiet(&self.t("Copy summary")).icon(Icon::Copy))
                    .clicked()
                {
                    ui.ctx().copy_text(self.debug_summary());
                }
                if ui
                    .add(Btn::secondary(&self.t("Report a bug")).icon(Icon::Alert))
                    .clicked()
                {
                    self.report_bug();
                }
            });
        });
        ui.add_space(space::XS);
        egui::Grid::new("wsd-debug-facts")
            .num_columns(2)
            .spacing([space::L, space::XS])
            .striped(true)
            .show(ui, |ui| {
                for (label, value) in &facts {
                    ui.label(meta(ui, self.t(label)));
                    ui.add(egui::Label::new(mono(value)).wrap());
                    ui.end_row();
                }
            });

        ui.add_space(space::L);
        widgets::section(ui, &self.t("API health"), |ui| {
            ui.horizontal(|ui| {
                let busy = self.debug.health.is_some();
                if ui
                    .add_enabled(
                        !busy,
                        Btn::secondary(&self.t("Check API health")).icon(Icon::Refresh),
                    )
                    .clicked()
                {
                    self.start_health_check();
                }
                if busy {
                    ui.add(egui::Spinner::new());
                }
            });
            if let Some((tone, text)) = &self.debug.health_result {
                let color = widgets::palette(ui).tone(*tone);
                ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
            }
        });

        ui.add_space(space::L);
        widgets::section(ui, &self.t("Stream Decks"), |ui| {
            ui.horizontal(|ui| {
                let busy = self.debug.decks.is_some();
                if ui
                    .add_enabled(
                        !busy,
                        Btn::secondary(&self.t("Scan decks")).icon(Icon::Search),
                    )
                    .clicked()
                {
                    self.start_deck_scan();
                }
                if busy {
                    ui.add(egui::Spinner::new());
                }
            });
            match &self.debug.deck_result {
                Some(Ok(decks)) if decks.is_empty() => {
                    ui.label(meta(ui, self.t("No Stream Deck found.")));
                }
                Some(Ok(decks)) => {
                    for deck in decks {
                        ui.label(mono(deck));
                    }
                }
                Some(Err(error)) => widgets::inline_error(ui, error),
                None => {
                    ui.label(meta(
                        ui,
                        self.t("Lists connected decks with model, serial number and firmware."),
                    ));
                }
            }
        });
    }

    /// Writes the diagnostics ZIP first, then opens the prefilled bug report
    /// so the user can attach the ZIP to it.
    fn report_bug(&mut self) {
        self.debug.status = Some(match self.write_diagnostics() {
            Ok(path) => {
                if let Some(folder) = path.parent() {
                    open_folder(folder);
                }
                (
                    Tone::Connected,
                    format!(
                        "{} {}",
                        self.t("Attach this diagnostics ZIP to the bug report:"),
                        path.display()
                    ),
                )
            }
            Err(error) => (Tone::Danger, error.to_string()),
        });
        crate::help::open_url(&self.bug_report_url());
    }

    fn start_health_check(&mut self) {
        let base = self.settings.network.api_base_url.trim().to_owned();
        let (sender, receiver) = mpsc::channel();
        self.debug.health = Some(receiver);
        self.debug.health_result = None;
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-debug-health".into())
            .spawn(move || {
                let _ = sender.send(health_check(&base));
            })
        {
            self.debug.health = None;
            self.debug.health_result = Some((Tone::Danger, error.to_string()));
        }
    }

    fn start_deck_scan(&mut self) {
        let (sender, receiver) = mpsc::channel();
        self.debug.decks = Some(receiver);
        self.debug.deck_result = None;
        if let Err(error) = std::thread::Builder::new()
            .name("wsd-debug-decks".into())
            .spawn(move || {
                let _ = sender.send(scan_decks());
            })
        {
            self.debug.decks = None;
            self.debug.deck_result = Some(Err(error.to_string()));
        }
    }

    // --------------------------------------------------------------- actions

    fn debug_actions(&mut self, ui: &mut egui::Ui) {
        widgets::section(ui, &self.t("Connection and data"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(Btn::secondary(&self.t("Reconnect")).icon(Icon::Refresh))
                    .clicked()
                {
                    self.restart_network();
                    self.record_audit("system admin restarted the connection");
                    self.debug.status = Some((Tone::Connected, self.t("Reconnecting")));
                }
                if ui
                    .add(Btn::secondary(&self.t("Reload configuration")).icon(Icon::Retry))
                    .clicked()
                {
                    self.debug.status = Some(match self.config_store.load() {
                        Ok(config) => {
                            self.replace_config(config);
                            self.record_audit("system admin reloaded config.json");
                            (Tone::Connected, self.t("Configuration reloaded"))
                        }
                        Err(error) => (Tone::Danger, error.to_string()),
                    });
                }
                if ui
                    .add(Btn::secondary(&self.t("Save now")).icon(Icon::Save))
                    .clicked()
                {
                    self.save_all();
                }
            });
        });
        ui.add_space(space::L);
        widgets::section(ui, &self.t("Diagnostics"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(Btn::primary(&self.t("Create diagnostics ZIP")).icon(Icon::Download))
                    .clicked()
                {
                    self.debug.status = Some(match self.write_diagnostics() {
                        Ok(path) => {
                            if let Some(folder) = path.parent() {
                                open_folder(folder);
                            }
                            (Tone::Connected, path.display().to_string())
                        }
                        Err(error) => (Tone::Danger, error.to_string()),
                    });
                }
                if ui
                    .add(Btn::secondary(&self.t("Open data folder")).icon(Icon::Folder))
                    .clicked()
                {
                    open_folder(&self.paths.dirs.config);
                }
                if ui
                    .add(Btn::secondary(&self.t("Open log folder")).icon(Icon::Folder))
                    .clicked()
                {
                    open_folder(&self.paths.dirs.state);
                }
            });
            ui.add(
                egui::Label::new(meta(
                    ui,
                    self.t("The ZIP holds the logs, the panic and audit logs, config.json, settings without secrets and the system summary. Pairing keys are never included."),
                ))
                .wrap(),
            );
        });
        ui.add_space(space::L);
        widgets::section(ui, &self.t("Error tests"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add(Btn::secondary(&self.t("Log test error")).icon(Icon::Alert))
                    .clicked()
                {
                    log::error!("test error from the debug mode");
                }
                if ui
                    .add(Btn::danger(&self.t("Trigger test panic")).icon(Icon::Failure))
                    .clicked()
                {
                    let spawned = std::thread::Builder::new()
                        .name("wsd-debug-panic".into())
                        .spawn(|| panic!("test panic from the debug mode"));
                    self.debug.status = Some(match spawned {
                        Ok(_) => (
                            Tone::Warning,
                            self.t("A background thread panicked. See the panic log."),
                        ),
                        Err(error) => (Tone::Danger, error.to_string()),
                    });
                }
            });
        });
    }

    fn write_diagnostics(&self) -> io::Result<PathBuf> {
        let log_file = self.paths.log_file();
        let previous = fastframe_log::previous_log(&log_file);
        let settings = serde_json::to_string_pretty(&self.settings).unwrap_or_default();
        bundle::write_bundle(
            &self.paths.dirs.state.join("diagnostics"),
            &[
                ("wireless-stream-deck.log", log_file),
                ("wireless-stream-deck.previous.log", previous),
                ("panic.log", self.paths.panic_file()),
                ("audit.log", self.paths.audit_file()),
                ("config.json", self.config_store.path().to_path_buf()),
            ],
            &[
                ("system.txt", self.debug_summary()),
                ("settings.json", bundle::redact_settings(&settings)),
            ],
            OffsetDateTime::now_utc(),
        )
    }

    // ----------------------------------------------------------------- admin

    fn debug_admin(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        let role = self.settings.role;
        let host = role == Some(AppRole::Host);

        widgets::section(ui, &self.t("Role and pairing"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for option in [AppRole::Host, AppRole::User, AppRole::Client] {
                    let label = self.t(super::shell::role_label(option));
                    if ui
                        .add(Btn::secondary(&label).selected(role == Some(option)))
                        .clicked()
                        && role != Some(option)
                    {
                        action = Some(AdminAction::Role(option));
                    }
                }
                ui.add_space(space::M);
                if ui
                    .add(Btn::danger(&self.t("Reset pairing")).icon(Icon::Disconnect))
                    .clicked()
                {
                    action = Some(AdminAction::ResetPairing);
                }
            });
            ui.label(meta(
                ui,
                self.t("Switches apply at once, without confirmation. Resetting forgets the room and pairs again."),
            ));
        });

        ui.add_space(space::L);
        widgets::section(ui, &self.t("Devices and permissions"), |ui| {
            if !host {
                widgets::notice(
                    ui,
                    Tone::Neutral,
                    &self.t("Only on the host"),
                    &self.t("Devices, blocks and permissions are managed by the host computer."),
                    None,
                );
                return;
            }
            self.debug_peers(ui, &mut action);
        });

        ui.add_space(space::L);
        widgets::section(ui, &self.t("config.json"), |ui| {
            self.debug_config_editor(ui, &mut action);
        });

        ui.add_space(space::L);
        widgets::collapsible(
            ui,
            "wsd-debug-settings",
            &self.t("settings.json without secrets"),
            false,
            |ui| {
                let settings = serde_json::to_string_pretty(&self.settings).unwrap_or_default();
                ui.add(egui::Label::new(mono(bundle::redact_settings(&settings))).wrap());
            },
        );

        ui.add_space(space::L);
        widgets::collapsible(ui, "wsd-debug-audit", &self.t("Audit log"), true, |ui| {
            if self.audit_log.is_empty() {
                ui.label(meta(ui, self.t("No audit entries yet.")));
            }
            let palette = widgets::palette(ui);
            for line in self.audit_log.iter().rev().take(AUDIT_LINES) {
                let (_, event) = super::admin::parse_audit(line);
                let tone = super::admin::audit_tone(event);
                let color = if tone == Tone::Neutral {
                    palette.text
                } else {
                    palette.tone(tone)
                };
                ui.label(RichText::new(line).monospace().color(color));
            }
        });

        if let Some(action) = action {
            self.apply_admin_action(action);
        }
    }

    fn debug_peers(&self, ui: &mut egui::Ui, action: &mut Option<AdminAction>) {
        let kick = self.t("Kick");
        let block = self.t("Block");
        ui.label(strong(self.t("Connected devices")));
        if self.network_peers.is_empty() {
            ui.label(meta(ui, self.t("No devices connected.")));
        }
        for (device, peer_role) in &self.network_peers {
            ui.horizontal(|ui| {
                ui.label(mono(format!(
                    "{} {}",
                    peer_role_label(*peer_role),
                    short_device_id(device)
                )));
                let mut admin = self
                    .config
                    .acl
                    .admins
                    .iter()
                    .any(|existing| existing.as_str() == device);
                if ui.checkbox(&mut admin, self.t("Admin")).changed() {
                    *action = Some(AdminAction::SetAdmin(device.clone(), admin));
                }
                if ui.add(Btn::quiet(&kick)).clicked() {
                    *action = Some(AdminAction::Kick(device.clone()));
                }
                if ui.add(Btn::danger(&block)).clicked() {
                    *action = Some(AdminAction::Block(device.clone()));
                }
            });
        }

        if !self.pending_peers.is_empty() {
            ui.add_space(space::S);
            ui.label(strong(self.t("Pending devices")));
            for (device, peer) in &self.pending_peers {
                ui.horizontal(|ui| {
                    ui.label(mono(format!(
                        "{} {} ({})",
                        peer_role_label(peer.role),
                        peer.device_name,
                        short_device_id(device)
                    )));
                    if ui.add(Btn::primary(&self.t("Approve"))).clicked() {
                        *action = Some(AdminAction::Approve(device.clone()));
                    }
                    if ui.add(Btn::quiet(&self.t("Reject"))).clicked() {
                        *action = Some(AdminAction::Reject(device.clone()));
                    }
                });
            }
        }

        if !self.config.acl.blocked.is_empty() {
            ui.add_space(space::S);
            ui.label(strong(self.t("Blocked devices")));
            for device in &self.config.acl.blocked {
                ui.horizontal(|ui| {
                    ui.label(mono(short_device_id(device.as_str())));
                    if ui.add(Btn::quiet(&self.t("Unblock"))).clicked() {
                        *action = Some(AdminAction::Unblock(device.as_str().to_owned()));
                    }
                });
            }
        }

        if !self.pending_permissions.is_empty() {
            ui.add_space(space::S);
            ui.label(strong(self.t("Permission requests")));
            for (id, request) in &self.pending_permissions {
                ui.horizontal_wrapped(|ui| {
                    ui.label(mono(format!(
                        "{}: {} ({})",
                        short_device_id(&request.requester),
                        request.description,
                        request.scopes.join(", ")
                    )));
                    for (label, decision) in [
                        ("Allow once", PermissionDecision::Once),
                        ("Allow permanently", PermissionDecision::Permanent),
                        ("Deny", PermissionDecision::Deny),
                    ] {
                        if ui.add(Btn::quiet(&self.t(label))).clicked() {
                            *action = Some(AdminAction::Decide(id.clone(), decision));
                        }
                    }
                });
            }
        }

        ui.add_space(space::S);
        ui.label(strong(self.t("Granted permissions")));
        if self.config.acl.entries.is_empty() {
            ui.label(meta(ui, self.t("No permissions granted.")));
        }
        for entry in &self.config.acl.entries {
            ui.horizontal(|ui| {
                let expires = entry
                    .expires_at
                    .map_or_else(String::new, |at| format!(", until {at}"));
                ui.label(mono(format!(
                    "{} {} {:?}{expires}",
                    short_device_id(entry.device.as_str()),
                    entry.scope,
                    entry.grant
                )));
                if ui.add(Btn::quiet(&self.t("Revoke"))).clicked() {
                    *action = Some(AdminAction::Revoke(
                        entry.device.as_str().to_owned(),
                        entry.scope.clone(),
                    ));
                }
            });
        }
    }

    fn debug_config_editor(&mut self, ui: &mut egui::Ui, action: &mut Option<AdminAction>) {
        let Some(text) = self.debug.config_text.as_mut() else {
            ui.horizontal(|ui| {
                if ui
                    .add(Btn::secondary(&self.t("Edit config.json")).icon(Icon::Pencil))
                    .clicked()
                {
                    *action = Some(AdminAction::LoadConfig);
                }
                ui.label(meta(ui, self.config_store.path().display().to_string()));
            });
            return;
        };
        ui.add(
            egui::TextEdit::multiline(text)
                .code_editor()
                .desired_rows(18)
                .desired_width(f32::INFINITY),
        );
        if let Some(error) = &self.debug.config_error {
            widgets::inline_error(ui, error);
        }
        ui.horizontal(|ui| {
            if ui
                .add(Btn::primary(&self.t("Apply")).icon(Icon::Check))
                .clicked()
            {
                *action = Some(AdminAction::ApplyConfig);
            }
            if ui.add(Btn::quiet(&self.t("Discard"))).clicked() {
                *action = Some(AdminAction::DiscardConfig);
            }
        });
    }

    fn apply_admin_action(&mut self, action: AdminAction) {
        match action {
            AdminAction::Role(role) => {
                self.choose_role(role);
                self.record_audit(format!(
                    "system admin switched role to {}",
                    super::shell::role_label(role)
                ));
            }
            AdminAction::ResetPairing => self.reset_pairing(),
            AdminAction::SetAdmin(device, admin) => self.set_peer_admin(&device, admin),
            AdminAction::Kick(device) => self.kick_peer(&device, false),
            AdminAction::Block(device) => self.kick_peer(&device, true),
            AdminAction::Unblock(device) => {
                self.config
                    .acl
                    .blocked
                    .retain(|blocked| blocked.as_str() != device);
                self.mark_config_dirty();
                self.record_audit(format!("unblocked {device}"));
            }
            AdminAction::Approve(device) => self.approve_pending_peer(&device),
            AdminAction::Reject(device) => self.reject_pending_peer(&device),
            AdminAction::Decide(id, decision) => self.submit_permission_decision(&id, decision),
            AdminAction::Revoke(device, scope) => self.revoke_permission(&device, &scope),
            AdminAction::LoadConfig => {
                self.debug.config_error = None;
                match self.config.to_json() {
                    Ok(bytes) => {
                        self.debug.config_text = Some(String::from_utf8_lossy(&bytes).into_owned());
                    }
                    Err(error) => self.debug.config_error = Some(error.to_string()),
                }
            }
            AdminAction::ApplyConfig => {
                let text = self.debug.config_text.clone().unwrap_or_default();
                match self.apply_config_json(&text) {
                    Ok(()) => {
                        self.debug.config_text = None;
                        self.debug.config_error = None;
                        self.debug.status =
                            Some((Tone::Connected, self.t("Configuration applied")));
                    }
                    Err(error) => self.debug.config_error = Some(error),
                }
            }
            AdminAction::DiscardConfig => {
                self.debug.config_text = None;
                self.debug.config_error = None;
            }
        }
    }

    /// Replaces the configuration after validating and migrating `text`.
    pub(super) fn apply_config_json(&mut self, text: &str) -> Result<(), String> {
        let config = Config::from_json(text.as_bytes()).map_err(|error| error.to_string())?;
        self.replace_config(config);
        self.record_audit("system admin replaced config.json");
        Ok(())
    }

    fn replace_config(&mut self, config: Config) {
        self.config = config;
        self.ensure_selection();
        self.set_page_from_profile();
        self.mark_config_dirty();
    }

    /// Forgets the room so the next start pairs from scratch.
    fn reset_pairing(&mut self) {
        self.network = None;
        let room = self.paths.room_file();
        match std::fs::remove_file(&room) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                self.debug.status = Some((Tone::Danger, error.to_string()));
                return;
            }
        }
        self.pairing_code = None;
        self.pairing_expires_at = None;
        self.restart_network();
        self.record_audit("system admin reset the pairing");
        self.debug.status = Some((Tone::Connected, self.t("Pairing reset")));
    }
}

fn peer_role_label(role: Role) -> &'static str {
    match role {
        Role::Host => "Host",
        Role::Client => "Client",
        Role::User => "User",
    }
}

fn poll_job<T>(job: &mut Option<Receiver<T>>, ctx: &egui::Context) -> Option<T> {
    let receiver = job.as_ref()?;
    match receiver.try_recv() {
        Ok(result) => {
            *job = None;
            Some(result)
        }
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(Duration::from_millis(200));
            None
        }
        Err(TryRecvError::Disconnected) => {
            *job = None;
            None
        }
    }
}

fn health_check(base: &str) -> (Tone, String) {
    if base.is_empty() {
        return (Tone::Warning, "No API base URL configured".to_owned());
    }
    let url = format!("{}/api/health", base.trim_end_matches('/'));
    let client = match reqwest::blocking::Client::builder()
        .timeout(HEALTH_TIMEOUT)
        .build()
    {
        Ok(client) => client,
        Err(error) => return (Tone::Danger, error.to_string()),
    };
    let started = Instant::now();
    match client.get(&url).send() {
        Ok(response) => {
            let status = response.status();
            let body = response.text().unwrap_or_default();
            let body = body.chars().take(300).collect::<String>();
            let tone = if status.is_success() {
                Tone::Connected
            } else {
                Tone::Danger
            };
            (
                tone,
                format!(
                    "{url} → {status} in {} ms {}",
                    started.elapsed().as_millis(),
                    body.trim()
                ),
            )
        }
        Err(error) => (Tone::Danger, format!("{url}: {error}")),
    }
}

fn scan_decks() -> Result<Vec<String>, String> {
    let mut registry = DeckRegistry::new();
    let events = registry.refresh().map_err(|error| error.to_string())?;
    let mut decks = Vec::new();
    for event in events {
        match event {
            DeckHotplugEvent::Added(deck) => {
                let firmware = registry
                    .get_mut(&deck.id)
                    .and_then(|device| device.firmware_version().ok())
                    .unwrap_or_else(|| "?".to_owned());
                decks.push(format!(
                    "{} ({:?}), serial {}, firmware {firmware}",
                    deck.name, deck.model, deck.id
                ));
            }
            DeckHotplugEvent::Unsupported { id, kind } => {
                decks.push(format!("unsupported {kind}, serial {id}"));
            }
            DeckHotplugEvent::Failed { id, error } => decks.push(format!("{id}: {error}")),
            DeckHotplugEvent::Removed(_) => {}
        }
    }
    Ok(decks)
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    use super::*;
    use crate::app::tests::editor;

    fn no_browser(_: &str) {}

    fn harness<'a>(app: WirelessStreamDeckApp) -> Harness<'a, WirelessStreamDeckApp> {
        let mut ready = false;
        let mut harness = Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(
                move |ui, app: &mut WirelessStreamDeckApp| {
                    // Fonts become active on the pass after they are installed.
                    if !ready {
                        crate::theme::install_fonts(ui.ctx());
                        ready = true;
                        ui.ctx().request_repaint();
                        return;
                    }
                    app.show_debug(ui);
                },
                app,
            );
        harness.run();
        harness
    }

    #[test]
    fn f8_without_an_admin_key_reports_an_unconfigured_build() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.debug.key = None;
        let mut harness = harness(app);
        assert!(!harness.state().debug.open);
        harness.key_press(egui::Key::F8);
        harness.run();
        assert!(harness.state().debug.open);
        assert!(matches!(harness.state().debug.phase, Phase::Unconfigured));
        harness.get_by_label("Debug mode is not configured in this build");
    }

    #[test]
    fn f8_starts_a_browser_login_with_a_loopback_callback() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.debug.key = Some(ed25519_dalek::SigningKey::from_bytes(&[3; 32]).verifying_key());
        app.debug.auth_url = "https://wsd.example/auth".into();
        app.debug.open_browser = no_browser;
        let mut harness = harness(app);
        harness.key_press(egui::Key::F8);
        // The waiting view shows a spinner, so the UI never settles.
        harness.run_steps(3);
        let Phase::Waiting(login) = &harness.state().debug.phase else {
            panic!("expected a running login");
        };
        assert!(
            login
                .url
                .starts_with("https://wsd.example/auth?callback=http%3A%2F%2F127.0.0.1%3A")
        );
        assert!(!harness.state().debug.grants.session());
        harness.get_by_label("Waiting for the browser login");
    }

    #[test]
    fn system_admin_unlocks_screens_until_the_window_closes() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        assert!(!app.screen_allowed(Screen::Plugins, AppRole::Client));
        app.debug.open = true;
        app.debug_login_succeeded(&AdminClaims {
            sub: "root".into(),
            exp: 0,
        });
        assert!(app.screen_allowed(Screen::Plugins, AppRole::Client));
        assert!(
            app.audit_log
                .back()
                .unwrap()
                .contains("system admin login as root")
        );

        app.close_debug();
        assert!(!app.screen_allowed(Screen::Plugins, AppRole::Client));

        app.debug.open = true;
        app.debug_login_succeeded(&AdminClaims {
            sub: "root".into(),
            exp: 0,
        });
        app.debug
            .grants
            .keep(&[Unlock::AllScreens], Keep::UntilRestart, Instant::now());
        app.close_debug();
        assert!(app.screen_allowed(Screen::Plugins, AppRole::Client));
        assert!(!app.system_admin(Unlock::SkipConfirmations));
        app.end_system_admin();
        assert!(!app.screen_allowed(Screen::Plugins, AppRole::Client));
    }

    #[test]
    fn config_editor_rejects_invalid_json_and_applies_valid_json() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        let before = app.config.clone();
        assert!(app.apply_config_json("{ not json").is_err());
        assert!(app.apply_config_json(r#"{"schema": 999}"#).is_err());
        assert_eq!(app.config, before);

        let mut changed = before.clone();
        changed.profiles[0].name = "Debugged".into();
        let text = String::from_utf8(changed.to_json().unwrap()).unwrap();
        app.apply_config_json(&text).unwrap();
        assert_eq!(app.config.profiles[0].name, "Debugged");
        assert!(app.config_dirty_at.is_some());
    }
}
