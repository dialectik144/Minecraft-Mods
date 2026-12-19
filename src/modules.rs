//! The four concrete starter modules plus the wider toggle catalog.
//! Catalog entries below (`CatalogModule`) are real, searchable,
//! pinnable, gateable toggles whose *behaviour* lands incrementally —
//! they report `is_stub()` so the UI can badge them honestly.

use crate::module::*;
use std::collections::BTreeMap;

// ---------------------------------------------------------------- helpers
fn get<'a>(map: &'a BTreeMap<&'static str, SettingValue>, id: &str) -> Option<SettingValue> {
    map.get(id).cloned()
}
fn set(map: &mut BTreeMap<&'static str, SettingValue>, schema: &[SettingDef], id: &str, v: SettingValue) -> Result<(), String> {
    let def = schema.iter().find(|d| d.id == id).ok_or_else(|| format!("unknown setting {id:?}"))?;
    let coerced = def.coerce(&v).ok_or_else(|| format!("wrong value kind for {id:?}"))?;
    map.insert(def.id, coerced);
    Ok(())
}
fn record(schema: &[SettingDef]) -> BTreeMap<&'static str, SettingValue> {
    schema.iter().map(|d| (d.id, d.default.clone())).collect()
}

// ---------------------------------------------------------------- Fullbright
pub struct Fullbright { vals: BTreeMap<&'static str, SettingValue>, schema: Vec<SettingDef>, saved_gamma: Option<f64> }
impl Fullbright {
    pub fn new() -> Self { let schema = Self::schema_defs(); Self { vals: record(&schema), schema, saved_gamma: None } }
    fn schema_defs() -> Vec<SettingDef> {
        vec![
            SettingDef::slider("gamma", "Gamma", 0.0, 3.0, 0.1, 1.5),
            SettingDef::choice("mode", "Mode", &["Gamma table", "Bright overlay"], 0),
            SettingDef::color("overlay_color", "Overlay colour", 0xFFFF_F0C0),
        ]
    }
    fn gamma(&self) -> f64 { get(&self.vals, "gamma").map(|v| if let SettingValue::Float(f) = v { f } else { 1.0 }).unwrap_or(1.0) }
}
impl Default for Fullbright { fn default() -> Self { Self::new() } }
impl Module for Fullbright {
    fn id(&self) -> &'static str { "fullbright" }
    fn name(&self) -> &'static str { "Fullbright" }
    fn category(&self) -> Category { Category::RenderHud }
    fn tier(&self) -> SafetyTier { SafetyTier::Cosmetic }
    fn tags(&self) -> &'static [&'static str] { &["gamma", "night", "brightness", "lighting"] }
    fn description(&self) -> &'static str { "Raises effective light via the gamma table (or a bright overlay)." }
    fn settings_schema(&self) -> &[SettingDef] { &self.schema }
    fn get_setting(&self, id: &str) -> Option<SettingValue> { get(&self.vals, id) }
    fn set_setting(&mut self, id: &str, v: SettingValue) -> Result<(), String> { let s = self.schema.clone(); set(&mut self.vals, &s, id, v) }
    fn on_enable(&mut self, w: &mut dyn WorldView) {
        if self.saved_gamma.is_none() { self.saved_gamma = Some(w.gamma()); }
        w.set_gamma(self.gamma());
    }
    fn on_tick(&mut self, w: &mut dyn WorldView, _dt: f32, _sink: &mut dyn DrawSink) {
        // Keep gamma pinned if something else (a cutscene, a flash) moved it.
        if (w.gamma() - self.gamma()).abs() > f64::EPSILON { w.set_gamma(self.gamma()); }
    }
    fn on_disable(&mut self, w: &mut dyn WorldView) {
        if let Some(g) = self.saved_gamma.take() { w.set_gamma(g); }
    }
}

