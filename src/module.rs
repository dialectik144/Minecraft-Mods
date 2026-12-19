//! Module trait, setting schema, and the engine-facing abstractions
//! (`WorldView`, `DrawSink`) that every module is written against.
//!
//! Nothing in this crate knows a memory offset, a JNI signature, or a
//! Starling private. The `horizon-mixins` loader supplies adapters for
//! these traits; tests supply mocks. That is the whole stability story.

/// Colour as `0xAARRGGBB`.
pub type Color = u32;
pub type Vec3 = [f32; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    RenderHud,
    Movement,
    WorldUtility,
    SystemSafety,
}

impl Category {
    pub const ALL: [Category; 4] = [
        Category::RenderHud,
        Category::Movement,
        Category::WorldUtility,
        Category::SystemSafety,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Category::RenderHud => "Render & HUD",
            Category::Movement => "Movement",
            Category::WorldUtility => "World & 26.3 Utility",
            Category::SystemSafety => "System & Safety",
        }
    }
}

/// How much server trust a module needs. This is the gate's only input:
/// widening a module's tier is a deliberate, reviewable one-line change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SafetyTier {
    /// Pure client cosmetics (gamma, HUD text, own-waypoint markers).
    /// Allowed under every profile, even unknown servers.
    Cosmetic = 0,
    /// QoL that only touches local inventory/tool choice.
    Qol = 1,
    /// Alters movement/rendering in ways a server *may* forbid.
    /// Needs `ModFriendly` (and a server that doesn't say no).
    ServerPermitted = 2,
    /// Only ever in singleplayer / LAN you host.
    SingleplayerOnly = 3,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingValue {
    Bool(bool),
    Float(f64),
    Int(i64),
    Color(Color),
    Keybind(String),
    Choice(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingKind {
    Bool,
    Slider { min: f64, max: f64, step: f64 },
    Int { min: i64, max: i64 },
    Color,
    Keybind,
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone)]
pub struct SettingDef {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: SettingKind,
    pub default: SettingValue,
}

impl SettingDef {
    pub fn bool(id: &'static str, label: &'static str, default: bool) -> Self {
        Self { id, label, kind: SettingKind::Bool, default: SettingValue::Bool(default) }
    }
    pub fn slider(id: &'static str, label: &'static str, min: f64, max: f64, step: f64, default: f64) -> Self {
        Self { id, label, kind: SettingKind::Slider { min, max, step }, default: SettingValue::Float(default) }
    }
    pub fn int(id: &'static str, label: &'static str, min: i64, max: i64, default: i64) -> Self {
        Self { id, label, kind: SettingKind::Int { min, max }, default: SettingValue::Int(default) }
    }
    pub fn color(id: &'static str, label: &'static str, default: Color) -> Self {
        Self { id, label, kind: SettingKind::Color, default: SettingValue::Color(default) }
    }
    pub fn keybind(id: &'static str, label: &'static str, default: &str) -> Self {
        Self { id, label, kind: SettingKind::Keybind, default: SettingValue::Keybind(default.into()) }
    }
    pub fn choice(id: &'static str, label: &'static str, options: &'static [&'static str], default: usize) -> Self {
        Self { id, label, kind: SettingKind::Choice(options), default: SettingValue::Choice(default) }
    }

    /// Validate + clamp a user/config-supplied value against this schema.
    /// Returns `None` on a kind mismatch (caller records a warning).
    pub fn coerce(&self, v: &SettingValue) -> Option<SettingValue> {
        Some(match (self.kind, v) {
            (SettingKind::Bool, SettingValue::Bool(b)) => SettingValue::Bool(*b),
            (SettingKind::Slider { min, max, step }, SettingValue::Float(f)) => {
                let mut x = f.clamp(min, max);
                if step > 0.0 { x = (x / step).round() * step; }
                SettingValue::Float(x)
            }
            (SettingKind::Slider { min, max, .. }, SettingValue::Int(i)) => {
                SettingValue::Float((*i as f64).clamp(min, max))
            }
            (SettingKind::Int { min, max }, SettingValue::Int(i)) => {
                SettingValue::Int((*i).clamp(min, max))
            }
            (SettingKind::Int { min, max }, SettingValue::Float(f)) => {
                SettingValue::Int((*f as i64).clamp(min, max))
            }
            (SettingKind::Color, SettingValue::Color(c)) => SettingValue::Color(*c),
            (SettingKind::Keybind, SettingValue::Keybind(k)) => SettingValue::Keybind(k.clone()),
            (SettingKind::Choice(opts), SettingValue::Choice(i)) if *i < opts.len() => {
                SettingValue::Choice(*i)
            }
            _ => return None,
        })
    }
}

