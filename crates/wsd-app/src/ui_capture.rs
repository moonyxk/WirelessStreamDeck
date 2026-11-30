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
    app.network_peers
        .insert("c2a5f0de9b7748e1a0f2".into(), Role::Client);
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
    app.pairing_code = Some("482 913".into());
    app.pairing_expires_at = Some("10:14".into());
    for line in [
        "2026-11-30T09:58:12Z approved device c2a5f0de (client)",
        "2026-11-30T10:01:40Z permission shell granted once to c2a5f0de",
        "2026-11-30T10:02:03Z revoked shell for c2a5f0de",
    ] {
        app.audit_log.push_back(line.into());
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
                app.screen = Screen::Integrations;
            },
        },
        Scenario {
            name: "plugins",
            role: Some(AppRole::Host),
            setup: |app| {
                populate_sample(app);
                app.screen = Screen::Plugins;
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

fn strict_accessibility() -> bool {
    std::env::var_os("WSD_CAPTURE_A11Y").is_some()
}