// ---------------------------------------------------------------- WaypointESP
pub struct WaypointEsp { vals: BTreeMap<&'static str, SettingValue>, schema: Vec<SettingDef> }
impl WaypointEsp {
    pub fn new() -> Self { let schema = Self::schema_defs(); Self { vals: record(&schema), schema } }
    fn schema_defs() -> Vec<SettingDef> {
    vec![
            SettingDef::int("max_radius", "Max radius (blocks)", 8, 512, 128),
            SettingDef::int("max_waypoints", "Max waypoints drawn", 1, 64, 32),
            SettingDef::bool("show_distance", "Show distance", true),
            SettingDef::bool("through_walls", "Draw through walls", false),
            SettingDef::color("color", "Beacon colour", 0xFF40_C8FF),
        ]
    }
    fn int(&self, id: &str) -> i64 { get(&self.vals, id).map(|v| if let SettingValue::Int(i) = v { i } else { 0 }).unwrap_or(0) }
    fn flag(&self, id: &str) -> bool { get(&self.vals, id).map(|v| matches!(v, SettingValue::Bool(true))).unwrap_or(false) }
}
impl Default for WaypointEsp { fn default() -> Self { Self::new() } }
impl Module for WaypointEsp {
    fn id(&self) -> &'static str { "waypoint-esp" }
    fn name(&self) -> &'static str { "Waypoint ESP" }
    fn category(&self) -> Category { Category::RenderHud }
    fn tier(&self) -> SafetyTier { SafetyTier::Cosmetic }
    fn tags(&self) -> &'static [&'static str] { &["waypoint", "death", "camp", "structure", "beacon", "marker"] }
    fn description(&self) -> &'static str { "Draws your own waypoints (death markers, camp/structure pins) within budget caps." }
    fn settings_schema(&self) -> &[SettingDef] { &self.schema }
    fn get_setting(&self, id: &str) -> Option<SettingValue> { get(&self.vals, id) }
    fn set_setting(&mut self, id: &str, v: SettingValue) -> Result<(), String> { let s = self.schema.clone(); set(&mut self.vals, &s, id, v) }
    fn on_tick(&mut self, w: &mut dyn WorldView, _dt: f32, sink: &mut dyn DrawSink) {
        // Receives the *budget-capped* sink from the runtime through a
        // thread through `FrameBudget` set by the caller via draw order:
        // here we cap with our own settings; the runtime additionally
        // truncates at draw-call budget (see RecorderSink).
        let radius = self.int("max_radius").clamp(0, 512) as f32;
        let cap = (self.int("max_waypoints").clamp(1, 64)) as usize;
        let color = get(&self.vals, "color").map(|v| if let SettingValue::Color(c) = v { c } else { 0xFF40_C8FF }).unwrap_or(0xFF40_C8FF);
        let p = w.player_pos();
        let mut drawn = 0usize;
        for wp in w.waypoints() {
            if drawn >= cap { break; }
            let d2 = (wp[0] - p[0]).powi(2) + (wp[1] - p[1]).powi(2) + (wp[2] - p[2]).powi(2);
            if d2 <= radius * radius {
                sink.marker(*wp, if self.flag("show_distance") { 0.6 } else { 0.45 }, color);
                drawn += 1;
            }
        }
    }
}

/// Helper used by the runtime so WaypointESP honours the *global*
/// thermal budget, not just its own settings.
pub fn effective_esp_radius(requested: f32, budget_radius: f32) -> f32 { requested.min(budget_radius) }

// ---------------------------------------------------------------- AutoTool
pub struct AutoTool { vals: BTreeMap<&'static str, SettingValue>, schema: Vec<SettingDef> }
impl AutoTool {
    pub fn new() -> Self { let schema = Self::schema_defs(); Self { vals: record(&schema), schema } }
    fn schema_defs() -> Vec<SettingDef> {
    vec![
            SettingDef::bool("auto_switch", "Auto-switch tool", true),
            SettingDef::bool("only_when_better", "Only switch if strictly better", true),
            SettingDef::bool("restore_after", "Restore previous slot after break", false),
        ]
    }
    fn flag(&self, id: &str) -> bool { get(&self.vals, id).map(|v| matches!(v, SettingValue::Bool(true))).unwrap_or(false) }
}
impl Default for AutoTool { fn default() -> Self { Self::new() } }
impl Module for AutoTool {
    fn id(&self) -> &'static str { "autotool" }
    fn name(&self) -> &'static str { "AutoTool" }
    fn category(&self) -> Category { Category::WorldUtility }
    fn tier(&self) -> SafetyTier { SafetyTier::Qol }
    fn tags(&self) -> &'static [&'static str] { &["tool", "pickaxe", "axe", "shovel", "hotbar", "mine"] }
    fn description(&self) -> &'static str { "Selects the best hotbar tool for the block you are breaking." }
    fn settings_schema(&self) -> &[SettingDef] { &self.schema }
    fn get_setting(&self, id: &str) -> Option<SettingValue> { get(&self.vals, id) }
    fn set_setting(&mut self, id: &str, v: SettingValue) -> Result<(), String> { let s = self.schema.clone(); set(&mut self.vals, &s, id, v) }
    fn on_tick(&mut self, w: &mut dyn WorldView, _dt: f32, _sink: &mut dyn DrawSink) {
        if !self.flag("auto_switch") { return; }
        let Some(_hardness) = w.active_block_hardness() else { return };
        let current = w.selected_slot();
        let current_score = w.tool_score(current);
        let mut best: Option<(u8, f64)> = None;
        for slot in 0u8..9 {
            if let Some(s) = w.tool_score(slot) {
                if best.map(|(_, bs)| s > bs).unwrap_or(true) { best = Some((slot, s)); }
            }
        }
        if let Some((slot, score)) = best {
            if slot == current { return; }
            let strictly_better = current_score.map(|cs| score > cs).unwrap_or(true);
            if strictly_better || !self.flag("only_when_better") { w.select_hotbar(slot); }
        }
    }
}