/// The game's mutable surface, as seen by modules. Provided by the
/// Starling mixin adapter (`hooks::StarlingWorld`); mocked in tests.
pub trait WorldView {
    fn gamma(&self) -> f64;
    fn set_gamma(&mut self, gamma: f64);
    fn player_pos(&self) -> Vec3;
    fn look_dir(&self) -> Vec3;
    /// (forward, strafe, up), each roughly -1..=1, from touch/keyboard/gamepad.
    fn move_axis(&self) -> Vec3;
    fn camera_pos(&self) -> Vec3;
    fn set_camera(&mut self, pos: Vec3, look: Vec3);
    fn waypoints(&self) -> &[Vec3];
    /// `Some(hardness)` when the player is actively breaking a block.
    fn active_block_hardness(&self) -> Option<f64>;
    /// Higher = better for the active block; `None` = empty slot.
    fn tool_score(&self, hotbar_slot: u8) -> Option<f64>;
    fn selected_slot(&self) -> u8;
    fn select_hotbar(&mut self, slot: u8);
    fn is_singleplayer_or_lan(&self) -> bool;
    /// `None` = server hasn't declared a mod policy.
    fn server_permits_mods(&self) -> Option<bool>;
}

/// One recorded draw. Coordinates are screen-normalized (0..=1) except
/// world-space ESP commands, which carry `depth` and a world position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DrawCmd {
    Rect { x: f32, y: f32, w: f32, h: f32, color: Color },
    Text { x: f32, y: f32, color: Color, len: u16 },
    /// World-space marker (waypoint beacon / highlight box centre).
    Marker { pos: Vec3, size: f32, color: Color },
}

/// Rendering sink. On device this is backed by the Starling/Vulkan
/// command buffer via the mixin hook; in tests it is a recorder.
/// Implementations must not allocate per call (see `hooks::RecorderSink`).
pub trait DrawSink {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Color);
    fn text(&mut self, x: f32, y: f32, s: &str, color: Color);
    fn marker(&mut self, pos: Vec3, size: f32, color: Color);
}

/// A toggleable feature with its own settings schema.
pub trait Module {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn category(&self) -> Category;
    fn tier(&self) -> SafetyTier;
    fn tags(&self) -> &'static [&'static str] { &[] }
    fn description(&self) -> &'static str { "" }
    /// `true` for catalog entries whose behaviour isn't implemented yet.
    /// They still toggle/search/pin correctly so the Navigator is real.
    fn is_stub(&self) -> bool { false }

    fn settings_schema(&self) -> &[SettingDef];
    fn get_setting(&self, id: &str) -> Option<SettingValue>;
    /// Validate against the schema; `Err` = unknown id or wrong kind.
    fn set_setting(&mut self, id: &str, value: SettingValue) -> Result<(), String>;
    /// Raw stored setting *strings* feed the config layer (TOML/JSON).
    fn setting_as_config_str(&self, id: &str) -> Option<String> { self.get_setting(id).map(|v| value_to_config_str(&v)) }

    fn on_enable(&mut self, _w: &mut dyn WorldView) {}
    fn on_disable(&mut self, _w: &mut dyn WorldView) {}
    fn on_tick(&mut self, _w: &mut dyn WorldView, _dt_secs: f32, _sink: &mut dyn DrawSink) {}
}

pub fn value_to_config_str(v: &SettingValue) -> String {
    match v {
        SettingValue::Bool(b) => b.to_string(),
        SettingValue::Float(f) => {
            // Trim trailing zeros so hand-edited files stay readable.
            let s = format!("{f:.4}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        SettingValue::Int(i) => i.to_string(),
        SettingValue::Color(c) => format!("#{:06X}", c & 0xFF_FFFF),
        SettingValue::Keybind(k) => k.clone(),
        SettingValue::Choice(i) => i.to_string(),
    }
}

/// Parse a config scalar for a given schema kind. `Err` carries the reason.
pub fn parse_config_value(kind: SettingKind, raw: &str) -> Result<SettingValue, String> {
    let raw = raw.trim().trim_matches('"').trim_matches('\'');
    match kind {
        SettingKind::Bool => match raw {
            "true" | "1" => Ok(SettingValue::Bool(true)),
            "false" | "0" => Ok(SettingValue::Bool(false)),
            _ => Err(format!("not a boolean: {raw:?}")),
        },
        SettingKind::Slider { .. } => raw.parse::<f64>().map(SettingValue::Float).map_err(|_| format!("not a number: {raw:?}")),
        SettingKind::Int { .. } | SettingKind::Choice(_) => {
            raw.parse::<i64>().map(|i| if matches!(kind, SettingKind::Choice(_)) { SettingValue::Choice(i as usize) } else { SettingValue::Int(i) })
                .map_err(|_| format!("not an integer: {raw:?}"))
        }
        SettingKind::Color => {
            let hex = raw.trim_start_matches('#');
            u32::from_str_radix(hex, 16).map(|c| SettingValue::Color(0xFF00_0000 | (c & 0xFF_FFFF)))
                .map_err(|_| format!("not a #RRGGBB colour: {raw:?}"))
        }
        SettingKind::Keybind => Ok(SettingValue::Keybind(raw.to_string())),
    }
}
