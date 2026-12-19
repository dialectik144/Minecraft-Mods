//! Module registry: catalog, enable state, pinning, fuzzy Navigator search.

use crate::module::*;
use std::collections::HashSet;

pub struct ModuleEntry {
    pub module: Box<dyn Module>,
    pub enabled: bool,
    pub pinned: bool,
}

pub struct ModuleRegistry {
    entries: Vec<ModuleEntry>,
}

impl Default for ModuleRegistry { fn default() -> Self { Self::new() } }

impl ModuleRegistry {
    pub fn new() -> Self { Self { entries: Vec::new() } }

    pub fn register(&mut self, module: Box<dyn Module>) {
        debug_assert!(!self.entries.iter().any(|e| e.module.id() == module.id()),
            "duplicate module id: {}", module.id());
        self.entries.push(ModuleEntry { module, enabled: false, pinned: false });
    }

    pub fn len(&self) -> usize { self.entries.len() }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }
    pub fn ids(&self) -> Vec<&'static str> { self.entries.iter().map(|e| e.module.id()).collect() }

    fn entry_mut(&mut self, id: &str) -> Option<&mut ModuleEntry> {
        self.entries.iter_mut().find(|e| e.module.id() == id)
    }
    pub fn get(&self, id: &str) -> Option<&dyn Module> {
        self.entries.iter().find(|e| e.module.id() == id).map(|e| &*e.module)
    }
    pub fn is_enabled(&self, id: &str) -> bool {
        self.entries.iter().find(|e| e.module.id() == id).map(|e| e.enabled).unwrap_or(false)
    }
    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        if let Some(e) = self.entry_mut(id) { e.pinned = pinned; }
    }
    pub fn is_pinned(&self, id: &str) -> bool {
        self.entries.iter().find(|e| e.module.id() == id).map(|e| e.pinned).unwrap_or(false)
    }
    pub fn pinned_ids(&self) -> Vec<&'static str> {
        self.entries.iter().filter(|e| e.pinned).map(|e| e.module.id()).collect()
    }

    /// Enable/disable with lifecycle hooks. Returns `false` for unknown id.
    pub fn set_enabled(&mut self, id: &str, on: bool, world: &mut dyn WorldView) -> bool {
        match self.entry_mut(id) {
            Some(e) if e.enabled != on => {
                e.enabled = on;
                let m = &mut *e.module;
                if on { m.on_enable(world) } else { m.on_disable(world) }
                true
            }
            Some(_) => true,
            None => false,
        }
    }

    pub fn toggle(&mut self, id: &str, world: &mut dyn WorldView) -> bool {
        let cur = self.is_enabled(id);
        self.set_enabled(id, !cur, world)
    }

    pub fn set_setting(&mut self, id: &str, key: &str, v: SettingValue) -> Result<(), String> {
        let e = self.entry_mut(id).ok_or_else(|| format!("unknown module {id:?}"))?;
        e.module.set_setting(key, v)
    }

    /// Tick every enabled module. Iteration order is registration order
    /// (stable, allocation-free).
    pub fn tick(&mut self, world: &mut dyn WorldView, dt: f32, sink: &mut dyn DrawSink) {
        for e in &mut self.entries {
            if e.enabled { e.module.on_tick(world, dt, sink); }
        }
    }

    /// Navigator search. Empty query = whole catalog in category order.
    /// Otherwise case-insensitive subsequence fuzzy match over name,
    /// id, category label and tags; pinned matches win ties.
    /// Editor-time API: allocates its result list (never called per frame).
    pub fn search(&self, query: &str) -> Vec<&'static str> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            let mut out: Vec<&'static str> = Vec::with_capacity(self.entries.len());
            for cat in Category::ALL {
                for e in &self.entries {
                    if e.module.category() == cat { out.push(e.module.id()); }
                }
            }
            return out;
        }
        let mut scored: Vec<(i64, bool, &'static str)> = Vec::new();
        for e in &self.entries {
            if let Some(s) = fuzzy_score(&q, e.module.name())
                .max_with(|| fuzzy_score(&q, e.module.id()))
                .max_with(|| fuzzy_score(&q, e.module.category().label()))
                .max_with(|| e.module.tags().iter().filter_map(|t| fuzzy_score(&q, t)).max())
            {
                // Field bonuses: exact-name-prefix beats tag-only hits.
                let bonus = if e.module.name().to_ascii_lowercase().starts_with(&q) { 100 } else { 0 };
                scored.push((s + bonus, e.pinned, e.module.id()));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        scored.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Modules grouped by category (for tabbed ClickGUI), in search order.
    pub fn by_category(&self, cat: Category) -> Vec<&'static str> {
        self.entries.iter().filter(|e| e.module.category() == cat).map(|e| e.module.id()).collect()
    }

    #[allow(dead_code)]
    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut ModuleEntry> {
        self.entries.iter_mut()
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = &ModuleEntry> + '_ {
        self.entries.iter()
    }
    #[allow(dead_code)]
    pub(crate) fn enabled_ids(&self) -> HashSet<&'static str> {
        self.entries.iter().filter(|e| e.enabled).map(|e| e.module.id()).collect()
    }
}

trait MaxWith<T: Ord> { fn max_with<F: FnOnce() -> Option<T>>(self, f: F) -> Option<T>; }
impl<T: Ord> MaxWith<T> for Option<T> {
    fn max_with<F: FnOnce() -> Option<T>>(self, f: F) -> Option<T> {
        match (self, f()) {
            (None, b) => b,
            (Some(a), None) => Some(a),
            (Some(a), Some(b)) => Some(a.max(b)),
        }
    }
}

/// Subsequence fuzzy score: every query char must appear in order.
/// Word-boundary and consecutive hits score higher. `None` = no match.
pub fn fuzzy_score(query_lower: &str, text: &str) -> Option<i64> {
    if query_lower.is_empty() { return Some(0); }
    let text_l = text.to_ascii_lowercase();
    let mut score: i64 = 0;
    let mut ti = text_l.char_indices().peekable();
    let mut prev_matched = false;
    for qc in query_lower.chars() {
        let mut found = false;
        while let Some((idx, tc)) = ti.next() {
            if tc == qc {
                score += 10;
                if prev_matched { score += 5; }
                if idx == 0 || text_l.as_bytes()[idx - 1] == b' ' || text_l.as_bytes()[idx - 1] == b'-' {
                    score += 8;
                }
                prev_matched = true;
                found = true;
                break;
            } else {
                prev_matched = false;
            }
        }
        if !found { return None; }
    }
    Some(score)
}
