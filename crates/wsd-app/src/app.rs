use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;
use fastframe_file::{Access, Writer};
use fastframe_tray::Event as TrayEvent;
use fastframe_tray::Tray;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use wsd_core::{
    Action, ActionStep, AssetReference, Config, ConfigStore, ConfigStoreError, DeckModel, DeviceId,
    HttpMethod, Key, MediaCommand, Page, PageId, Profile, Rev, Shell, TextPosition,
};
use wsd_deck::{DeckDevice, DeckEvent, KeyMedia, Renderer, VirtualDeck};

use crate::i18n::{Locale, text};
use crate::settings::{AppPaths, AppRole, AppSettings, ThemePreference, media_extension};

const SAVE_DELAY: Duration = Duration::from_millis(800);
const MAX_EVENTS: usize = 80;
const DRAG_KEY: &str = "wireless-stream-deck-drag-key";

#[derive(Clone, Debug)]
pub enum AppSignal {
    Wake,
    Show,
}

pub struct AppStartup {
    pub paths: AppPaths,
    pub settings: AppSettings,
    pub startup_warning: Option<String>,
    pub tray: Option<Tray>,
    pub signals: Receiver<AppSignal>,
    pub repaint: Arc<Mutex<Option<egui::Context>>>,
    pub system_dark: bool,
}

pub struct WirelessStreamDeckApp {
    paths: AppPaths,
    settings: AppSettings,
    config_store: ConfigStore,
    config: Config,
    active_page: PageId,
    selected_key: Option<u8>,
    screen: Screen,
    renderer: Renderer,
    virtual_deck: VirtualDeck,
    textures: BTreeMap<u8, egui::TextureHandle>,
    render_dirty: bool,
    file_writer: Writer,
    save_failures: Receiver<String>,
    save_failure_sender: Sender<String>,
    config_dirty_at: Option<Instant>,
    settings_dirty_at: Option<Instant>,
    save_status: String,
    event_log: VecDeque<String>,
    pending_assets: BTreeMap<String, Vec<u8>>,
    tray: Option<Tray>,
    signals: Receiver<AppSignal>,
    startup_warning: Option<String>,
    system_dark: bool,
}

impl WirelessStreamDeckApp {
    pub fn new(mut startup: AppStartup) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        fastframe_file::mark_ui_thread();
        let config_store = ConfigStore::at(startup.paths.dirs.config.clone());
        let (config, startup_warning) = match config_store.load() {
            Ok(config) => (config, startup.startup_warning),
            Err(ConfigStoreError::Read { source, .. })
                if source.kind() == io::ErrorKind::NotFound =>
            {
                (
                    Config::new("Default", DeviceId::from("local-editor")),
                    startup.startup_warning,
                )
            }
            Err(error) => (
                Config::new("Default", DeviceId::from("local-editor")),
                Some(match startup.startup_warning {
                    Some(warning) => format!("{warning}; {error}"),
                    None => error.to_string(),
                }),
            ),
        };
        let active_page = config
            .active_profile()
            .map(|profile| profile.home)
            .unwrap_or(PageId::nil());
        let screen = if startup.settings.role == Some(AppRole::Client) {
            Screen::VirtualDeck
        } else {
            Screen::Editor
        };
        let renderer = Renderer::new().map_err(|error| error.to_string())?;
        let virtual_deck =
            VirtualDeck::new("local-virtual-deck", startup.settings.virtual_model.clone());
        let (save_failure_sender, save_failures) = std::sync::mpsc::channel();
        if let Some(tray) = startup.tray.as_mut() {
            tray.attach();
        }
        let (repaint, system_dark) = (startup.repaint, startup.system_dark);
        let _ = repaint;

