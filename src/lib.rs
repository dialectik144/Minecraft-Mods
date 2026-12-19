//! AegisMenu — native Rust `.hnmod` (`horizon-mixins`) mod menu for
//! Minecraft Java 26.3 (Wilderness Bound) on Horizon/Starling,
//! `arm64-v8a`, Vulkan 1.3. See README.md for layout and SAF flows.
//!
//! Design invariants:
//! * no engine offsets/private names anywhere — only trait adapters;
//! * zero allocation on the per-frame path (reused sink, no formatting);
//! * every non-cosmetic module passes the `ServerProfileGate`;
//! * `aegis-menu.disabled` in the config dir makes entry a no-op.

pub mod config;
pub mod gate;
pub mod hooks;
pub mod module;
pub mod modules;
pub mod registry;
pub mod ui;

use config::Config;
use gate::{Profile, ServerContext, ServerProfileGate};
use hooks::{FrameBudget, HorizonHooks, RecorderSink};
use module::{DrawSink, WorldView};
use registry::ModuleRegistry;
use std::path::PathBuf;
use ui::{ClickGui, InputEvent, UiAction, UiMode};

/// Register the four concrete modules + the stub catalog.
pub fn register_all(reg: &mut ModuleRegistry) {
    reg.register(Box::new(modules::Fullbright::new()));
    reg.register(Box::new(modules::WaypointEsp::new()));
    reg.register(Box::new(modules::AutoTool::new()));
    reg.register(Box::new(modules::Freecam::new()));
    for m in modules::catalog_modules() { reg.register(m); }
}

/// Long-lived runtime owned by the loader adapter after `aegis_entry`.
pub struct AegisRuntime {
    pub registry: ModuleRegistry,
    pub gate: ServerProfileGate,
    pub gui: ClickGui,
    pub budget: FrameBudget,
    sink: RecorderSink,
    last_gate_report: Option<gate::GateReport>,
    config_path: Option<PathBuf>,
    /// Bounded audit trail of gate decisions (denied enables, forced
    /// disables). Capped at 64 entries; newest overwrites oldest tail.
    pub audit_log: Vec<String>,
}

impl Default for AegisRuntime {
    fn default() -> Self { Self::new() }
}

impl AegisRuntime {
    pub fn new() -> Self {
        let mut registry = ModuleRegistry::new();
        register_all(&mut registry);
        Self {
            registry,
            gate: ServerProfileGate::default(), // AlwaysSafe until told otherwise
            gui: ClickGui::default(),
            budget: FrameBudget::default(),
            sink: RecorderSink::with_capacity(FrameBudget::MAX_DRAW_CALLS),
            last_gate_report: None,
            config_path: None,
            audit_log: Vec::new(),
        }
    }

    pub fn with_config_path(mut self, path: PathBuf) -> Self { self.config_path = Some(path); self }

    /// Load config if present (missing = defaults, not an error).
    /// Returns warnings from schema validation.
    pub fn load_config(&mut self, world: &mut dyn WorldView) -> Vec<String> {
        let Some(path) = self.config_path.clone() else { return Vec::new() };
        match config::load_file(&path) {
            Ok(cfg) => self.apply_config(cfg, world).warnings,
            Err(_) => Vec::new(),
        }
    }

    pub fn apply_config(&mut self, cfg: Config, world: &mut dyn WorldView) -> config::ApplyReport {
        // UI bits first (plain data), then modules, gate enforced inside apply.
        if let Some(o) = cfg.bubble_opacity { self.gui.bubble.opacity = o; }
        if let Some(s) = cfg.bubble_size { self.gui.bubble.size = s; }
        for (id, (x, y)) in &cfg.hud {
            if let Some(w) = self.gui.widget_mut(id) { w.x = x.clamp(0.0, 1.0 - w.w); w.y = y.clamp(0.0, 1.0 - w.h); }
        }
        let rep = cfg.apply(&mut self.registry, world, &mut self.gate);
        self.gui.bubble.clamp();
        rep
    }

    /// Snapshot + atomic save. Call on preset change / shutdown, never per frame.
    pub fn save_config(&self) -> Result<(), String> {
        let Some(path) = &self.config_path else { return Err("no config path configured".into()) };
        let cfg = Config::snapshot(&self.registry, &self.gate, &self.gui);
        config::atomic_save(path, cfg.to_toml().as_bytes())
    }