// ---------------------------------------------------------------- Freecam
pub struct Freecam {
    vals: BTreeMap<&'static str, SettingValue>,
    schema: Vec<SettingDef>,
    saved: Option<(Vec3, Vec3)>, // (camera pos, look dir) before takeover
}
impl Freecam {
    pub fn new() -> Self { let schema = Self::schema_defs(); Self { vals: record(&schema), schema, saved: None } }
    fn schema_defs() -> Vec<SettingDef> {
    vec![
            SettingDef::int("distance", "Max distance from player (blocks)", 2, 32, 12),
            SettingDef::slider("speed", "Move speed", 1.0, 20.0, 0.5, 6.0),
            SettingDef::bool("restore_on_disable", "Restore camera on disable", true),
            SettingDef::color("tether_color", "Tether colour", 0xFF80_8080),
            SettingDef::keybind("toggle_key", "Toggle key", "KeyF8"),
        ]
    }
    fn int(&self, id: &str) -> i64 { get(&self.vals, id).map(|v| if let SettingValue::Int(i) = v { i } else { 0 }).unwrap_or(0) }
    fn speed(&self) -> f32 { get(&self.vals, "speed").map(|v| if let SettingValue::Float(f) = v { f as f32 } else { 6.0 }).unwrap_or(6.0) }
    fn flag(&self, id: &str) -> bool { get(&self.vals, id).map(|v| matches!(v, SettingValue::Bool(true))).unwrap_or(false) }
}
impl Default for Freecam { fn default() -> Self { Self::new() } }
impl Module for Freecam {
    fn id(&self) -> &'static str { "freecam" }
    fn name(&self) -> &'static str { "Freecam" }
    fn category(&self) -> Category { Category::Movement }
    fn tier(&self) -> SafetyTier { SafetyTier::ServerPermitted }
    fn tags(&self) -> &'static [&'static str] { &["camera", "spectate", "peek", "fly-cam"] }
    fn description(&self) -> &'static str { "Detached camera within a leash radius. Blocked unless your profile/server permits it." }
    fn settings_schema(&self) -> &[SettingDef] { &self.schema }
    fn get_setting(&self, id: &str) -> Option<SettingValue> { get(&self.vals, id) }
    fn set_setting(&mut self, id: &str, v: SettingValue) -> Result<(), String> { let s = self.schema.clone(); set(&mut self.vals, &s, id, v) }
    fn on_enable(&mut self, w: &mut dyn WorldView) {
        if self.saved.is_none() { self.saved = Some((w.camera_pos(), w.look_dir())); }
    }
    fn on_tick(&mut self, w: &mut dyn WorldView, dt: f32, sink: &mut dyn DrawSink) {
        let axis = w.move_axis();
        let look = w.look_dir();
        // Forward = look projected on XZ, kept simple and allocation-free.
        let fwd_len = (look[0] * look[0] + look[2] * look[2]).sqrt().max(1e-4);
        let fwd = [look[0] / fwd_len, 0.0, look[2] / fwd_len];
        let right = [-fwd[2], 0.0, fwd[0]];
        let step = self.speed() * dt;
        let mut pos = w.camera_pos();
        for i in 0..3 {
            pos[i] += fwd[i] * axis[0] * step + right[i] * axis[1] * step;
        }
        pos[1] += axis[2] * step;
        // Leash: clamp to distance from the player.
        let p = w.player_pos();
        let max_d = self.int("distance").clamp(2, 32) as f32;
        let d = ((pos[0] - p[0]).powi(2) + (pos[1] - p[1]).powi(2) + (pos[2] - p[2]).powi(2)).sqrt();
        if d > max_d && d > 1e-4 {
            let s = max_d / d;
            pos = [p[0] + (pos[0] - p[0]) * s, p[1] + (pos[1] - p[1]) * s, p[2] + (pos[2] - p[2]) * s];
        }
        w.set_camera(pos, look);
        let color = get(&self.vals, "tether_color").map(|v| if let SettingValue::Color(c) = v { c } else { 0xFF80_8080 }).unwrap_or(0xFF80_8080);
        sink.marker(p, 0.35, color);
    }
    fn on_disable(&mut self, w: &mut dyn WorldView) {
        if self.flag("restore_on_disable") {
            if let Some((pos, look)) = self.saved.take() { w.set_camera(pos, look); }
            return;
        }
        self.saved = None;
    }
}

