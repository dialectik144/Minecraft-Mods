//! `horizon-mixins` hook layer + Vulkan-side draw budget.
//!
//! The loader (outside this crate) patches Starling at the anchors named
//! in `horizon-manifest.toml` and adapts the engine to the traits here.
//! This crate deliberately contains **no** offsets, signatures, or
//! private names: when Starling drifts, only the adapter changes.

use crate::module::*;
use std::path::Path;

/// Crash-safe disable: checked before anything else at entry.
/// Create this file (SAF, adb, or file manager) and the mod is inert.
pub const DISABLE_FLAG: &str = "aegis-menu.disabled";

pub fn should_disable(config_dir: &Path) -> bool {
    config_dir.join(DISABLE_FLAG).exists()
        || std::env::var_os("AEGIS_MENU_DISABLED").is_some_and(|v| v != "0")
}

/// Per-frame draw recording into a reused buffer.
/// `clear()` keeps capacity: steady-state frames allocate nothing.
#[derive(Debug, Default)]
pub struct RecorderSink {
    cmds: Vec<DrawCmd>,
    dropped: u32,
}

impl RecorderSink {
    pub fn with_capacity(cap: usize) -> Self { Self { cmds: Vec::with_capacity(cap), dropped: 0 } }
    pub fn clear(&mut self) { self.cmds.clear(); self.dropped = 0; }
    pub fn cmds(&self) -> &[DrawCmd] { &self.cmds }
    pub fn capacity(&self) -> usize { self.cmds.capacity() }
    pub fn dropped(&self) -> u32 { self.dropped }
    /// Hand the recorded commands to the Starling/Vulkan adapter.
    /// The adapter copies into its own ring buffer; we keep ours.
    pub fn flush_into(&self, out: &mut Vec<DrawCmd>) { out.extend_from_slice(&self.cmds); }
}

impl DrawSink for RecorderSink {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        self.push(DrawCmd::Rect { x, y, w, h, color });
    }
    fn text(&mut self, x: f32, y: f32, s: &str, color: Color) {
        // Real adapters draw glyphs from the string; the recorder stores
        // length only so the hot path stays allocation-free.
        self.push(DrawCmd::Text { x, y, color, len: s.len().min(u16::MAX as usize) as u16 });
    }
    fn marker(&mut self, pos: Vec3, size: f32, color: Color) {
        self.push(DrawCmd::Marker { pos, size, color });
    }
}

impl RecorderSink {
    fn push(&mut self, c: DrawCmd) {
        if self.cmds.len() >= FrameBudget::MAX_DRAW_CALLS { self.dropped += 1; return; }
        self.cmds.push(c);
    }
}

/// Budgets for mid-range Mali-G615 / Vulkan 1.3 targets.
/// ESP radius and entity count shrink automatically when frames run long.
#[derive(Debug, Clone)]
pub struct FrameBudget {
    pub max_draw_calls: usize,
    pub esp_radius_cap: f32,
    pub esp_max_entities: usize,
    /// EMA frame time above this counts as "long".
    pub frame_time_throttle_ms: f32,
    ema_ms: f32,
    long_frames: usize,
    esp_radius_scale: f32,
}

impl Default for FrameBudget {
    fn default() -> Self {
        Self {
            max_draw_calls: Self::MAX_DRAW_CALLS,
            esp_radius_cap: Self::ESP_RADIUS_CAP,
            esp_max_entities: Self::ESP_MAX_ENTITIES,
            frame_time_throttle_ms: Self::THROTTLE_MS,
            ema_ms: 16.0,
            long_frames: 0,
            esp_radius_scale: 1.0,
        }
    }
}

impl FrameBudget {
    pub const MAX_DRAW_CALLS: usize = 256;
    pub const ESP_RADIUS_CAP: f32 = 128.0;
    pub const ESP_MAX_ENTITIES: usize = 64;
    pub const THROTTLE_MS: f32 = 26.0;

    pub fn esp_radius(&self) -> f32 {
        (self.esp_radius_cap * self.esp_radius_scale).max(16.0)
    }
    /// Effective per-module cap: settings can only tighten, never widen.
    pub fn esp_radius_for(&self, requested: f32) -> f32 { requested.min(self.esp_radius()) }
    pub fn esp_entities_for(&self, requested: usize) -> usize { requested.min(self.esp_max_entities) }
    pub fn ema_ms(&self) -> f32 { self.ema_ms }

