//! Screenshot capture of the real GUI for design reviews.
//!
//! Run with `cargo test -p wsd-app ui_capture -- --ignored --nocapture`.
//! `WSD_CAPTURE_DIR` selects the output folder (default `target/ui-captures`).

use std::path::PathBuf;
use std::time::Instant;

use egui_kittest::Harness;
use fastframe_dirs::Dirs;
use wsd_core::KeyState;

use super::*;

const SIZES: [(&str, f32, f32); 2] = [("1440", 1440.0, 900.0), ("1180", 1180.0, 760.0)];

struct Scenario {
    name: &'static str,
    role: Option<AppRole>,
    setup: fn(&mut WirelessStreamDeckApp),
}

fn rev() -> Rev {
    Rev::new(1, OffsetDateTime::now_utc(), DeviceId::from("local-editor"))
}

fn key(title: &str, icon: &str, background: [u8; 3], action: Action) -> Key {
    Key {
        action,
        appearance: KeyAppearance {
            title: title.into(),
            icon: Some(icon.into()),
            background: wsd_core::Color {
                r: background[0],
                g: background[1],
                b: background[2],
                a: 255,
            },
            title_position: TextPosition::Bottom,
            title_size: 13,
            ..KeyAppearance::default()
        },
        states: Vec::new(),
        rev: rev(),
    }
}

fn operation(name: &str) -> IntegrationOperation {
    IntegrationOperation {
        name: name.into(),
        parameters: BTreeMap::new(),
    }
}

pub(super) fn populate_sample(app: &mut WirelessStreamDeckApp) {
    let profile = app.current_profile_mut().unwrap();
    profile.name = "Streaming".into();
    let scenes = Page::new("Scenes", DeviceId::from("local-editor"));
    let audio = Page::new("Audio", DeviceId::from("local-editor"));
    let scenes_id = scenes.id;
    profile.pages[0].name = "Live".into();
    profile.pages.push(scenes);
    profile.pages.push(audio);
    let page = &mut profile.pages[0];
    page.keys.insert(
        0,
        key(
            "Go live",
            "monitor",
            [178, 34, 52],
            Action::Obs {
                operation: operation("start_stream"),
            },
        ),
    );
    page.keys.insert(
        1,
        key(
            "Camera",
            "eye",
            [33, 54, 92],
            Action::Obs {
                operation: IntegrationOperation {
                    name: "set_scene".into(),
                    parameters: BTreeMap::from([(
                        "scene".into(),
                        serde_json::Value::String("Camera".into()),
                    )]),
                },
            },
        ),
    );
    let mut mute = key("Mic", "mic", [22, 101, 72], Action::Toggle);
    mute.states = vec![
        KeyState {
            name: "Live".into(),
            action: Action::Discord {
                operation: operation("toggle_mute"),
            },
            appearance: mute.appearance.clone(),
        },
        KeyState {
            name: "Muted".into(),
            action: Action::Discord {
                operation: operation("toggle_mute"),
            },
            appearance: KeyAppearance {
                title: "Muted".into(),
                icon: Some("volume-x".into()),
                background: wsd_core::Color {
                    r: 120,
                    g: 28,
                    b: 40,
                    a: 255,
                },
                ..mute.appearance.clone()
            },
        },
    ];
    page.keys.insert(2, mute);
    page.keys.insert(
        3,
        key(
            "Marker",
            "pin",
            [88, 52, 150],
            Action::Twitch {
                operation: operation("marker"),
            },
        ),
    );
    page.keys.insert(
        4,
        key(
            "BRB",
            "pause",
            [40, 48, 64],
            Action::Multi {
                steps: vec![
                    ActionStep {
                        action: Action::Obs {
                            operation: operation("set_scene"),
                        },
                        delay_after_ms: 250,
                    },
                    ActionStep {
                        action: Action::Discord {
                            operation: operation("toggle_mute"),
                        },
                        delay_after_ms: 0,
                    },
                ],
            },
        ),
    );
    let mut timer = key(
        "Break",
        "clock",
        [36, 44, 60],
        Action::Display {
            command: DisplayCommand::StartTimer { seconds: 300 },
        },
    );
    timer.appearance.live_status = Some("timer".into());
    timer.appearance.title_position = TextPosition::Top;
    page.keys.insert(5, timer);
    let mut clock = key("", "clock", [24, 30, 42], Action::None);
    clock.appearance.live_status = Some("clock".into());
    page.keys.insert(6, clock);
    page.keys.insert(
        7,
        key(
            "Play/Pause",
            "play",
            [24, 112, 64],
            Action::Media {
                command: MediaCommand::PlayPause,
            },
        ),
    );
    page.keys.insert(
        9,
        key(
            "Scenes",
            "chevron-right",
            [33, 54, 92],
            Action::OpenPage { page: scenes_id },
        ),
    );
    page.keys.insert(
        14,
        key(
            "Lock PC",
            "lock",
            [40, 48, 64],
            Action::System {
                command: SystemCommand::Lock,
            },
        ),
    );
    app.network_status = "Connected".into();
    app.link = Link::Connected;
    app.integration_status
        .insert(IntegrationProvider::Obs, "connected (OBS 31.0)".into());
    app.integration_status.insert(
        IntegrationProvider::Spotify,
        "error: token expired — reconnect".into(),
    );
    app.integration_status
        .insert(IntegrationProvider::Discord, "Connecting".into());
    app.network_peers
        .insert("c2a5f0de9b7748e1a0f2".into(), Role::Client);
    app.network_peers
        .insert("9d01e4b2a7c34f60b8aa".into(), Role::User);
    let host = DeviceId::from("local-editor");
    let now = OffsetDateTime::now_utc();
    app.config
        .acl
        .admins
        .push(DeviceId::from("9d01e4b2a7c34f60b8aa"));
    app.config
        .acl
        .blocked
        .push(DeviceId::from("e7f3a90c11d24b55a6c3"));
    app.config.acl.entries.push(AclEntry {
        device: DeviceId::from("c2a5f0de9b7748e1a0f2"),
        scope: "shell".into(),
        grant: AclGrant::Timed,
        expires_at: Some(now + time::Duration::minutes(25)),
        granted_by: host.clone(),
        ..AclEntry::default()
    });
    app.config.acl.entries.push(AclEntry {
        device: DeviceId::from("9d01e4b2a7c34f60b8aa"),
        scope: "media".into(),
        grant: AclGrant::Permanent,
        granted_by: host,
        ..AclEntry::default()
    });
    app.pending_peers.insert(
        "77be19aa0c4d4b9f8e21".into(),
        PendingPeer {
            role: Role::User,
            device_name: "Studio-Laptop".into(),
            deck_models: vec![DeckModel::Mk2],
            app_version: env!("CARGO_PKG_VERSION").into(),
        },
    );
    app.pending_permissions.insert(
        "req-1".into(),
        PendingPermission {
            requester: "c2a5f0de9b7748e1a0f2".into(),
            scopes: vec!["shell".into()],
            description: "Run shell command: obs-restart.ps1".into(),
            received_at: Instant::now(),
            deferred: None,
        },
    );
    app.pairing_code = Some("482913".into());
    app.pairing_expires_at = (now + time::Duration::seconds(412))
        .format(&time::format_description::well_known::Rfc3339)
        .ok();
    let unix = now.unix_timestamp();
    for (ago, event) in [
        (1_800, "accepted Client device c2a5f0de9b7748e1a0f2"),
        (1_500, "accepted User device 9d01e4b2a7c34f60b8aa"),
        (900, "blocked device e7f3a90c11d24b55a6c3"),
        (
            600,
            "rejected invalid config patch from 9d01e4b2a7c34f60b8aa: stale revision",
        ),
        (240, "permission granted to c2a5f0de9b7748e1a0f2 for shell"),
        (60, "permission requested by c2a5f0de9b7748e1a0f2: shell"),
    ] {
        app.audit_log.push_back(format!("{} | {event}", unix - ago));
    }
    app.notify(Tone::Neutral, "Scene \u{2192} OBS \u{b7} switch to Camera");
    app.notify(Tone::Warning, "Spotify: token expired \u{2014} reconnect");
    app.notify(Tone::Connected, "Go live \u{2192} OBS \u{b7} start stream");
    app.render_dirty = true;
}

fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "onboarding",
            role: None,
            setup: |_| {},
        },
        Scenario {
            name: "editor-empty",
            role: Some(AppRole::Host),
            setup: |app| {
                app.selected_key = None;
            },
        },
        Scenario {
            name: "editor",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.selected_key = Some(2);
            },
        },
        Scenario {
            name: "editor-plus",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.settings.virtual_model = DeckModel::Plus;
                app.selected_key = Some(0);
                app.selected_control = Some(editor::PlusControl::Dial(0));
            },
        },
        Scenario {
            name: "editor-dirty",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.selected_key = Some(2);
                app.mark_config_dirty();
                // Keep the autosave debounce from settling while frames render.
                app.config_dirty_at = Some(Instant::now() + std::time::Duration::from_secs(3600));
            },
        },
        Scenario {
            name: "editor-delete",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.selected_key = Some(4);
                app.pending_delete = Some(editor::DeleteTarget::Key(4));
            },
        },
        Scenario {
            name: "virtual-deck",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::VirtualDeck;
            },
        },
        Scenario {
            name: "settings",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
            },
        },
        Scenario {
            name: "settings-network",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.settings_category = admin::SettingsCategory::Network;
            },
        },
        Scenario {
            name: "settings-updates",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.settings_category = admin::SettingsCategory::Updates;
                app.fail_update("Download failed: connection reset".into());
            },
        },
        Scenario {
            name: "settings-updates-downloading",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.settings_category = admin::SettingsCategory::Updates;
                app.update_downloading = true;
                app.update_status = format!("{}: 4.2/11.8 MB", app.t("Downloading update"));
            },
        },
        Scenario {
            name: "settings-autostart",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.settings_category = admin::SettingsCategory::Autostart;
            },
        },
        Scenario {
            name: "settings-diagnostics",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.settings_category = admin::SettingsCategory::Diagnostics;
            },
        },
        Scenario {
            name: "settings-role-confirm",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
                app.admin.pending_role = Some(AppRole::Client);
            },
        },
    ]
    .into_iter()
    .chain(extra_scenarios())
    .collect()
}