// ---------------------------------------------------------------- catalog
/// Data-only module definition (see module doc comment).
pub struct CatalogModule {
    id: &'static str,
    name: &'static str,
    category: Category,
    tier: SafetyTier,
    tags: &'static [&'static str],
    description: &'static str,
    schema: Vec<SettingDef>,
    vals: BTreeMap<&'static str, SettingValue>,
}

impl Module for CatalogModule {
    fn id(&self) -> &'static str { self.id }
    fn name(&self) -> &'static str { self.name }
    fn category(&self) -> Category { self.category }
    fn tier(&self) -> SafetyTier { self.tier }
    fn tags(&self) -> &'static [&'static str] { self.tags }
    fn description(&self) -> &'static str { self.description }
    fn is_stub(&self) -> bool { true }
    fn settings_schema(&self) -> &[SettingDef] { &self.schema }
    fn get_setting(&self, id: &str) -> Option<SettingValue> { get(&self.vals, id) }
    fn set_setting(&mut self, id: &str, v: SettingValue) -> Result<(), String> { let s = self.schema.clone(); set(&mut self.vals, &s, id, v) }
}

macro_rules! catalog {
    ($id:expr, $name:expr, $cat:expr, $tier:expr, $tags:expr, $desc:expr, $schema:expr) => {{
        let schema: Vec<SettingDef> = $schema.to_vec();
        let vals = record(&schema);
        CatalogModule { id: $id, name: $name, category: $cat, tier: $tier, tags: $tags,
            description: $desc, schema, vals }
    }};
}

use Category::*;
use SafetyTier::*;

