//! ClickGUI / floating bubble / HUD-editor state machine.
//! Renderer-independent: this module only mutates state from input
//! events and emits `DrawCmd`s. Touch, keyboard and gamepad all funnel
//! into `InputEvent`, so every modality exercises the same transitions.

use crate::module::Category;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InputEvent {
    TouchDown { id: u32, x: f32, y: f32 },
    TouchMove { id: u32, x: f32, y: f32 },
    TouchUp { id: u32, x: f32, y: f32 },
    KeyEscape,
    KeyEnter,
    KeyBackspace,
    Char(char),
    /// D-pad / left stick discrete steps: dx, dy in {-1,0,1}.
    NavStep { dx: i32, dy: i32 },
    /// Controller face button (confirm) / shoulder (cycle tab).
    Confirm,
    TabCycle(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMode {
    /// Only the quick-toggle bubble is on screen.
    BubbleOnly,
    /// ClickGUI open on a category tab.
    ClickGui,
    /// ClickGUI open, dragging HUD widgets on a snap grid.
    HudEditor,
}

/// Floating quick-toggle bubble. Position is screen-normalized (0..=1)
/// so it survives rotation/resolution changes; rendering scales it.
#[derive(Debug, Clone, Copy)]
pub struct Bubble {
    pub x: f32,
    pub y: f32,
    pub size: f32,    // normalized diameter, default ~56dp on a phone
    pub opacity: f32, // 0.25..=1.0
    pub edge_snap: bool,
    dragging: Option<(u32, f32, f32)>, // (touch id, grab dx, dy)
    down_at: Option<(u32, f32, f32)>,  // for tap detection
}

pub const BUBBLE_EDGE_MARGIN: f32 = 0.06;

impl Default for Bubble {
    fn default() -> Self {
        Self { x: 0.03, y: 0.45, size: 0.075, opacity: 0.85, edge_snap: true, dragging: None, down_at: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BubbleAction { None, OpenMenu }

impl Bubble {
    pub fn clamp(&mut self) {
        self.size = self.size.clamp(0.04, 0.16);
        self.opacity = self.opacity.clamp(0.25, 1.0);
        let m = 0.01;
        self.x = self.x.clamp(m, 1.0 - self.size - m);
        self.y = self.y.clamp(m, 1.0 - self.size - m);
        if self.edge_snap {
            if self.x < BUBBLE_EDGE_MARGIN { self.x = 0.01; }
            if self.x + self.size > 1.0 - BUBBLE_EDGE_MARGIN { self.x = 1.0 - self.size - 0.01; }
        }
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.size && y >= self.y && y <= self.y + self.size
    }

    /// Returns `OpenMenu` on a tap (press+release inside, minimal move).
    pub fn handle(&mut self, ev: &InputEvent) -> BubbleAction {
        match *ev {
            InputEvent::TouchDown { id, x, y } if self.contains(x, y) => {
                self.dragging = Some((id, x - self.x, y - self.y));
                self.down_at = Some((id, x, y));
                BubbleAction::None
            }
            InputEvent::TouchMove { id, x, y } => {
                if let Some((did, dx, dy)) = self.dragging {
                    if did == id { self.x = x - dx; self.y = y - dy; self.clamp(); }
                }
                BubbleAction::None
            }
            InputEvent::TouchUp { id, x, y } => {
                let was_drag = self.dragging.take();
                let down = self.down_at.take();
                if let (Some((did, _, _)), Some((_, dx0, dy0))) = (was_drag, down) {
                    if did == id && (x - dx0).abs() < 0.01 && (y - dy0).abs() < 0.01 && self.contains(x, y) {
                        return BubbleAction::OpenMenu;
                    }
                }
                self.clamp();
                BubbleAction::None
            }
            _ => BubbleAction::None,
        }
    }
}

/// Feather-style HUD widget in normalized screen space.
#[derive(Debug, Clone, PartialEq)]
pub struct HudWidget {
    pub id: &'static str,
    pub label: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub enabled: bool,
}

impl HudWidget {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

pub const HUD_GRID: f32 = 0.01; // snap-to-grid pitch (normalized)

#[derive(Debug, Clone)]
pub struct ClickGui {
    pub mode: UiMode,
    pub bubble: Bubble,
    pub active_tab: Category,
    pub search: String,
    pub search_focused: bool,
    /// Index into the *currently filtered* module list (keyboard/pad nav).
    pub selected: usize,
    pub scroll: usize,
    /// Modules whose settings row is expanded.
    pub expanded: Vec<&'static str>,
    pub widgets: Vec<HudWidget>,
    /// (touch id, widget index, grab dx, dy) while dragging in the editor.
    dragging_widget: Option<(u32, usize, f32, f32)>,
    /// Last filtered list, refreshed by the runtime each frame it changes.
    pub visible: Vec<&'static str>,
}

impl Default for ClickGui {
    fn default() -> Self {
        Self {
            mode: UiMode::BubbleOnly,
            bubble: Bubble::default(),
            active_tab: Category::RenderHud,
            search: String::new(),
            search_focused: false,
            selected: 0,
            scroll: 0,
            expanded: Vec::new(),
            widgets: default_widgets(),
            dragging_widget: None,
            visible: Vec::new(),
        }
    }
}

pub fn default_widgets() -> Vec<HudWidget> {
    let w = |id, label, x, y, w, h| HudWidget { id, label, x, y, w, h, enabled: true };
    vec![
        w("fps", "FPS", 0.01, 0.01, 0.09, 0.035),
        w("ping", "Ping", 0.11, 0.01, 0.09, 0.035),
        w("coords", "Coords / Facing", 0.01, 0.055, 0.16, 0.035),
        w("cps", "CPS", 0.01, 0.10, 0.08, 0.035),
        w("armor", "Armor / Potion", 0.78, 0.85, 0.20, 0.09),
        w("keystrokes", "Keystrokes", 0.01, 0.78, 0.12, 0.14),
        w("zoom", "Zoom", 0.45, 0.92, 0.10, 0.035),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiAction {
    None,
    /// Toggle module under the selection / tapped row.
    ToggleSelected,
}

impl ClickGui {
    pub fn is_open(&self) -> bool { self.mode != UiMode::BubbleOnly }

    pub fn open(&mut self) {
        self.mode = UiMode::ClickGui;
        self.selected = 0;
        self.scroll = 0;
    }
    pub fn close(&mut self) {
        self.mode = UiMode::BubbleOnly;
        self.search.clear();
        self.search_focused = false;
        self.dragging_widget = None;
    }
    pub fn enter_hud_editor(&mut self) { if self.is_open() { self.mode = UiMode::HudEditor; } }
    pub fn exit_hud_editor(&mut self) { if self.mode == UiMode::HudEditor { self.mode = UiMode::ClickGui; } }

    pub fn refresh_visible(&mut self, ids: Vec<&'static str>) {
        self.visible = ids;
        if self.selected >= self.visible.len() { self.selected = self.visible.len().saturating_sub(1); }
    }
    pub fn selected_id(&self) -> Option<&'static str> { self.visible.get(self.selected).copied() }

    pub fn type_char(&mut self, c: char) {
        if self.search_focused && !c.is_control() {
            self.search.push(c);
            self.selected = 0;
            self.scroll = 0;
        }
    }
    pub fn backspace(&mut self) {
        if self.search_focused {
            self.search.pop();
            self.selected = 0;
        }
    }

    pub fn cycle_tab(&mut self, dir: i32) {
        let all = Category::ALL;
        let i = all.iter().position(|c| *c == self.active_tab).unwrap_or(0) as i32;
        let n = all.len() as i32;
        self.active_tab = all[((i + dir).rem_euclid(n)) as usize];
        self.selected = 0;
        self.scroll = 0;
    }

    fn nav(&mut self, dx: i32, dy: i32) {
        if self.visible.is_empty() { return; }
        let len = self.visible.len() as i32;
        let mut s = self.selected as i32;
        // dy steps rows; dx jumps by a "page" of 5 (shoulder-like behaviour).
        s = (s + dy + dx * 5).clamp(0, len - 1);
        self.selected = s as usize;
        if self.selected < self.scroll { self.scroll = self.selected; }
        if self.selected >= self.scroll + 8 { self.scroll = self.selected - 7; }
    }

    fn toggle_expanded(&mut self, id: &'static str) {
        if let Some(pos) = self.expanded.iter().position(|x| *x == id) {
            self.expanded.remove(pos);
        } else {
            self.expanded.push(id);
        }
    }

    fn snap(v: f32) -> f32 { (v / HUD_GRID).round() * HUD_GRID }

    /// Central input router. Bubble gets first claim in `BubbleOnly`;
    /// in the editor, widget drags claim touches before anything else.
    pub fn handle(&mut self, ev: &InputEvent) -> UiAction {
        match self.mode {
            UiMode::BubbleOnly => match ev {
                // Controller/keyboard activation: Confirm (gamepad face
                // button) or Enter opens the menu from the bubble.
                InputEvent::Confirm | InputEvent::KeyEnter => { self.open(); UiAction::None }
                _ => match self.bubble.handle(ev) {
                    BubbleAction::OpenMenu => { self.open(); UiAction::None }
                    BubbleAction::None => UiAction::None,
                },
            },
            UiMode::HudEditor => {
                match *ev {
                    InputEvent::TouchDown { id, x, y } => {
                        if let Some((i, w)) = self.widgets.iter().enumerate().find(|(_, w)| w.contains(x, y)) {
                            self.dragging_widget = Some((id, i, x - w.x, y - w.y));
                        }
                    }
                    InputEvent::TouchMove { id, x, y } => {
                        if let Some((did, i, dx, dy)) = self.dragging_widget {
                            if did == id {
                                let w = &mut self.widgets[i];
                                // Snap first, then re-clamp: snapping a maxed-out
                                // coordinate can round it back off-screen.
                                w.x = Self::snap(x - dx).clamp(0.0, 1.0 - w.w);
                                w.y = Self::snap(y - dy).clamp(0.0, 1.0 - w.h);
                            }
                        }
                    }
                    InputEvent::TouchUp { id, .. } => {
                        if self.dragging_widget.map(|(d, ..)| d) == Some(id) { self.dragging_widget = None; }
                    }
                    InputEvent::KeyEscape | InputEvent::Confirm => self.exit_hud_editor(),
                    _ => {}
                }
                UiAction::None
            }
            UiMode::ClickGui => {
                match *ev {
                    InputEvent::KeyEscape => {
                        if self.search_focused { self.search_focused = false; }
                        else { self.close(); }
                    }
                    InputEvent::Char(c) => self.type_char(c),
                    InputEvent::KeyBackspace => self.backspace(),
                    InputEvent::NavStep { dx, dy } => self.nav(dx, dy),
                    InputEvent::TabCycle(d) => self.cycle_tab(d),
                    InputEvent::Confirm | InputEvent::KeyEnter => return UiAction::ToggleSelected,
                    InputEvent::TouchDown { id, x, y } => {
                        // Tap on bubble toggles shut; taps elsewhere are
                        // routed by the renderer to row hit-testing, which
                        // calls `tap_row`. Drag still works via bubble.
                        let _ = (id, x, y);
                        let _ = self.bubble.handle(ev);
                    }
                    _ => {}
                }
                UiAction::None
            }
        }
    }

    /// Renderer hit-test callback: user tapped row `index` of `visible`.
    pub fn tap_row(&mut self, index: usize) -> UiAction {
        if let Some(id) = self.visible.get(index).copied() {
            self.selected = index;
            self.toggle_expanded(id);
            UiAction::ToggleSelected
        } else { UiAction::None }
    }

    pub fn reset_widget_layout(&mut self) { self.widgets = default_widgets(); }

    pub fn widget(&self, id: &str) -> Option<&HudWidget> { self.widgets.iter().find(|w| w.id == id) }
    pub fn widget_mut(&mut self, id: &str) -> Option<&mut HudWidget> { self.widgets.iter_mut().find(|w| w.id == id) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bubble_tap_opens_and_drag_snaps_to_edge() {
        let mut b = Bubble::default();
        let (cx, cy) = (b.x + b.size / 2.0, b.y + b.size / 2.0);
        b.handle(&InputEvent::TouchDown { id: 1, x: cx, y: cy });
        assert_eq!(b.handle(&InputEvent::TouchUp { id: 1, x: cx, y: cy }), BubbleAction::OpenMenu);
        // Drag far left: must clamp + edge-snap, never leave the screen.
        let mut b2 = Bubble::default();
        b2.handle(&InputEvent::TouchDown { id: 2, x: b2.x + 0.01, y: b2.y + 0.01 });
        b2.handle(&InputEvent::TouchMove { id: 2, x: -5.0, y: 0.5 });
        assert!(b2.x >= 0.0 && b2.x + b2.size <= 1.0);
        b2.handle(&InputEvent::TouchUp { id: 2, x: -5.0, y: 0.5 });
        assert_eq!(b2.x, 0.01, "left edge snap");
    }
    #[test]
    fn bubble_opacity_and_size_clamped() {
        let mut b = Bubble { opacity: 99.0, size: 9.0, ..Bubble::default() };
        b.clamp();
        assert_eq!(b.opacity, 1.0);
        assert!(b.size <= 0.16);
    }
    #[test]
    fn gui_keyboard_flow_search_nav_toggle_escape() {
        let mut g = ClickGui::default();
        g.handle(&InputEvent::TouchDown { id: 1, x: g.bubble.x + 0.01, y: g.bubble.y + 0.01 });
        g.handle(&InputEvent::TouchUp { id: 1, x: g.bubble.x + 0.01, y: g.bubble.y + 0.01 });
        assert_eq!(g.mode, UiMode::ClickGui);
        g.refresh_visible(vec!["fullbright", "freecam", "autotool"]);
        g.search_focused = true;
        g.type_char('f');
        g.type_char('r');
        assert_eq!(g.search, "fr");
        g.handle(&InputEvent::NavStep { dx: 0, dy: 1 });
        assert_eq!(g.selected_id(), Some("freecam"));
        assert_eq!(g.handle(&InputEvent::Confirm), UiAction::ToggleSelected);
        g.handle(&InputEvent::KeyEscape); // unfocus search first
        assert_eq!(g.mode, UiMode::ClickGui);
        g.handle(&InputEvent::KeyEscape);
        assert_eq!(g.mode, UiMode::BubbleOnly);
        assert!(g.search.is_empty(), "closing clears the Navigator query");
    }
    #[test]
    fn hud_editor_drag_snaps_to_grid_and_clamps() {
        let mut g = ClickGui::default();
        g.open();
        g.enter_hud_editor();
        let (x0, y0) = (g.widgets[0].x, g.widgets[0].y);
        g.handle(&InputEvent::TouchDown { id: 7, x: x0 + 0.01, y: y0 + 0.01 });
        g.handle(&InputEvent::TouchMove { id: 7, x: 0.3333, y: 0.7777 });
        let w = &g.widgets[0];
        assert!(((w.x / HUD_GRID).fract()).abs() < 1e-4, "x snapped to grid: {}", w.x);
        assert!(((w.y / HUD_GRID).fract()).abs() < 1e-4, "y snapped to grid: {}", w.y);
        g.handle(&InputEvent::TouchMove { id: 7, x: 99.0, y: 99.0 });
        let w = &g.widgets[0];
        assert!(w.x + w.w <= 1.0001 && w.y + w.h <= 1.0001, "clamped on screen");
        g.handle(&InputEvent::TouchUp { id: 7, x: 99.0, y: 99.0 });
        g.handle(&InputEvent::KeyEscape);
        assert_eq!(g.mode, UiMode::ClickGui);
    }
    #[test]
    fn tab_cycle_wraps() {
        let mut g = ClickGui::default();
        g.cycle_tab(-1);
        assert_eq!(g.active_tab, Category::SystemSafety);
        g.cycle_tab(1);
        assert_eq!(g.active_tab, Category::RenderHud);
    }
}