fn build(
    role: Option<AppRole>,
    theme: ThemePreference,
    temp: &tempfile::TempDir,
) -> WirelessStreamDeckApp {
    let (signal_sender, signals) = std::sync::mpsc::channel();
    drop(signal_sender);
    WirelessStreamDeckApp::new(AppStartup {
        paths: AppPaths::for_test(Dirs::inside(temp.path())),
        settings: AppSettings {
            role,
            theme,
            automatic_updates: false,
            ..AppSettings::default()
        },
        startup_warning: None,
        tray: None,
        signals,
        repaint: Arc::new(Mutex::new(None)),
        system_dark: true,
        update_receipt: None,
        initial_package: None,
    })
    .unwrap()
}

fn output_dir() -> PathBuf {
    std::env::var_os("WSD_CAPTURE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-captures"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "renders the GUI with wgpu; run manually for design reviews"]
fn ui_capture() {
    let out = output_dir();
    std::fs::create_dir_all(&out).unwrap();
    let filter = std::env::var("WSD_CAPTURE_ONLY").ok();
    for scenario in scenarios() {
        if filter
            .as_deref()
            .is_some_and(|only| !scenario.name.contains(only))
        {
            continue;
        }
        for (theme_name, theme) in [
            ("dark", ThemePreference::Dark),
            ("light", ThemePreference::Light),
        ] {
            for (size_name, width, height) in SIZES {
                let role = scenario.role;
                let setup = scenario.setup;
                let path = out.join(format!("{}-{theme_name}-{size_name}.png", scenario.name));
                std::thread::spawn(move || {
                    let temp = tempfile::tempdir().unwrap();
                    let mut app = build(role, theme, &temp);
                    setup(&mut app);
                    let mut harness = Harness::builder()
                        .with_size(egui::vec2(width, height))
                        .with_max_steps(12)
                        .allow_missing_glyphs()
                        .with_accessibility_check(strict_accessibility())
                        .wgpu()
                        .build_eframe(|creation| {
                            crate::theme::install_fonts(&creation.egui_ctx);
                            app
                        });
                    harness.run_steps(6);
                    let image = harness.render().unwrap();
                    image.save(&path).unwrap();
                    println!("captured {}", path.display());
                })
                .join()
                .unwrap();
            }
        }
    }
}

fn extra_scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "client",
            role: Some(AppRole::Client),
            setup: |app| {
                app.pairing_code_input = "482913".into();
            },
        },
        Scenario {
            name: "client-connections",
            role: Some(AppRole::Client),
            setup: |app| {
                app.pairing_code_input = "4829".into();
                app.screen = Screen::Connections;
            },
        },
        Scenario {
            name: "connections",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Connections;
            },
        },
        Scenario {
            name: "integrations",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                // Keep the sample statuses; a live worker reports "not connected".
                app.integration_worker = None;
                app.screen = Screen::Integrations;
            },
        },
        Scenario {
            name: "plugins",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                install_sample_plugin(app);
                app.screen = Screen::Plugins;
            },
        },
        Scenario {
            name: "plugins-empty",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Plugins;
            },
        },
        Scenario {
            name: "plugins-broken",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                install_sample_plugin(app);
                let broken = app.paths.plugins_dir().join("broken");
                std::fs::create_dir_all(&broken).unwrap();
                std::fs::write(broken.join("plugin.toml"), "id = \"broken\"\n").unwrap();
                app.restart_plugin_worker();
                app.screen = Screen::Plugins;
            },
        },
        Scenario {
            name: "connections-block",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Connections;
                app.admin.pending_block = Some("c2a5f0de9b7748e1a0f2".into());
            },
        },
        Scenario {
            name: "connections-failed",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.link = Link::Failed;
                app.network_status = "error: room service unreachable".into();
                app.screen = Screen::Connections;
            },
        },
        Scenario {
            name: "permissions-permanent",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Permissions;
                app.admin.pending_permanent = Some("req-1".into());
            },
        },
        Scenario {
            name: "permissions",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Permissions;
                app.show_activity = true;
            },
        },
        Scenario {
            name: "user",
            role: Some(AppRole::User),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Settings;
            },
        },
    ]
}

fn install_sample_plugin(app: &mut WirelessStreamDeckApp) {
    let sample = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/sample");
    let package_dir = tempfile::tempdir().unwrap();
    let package = package_dir.path().join("sample-0.1.0.wsd");
    wsd_plugin_format::package_directory(&sample, &package, None).unwrap();
    PluginManager::install_package(&package, &app.paths.plugins_dir()).unwrap();
    app.restart_plugin_worker();
}

fn strict_accessibility() -> bool {
    std::env::var_os("WSD_CAPTURE_A11Y").is_some()
}