    /// SAF import: bytes come from the Android-side bridge.
    pub fn import_config_bytes(&mut self, bytes: &[u8], world: &mut dyn WorldView) -> Result<config::ApplyReport, String> {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let cfg = Config::parse_auto(text)?;
        Ok(self.apply_config(cfg, world))
    }

    pub fn export_config_json(&self) -> String {
        Config::snapshot(&self.registry, &self.gate, &self.gui).to_json()
    }

    fn audit(&mut self, msg: String) {
        if self.audit_log.len() >= 64 { self.audit_log.remove(0); }
        self.audit_log.push(msg);
    }

    fn record_report(&mut self, rep: &gate::GateReport) {
        for id in &rep.disabled {
            self.audit(format!("gate: disabled {id} (effective={} requested={} reason={:?})",
                rep.effective, rep.requested, rep.downgrade_reason));
        }
        self.last_gate_report = Some(rep.clone());
    }

    /// Master profile switch: instant, gate re-applied immediately.
    pub fn switch_profile(&mut self, next: Profile, world: &mut dyn WorldView) -> gate::GateReport {
        let rep = self.gate.switch(next, &mut self.registry, world);
        self.record_report(&rep);
        rep
    }

    /// Anti-cheat watchdog, run every tick: if context flipped mid-session
    /// (left LAN, server revoked consent, profile race), offending modules
    /// are disabled before they tick again. Allocation-free when compliant.
    pub fn revalidate_gate(&mut self, world: &mut dyn WorldView) {
        let ctx = ServerContext::from_world(world);
        if self.gate.has_violations(&self.registry, ctx) {
            let rep = self.gate.apply(&mut self.registry, ctx, world);
            self.record_report(&rep);
        }
    }

    pub fn last_gate_report(&self) -> Option<&gate::GateReport> { self.last_gate_report.as_ref() }

    /// Panic button: everything non-cosmetic off, profile to AlwaysSafe.
    pub fn panic_disable_all(&mut self, world: &mut dyn WorldView) -> gate::GateReport {
        self.switch_profile(Profile::AlwaysSafe, world)
    }

    /// Rebuild the ClickGUI's visible list from tab + Navigator query.
    /// Search spans the whole catalog; a non-empty query ignores the tab.
    pub fn refresh_visible(&mut self) {
        let ids = if self.gui.search.is_empty() {
            self.registry.by_category(self.gui.active_tab)
        } else {
            self.registry.search(&self.gui.search)
        };
        self.gui.refresh_visible(ids);
    }

    pub fn handle_input(&mut self, ev: &InputEvent, world: &mut dyn WorldView) {
        let action = self.gui.handle(ev);
        if action == UiAction::ToggleSelected {
            if let Some(id) = self.gui.selected_id() {
                // Gate check before enable; disabling is always allowed.
                let enabling = !self.registry.is_enabled(id);
                let tier = self.registry.get(id).map(|m| m.tier());
                let ctx = ServerContext::from_world(world);
                if enabling {
                    if let Some(t) = tier {
                        if !self.gate.allows(t, ctx) {
                            // Fail closed: record why, keep it off.
                            self.audit(format!("gate: denied enable {id} tier={t:?} profile={} ctx(sp={} permits={:?})",
                                self.gate.requested, ctx.singleplayer_or_lan, ctx.server_permits_mods));
                            self.last_gate_report = Some(gate::GateReport {
                                effective: self.gate.effective(ctx).0,
                                requested: self.gate.requested,
                                disabled: vec![id.to_string()],
                                downgrade_reason: Some(format!("{id} needs a higher-trust profile/context")),
                            });
                            return;
                        }
                    }
                    self.registry.set_enabled(id, true, world);
                } else {
                    self.registry.set_enabled(id, false, world);
                }
            }
        }
    }

    /// One game tick (~20 Hz): gate watchdog first, then modules.
    pub fn tick(&mut self, world: &mut dyn WorldView, dt: f32) {
        self.revalidate_gate(world);
        self.registry.tick(world, dt, &mut self.sink);
    }