    /// Feed each presented frame's CPU+GPU time. After 30 consecutive
    /// long frames, ESP radius drops 25% (floored at 16 blocks); it
    /// recovers 5% per 60 calm frames up to the cap. Never allocates.
    pub fn observe_frame(&mut self, ms: f32) {
        self.ema_ms += (ms - self.ema_ms) * 0.1;
        if self.ema_ms > self.frame_time_throttle_ms {
            self.long_frames += 1;
            if self.long_frames >= 30 {
                self.esp_radius_scale = (self.esp_radius_scale * 0.75).max(16.0 / self.esp_radius_cap);
                self.long_frames = 0;
            }
        } else {
            self.long_frames = 0;
            if self.ema_ms < 18.0 && self.esp_radius_scale < 1.0 {
                self.esp_radius_scale = (self.esp_radius_scale * 1.05).min(1.0);
            }
        }
    }
}

/// Engine callbacks the loader drives into the runtime. `world` is the
/// Startling adapter's `WorldView`; `sink` is reused every frame.
pub trait HorizonHooks {
    fn on_attach(&mut self, _w: &mut dyn WorldView) {}
    /// ~20 Hz game tick: module logic (autotool, freecam, ...).
    fn on_tick(&mut self, _w: &mut dyn WorldView, _dt: f32) {}
    /// Per presented frame: HUD/ESP recording + budget observation.
    fn on_frame(&mut self, _w: &mut dyn WorldView, _dt: f32, _budget: &mut FrameBudget, _sink: &mut RecorderSink) {}
    fn on_input(&mut self, _ev: &crate::ui::InputEvent) -> bool { false }
    fn on_server_join(&mut self, _w: &mut dyn WorldView) { let _ = _w; }
    fn on_detach(&mut self, _w: &mut dyn WorldView) {}
}

/// SAF (Storage Access Framework) bridge. Android hands us a content
/// URI / fd from the Horizon side; Rust reads/writes plain bytes here.
/// Returning an fd path keeps this crate free of Android APIs.
pub trait SafBridge {
    fn read_file(&mut self, display_name: &str) -> Result<Vec<u8>, String>;
    fn write_file(&mut self, display_name: &str, bytes: &[u8]) -> Result<(), String>;
}

/// Default in-memory bridge for tests and the internal config dir.
#[derive(Default)]
pub struct MemorySaf {
    pub files: std::collections::BTreeMap<String, Vec<u8>>,
}
impl SafBridge for MemorySaf {
    fn read_file(&mut self, name: &str) -> Result<Vec<u8>, String> {
        self.files.get(name).cloned().ok_or_else(|| format!("no such SAF file: {name}"))
    }
    fn write_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.files.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }
}

/// Placeholder adapter target: the real Starling adapter lives in the
/// loader crate. This stub documents the four mixin anchor points as
/// named methods so drift shows up as a compile error, not a crash.
pub struct StarlingAdapter;

impl StarlingAdapter {
    /// MIXIN ANCHOR: gamma/brightness table write (Fullbright).
    pub fn mixin_gamma_write(&self, _world: &mut dyn WorldView, _gamma: f64) {}
    /// MIXIN ANCHOR: camera position/rotation override (Freecam).
    pub fn mixin_camera_override(&self, _world: &mut dyn WorldView, _pos: Vec3, _look: Vec3) {}
    /// MIXIN ANCHOR: hotbar selection (AutoTool).
    pub fn mixin_hotbar_select(&self, _world: &mut dyn WorldView, _slot: u8) {}
    /// MIXIN ANCHOR: overlay draw submission into Starling's Vulkan
    /// command buffer (draws already budget-checked by `RecorderSink`).
    pub fn mixin_submit_draws(&self, _cmds: &[DrawCmd]) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_throttles_esp_under_sustained_long_frames() {
        let mut b = FrameBudget::default();
        assert_eq!(b.esp_radius(), 128.0);
        for _ in 0..40 { b.observe_frame(40.0); }
        assert!(b.esp_radius() < 128.0, "radius should shrink, got {}", b.esp_radius());
        assert!(b.esp_radius() >= 16.0);
        // Module settings can only tighten the budget, never widen it.
        assert_eq!(b.esp_radius_for(999.0), b.esp_radius());
    }
    #[test]
    fn recorder_enforces_draw_cap_and_reuses_buffer() {
        let mut s = RecorderSink::with_capacity(4);
        for _ in 0..(FrameBudget::MAX_DRAW_CALLS + 10) { s.rect(0.0, 0.0, 1.0, 1.0, 0xFFFF_FFFF); }
        assert_eq!(s.cmds().len(), FrameBudget::MAX_DRAW_CALLS);
        assert_eq!(s.dropped(), 10);
        let cap = s.capacity();
        s.clear();
        assert_eq!(s.capacity(), cap, "clear must keep capacity (zero-alloc steady state)");
    }
    #[test]
    fn disable_flag_file_detected() {
        let dir = std::env::temp_dir().join("aegis-test-disable-flag");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!should_disable(&dir));
        std::fs::write(dir.join(DISABLE_FLAG), b"").unwrap();
        assert!(should_disable(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
