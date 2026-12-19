//! End-to-end tests against a mock Starling world.

use aegis_menu::config::{Config, BUILDER_CREATIVE, PERFORMANCE_DEBUG, SURVIVAL_QOL};
use aegis_menu::gate::{Profile, ServerContext, ServerProfileGate};
use aegis_menu::hooks::{FrameBudget, MemorySaf, SafBridge};
use aegis_menu::module::*;
use aegis_menu::registry::ModuleRegistry;
use aegis_menu::{register_all, AegisRuntime};
use aegis_menu::ui::{ClickGui, InputEvent, UiMode};
use std::collections::HashMap;

#[derive(Default)]
struct MockWorld {
    gamma: f64,
    player: Vec3,
    camera: Vec3,
    look: Vec3,
    axis: Vec3,
    waypoints: Vec<Vec3>,
    hardness: Option<f64>,
    tools: HashMap<u8, f64>,
    slot: u8,
    sp: bool,
    permits: Option<bool>,
    gamma_writes: Vec<f64>,
    camera_history: Vec<Vec3>,
}

impl MockWorld {
    fn sp_world() -> Self {
        Self { look: [0.0, 0.0, 1.0], gamma: 1.0, sp: true, permits: None, ..Default::default() }
    }
    fn online_world() -> Self {
        Self { gamma: 1.0, sp: false, permits: None, ..Default::default() }
    }
}

impl WorldView for MockWorld {
    fn gamma(&self) -> f64 { self.gamma }
    fn set_gamma(&mut self, g: f64) { self.gamma = g; self.gamma_writes.push(g); }
    fn player_pos(&self) -> Vec3 { self.player }
    fn look_dir(&self) -> Vec3 { self.look }
    fn move_axis(&self) -> Vec3 { self.axis }
    fn camera_pos(&self) -> Vec3 { self.camera }
    fn set_camera(&mut self, p: Vec3, _l: Vec3) { self.camera = p; self.camera_history.push(p); }
    fn waypoints(&self) -> &[Vec3] { &self.waypoints }
    fn active_block_hardness(&self) -> Option<f64> { self.hardness }
    fn tool_score(&self, s: u8) -> Option<f64> { self.tools.get(&s).copied() }
    fn selected_slot(&self) -> u8 { self.slot }
    fn select_hotbar(&mut self, s: u8) { self.slot = s; }
    fn is_singleplayer_or_lan(&self) -> bool { self.sp }
    fn server_permits_mods(&self) -> Option<bool> { self.permits }
}

#[derive(Default)]
struct RecordingSink { markers: Vec<Vec3>, rects: u32 }
impl DrawSink for RecordingSink {
    fn rect(&mut self, _x: f32, _y: f32, _w: f32, _h: f32, _c: Color) { self.rects += 1; }
    fn text(&mut self, _x: f32, _y: f32, _s: &str, _c: Color) {}
    fn marker(&mut self, pos: Vec3, _s: f32, _c: Color) { self.markers.push(pos); }
}

#[test]
fn catalog_is_searchable_and_categorized() {
    let mut reg = ModuleRegistry::new();
    register_all(&mut reg);
    assert!(reg.len() >= 28, "4 concrete + catalog, got {}", reg.len());
    // Fuzzy: subsequence across name.
    let hits = reg.search("fulbr");
    assert!(hits.contains(&"fullbright"), "{hits:?}");
    let hits = reg.search("waypoint death");
    // word-ish: prefix hit should survive at least via "waypoint"
    assert!(!hits.is_empty() || reg.search("waypoin").contains(&"waypoint-esp"));
    assert!(reg.search("waypoin").contains(&"waypoint-esp"));
    assert!(reg.search("hud").iter().any(|i| i.starts_with("hud-")));
    // by-tag/category coverage
    assert!(reg.by_category(Category::Movement).contains(&"freecam"));
    assert!(reg.by_category(Category::SystemSafety).contains(&"panic-disable"));
    assert_eq!(reg.search("").len(), reg.len());
    assert!(reg.search("zzzznope").is_empty());
}

#[test]
fn gate_disables_noncosmetic_on_server_hop() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::sp_world();
    rt.switch_profile(Profile::SingleplayerOnly, &mut w);
    assert!(rt.registry.set_enabled("freecam", true, &mut w));
    assert!(rt.registry.set_enabled("fullbright", true, &mut w));
    // Hop to an unknown online server: SingleplayerOnly fails closed.
    w.sp = false;
    let rep = rt.gate.apply_from_world(&mut rt.registry, &mut w);
    assert_eq!(rep.effective, Profile::AlwaysSafe);
    assert!(rep.disabled.contains(&"freecam".to_string()), "{rep:?}");
    assert!(!rt.registry.is_enabled("freecam"));
    assert!(rt.registry.is_enabled("fullbright"), "cosmetic survives AlwaysSafe");
    // Freecam disable restored the camera (it never moved here).
    assert!(rep.downgrade_reason.is_some());
}