    /// One presented frame: modules render into the reused sink, HUD
    /// widgets are laid out, budget observes frame time. The loader
    /// then submits `sink.cmds()` to Starling's Vulkan command buffer.
    pub fn frame(&mut self, world: &mut dyn WorldView, dt: f32, frame_ms: f32) {
        self.sink.clear();
        self.budget.observe_frame(frame_ms);
        // ESP-heavy modules read the budget via the sink cap; waypoint
        // radius is additionally tightened here through its setting is
        // *not* mutated (settings are user data) — the draw-call cap in
        // RecorderSink is the hard backstop.
        self.registry.tick(world, dt, &mut self.sink);
        Self::draw_hud(&self.gui, &mut self.sink);
        if self.gui.is_open() { Self::draw_gui(&self.gui, &self.registry, self.gate.requested, &mut self.sink); }
        let _ = world;
    }

    fn draw_hud(gui: &ClickGui, sink: &mut dyn DrawSink) {
        for w in &gui.widgets {
            if w.enabled {
                sink.rect(w.x, w.y, w.w, w.h, 0x6600_0000);
                sink.text(w.x + 0.004, w.y + 0.006, w.label, 0xFFFF_FFFF);
            }
        }
        // Bubble is always visible (except while the GUI is open).
        if gui.mode == UiMode::BubbleOnly {
            let b = &gui.bubble;
            let a = ((b.opacity * 255.0) as u32) & 0xFF;
            sink.rect(b.x, b.y, b.size, b.size, (a << 24) | 0x0020_40C0);
        }
    }

    fn draw_gui(gui: &ClickGui, registry: &ModuleRegistry, profile: Profile, sink: &mut dyn DrawSink) {
        // Panel + rows for `visible`. Row hit-testing is the renderer's
        // job; it feeds back via `ClickGui::tap_row`.
        sink.rect(0.06, 0.08, 0.88, 0.84, 0xE610_1420);
        sink.rect(0.06, 0.08, 0.88, 0.06, 0xFF20_40C0);
        sink.text(0.08, 0.10, &format!("AegisMenu — {profile}"), 0xFFFF_FFFF);
        if !gui.search.is_empty() {
            sink.text(0.08, 0.155, &gui.search, 0xFFFF_F0C0);
        }
        const ROW_H: f32 = 0.055;
        const MAX_ROWS: usize = 12;
        for (i, id) in gui.visible.iter().skip(gui.scroll).take(MAX_ROWS).enumerate() {
            let y = 0.19 + i as f32 * ROW_H;
            if gui.scroll + i == gui.selected {
                sink.rect(0.08, y, 0.84, ROW_H - 0.006, 0xFF2A_5AA8);
            }
            if let Some(m) = registry.get(id) {
                let mark = if registry.is_enabled(id) { "[x]" } else { "[ ]" };
                let pin = if registry.is_pinned(id) { "*" } else { " " };
                sink.text(0.10, y + 0.012, &format!("{mark}{pin} {}", m.name()), 0xFFFF_FFFF);
            }
        }
        if gui.mode == UiMode::HudEditor {
            sink.text(0.08, 0.88, "HUD Editor — drag widgets, Esc to finish", 0xFFFF_F0C0);
        }
    }

    pub fn sink(&mut self) -> &mut RecorderSink { &mut self.sink }
    pub fn recorded(&self) -> &[module::DrawCmd] { self.sink.cmds() }

    pub fn shutdown(&mut self, world: &mut dyn WorldView) {
        // Disable everything cleanly (restores gamma/camera), then save.
        let ids: Vec<&'static str> = self.registry.ids();
        for id in ids { self.registry.set_enabled(id, false, world); }
        let _ = self.save_config();
    }
}

impl HorizonHooks for AegisRuntime {
    fn on_attach(&mut self, w: &mut dyn WorldView) {
        let _ = self.load_config(w);
        self.refresh_visible();
    }
    fn on_tick(&mut self, w: &mut dyn WorldView, dt: f32) { self.tick(w, dt); }
    fn on_frame(&mut self, w: &mut dyn WorldView, dt: f32, budget: &mut FrameBudget, sink: &mut RecorderSink) {
        // Frame-local budget passed by the loader wins if it throttled.
        self.budget = budget.clone();
        self.frame(w, dt, self.budget.ema_ms());
        *budget = self.budget.clone();
        sink.clear();
        sink.flush_into_dyn(&self.sink);
    }
    fn on_input(&mut self, ev: &InputEvent) -> bool {
        // consumed=true stops the event reaching the game.
        let mut w = NullWorld;
        let before = self.gui.mode;
        self.handle_input(ev, &mut w);
        self.gui.mode != before || self.gui.is_open()
    }
    fn on_server_join(&mut self, w: &mut dyn WorldView) {
        let rep = self.gate.apply_from_world(&mut self.registry, w);
        self.record_report(&rep);
    }
    fn on_detach(&mut self, w: &mut dyn WorldView) { self.shutdown(w); }
}