        Ok(Self {
            paths: startup.paths,
            settings: startup.settings,
            config_store,
            config,
            active_page,
            selected_key: None,
            screen,
            renderer,
            virtual_deck,
            textures: BTreeMap::new(),
            render_dirty: true,
            file_writer: Writer::new(),
            save_failures,
            save_failure_sender,
            config_dirty_at: None,
            settings_dirty_at: None,
            save_status: String::new(),
            event_log: VecDeque::new(),
            pending_assets: BTreeMap::new(),
            tray: startup.tray,
            signals: startup.signals,
            startup_warning,
            system_dark,
        })
    }

    fn t(&self, source: &'static str) -> String {
        text(self.settings.locale, source)
    }

    fn mark_config_dirty(&mut self) {
        self.config_dirty_at = Some(Instant::now());
        self.render_dirty = true;
        self.save_status = self.t("Save queued");
    }

    fn mark_settings_dirty(&mut self) {
        self.settings_dirty_at = Some(Instant::now());
        self.save_status = self.t("Save queued");
    }

    fn queue_config_save(&mut self) {
        match self.config.to_json() {
            Ok(bytes) => self.queue_write(
                "configuration",
                self.config_store.path().to_owned(),
                bytes,
                Access::Default,
            ),
            Err(error) => {
                self.save_status = error.to_string();
                log::error!("configuration save rejected: {error}");
            }
        }
        self.config_dirty_at = None;
    }

    fn queue_settings_save(&mut self) {
        match AppPaths::encode_settings(&self.settings) {
            Ok(bytes) => {
                let path = self.paths.settings_file();
                self.queue_write("settings", path, bytes, Access::Default);
            }
            Err(error) => {
                self.save_status = error.to_string();
                log::error!("settings save rejected: {error}");
            }
        }
        self.settings_dirty_at = None;
    }

    fn queue_write(&mut self, label: &'static str, path: PathBuf, bytes: Vec<u8>, access: Access) {
        let failures = self.save_failure_sender.clone();
        self.file_writer.write_or(&path, bytes, access, move || {
            let _ = failures.send(label.to_owned());
        });
    }

    fn flush(&mut self) {
        if self.config_dirty_at.is_some() {
            self.queue_config_save();
        }
        if self.settings_dirty_at.is_some() {
            self.queue_settings_save();
        }
        if !self.file_writer.flush(fastframe_file::FLUSH_TIMEOUT) {
            log::warn!("not all pending editor writes completed before shutdown");
        }
    }

    fn save_all(&mut self) {
        self.queue_config_save();
        self.queue_settings_save();
    }

    fn process_background(&mut self, ctx: &egui::Context) {
        for failure in self.save_failures.try_iter() {
            self.save_status = self.t("Saving failed; try again");
            log::warn!("could not save {failure}");
        }
        for signal in self.signals.try_iter() {
            match signal {
                AppSignal::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppSignal::Wake => {}
            }
        }
        let tray_events = self.tray.as_ref().map(Tray::events).unwrap_or_default();
        for event in tray_events {
            match event {
                TrayEvent::Show | TrayEvent::Toggle | TrayEvent::Menu("show") => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayEvent::Menu("save") => self.save_all(),
                TrayEvent::Menu("quit") => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                TrayEvent::Menu(_) => {}
            }
        }

        let now = Instant::now();
        if self
            .config_dirty_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            self.queue_config_save();
        }
        if self
            .settings_dirty_at
            .is_some_and(|at| now.duration_since(at) >= SAVE_DELAY)
        {
            self.queue_settings_save();
        }
    }

    fn current_profile(&self) -> Option<&Profile> {
        self.config.active_profile()
    }

    fn current_profile_mut(&mut self) -> Option<&mut Profile> {
        self.config.active_profile_mut()
    }

    fn current_page(&self) -> Option<&Page> {
        self.current_profile()?.page(self.active_page)
    }

    fn current_page_mut(&mut self) -> Option<&mut Page> {
        let active_page = self.active_page;
        self.current_profile_mut()?.page_mut(active_page)
    }

    fn ensure_selection(&mut self) {
        if self.config.profiles.is_empty() {
            self.config = Config::new("Default", DeviceId::from("local-editor"));
            if let Some(profile) = self.config.active_profile_mut() {
                self.active_page = profile.home;
            }
        }
        if self.current_profile().is_none() {
            self.config.active_profile = self.config.profiles[0].id;
        }
        if self.current_page().is_none()
            && let Some(profile) = self.current_profile()
        {
            self.active_page = profile.home;
        }
    }

    fn refresh_virtual(&mut self, ctx: &egui::Context) {
        if !self.render_dirty {
            return;
        }
        self.render_dirty = false;
        if self.settings.virtual_model != self.virtual_deck.model() {
            self.virtual_deck =
                VirtualDeck::new("local-virtual-deck", self.settings.virtual_model.clone());
            self.textures.clear();
        }

        let Some(page) = self.current_page().cloned() else {
            return;
        };
        let layout = self.virtual_deck.layout().clone();
        let (width, height) = layout.image_size.unwrap_or((72, 72));
        for key in 0..layout.key_count {
            let Some(key_data) = page.keys.get(&key) else {
                let _ = self.virtual_deck.clear_key(key);
                self.textures.remove(&key);
                continue;
            };
            let media_bytes = key_data
                .appearance
                .image
                .as_ref()
                .and_then(|asset| self.asset_bytes(asset));
            let media = media_bytes.as_deref().map(|bytes| {
                match key_data
                    .appearance
                    .image
                    .as_ref()
                    .and_then(|asset| asset.media_type.as_deref())
                {
                    Some("image/gif") => KeyMedia::Gif(bytes),
                    _ => KeyMedia::Raster(bytes),
                }
            });
            match self.renderer.render(
                u32::from(width),
                u32::from(height),
                &key_data.appearance,
                media,
                key_data.appearance.live_status.as_deref(),
            ) {
                Ok(animation) => {
                    if let Err(error) = self.virtual_deck.set_key_animation(key, animation) {
                        self.startup_warning = Some(error.to_string());
                    }
                }
                Err(error) => self.startup_warning = Some(error.to_string()),
            }
        }
        self.sync_textures(ctx);
    }

    fn asset_bytes(&self, asset: &AssetReference) -> Option<Vec<u8>> {
        let file_name = asset.file_name.as_deref()?;
        self.pending_assets
            .get(file_name)
            .cloned()
            .or_else(|| fs::read(self.paths.assets_dir().join(file_name)).ok())
    }

    fn sync_textures(&mut self, ctx: &egui::Context) {
        self.textures
            .retain(|key, _| self.virtual_deck.key_frame(*key).is_some());

        let layout = self.virtual_deck.layout().clone();
        for key in 0..layout.key_count {
            let Some(frame) = self.virtual_deck.key_frame(key) else {
                continue;
            };
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [frame.width() as usize, frame.height() as usize],
                frame.as_raw(),
            );
            match self.textures.get_mut(&key) {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.textures.insert(
                        key,
                        ctx.load_texture(
                            format!("wireless-stream-deck-key-{key}"),
                            image,
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
            }
        }
    }

    fn tick_virtual(&mut self, ctx: &egui::Context) {
        match self.virtual_deck.tick(Instant::now()) {
            Ok(changed) if !changed.is_empty() => {
                self.sync_textures(ctx);
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            Ok(_) => {}
            Err(error) => self.startup_warning = Some(error.to_string()),
        }
    }

    fn handle_dropped_file(&mut self, ctx: &egui::Context) {
        if self.settings.role == Some(AppRole::Client) {
            return;
        }
        let Some(key_index) = self.selected_key else {
            return;
        };
        let files = ctx.input(|input| input.raw.dropped_files.clone());
        for file in files {
            let path = file.path().to_path_buf();
            let Some((extension, media_type)) = media_extension(&path) else {
                self.startup_warning = Some(self.t("Drop PNG, JPEG, or GIF here"));
                continue;
            };
            let bytes = match file.bytes() {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.startup_warning = Some(error);
                    continue;
                }
            };
            if let Err(error) = image::load_from_memory(&bytes) {
                self.startup_warning = Some(error.to_string());
                continue;
            }

            let hash = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let file_name = format!("{hash}.{extension}");
            let destination = self.paths.assets_dir().join(&file_name);
            self.pending_assets.insert(file_name.clone(), bytes.clone());
            self.queue_write("asset", destination, bytes, Access::Default);
            let mut changed = false;
            if let Some(key) = self
                .current_page_mut()
                .and_then(|page| page.keys.get_mut(&key_index))
            {
                key.appearance.image = Some(AssetReference {
                    sha256: hash,
                    file_name: Some(file_name),
                    media_type: Some(media_type.into()),
                });
                touch_revision(&mut key.rev);
                changed = true;
            }
            if changed {
                self.mark_config_dirty();
            }
        }
    }

    fn choose_role(&mut self, role: AppRole) {
        self.settings.role = Some(role);
        self.screen = if role == AppRole::Client {
            Screen::VirtualDeck
        } else {
            Screen::Editor
        };
        self.mark_settings_dirty();
    }

    fn refresh_tray_labels(&mut self) {
        let show = self.t("Show window");
        let save = self.t("Save");
        let quit = self.t("Quit");
        let Some(tray) = self.tray.as_mut() else {
            return;
        };
        tray.set_label("show", show);
        tray.set_label("save", save);
        tray.set_label("quit", quit);
    }

    fn set_page_from_profile(&mut self) {
        if let Some(profile) = self.current_profile() {
            self.active_page = profile.home;
        }
        self.selected_key = None;
        self.render_dirty = true;
    }

    fn show_role_wizard(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(36.0);
            ui.heading(self.t("Choose a role"));
            ui.add_space(16.0);
            for (role, description) in [
                (
                    AppRole::Host,
                    "Runs every action and owns the authoritative configuration.",
                ),
                (
                    AppRole::Client,
                    "Connects a physical or virtual deck and reports inputs.",
                ),
                (
                    AppRole::User,
                    "Edits layouts remotely without executing actions locally.",
                ),
            ] {
                ui.group(|ui| {
                    let label = match role {
                        AppRole::Host => self.t("Host"),
                        AppRole::Client => self.t("Client"),
                        AppRole::User => self.t("User"),
                    };
                    ui.heading(label);
                    ui.label(self.t(description));
                    if ui.button(format!("{} →", self.t("Continue"))).clicked() {
                        self.choose_role(role);
                    }
                });
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                ui.label(self.t("Language"));
                for locale in [Locale::English, Locale::German] {
                    if ui
                        .selectable_label(self.settings.locale == locale, locale.native_name())
                        .clicked()
                    {
                        self.settings.locale = locale;
                        self.refresh_tray_labels();
                        self.mark_settings_dirty();
                    }
                }
            });
        });
    }

    fn show_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading(self.t("Wireless Stream Deck"));
            ui.separator();
            if self.settings.role != Some(AppRole::Client)
                && ui
                    .selectable_label(self.screen == Screen::Editor, self.t("Editor"))
                    .clicked()
            {
                self.screen = Screen::Editor;
            }
            if ui
                .selectable_label(self.screen == Screen::VirtualDeck, self.t("Virtual deck"))
                .clicked()
            {
                self.screen = Screen::VirtualDeck;
            }
            if ui
                .selectable_label(self.screen == Screen::Settings, self.t("Settings"))
                .clicked()
            {
                self.screen = Screen::Settings;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(self.t("Save")).clicked() {
                    self.save_all();
                }
                ui.label(self.t("Offline workspace"));
                if !self.save_status.is_empty() {
                    ui.label(&self.save_status);
                }
            });
        });
    }

    fn show_editor(&mut self, ui: &mut egui::Ui) {
        self.ensure_selection();
        ui.columns(3, |columns| {
            self.show_navigation(&mut columns[0]);
            self.show_key_grid(&mut columns[1], true);
            self.show_inspector(&mut columns[2]);
        });
    }

    fn show_navigation(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Profiles"));
        let profiles = self
            .config
            .profiles
            .iter()
            .map(|profile| (profile.id, profile.name.clone()))
            .collect::<Vec<_>>();
        let active_name = profiles
            .iter()
            .find(|(id, _)| *id == self.config.active_profile)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| self.t("Profile"));
        egui::ComboBox::from_id_salt("profile-selector")
            .selected_text(active_name)
            .show_ui(ui, |ui| {
                for (id, name) in profiles {
                    if ui
                        .selectable_label(id == self.config.active_profile, name)
                        .clicked()
                    {
                        self.config.active_profile = id;
                        self.set_page_from_profile();
                    }
                }
            });
        ui.horizontal(|ui| {
            if ui.button(self.t("Add profile")).clicked() {
                let profile = Profile::new("Profile", DeviceId::from("local-editor"));
                self.active_page = profile.home;
                self.config.active_profile = profile.id;
                self.config.profiles.push(profile);
                self.selected_key = None;
                self.mark_config_dirty();
            }
            if self.config.profiles.len() > 1 && ui.button("−").clicked() {
                let active = self.config.active_profile;
                self.config.profiles.retain(|profile| profile.id != active);
                self.config.active_profile = self.config.profiles[0].id;
                self.set_page_from_profile();
                self.mark_config_dirty();
            }
        });

        if let Some(profile) = self.current_profile_mut() {
            let changed = ui.text_edit_singleline(&mut profile.name).changed();
            if changed {
                touch_revision(&mut profile.rev);
                self.mark_config_dirty();
            }
        }

        ui.add_space(18.0);
        ui.heading(self.t("Pages"));
        let pages = self
            .current_profile()
            .map(|profile| {
                profile
                    .pages
                    .iter()
                    .map(|page| (page.id, page.name.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let page_name = pages
            .iter()
            .find(|(id, _)| *id == self.active_page)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| self.t("Page"));
        egui::ComboBox::from_id_salt("page-selector")
            .selected_text(page_name)
            .show_ui(ui, |ui| {
                for (id, name) in pages {
                    if ui.selectable_label(id == self.active_page, name).clicked() {
                        self.active_page = id;
                        self.selected_key = None;
                        self.render_dirty = true;
                    }
                }
            });
        ui.horizontal(|ui| {
            if ui.button(self.t("Add page")).clicked() {
                let page_id = {
                    let page = Page::new("Page", DeviceId::from("local-editor"));
                    let page_id = page.id;
                    if let Some(profile) = self.current_profile_mut() {
                        profile.pages.push(page);
                        touch_revision(&mut profile.rev);
                    }
                    page_id
                };
                self.active_page = page_id;
                self.selected_key = None;
                self.mark_config_dirty();
            }
            let can_remove = self
                .current_profile()
                .is_some_and(|profile| profile.pages.len() > 1);
            if can_remove && ui.button("−").clicked() {
                let active = self.active_page;
                let mut next_page = None;
                if let Some(profile) = self.current_profile_mut() {
                    profile.pages.retain(|page| page.id != active);
                    if profile.home == active {
                        profile.home = profile.pages[0].id;
                    }
                    next_page = Some(profile.home);
                    touch_revision(&mut profile.rev);
                }
                if let Some(next_page) = next_page {
                    self.active_page = next_page;
                }
                self.selected_key = None;
                self.mark_config_dirty();
            }
        });

        if let Some(page) = self.current_page_mut() {
            let changed = ui.text_edit_singleline(&mut page.name).changed();
            if changed {
                touch_revision(&mut page.rev);
                self.mark_config_dirty();
            }
        }
    }

    fn show_key_grid(&mut self, ui: &mut egui::Ui, editable: bool) {
        let layout = self.virtual_deck.layout().clone();
        ui.heading(format!(
            "{} – {}",
            self.t("Page"),
            self.current_page().map_or("", |page| page.name.as_str())
        ));
        ui.label(self.t("Drag keys to reorder them"));
        let mut target = None;
        for row in 0..layout.rows {
            ui.horizontal(|ui| {
                for column in 0..layout.columns {
                    let key = row * layout.columns + column;
                    let texture = self.textures.get(&key).cloned();
                    let sense = if editable {
                        egui::Sense::click_and_drag()
                    } else {
                        egui::Sense::click()
                    };
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(82.0, 82.0), sense);
                    ui.painter().rect_filled(
                        rect,
                        8.0,
                        if self.selected_key == Some(key) {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().widgets.inactive.bg_fill
                        },
                    );
                    if let Some(texture) = texture {
                        ui.painter().image(
                            texture.id(),
                            rect.shrink(4.0),
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            key + 1,
                            egui::FontId::proportional(18.0),
                            ui.visuals().text_color(),
                        );
                    }
                    if self.selected_key == Some(key) {
                        ui.painter().rect_stroke(
                            rect,
                            8.0,
                            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
                            egui::StrokeKind::Inside,
                        );
                    }

                    if response.clicked() {
                        if editable {
                            self.selected_key = Some(key);
                        } else {
                            self.push_virtual_event(DeckEvent::KeyDown(key));
                            self.push_virtual_event(DeckEvent::KeyUp(key));
                        }
                    }
                    if editable && response.drag_started() {
                        ui.memory_mut(|memory| {
                            memory.data.insert_temp(egui::Id::new(DRAG_KEY), key)
                        });
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    if editable && response.dragged() {
                        ui.ctx().request_repaint();
                    }
                    if editable
                        && response.hovered()
                        && ui.input(|input| input.pointer.any_released())
                    {
                        let source = ui.memory_mut(|memory| {
                            memory.data.remove_temp::<u8>(egui::Id::new(DRAG_KEY))
                        });
                        if let Some(source) = source {
                            target = Some((source, key));
                        }
                    }
                }
            });
        }
        if editable && let Some((source, target)) = target {
            self.reorder_keys(source, target);
        }
    }

    fn reorder_keys(&mut self, source: u8, target: u8) {
        if source == target {
            return;
        }
        let Some(page) = self.current_page_mut() else {
            return;
        };
        let source_key = page.keys.remove(&source);
        let target_key = page.keys.remove(&target);
        if let Some(source_key) = source_key {
            page.keys.insert(target, source_key);
        }
        if let Some(target_key) = target_key {
            page.keys.insert(source, target_key);
        }
        touch_revision(&mut page.rev);
        self.selected_key = Some(target);
        self.mark_config_dirty();
    }

    fn show_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(key_index) = self.selected_key else {
            ui.heading(self.t("Key"));
            ui.label(self.t("No key selected"));
            return;
        };
        ui.heading(format!("{} {}", self.t("Key"), key_index + 1));
        let is_present = self
            .current_page()
            .is_some_and(|page| page.keys.contains_key(&key_index));
        if !is_present {
            if ui.button(self.t("Action")).clicked() {
                if let Some(page) = self.current_page_mut() {
                    page.keys.insert(
                        key_index,
                        Key {
                            rev: Rev::new(
                                1,
                                OffsetDateTime::now_utc(),
                                DeviceId::from("local-editor"),
                            ),
                            ..Key::default()
                        },
                    );
                    touch_revision(&mut page.rev);
                }
                self.mark_config_dirty();
            }
            return;
        }

        ui.heading(self.t("Appearance"));
        let locale = self.settings.locale;
        let none_label = self.t("None");
        let drop_label = self.t("Drop PNG, JPEG, or GIF here");
        let action_label = self.t("Action");
        let icon_names = fastframe_icons::lucide::ALL
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>();
        let mut changed = false;
        {
            let Some(key) = self
                .current_page_mut()
                .and_then(|page| page.keys.get_mut(&key_index))
            else {
                return;
            };
            changed |= ui.text_edit_singleline(&mut key.appearance.title).changed();
            changed |= ui
                .add(
                    egui::DragValue::new(&mut key.appearance.title_size)
                        .range(8..=32)
                        .suffix(" px"),
                )
                .changed();
            ui.horizontal(|ui| {
                for (position, label) in [
                    (TextPosition::Top, "↑"),
                    (TextPosition::Center, "•"),
                    (TextPosition::Bottom, "↓"),
                ] {
                    if ui
                        .selectable_label(key.appearance.title_position == position, label)
                        .clicked()
                    {
                        key.appearance.title_position = position;
                        changed = true;
                    }
                }
            });

            let selected_icon = key
                .appearance
                .icon
                .clone()
                .unwrap_or_else(|| none_label.clone());
            egui::ComboBox::from_id_salt("key-icon")
                .selected_text(selected_icon)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(key.appearance.icon.is_none(), &none_label)
                        .clicked()
                    {
                        key.appearance.icon = None;
                        changed = true;
                    }
                    for icon in icon_names {
                        if ui
                            .selectable_label(key.appearance.icon.as_deref() == Some(icon), icon)
                            .clicked()
                        {
                            key.appearance.icon = Some(icon.into());
                            changed = true;
                        }
                    }
                });

            ui.label(drop_label);
            ui.add_space(10.0);
            ui.separator();
            ui.heading(action_label);
            changed |= edit_action(ui, &mut key.action, locale);
            if changed {
                touch_revision(&mut key.rev);
            }
        }
        if changed {
            self.mark_config_dirty();
        }
    }

    fn show_virtual_deck(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Virtual deck"));
        if let Some(startup_warning) = self.startup_warning.as_deref() {
            ui.colored_label(egui::Color32::YELLOW, startup_warning);
        }
        self.show_key_grid(ui, false);
        ui.add_space(8.0);
        let layout = self.virtual_deck.layout().clone();
        if layout.dial_count > 0 {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    for dial in 0..layout.dial_count {
                        if ui.button(format!("− {}", dial + 1)).clicked() {
                            self.push_virtual_event(DeckEvent::DialRotate { dial, delta: -1 });
                        }
                        if ui.button(format!("+ {}", dial + 1)).clicked() {
                            self.push_virtual_event(DeckEvent::DialRotate { dial, delta: 1 });
                        }
                    }
                });
            });
        }
        if let Some(size) = self.virtual_deck.touchstrip_size() {
            let strip = ui.allocate_response(
                egui::vec2(ui.available_width().min(520.0), 72.0),
                egui::Sense::click(),
            );
            ui.painter()
                .rect_filled(strip.rect, 6.0, ui.visuals().widgets.inactive.bg_fill);
            ui.painter().text(
                strip.rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{}x{}", size.0, size.1),
                egui::FontId::monospace(13.0),
                ui.visuals().text_color(),
            );
            if let Some(position) = strip.interact_pointer_pos() {
                let x =
                    ((position.x - strip.rect.left()) / strip.rect.width() * size.0 as f32) as u16;
                let y =
                    ((position.y - strip.rect.top()) / strip.rect.height() * size.1 as f32) as u16;
                if strip.clicked() {
                    self.push_virtual_event(DeckEvent::TouchPress(wsd_deck::TouchCoordinates {
                        x,
                        y,
                    }));
                }
            }
        }

        ui.separator();
        for event in self.event_log.iter().rev().take(12) {
            ui.monospace(event);
        }
    }

    fn push_virtual_event(&mut self, event: DeckEvent) {
        match self.virtual_deck.push_event(event) {
            Ok(()) => {
                self.event_log.push_back(format!("{event:?}"));
                while self.event_log.len() > MAX_EVENTS {
                    self.event_log.pop_front();
                }
            }
            Err(error) => self.startup_warning = Some(error.to_string()),
        }
    }

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.t("Settings"));
        ui.horizontal(|ui| {
            ui.label(self.t("Role"));
            for role in [AppRole::Host, AppRole::Client, AppRole::User] {
                let label = match role {
                    AppRole::Host => self.t("Host"),
                    AppRole::Client => self.t("Client"),
                    AppRole::User => self.t("User"),
                };
                if ui
                    .selectable_label(self.settings.role == Some(role), label)
                    .clicked()
                {
                    self.settings.role = Some(role);
                    self.mark_settings_dirty();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Language"));
            for locale in [Locale::English, Locale::German] {
                if ui
                    .selectable_label(self.settings.locale == locale, locale.native_name())
                    .clicked()
                {
                    self.settings.locale = locale;
                    self.refresh_tray_labels();
                    self.mark_settings_dirty();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Theme"));
            for (choice, label) in [
                (ThemePreference::System, self.t("System")),
                (ThemePreference::Light, self.t("Light")),
                (ThemePreference::Dark, self.t("Dark")),
            ] {
                if ui
                    .selectable_label(self.settings.theme == choice, label)
                    .clicked()
                {
                    self.settings.theme = choice;
                    self.mark_settings_dirty();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(self.t("Deck model"));
            for model in [
                DeckModel::Original,
                DeckModel::Mk2,
                DeckModel::Mini,
                DeckModel::Xl,
                DeckModel::Neo,
                DeckModel::Plus,
            ] {
                let selected = self.settings.virtual_model == model;
                if ui
                    .selectable_label(selected, format!("{model:?}"))
                    .clicked()
                {
                    self.settings.virtual_model = model;
                    self.render_dirty = true;
                    self.mark_settings_dirty();
                }
            }
        });
        ui.separator();
        ui.label(format!("{}: {}", self.t("Page"), self.paths.mode));
        ui.label(format!("config: {}", self.config_store.path().display()));
        ui.label(format!(
            "settings: {}",
            self.paths.settings_file().display()
        ));
    }
}

impl eframe::App for WirelessStreamDeckApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_background(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        crate::theme::apply(ui.ctx(), self.settings.theme, self.system_dark);
        self.handle_dropped_file(ui.ctx());
        self.refresh_virtual(ui.ctx());
        self.tick_virtual(ui.ctx());

        egui::Panel::top("global-header").show(ui, |ui| {
            if self.settings.role.is_some() {
                self.show_header(ui);
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.settings.role.is_none() {
                self.show_role_wizard(ui);
                return;
            }
            match self.screen {
                Screen::Editor => self.show_editor(ui),
                Screen::VirtualDeck => self.show_virtual_deck(ui),
                Screen::Settings => self.show_settings(ui),
            }
        });
    }

    fn on_exit(&mut self) {
        self.flush();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Editor,
    VirtualDeck,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKind {
    None,
    Hotkey,
    Launch,
    Url,
    TypeText,
    Media,
    Multi,
    Shell,
    Http,
}

fn action_kind(action: &Action) -> ActionKind {
    match action {
        Action::None => ActionKind::None,
        Action::Hotkey { .. } => ActionKind::Hotkey,
        Action::Launch { .. } => ActionKind::Launch,
        Action::Url { .. } => ActionKind::Url,
        Action::TypeText { .. } => ActionKind::TypeText,
        Action::Media { .. } => ActionKind::Media,
        Action::Multi { .. } => ActionKind::Multi,
        Action::Shell { .. } => ActionKind::Shell,
        Action::Http { .. } => ActionKind::Http,
        _ => ActionKind::None,
    }
}

fn default_action(kind: ActionKind) -> Action {
    match kind {
        ActionKind::None => Action::None,
        ActionKind::Hotkey => Action::Hotkey {
            keys: Vec::new(),
            hold: false,
        },
        ActionKind::Launch => Action::Launch {
            path: String::new(),
            arguments: Vec::new(),
            working_directory: None,
        },
        ActionKind::Url => Action::Url {
            url: String::new(),
            browser: None,
        },
        ActionKind::TypeText => Action::TypeText {
            text: String::new(),
            character_delay_ms: 0,
            press_enter: false,
        },
        ActionKind::Media => Action::Media {
            command: MediaCommand::PlayPause,
        },
        ActionKind::Multi => Action::Multi {
            steps: vec![ActionStep::default()],
        },
        ActionKind::Shell => Action::Shell {
            command: String::new(),
            shell: Shell::default(),
        },
        ActionKind::Http => Action::Http {
            url: String::new(),
            method: HttpMethod::Get,
            headers: BTreeMap::new(),
            body: String::new(),
        },
    }
}

fn edit_action(ui: &mut egui::Ui, action: &mut Action, locale: Locale) -> bool {
    let translate = |source: &'static str| text(locale, source);
    let mut changed = false;
    let mut kind = action_kind(action);
    egui::ComboBox::from_id_salt("action-kind")
        .selected_text(match kind {
            ActionKind::None => translate("None"),
            ActionKind::Hotkey => translate("Hotkey"),
            ActionKind::Launch => translate("Program"),
            ActionKind::Url => translate("URL"),
            ActionKind::TypeText => translate("Text"),
            ActionKind::Media => translate("Media"),
            ActionKind::Multi => "Multi".into(),
            ActionKind::Shell => translate("Shell"),
            ActionKind::Http => translate("HTTP"),
        })
        .show_ui(ui, |ui| {
            for choice in [
                ActionKind::None,
                ActionKind::Hotkey,
                ActionKind::Launch,
                ActionKind::Url,
                ActionKind::TypeText,
                ActionKind::Media,
                ActionKind::Multi,
                ActionKind::Shell,
                ActionKind::Http,
            ] {
                let label = match choice {
                    ActionKind::None => "None",
                    ActionKind::Hotkey => "Hotkey",
                    ActionKind::Launch => "Program",
                    ActionKind::Url => "URL",
                    ActionKind::TypeText => "Text",
                    ActionKind::Media => "Media",
                    ActionKind::Multi => "Multi",
                    ActionKind::Shell => "Shell",
                    ActionKind::Http => "HTTP",
                };
                if ui
                    .selectable_label(kind == choice, translate(label))
                    .clicked()
                {
                    kind = choice;
                    changed = true;
                }
            }
        });
    if changed {
        *action = default_action(kind);
    }

    match action {
        Action::Hotkey { keys, hold } => {
            let mut value = keys.join("+");
            changed |= ui
                .text_edit_singleline(&mut value)
                .on_hover_text(translate("Hotkey"))
                .changed();
            if changed {
                *keys = value
                    .split('+')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            changed |= ui.checkbox(hold, "Hold").changed();
        }
        Action::Launch {
            path,
            arguments,
            working_directory,
        } => {
            ui.label(translate("Path"));
            changed |= ui.text_edit_singleline(path).changed();
            let mut args = arguments.join(" ");
            if ui.text_edit_singleline(&mut args).changed() {
                *arguments = args.split_whitespace().map(str::to_owned).collect();
                changed = true;
            }
            let mut directory = working_directory.clone().unwrap_or_default();
            if ui.text_edit_singleline(&mut directory).changed() {
                *working_directory = (!directory.is_empty()).then_some(directory);
                changed = true;
            }
        }
        Action::Url { url, .. } => changed |= ui.text_edit_singleline(url).changed(),
        Action::TypeText {
            text,
            character_delay_ms,
            press_enter,
        } => {
            changed |= ui.text_edit_multiline(text).changed();
            changed |= ui
                .add(egui::DragValue::new(character_delay_ms).suffix(" ms"))
                .changed();
            changed |= ui.checkbox(press_enter, "Enter").changed();
        }
        Action::Media { command } => {
            changed |= egui::ComboBox::from_id_salt("media-command")
                .selected_text(format!("{command:?}"))
                .show_ui(ui, |ui| {
                    [
                        MediaCommand::PlayPause,
                        MediaCommand::Next,
                        MediaCommand::Previous,
                        MediaCommand::Stop,
                        MediaCommand::VolumeUp,
                        MediaCommand::VolumeDown,
                        MediaCommand::Mute,
                    ]
                    .into_iter()
                    .any(|candidate| {
                        ui.selectable_value(command, candidate, format!("{candidate:?}"))
                            .clicked()
                    })
                })
                .inner
                .unwrap_or(false);
        }
        Action::Multi { steps } => {
            if ui.button("+ Multi").clicked() {
                steps.push(ActionStep::default());
                changed = true;
            }
            if steps.len() > 1 && ui.button("− Multi").clicked() {
                steps.pop();
                changed = true;
            }
            ui.label(format!("{} {}", steps.len(), translate("Action")));
        }
        Action::Shell { command, .. } => {
            ui.label(translate("Command"));
            changed |= ui.text_edit_singleline(command).changed();
        }
        Action::Http {
            url, method, body, ..
        } => {
            changed |= ui.text_edit_singleline(url).changed();
            egui::ComboBox::from_id_salt("http-method")
                .selected_text(format!("{method:?}"))
                .show_ui(ui, |ui| {
                    for candidate in [
                        HttpMethod::Get,
                        HttpMethod::Post,
                        HttpMethod::Put,
                        HttpMethod::Patch,
                        HttpMethod::Delete,
                    ] {
                        if ui
                            .selectable_value(method, candidate, format!("{candidate:?}"))
                            .clicked()
                        {
                            changed = true;
                        }
                    }
                });
            changed |= ui.text_edit_multiline(body).changed();
        }
        _ => {}
    }
    changed
}

fn touch_revision(revision: &mut Rev) {
    revision.rev = revision.rev.saturating_add(1);
    revision.updated_at = OffsetDateTime::now_utc();
    revision.updated_by = DeviceId::from("local-editor");
}

#[cfg(test)]
mod tests {
    use fastframe_dirs::Dirs;

    use super::*;

    fn editor(temp: &tempfile::TempDir) -> WirelessStreamDeckApp {
        let (signal_sender, signals) = std::sync::mpsc::channel();
        drop(signal_sender);
        WirelessStreamDeckApp::new(AppStartup {
            paths: AppPaths::for_test(Dirs::inside(temp.path())),
            settings: AppSettings {
                role: Some(AppRole::Host),
                ..AppSettings::default()
            },
            startup_warning: None,
            tray: None,
            signals,
            repaint: Arc::new(Mutex::new(None)),
            system_dark: true,
        })
        .unwrap()
    }

    #[test]
    fn editor_changes_render_on_the_virtual_deck_and_persist() {
        let temp = tempfile::tempdir().unwrap();
        let mut app = editor(&temp);
        app.current_profile_mut().unwrap().name = "Local offline".into();
        let page = app.current_page_mut().unwrap();
        page.keys.insert(
            0,
            Key {
                appearance: wsd_core::KeyAppearance {
                    title: "Scene 1".into(),
                    icon: Some("play".into()),
                    ..Default::default()
                },
                rev: Rev::new(1, OffsetDateTime::now_utc(), DeviceId::from("local-editor")),
                ..Key::default()
            },
        );
        app.settings.locale = Locale::German;
        app.mark_config_dirty();
        app.mark_settings_dirty();
        app.refresh_virtual(&egui::Context::default());
        assert!(app.virtual_deck.key_frame(0).is_some());

        app.queue_config_save();
        app.queue_settings_save();
        assert!(app.file_writer.flush(Duration::from_secs(5)));

        let config = app.config_store.load().unwrap();
        assert_eq!(config.active_profile().unwrap().name, "Local offline");
        assert_eq!(
            config.active_profile().unwrap().pages[0].keys[&0]
                .appearance
                .title,
            "Scene 1"
        );
        let settings = app.paths.load_settings().unwrap().unwrap();
        assert_eq!(settings.locale, Locale::German);
    }
}