/// The full toggle catalog. The four concrete modules are registered
/// separately in `crate::register_all`; everything here is a stub whose
/// settings schema is already final, so config files written today keep
/// working once the behaviour lands.
pub fn catalog_modules() -> Vec<Box<dyn Module>> {
    use SettingDef as S;
    vec![
        // Render & HUD
        Box::new(catalog!("zoom", "Zoom", RenderHud, Cosmetic, &["zoom", "scope", "fov"], "Smooth FOV zoom with adjustable levels.", &[S::slider("factor", "Zoom factor", 2.0, 8.0, 0.5, 4.0), S::keybind("key", "Zoom key", "KeyC")])),
        Box::new(catalog!("minimap", "Minimap", RenderHud, Cosmetic, &["map", "radar"], "Top-down local minimap.", &[S::int("radius", "Radius", 16, 128, 48), S::bool("waypoints", "Show waypoints", true)])),
        Box::new(catalog!("nametags", "Nametags", RenderHud, Cosmetic, &["hp", "armor", "distance", "name"], "Nameplates with HP/armor/distance.", &[S::bool("show_hp", "HP", true), S::bool("show_armor", "Armor", true), S::int("max_distance", "Max distance", 8, 128, 48)])),
        Box::new(catalog!("ore-highlighter", "Ore Highlighter", RenderHud, Qol, &["ore", "diamond", "highlight"], "Highlights ores within chunk-radius & draw caps.", &[S::int("radius", "Radius (blocks)", 4, 64, 24), S::color("color", "Colour", 0xFF40_FFD0)])),
        Box::new(catalog!("container-esp", "Container ESP", RenderHud, ServerPermitted, &["chest", "container", "loot"], "Highlights containers within budget caps.", &[S::int("radius", "Radius", 4, 64, 24)])),
        Box::new(catalog!("tracers", "Tracers", RenderHud, ServerPermitted, &["lines", "tracer"], "Lines to entities/other players.", &[S::int("max_distance", "Max distance", 8, 256, 96)])),
        Box::new(catalog!("hud-fps-ping", "FPS / Ping HUD", RenderHud, Cosmetic, &["fps", "ping", "ms"], "Feather-style FPS and latency readout.", &[])),
        Box::new(catalog!("hud-coords", "Coords / Facing HUD", RenderHud, Cosmetic, &["coords", "xyz", "facing", "compass"], "Position + facing direction.", &[])),
        Box::new(catalog!("hud-cps", "CPS HUD", RenderHud, Cosmetic, &["cps", "clicks"], "Clicks-per-second counter.", &[])),
        Box::new(catalog!("hud-armor-potion", "Armor / Potion HUD", RenderHud, Cosmetic, &["armor", "potion", "status"], "Equipment durability + active effects.", &[])),
        Box::new(catalog!("hud-keystrokes", "Keystrokes HUD", RenderHud, Cosmetic, &["keys", "clicks"], "WASD/mouse state display.", &[])),
        // Movement
        Box::new(catalog!("toggle-sprint", "Toggle Sprint", Movement, Qol, &["sprint"], "Sprint stays on until toggled off.", &[S::keybind("key", "key", "ControlLeft")])),
        Box::new(catalog!("safe-walk", "Safe Walk", Movement, Qol, &["edge", "sneak"], "Stops auto-move at ledge edges.", &[])),
        Box::new(catalog!("step-assist", "Step Assist", Movement, Qol, &["step", "stairs"], "Auto-step up single blocks.", &[S::slider("height", "Step height", 0.5, 1.5, 0.25, 1.0)])),
        Box::new(catalog!("elytra-cruise", "Elytra / Boat Cruise", Movement, ServerPermitted, &["elytra", "boat", "cruise"], "Steady assisted glide/cruise.", &[S::slider("speed", "Speed", 0.5, 3.0, 0.1, 1.0)])),
        Box::new(catalog!("fly", "Fly (SP)", Movement, SingleplayerOnly, &["fly", "creative"], "Singleplayer-only flight.", &[S::slider("speed", "Speed", 1.0, 20.0, 0.5, 8.0)])),
        Box::new(catalog!("speed", "Speed (SP)", Movement, SingleplayerOnly, &["speed", "haste"], "Singleplayer-only move speed.", &[S::slider("multiplier", "Multiplier", 1.0, 3.0, 0.1, 1.3)])),
        // World & 26.3 utility
        Box::new(catalog!("light-level-overlay", "Light Level Overlay", WorldUtility, Cosmetic, &["light", "spawn", "mob"], "Marks blocks below safe light levels.", &[S::int("threshold", "Unsafe below", 0, 15, 7), S::int("radius", "Radius", 4, 64, 24)])),
        Box::new(catalog!("fast-place", "FastPlace", WorldUtility, ServerPermitted, &["place", "build"], "Removes placement cooldown.", &[S::int("delay_ms", "Delay (ms)", 0, 250, 50)])),
        Box::new(catalog!("durability-alerts", "Durability Alerts", WorldUtility, Cosmetic, &["durability", "warn", "tool"], "Warns before a tool/armor piece breaks.", &[S::int("warn_at", "Warn at remaining", 1, 100, 15)])),
        Box::new(catalog!("inventory-quick-sort", "Inventory Quick-Sort", WorldUtility, Qol, &["sort", "inventory", "organize"], "One-key inventory sorting.", &[S::choice("mode", "Sort by", &["Type", "Name", "Durability"], 0)])),
        Box::new(catalog!("waypoint-manager", "Waypoint Manager", WorldUtility, Cosmetic, &["waypoint", "death", "camp", "pin"], "Death markers + Wilderness Bound camp/structure pins.", &[S::bool("death_marker", "Auto death marker", true), S::color("color", "Colour", 0xFFFF_C040)])),
        // System & safety
        Box::new(catalog!("frame-throttle-guard", "Frame-Time Throttle Guard", SystemSafety, Cosmetic, &["fps", "throttle", "perf", "thermal"], "Auto-shrinks ESP radius when frames run long.", &[])),
        Box::new(catalog!("panic-disable", "Panic Disable", SystemSafety, Cosmetic, &["panic", "disable", "safety"], "One action kills every non-cosmetic module.", &[S::keybind("key", "Panic key", "F9")])),
    ]
}