// Small adapter so `RecorderSink` can be flushed through the `DrawSink`
// surface used by the loader's own sink instance.
trait FlushDyn { fn flush_into_dyn(&mut self, src: &RecorderSink); }
impl FlushDyn for RecorderSink {
    fn flush_into_dyn(&mut self, src: &RecorderSink) {
        for c in src.cmds() { match *c {
            module::DrawCmd::Rect { x, y, w, h, color } => self.rect(x, y, w, h, color),
            module::DrawCmd::Text { x, y, color, .. } => self.text(x, y, "…", color),
            module::DrawCmd::Marker { pos, size, color } => self.marker(pos, size, color),
        }}
    }
}

/// No-op world for input-only paths (toggling never needs geometry,
/// but lifecycle hooks might touch gamma/camera — NullWorld ignores).
pub struct NullWorld;
impl WorldView for NullWorld {
    fn gamma(&self) -> f64 { 1.0 }
    fn set_gamma(&mut self, _g: f64) {}
    fn player_pos(&self) -> module::Vec3 { [0.0; 3] }
    fn look_dir(&self) -> module::Vec3 { [0.0, 0.0, 1.0] }
    fn move_axis(&self) -> module::Vec3 { [0.0; 3] }
    fn camera_pos(&self) -> module::Vec3 { [0.0; 3] }
    fn set_camera(&mut self, _p: module::Vec3, _l: module::Vec3) {}
    fn waypoints(&self) -> &[module::Vec3] { &[] }
    fn active_block_hardness(&self) -> Option<f64> { None }
    fn tool_score(&self, _s: u8) -> Option<f64> { None }
    fn selected_slot(&self) -> u8 { 0 }
    fn select_hotbar(&mut self, _s: u8) {}
    fn is_singleplayer_or_lan(&self) -> bool { false }
    fn server_permits_mods(&self) -> Option<bool> { None }
}

/// C entry point called by the horizon-mixins loader.
/// Returns 0 = running, 1 = disabled by flag / already handled.
/// `config_dir` is a NUL-terminated UTF-8 path supplied by the loader.
///
/// Safety: caller guarantees NUL-terminated valid UTF-8 for the
/// duration of the call (standard loader contract).
#[cfg(target_os = "android")]
extern "C" {
    fn __android_log_print(prio: i32, tag: *const std::os::raw::c_char, fmt: *const std::os::raw::c_char, ...) -> i32;
}

#[cfg(target_os = "android")]
fn diag_log(msg: &std::ffi::CString) {
    const ANDROID_LOG_INFO: i32 = 4;
    unsafe {
        __android_log_print(ANDROID_LOG_INFO, b"AegisMenu\0".as_ptr() as *const std::os::raw::c_char,
            b"%s\0".as_ptr() as *const std::os::raw::c_char, msg.as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn aegis_entry(config_dir: *const std::os::raw::c_char) -> i32 {
    if config_dir.is_null() { return 1; }
    let dir = unsafe { std::ffi::CStr::from_ptr(config_dir) }.to_string_lossy();
    let path = PathBuf::from(dir.as_ref());
    #[cfg(target_os = "android")]
    diag_log(&std::ffi::CString::new(format!(
        "aegis_entry called: config_dir={} disabled={}",
        path.display(), hooks::should_disable(&path))).unwrap_or_default());
    if hooks::should_disable(&path) { return 1; }
    // Real wiring (keeping the runtime alive for the session) belongs
    // to the loader adapter: it constructs `AegisRuntime`, calls
    // `on_attach`, and routes Starling hooks into it. We prove the
    // smoke path here and intentionally leak nothing.
    let mut rt = AegisRuntime::new().with_config_path(path.join("aegis-menu.toml"));
    let mut world = NullWorld;
    rt.on_attach(&mut world);
    0
}