#[test]
fn gui_toggle_respects_gate() {
    let mut rt = AegisRuntime::new(); // AlwaysSafe default
    let mut w = MockWorld::online_world();
    rt.gui.open();
    rt.gui.refresh_visible(vec!["freecam", "fullbright"]);
    rt.gui.selected = 0; // freecam, ServerPermitted -> denied under AlwaysSafe
    let ev = InputEvent::Confirm;
    rt.handle_input(&ev, &mut w);
    assert!(!rt.registry.is_enabled("freecam"));
    rt.gui.selected = 1; // fullbright, Cosmetic -> allowed
    rt.handle_input(&ev, &mut w);
    assert!(rt.registry.is_enabled("fullbright"));
    assert_eq!(w.gamma, 1.5);
}

#[test]
fn fullbright_saves_and_restores_gamma() {
    let mut reg = ModuleRegistry::new();
    reg.register(Box::new(aegis_menu::modules::Fullbright::new()));
    let mut w = MockWorld::sp_world();
    w.gamma = 0.8;
    reg.set_enabled("fullbright", true, &mut w);
    assert_eq!(w.gamma, 1.5);
    reg.set_setting("fullbright", "gamma", SettingValue::Float(9.0)).unwrap();
    assert_eq!(reg.get("fullbright").unwrap().get_setting("gamma"), Some(SettingValue::Float(3.0)), "clamped to schema max");
    reg.set_enabled("fullbright", false, &mut w);
    assert_eq!(w.gamma, 0.8, "original gamma restored on disable");
}

#[test]
fn autotool_picks_best_tool_and_respects_only_better() {
    let mut w = MockWorld::sp_world();
    w.hardness = Some(3.0);
    w.slot = 0;
    w.tools.insert(0, 1.0);
    w.tools.insert(2, 5.0);
    w.tools.insert(3, 2.0);
    let mut reg = ModuleRegistry::new();
    reg.register(Box::new(aegis_menu::modules::AutoTool::new()));
    reg.set_enabled("autotool", true, &mut w);
    reg.tick(&mut w, 0.05, &mut RecordingSink::default());
    assert_eq!(w.slot, 2);
    // No blocks being broken -> no switching.
    w.hardness = None; w.slot = 0;
    reg.tick(&mut w, 0.05, &mut RecordingSink::default());
    assert_eq!(w.slot, 0);
}

#[test]
fn freecam_leashes_and_restores() {
    let mut w = MockWorld::sp_world();
    w.camera = [0.0, 0.0, 0.0];
    w.axis = [1.0, 0.0, 0.0]; // forward = +Z (look dir)
    let mut reg = ModuleRegistry::new();
    reg.register(Box::new(aegis_menu::modules::Freecam::new()));
    reg.set_enabled("freecam", true, &mut w);
    // Default distance 12, speed 6: one 10s tick would fly 60 blocks -> leashed at 12.
    reg.tick(&mut w, 10.0, &mut RecordingSink::default());
    let d = (w.camera[2]).abs();
    assert!((d - 12.0).abs() < 0.6, "leashed at 12, camera={:?}", w.camera);
    reg.set_enabled("freecam", false, &mut w);
    assert_eq!(w.camera, [0.0, 0.0, 0.0], "camera restored on disable");
}

#[test]
fn waypoint_esp_respects_radius_and_cap() {
    let mut w = MockWorld::sp_world();
    w.waypoints = vec![[5.0, 0.0, 0.0], [500.0, 0.0, 0.0], [0.0, 0.0, 9.0]];
    let mut reg = ModuleRegistry::new();
    reg.register(Box::new(aegis_menu::modules::WaypointEsp::new()));
    reg.set_enabled("waypoint-esp", true, &mut w);
    let mut sink = RecordingSink::default();
    reg.tick(&mut w, 0.05, &mut sink);
    assert_eq!(sink.markers.len(), 2, "500-block waypoint beyond default 128 radius");
}

#[test]
fn presets_apply_and_gate() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::sp_world(); // Builder profile is ModFriendly; SP context allows it
    let cfg = Config::preset(BUILDER_CREATIVE).unwrap();
    let rep = rt.apply_config(cfg, &mut w);
    assert!(rep.warnings.is_empty(), "{:?}", rep.warnings);
    assert!(rt.registry.is_enabled("freecam"));
    assert_eq!(rt.gate.requested, Profile::ModFriendly);
    // Survival QoL on an unknown server: cosmetics/QoL survive, nothing breaks.
    let mut rt2 = AegisRuntime::new();
    let mut w2 = MockWorld::online_world();
    rt2.apply_config(Config::preset(SURVIVAL_QOL).unwrap(), &mut w2);
    assert!(rt2.registry.is_enabled("fullbright"));
    // Performance preset tightens waypoint radius via settings.
    let mut rt3 = AegisRuntime::new();
    let mut w3 = MockWorld::sp_world();
    rt3.apply_config(Config::preset(PERFORMANCE_DEBUG).unwrap(), &mut w3);
    assert_eq!(rt3.registry.get("waypoint-esp").unwrap().get_setting("max_radius"), Some(SettingValue::Int(32)));
}

#[test]
fn config_bad_input_warns_not_crashes() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::sp_world();
    let text = r#"
