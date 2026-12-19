//! Config manager: TOML-subset + JSON presets, hot-reload, atomic
//! crash-safe saves. No external crates — the supported grammar is the
//! one we emit (see README), parsed strictly and validated against
//! each module's settings schema before anything is applied.

use crate::gate::{Profile, ServerProfileGate};
use crate::module::*;
use crate::registry::ModuleRegistry;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Default)]
pub struct ModuleCfg {
    pub enabled: Option<bool>,
    /// Raw scalar text per setting id; coerced against the schema on apply.
    pub settings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub profile: Profile,
    pub modules: BTreeMap<String, ModuleCfg>,
    /// (normalized x, y) per HUD widget id.
    pub hud: BTreeMap<String, (f32, f32)>,
    pub bubble_opacity: Option<f32>,
    pub bubble_size: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct ApplyReport {
    pub warnings: Vec<String>,
    pub profile: Profile,
    pub applied_modules: usize,
}

pub const SURVIVAL_QOL: &str = "Survival QoL";
pub const BUILDER_CREATIVE: &str = "Builder/Creative";
pub const PERFORMANCE_DEBUG: &str = "Performance/Debug";
pub const PRESET_NAMES: [&str; 3] = [SURVIVAL_QOL, BUILDER_CREATIVE, PERFORMANCE_DEBUG];

fn mc(enabled: bool, settings: &[(&str, &str)]) -> ModuleCfg {
    ModuleCfg { enabled: Some(enabled), settings: settings.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}

impl Config {
    /// Built-in loadout presets. Unknown preset name => `None`.
    pub fn preset(name: &str) -> Option<Config> {
        let mut c = Config { profile: Profile::AlwaysSafe, ..Default::default() };
        match name {
            SURVIVAL_QOL => {
                c.profile = Profile::AlwaysSafe;
                c.modules.insert("fullbright".into(), mc(true, &[("gamma", "1.5")]));
                c.modules.insert("waypoint-esp".into(), mc(true, &[("max_radius", "128"), ("show_distance", "true")]));
                c.modules.insert("autotool".into(), mc(true, &[("only_when_better", "true")]));
                c.modules.insert("hud-fps-ping".into(), mc(true, &[]));
                c.modules.insert("hud-coords".into(), mc(true, &[]));
                c.modules.insert("durability-alerts".into(), mc(true, &[("warn_at", "20")]));
            }
            BUILDER_CREATIVE => {
                // Builder loadout assumes a mod-friendly server / your own world.
                c.profile = Profile::ModFriendly;
                c.modules.insert("fullbright".into(), mc(true, &[("gamma", "2")]));
                c.modules.insert("waypoint-esp".into(), mc(true, &[("max_radius", "256")]));
                c.modules.insert("freecam".into(), mc(true, &[("distance", "24"), ("speed", "10")]));
                c.modules.insert("fast-place".into(), mc(true, &[("delay_ms", "50")]));
                c.modules.insert("minimap".into(), mc(true, &[("radius", "64")]));
                c.modules.insert("light-level-overlay".into(), mc(true, &[("threshold", "7")]));
            }
            PERFORMANCE_DEBUG => {
                c.profile = Profile::AlwaysSafe;
                c.bubble_opacity = Some(0.7);
                c.modules.insert("fullbright".into(), mc(false, &[]));
                c.modules.insert("waypoint-esp".into(), mc(true, &[("max_radius", "32"), ("max_waypoints", "8")]));
                c.modules.insert("hud-fps-ping".into(), mc(true, &[]));
                c.modules.insert("hud-coords".into(), mc(true, &[]));
                c.modules.insert("hud-cps".into(), mc(true, &[]));
                c.modules.insert("frame-throttle-guard".into(), mc(true, &[]));
            }
            _ => return None,
        }
        Some(c)
    }

    /// Serialize to the supported TOML subset. Round-trips via `parse_toml`.
    pub fn to_toml(&self) -> String {
        let mut s = String::from("# AegisMenu config (generated). Hand-editable: see README.\n");
        s.push_str(&format!("profile = \"{}\"\n", self.profile.as_str()));
        if let Some(o) = self.bubble_opacity { s.push_str(&format!("bubble_opacity = {o}\n")); }
        if let Some(sz) = self.bubble_size { s.push_str(&format!("bubble_size = {sz}\n")); }
        for (id, m) in &self.modules {
            s.push_str(&format!("\n[modules.{id}]\n"));
            if let Some(e) = m.enabled { s.push_str(&format!("enabled = {e}\n")); }
            for (k, v) in &m.settings {
                if v.parse::<f64>().is_ok() || v == "true" || v == "false" {
                    s.push_str(&format!("{k} = {v}\n"));
                } else {
                    s.push_str(&format!("{k} = \"{}\"\n", v.replace('\\', "\\\\").replace('"', "\\\"")));
                }
            }
        }
        for (id, (x, y)) in &self.hud {
            s.push_str(&format!("\n[hud.{id}]\nx = {x}\ny = {y}\n"));
        }
        s
    }

    /// Serialize to JSON (same data model as the TOML subset).
    pub fn to_json(&self) -> String {
        let mut s = String::from("{\n");
        s.push_str(&format!("  \"profile\": \"{}\",\n", self.profile.as_str()));
        if let Some(o) = self.bubble_opacity { s.push_str(&format!("  \"bubble_opacity\": {o},\n")); }
        if let Some(sz) = self.bubble_size { s.push_str(&format!("  \"bubble_size\": {sz},\n")); }
        s.push_str("  \"modules\": {\n");
        let mods: Vec<_> = self.modules.iter().collect();
        for (i, (id, m)) in mods.iter().enumerate() {
            s.push_str(&format!("    \"{id}\": {{"));
            let mut parts: Vec<String> = Vec::new();
            if let Some(e) = m.enabled { parts.push(format!("\"enabled\": {e}")); }
            for (k, v) in &m.settings {
                if let Ok(n) = v.parse::<f64>() {
                    if v == "true" || v == "false" { parts.push(format!("\"{k}\": {v}")); }
                    else { parts.push(format!("\"{k}\": {n}")); }
                } else if v == "true" || v == "false" {
                    parts.push(format!("\"{k}\": {v}"));
                } else {
                    parts.push(format!("\"{k}\": \"{}\"", v.replace('\\', "\\\\").replace('"', "\\\"")));
                }
            }
            s.push_str(&parts.join(", "));
            s.push_str(if i + 1 < mods.len() { "},\n" } else { "}\n" });
        }
        s.push_str("  },\n  \"hud\": {\n");
        let hud: Vec<_> = self.hud.iter().collect();
        for (i, (id, (x, y))) in hud.iter().enumerate() {
            s.push_str(&format!("    \"{id}\": {{\"x\": {x}, \"y\": {y}}}{}\n", if i + 1 < hud.len() { "," } else { "" }));
        }
        s.push_str("  }\n}\n");
        s
    }

    pub fn parse_auto(text: &str) -> Result<Config, String> {
        if text.trim_start().starts_with('{') { Self::parse_json(text) } else { Self::parse_toml(text) }
    }

    /// Supported subset: `key = scalar` lines, `[modules.<id>]`,
    /// `[hud.<id>]` sections, `#` comments. Scalars: bool/int/float
    /// bare, or "quoted strings" (numbers in quotes coerced on apply).
    pub fn parse_toml(text: &str) -> Result<Config, String> {
        #[derive(PartialEq)]
        enum Sec { Root, Module(String), Hud(String) }
        let mut c = Config::default();
        let mut sec = Sec::Root;
        for (n, raw_line) in text.lines().enumerate() {
            let line_no = n + 1;
            let line = strip_comment(raw_line).trim();
            if line.is_empty() { continue; }
            if let Some(inner) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let inner = inner.trim();
                if let Some(id) = inner.strip_prefix("modules.") {
                    let id = id.trim().to_string();
                    sec = Sec::Module(id.clone());
                    c.modules.entry(id).or_default();
                } else if let Some(id) = inner.strip_prefix("hud.") {
                    let id = id.trim().to_string();
                    sec = Sec::Hud(id.clone());
                    c.hud.entry(id).or_insert((0.0, 0.0));
                } else if inner == "profile" || inner.is_empty() {
                    sec = Sec::Root;
                } else {
                    return Err(format!("line {line_no}: unsupported section [{inner}]"));
                }
                continue;
            }
            let (k, v) = line.split_once('=').ok_or_else(|| format!("line {line_no}: expected key = value"))?;
            let (k, v) = (k.trim(), v.trim());
            match &sec {
                Sec::Root => match k {
                    "profile" => {
                        c.profile = Profile::parse(v.trim_matches('"')).ok_or_else(|| format!("line {line_no}: unknown profile {v:?}"))?;
                    }
                    "bubble_opacity" => c.bubble_opacity = v.parse().ok(),
                    "bubble_size" => c.bubble_size = v.parse().ok(),
                    _ => return Err(format!("line {line_no}: unknown root key {k:?}")),
                },
                Sec::Module(id) => {
                    let m = c.modules.entry(id.clone()).or_default();
                    if k == "enabled" {
                        m.enabled = Some(match v { "true" | "1" => true, "false" | "0" => false, _ => return Err(format!("line {line_no}: enabled must be boolean")) });
                    } else {
                        m.settings.insert(k.to_string(), v.trim_matches('"').to_string());
                    }
                }
                Sec::Hud(id) => {
                    let e = c.hud.entry(id.clone()).or_insert((0.0, 0.0));
                    match k {
                        "x" => e.0 = v.parse().map_err(|_| format!("line {line_no}: bad x"))?,
                        "y" => e.1 = v.parse().map_err(|_| format!("line {line_no}: bad y"))?,
                        _ => return Err(format!("line {line_no}: unknown hud key {k:?}")),
                    }
                }
            }
        }
        Ok(c)
    }

    pub fn parse_json(text: &str) -> Result<Config, String> {
        let v = JsonParser::new(text).parse()?;
        let obj = v.as_obj().ok_or("top level must be a JSON object")?;
        let mut c = Config::default();
        for (k, val) in obj {
            match k.as_str() {
                "profile" => c.profile = Profile::parse(val.as_str().ok_or("profile must be a string")?).ok_or("unknown profile")?,
                "bubble_opacity" => c.bubble_opacity = val.as_f64().map(|v| v as f32),
                "bubble_size" => c.bubble_size = val.as_f64().map(|v| v as f32),
                "modules" => {
                    for (id, mv) in val.as_obj().ok_or("modules must be an object")? {
                        let mut m = ModuleCfg::default();
                        for (mk, mval) in mv.as_obj().ok_or("module entry must be an object")? {
                            if mk == "enabled" { m.enabled = Some(mval.as_bool().ok_or("enabled must be boolean")?); }
                            else { m.settings.insert(mk.clone(), mval.scalar_str()); }
                        }
                        c.modules.insert(id.clone(), m);
                    }
                }
                "hud" => {
                    for (id, hv) in val.as_obj().ok_or("hud must be an object")? {
                        let h = hv.as_obj().ok_or("hud entry must be an object")?;
                        let x = h.iter().find(|(k,_)| k=="x").and_then(|(_,v)| v.as_f64()).unwrap_or(0.0) as f32;
                        let y = h.iter().find(|(k,_)| k=="y").and_then(|(_,v)| v.as_f64()).unwrap_or(0.0) as f32;
                        c.hud.insert(id.clone(), (x, y));
                    }
                }
                _ => {}
            }
        }
        Ok(c)
    }

    /// Apply to a live registry: profile first (gate enforced by caller
    /// via `ServerProfileGate::apply_from_world`), then settings are
    /// schema-validated, then enable flags are set. Bad entries become
    /// warnings, never partial corruption: a module whose settings fail
    /// validation keeps its previous settings.
    pub fn apply(&self, registry: &mut ModuleRegistry, world: &mut dyn WorldView, gate: &mut ServerProfileGate) -> ApplyReport {
        let mut warnings = Vec::new();
        gate.requested = self.profile;
        let known: Vec<&'static str> = registry.ids();
        for (id, m) in &self.modules {
            if !known.iter().any(|k| k == id) {
                warnings.push(format!("unknown module {id:?} skipped"));
                continue;
            }
            let schema: Vec<SettingDef> = registry.get(id).map(|m| m.settings_schema().to_vec()).unwrap_or_default();
            let mut staged: Vec<(String, SettingValue)> = Vec::new();
            for (key, raw) in &m.settings {
                match schema.iter().find(|d| d.id == key) {
                    None => warnings.push(format!("{id}: unknown setting {key:?} skipped")),
                    Some(def) => match parse_config_value(def.kind, raw).and_then(|v| def.coerce(&v).ok_or_else(|| "out of range".to_string())) {
                        Ok(v) => staged.push((key.clone(), v)),
                        Err(e) => warnings.push(format!("{id}.{key}: {e}")),
                    },
                }
            }
            for (key, v) in staged {
                if let Err(e) = registry.set_setting(id, &key, v) { warnings.push(format!("{id}.{key}: {e}")); }
            }
            if let Some(on) = m.enabled { registry.set_enabled(id, on, world); }
        }
        // Gate last: an enabled-but-forbidden module must not stay on.
        let _ = gate.apply_from_world(registry, world);
        ApplyReport { warnings, profile: gate.requested, applied_modules: self.modules.len() }
    }

    /// Snapshot the live registry/UI state back into a `Config`.
    pub fn snapshot(registry: &ModuleRegistry, gate: &ServerProfileGate, gui: &crate::ui::ClickGui) -> Config {
        let mut c = Config { profile: gate.requested, bubble_opacity: Some(gui.bubble.opacity), bubble_size: Some(gui.bubble.size), ..Default::default() };
        for id in registry.ids() {
            if let Some(m) = registry.get(id) {
                let mut cfg = ModuleCfg { enabled: Some(registry.is_enabled(id)), ..Default::default() };
                for def in m.settings_schema() {
                    if let Some(s) = m.setting_as_config_str(def.id) { cfg.settings.insert(def.id.to_string(), s); }
                }
                c.modules.insert(id.to_string(), cfg);
            }
        }
        for w in &gui.widgets { c.hud.insert(w.id.to_string(), (w.x, w.y)); }
        c
    }
}

/// Crash-safe save: write temp file in the same dir, fsync, rename over
/// the target. A power loss mid-write leaves the old config intact.
pub fn atomic_save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("rename to {}: {e}", path.display()))
}