profile = "ModFriendly"
[modules.fullbright]
enabled = true
gamma = "banana"
nosuchkey = 3
[modules.does-not-exist]
enabled = true
"#;
    let cfg = Config::parse_toml(text).unwrap();
    let rep = rt.apply_config(cfg, &mut w);
    assert_eq!(rep.warnings.len(), 3, "{:?}", rep.warnings);
    // gamma unchanged despite bad value
    assert_eq!(rt.registry.get("fullbright").unwrap().get_setting("gamma"), Some(SettingValue::Float(1.5)));
}

#[test]
fn saf_round_trip_export_import() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::sp_world();
    rt.registry.set_enabled("fullbright", true, &mut w);
    let json = rt.export_config_json();
    let mut saf = MemorySaf::default();
    saf.write_file("aegis-menu.json", json.as_bytes()).unwrap();
    let bytes = saf.read_file("aegis-menu.json").unwrap();
    let mut rt2 = AegisRuntime::new();
    rt2.import_config_bytes(&bytes, &mut w).unwrap();
    assert!(rt2.registry.is_enabled("fullbright"));
}

#[test]
fn bubble_to_gui_to_hud_editor_flow() {
    let mut gui = ClickGui::default();
    let (x, y) = (gui.bubble.x + 0.01, gui.bubble.y + 0.01);
    gui.handle(&InputEvent::TouchDown { id: 1, x, y });
    gui.handle(&InputEvent::TouchUp { id: 1, x, y });
    assert_eq!(gui.mode, UiMode::ClickGui);
    gui.enter_hud_editor();
    assert_eq!(gui.mode, UiMode::HudEditor);
    gui.handle(&InputEvent::KeyEscape);
    assert_eq!(gui.mode, UiMode::ClickGui);
}

#[test]
fn frame_budget_caps_esp_settings() {
    let mut b = FrameBudget::default();
    assert_eq!(b.esp_radius_for(999.0), 128.0);
    assert_eq!(b.esp_radius_for(32.0), 32.0);
    for _ in 0..60 { b.observe_frame(50.0); }
    assert!(b.esp_radius() < 128.0 && b.esp_radius() >= 16.0);
    let _ = ServerContext::unknown();
    let _gate = ServerProfileGate::new(Profile::AlwaysSafe);
}

#[test]
fn watchdog_kills_modules_when_consent_revoked_mid_session() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::online_world();
    w.permits = Some(true); // consented mod-friendly server
    rt.switch_profile(Profile::ModFriendly, &mut w);
    assert!(rt.registry.set_enabled("freecam", true, &mut w));
    rt.tick(&mut w, 0.05);
    assert!(rt.registry.is_enabled("freecam"), "consented: freecam may run");
    // Server revokes consent mid-session: watchdog must disable within a tick.
    w.permits = Some(false);
    rt.tick(&mut w, 0.05);
    assert!(!rt.registry.is_enabled("freecam"), "vetoed: watchdog disabled freecam");
    assert!(rt.audit_log.iter().any(|l| l.contains("freecam")), "disable audit-logged: {:?}", rt.audit_log);
}

#[test]
fn unknown_server_denies_server_permitted_under_mod_friendly() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::online_world(); // permits=None (unknown)
    rt.switch_profile(Profile::ModFriendly, &mut w);
    rt.gui.open();
    rt.gui.refresh_visible(vec!["freecam", "autotool"]);
    rt.gui.selected = 0;
    rt.handle_input(&InputEvent::Confirm, &mut w);
    assert!(!rt.registry.is_enabled("freecam"), "unknown consent != consent");
    rt.gui.selected = 1; // QoL still allowed on unknown server under ModFriendly
    rt.handle_input(&InputEvent::Confirm, &mut w);
    assert!(rt.registry.is_enabled("autotool"));
    assert!(rt.audit_log.iter().any(|l| l.contains("denied enable freecam")), "{:?}", rt.audit_log);
}

#[test]
fn controller_confirm_opens_menu_from_bubble() {
    let mut gui = ClickGui::default();
    assert_eq!(gui.mode, UiMode::BubbleOnly);
    gui.handle(&InputEvent::Confirm); // gamepad face button
    assert_eq!(gui.mode, UiMode::ClickGui, "controller Confirm opens ClickGUI");
    gui.handle(&InputEvent::KeyEscape);
    assert_eq!(gui.mode, UiMode::BubbleOnly);
    gui.handle(&InputEvent::KeyEnter); // keyboard activation too
    assert_eq!(gui.mode, UiMode::ClickGui);
}

#[test]
fn toml_serialized_snapshot_reloads() {
    let mut rt = AegisRuntime::new();
    let mut w = MockWorld::sp_world();
    rt.registry.set_enabled("autotool", true, &mut w);
    let cfg = Config::snapshot(&rt.registry, &rt.gate, &rt.gui);
    let text = cfg.to_toml();
    let back = Config::parse_toml(&text).unwrap();
    assert_eq!(back.modules["autotool"].enabled, Some(true));
    assert!(back.hud.contains_key("fps"));
}