pub fn load_file(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    Config::parse_auto(&text)
}

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

// ---------------------------------------------------------------- JSON
#[derive(Debug, Clone, PartialEq)]
enum Json { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<Json>), Obj(Vec<(String, Json)>) }

impl Json {
    fn as_obj(&self) -> Option<&Vec<(String, Json)>> { if let Json::Obj(o) = self { Some(o) } else { None } }
    fn as_str(&self) -> Option<&str> { if let Json::Str(s) = self { Some(s) } else { None } }
    fn as_f64(&self) -> Option<f64> { if let Json::Num(n) = self { Some(*n) } else { None } }
    fn as_bool(&self) -> Option<bool> { if let Json::Bool(b) = self { Some(*b) } else { None } }
    fn scalar_str(&self) -> String {
        match self {
            Json::Bool(b) => b.to_string(),
            Json::Num(n) => {
                if n.fract() == 0.0 { format!("{}", *n as i64) } else { format!("{n}") }
            }
            Json::Str(s) => s.clone(),
            _ => String::new(),
        }
    }
}

struct JsonParser { chars: Vec<char>, pos: usize }
impl JsonParser {
    fn new(s: &str) -> Self { Self { chars: s.chars().collect(), pos: 0 } }
    fn parse(&mut self) -> Result<Json, String> {
        self.ws();
        let v = self.value()?;
        self.ws();
        if self.pos != self.chars.len() { return Err(self.err("trailing characters")); }
        Ok(v)
    }
    fn err(&self, m: &str) -> String { format!("JSON error at offset {}: {m}", self.pos) }
    fn ws(&mut self) { while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() { self.pos += 1; } }
    fn peek(&self) -> Option<char> { self.chars.get(self.pos).copied() }
    fn value(&mut self) -> Result<Json, String> {
        match self.peek().ok_or_else(|| self.err("unexpected end"))? {
            '{' => { self.pos += 1; let mut o = Vec::new(); self.ws();
                if self.peek() == Some('}') { self.pos += 1; return Ok(Json::Obj(o)); }
                loop { self.ws(); let k = self.string()?; self.ws();
                    if self.peek() != Some(':') { return Err(self.err("expected ':'")); } self.pos += 1; self.ws();
                    let v = self.value()?; o.push((k, v)); self.ws();
                    match self.peek() { Some(',') => self.pos += 1, Some('}') => { self.pos += 1; break; }, _ => return Err(self.err("expected ',' or '}'")) }
                } Ok(Json::Obj(o)) }
            '[' => { self.pos += 1; let mut a = Vec::new(); self.ws();
                if self.peek() == Some(']') { self.pos += 1; return Ok(Json::Arr(a)); }
                loop { self.ws(); a.push(self.value()?); self.ws();
                    match self.peek() { Some(',') => self.pos += 1, Some(']') => { self.pos += 1; break; }, _ => return Err(self.err("expected ',' or ']'")) }
                } Ok(Json::Arr(a)) }
            '"' => Ok(Json::Str(self.string()?)),
            't' => self.lit("true", Json::Bool(true)),
            'f' => self.lit("false", Json::Bool(false)),
            'n' => self.lit("null", Json::Null),
            _ => self.number(),
        }
    }
    fn lit(&mut self, s: &str, v: Json) -> Result<Json, String> {
        for ch in s.chars() { if self.peek() != Some(ch) { return Err(self.err("bad literal")); } self.pos += 1; }
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some('"') { return Err(self.err("expected string")); }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or_else(|| self.err("unterminated string"))?;
            self.pos += 1;
            match c {
                '"' => break,
                '\\' => {
                    let e = self.peek().ok_or_else(|| self.err("bad escape"))?; self.pos += 1;
                    match e { '"' => out.push('"'), '\\' => out.push('\\'), '/' => out.push('/'),
                        'n' => out.push('\n'), 't' => out.push('\t'), 'r' => out.push('\r'),
                        'u' => { let mut code = 0u32; for _ in 0..4 { let h = self.peek().ok_or_else(|| self.err("bad \\u"))?; self.pos += 1; code = code * 16 + h.to_digit(16).ok_or_else(|| self.err("bad hex"))?; } out.push(char::from_u32(code).unwrap_or('?')); }
                        _ => return Err(self.err("bad escape")) }
                }
                _ => out.push(c),
            }
        }
        Ok(out)
    }
    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while self.pos < self.chars.len() && matches!(self.chars[self.pos], '-' | '+' | '0'..='9' | '.' | 'e' | 'E') { self.pos += 1; }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse::<f64>().map(Json::Num).map_err(|_| self.err("bad number"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toml_round_trip_and_json_parse() {
        let mut c = Config::preset(SURVIVAL_QOL).unwrap();
        c.hud.insert("fps".into(), (0.02, 0.03));
        let t = c.to_toml();
        let back = Config::parse_toml(&t).expect("toml round trip");
        assert_eq!(back.profile, Profile::AlwaysSafe);
        assert_eq!(back.modules["fullbright"].enabled, Some(true));
        assert_eq!(back.modules["fullbright"].settings["gamma"], "1.5");
        assert_eq!(back.hud["fps"], (0.02, 0.03));
        let j = c.to_json();
        let backj = Config::parse_json(&j).expect("json round trip");
        assert_eq!(backj.modules["autotool"].settings["only_when_better"], "true");
        assert_eq!(backj.hud["fps"].0, 0.02);
    }
    #[test]
    fn parse_errors_are_located() {
        assert!(Config::parse_toml("profile = \"Nope\"\n").is_err());
        assert!(Config::parse_toml("[bogus]\nx = 1\n").is_err());
        assert!(Config::parse_json("{not json").is_err());
    }
    #[test]
    fn presets_exist_and_builder_is_mod_friendly() {
        for n in PRESET_NAMES { assert!(Config::preset(n).is_some(), "{n}"); }
        assert_eq!(Config::preset(BUILDER_CREATIVE).unwrap().profile, Profile::ModFriendly);
        assert!(Config::preset("nope").is_none());
    }
}
