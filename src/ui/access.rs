//! Keyboard focus for all controls, and the description of a window for screen readers.

use super::core::{Id, Key, Ui};
use crate::gfx::*;
use accesskit::{Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, NodeId, Toggled, TreeId, TreeInfo, TreeUpdate};
use std::sync::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// A change of a slider without the mouse.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Nudge {
    Steps(f32),
    To(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Button,
    Check,
    Radio,
    Menu,
    MenuItem,
    Slider,
    Field,
}

/// A control of a window.
#[derive(Clone, PartialEq, Debug)]
pub struct Node {
    pub id: Id,
    pub r: Rect,
    pub role: Role,
    pub name: String,
    /// The state of a check box or of one choice in a group.
    pub on: Option<bool>,
    /// The value, the smallest value and the largest value of a slider.
    pub range: Option<(f32, f32, f32)>,
    /// The content of a text field or the current choice of a menu.
    pub text: String,
    pub enabled: bool,
    /// The Tab key stops at the control.
    pub tab: bool,
    pub layer: u32,
    /// Choices in a row with the same number belong together. The Tab key stops one time for a
    /// group, and the arrow keys go to the other choices.
    pub group: Id,
    /// The scroll area that contains the control.
    pub area: Option<(Id, Rect)>,
}

impl Ui<'_> {
    /// Sets the name of the next control. Labels next to a control use this function.
    pub fn name_next(&mut self, name: &str) {
        self.m.name_next.clear();
        self.m.name_next.push_str(name);
    }

    /// Adds a control to the keyboard order and to the description of the window.
    pub fn node(&mut self, id: Id, r: Rect, role: Role, name: &str) -> &mut Node {
        let next = std::mem::take(&mut self.m.name_next);
        if let Some(i) = self.m.nodes.iter().position(|n| n.id == id) {
            return &mut self.m.nodes[i];
        }
        let name = if name.is_empty() { next } else { name.to_string() };
        let (enabled, layer, area) = (self.enabled, self.layer, self.area);
        self.m.nodes.push(Node { id, r, role, name, on: None, range: None, text: String::new(), enabled, tab: true, layer, group: 0, area });
        self.m.nodes.last_mut().unwrap()
    }

    /// The keyboard or a screen reader operates the control in this frame.
    pub(super) fn activated(&mut self, id: Id) -> bool {
        if !self.enabled {
            return false;
        }
        if self.m.act == Some(id) {
            self.m.act = None;
            return true;
        }
        self.m.kb == Some(id) && self.i.keys.iter().any(|k| (k.vk == VK_SPACE.0 || k.vk == VK_RETURN.0) && !k.ctrl && !k.alt && !k.shift)
    }

    /// The change of a slider from the arrow keys or a screen reader.
    pub(super) fn slider_nudge(&mut self, id: Id) -> Nudge {
        if let Some((_, n)) = self.m.nudge.take_if(|n| n.0 == id) {
            return n;
        }
        if self.m.kb != Some(id) {
            return Nudge::Steps(0.0);
        }
        let steps = self.i.keys.iter().map(|k| match VIRTUAL_KEY(k.vk) {
            VK_RIGHT | VK_UP => 1.0,
            VK_LEFT | VK_DOWN => -1.0,
            _ => 0.0,
        });
        Nudge::Steps(steps.sum())
    }

    /// The control with the keyboard focus takes these keys. The view must not use them also.
    pub(super) fn key_is_taken(&self, vk: VIRTUAL_KEY) -> bool {
        let Some(id) = self.m.kb else { return false };
        match vk {
            VK_SPACE | VK_RETURN => true,
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                self.m.nodes_last.iter().any(|n| n.id == id && matches!(n.role, Role::Slider | Role::Radio))
            }
            _ => false,
        }
    }

    /// Moves the keyboard focus and draws its mark. Runs one time at the end of a frame.
    pub(super) fn navigate(&mut self) {
        // A popover hides the controls below it.
        let top = self.m.nodes.iter().map(|n| n.layer).max().unwrap_or(0);
        if self.i.pressed || (top == 0 && self.i.keys.iter().any(|k| k.vk == VK_ESCAPE.0)) {
            self.m.kb = None;
        }
        let cur = self.m.focus.or(self.m.kb);
        // A text editor that is not a control uses the keys itself.
        let editor = self.m.focus.is_some_and(|f| !self.m.nodes.iter().any(|n| n.id == f));
        if (self.nav || cur.is_some()) && !editor {
            let usable = |n: &&Node| n.enabled && n.tab && n.layer == top && (self.nav || n.role == Role::Field);
            let v: Vec<&Node> = self.m.nodes.iter().filter(usable).collect();
            let to = self.i.keys.iter().filter(|k| !k.ctrl && !k.alt).find_map(|k| next_control(&v, cur, k));
            if let Some(to) = to.cloned() {
                self.set_keyboard(&to);
            }
        }
        if let Some(id) = self.m.kb.filter(|_| self.nav) {
            match self.m.nodes.iter().find(|n| n.id == id) {
                Some(n) => {
                    let (r, area) = (n.r.inset(-3.0), n.area);
                    let draw = || {
                        let rad = 6.0f32.min(r.h() / 2.0);
                        self.c.stroke_round(r, rad, 2.0, self.th.text);
                        self.c.stroke_round(r.inset(1.5), rad - 1.5, 1.0, self.th.bg);
                    };
                    match area {
                        Some((_, a)) => self.c.clip(a, draw),
                        None => draw(),
                    }
                }
                None => self.m.kb = None,
            }
        }
        self.m.nodes_last = std::mem::take(&mut self.m.nodes);
    }

    fn set_keyboard(&mut self, to: &Node) {
        if to.role == Role::Field {
            self.m.kb = None;
            self.m.focus_next = Some(to.id);
        } else {
            self.m.focus = None;
            self.m.kb = Some(to.id);
        }
        if let Some((area, view)) = to.area {
            let d = if to.r.b > view.b - 24.0 {
                to.r.b - view.b + 60.0
            } else if to.r.t < view.t + 24.0 {
                to.r.t - view.t - 60.0
            } else {
                0.0
            };
            if d != 0.0 {
                // The scroll area limits the value in the next frame.
                *self.m.scroll.entry(area).or_insert(0.0) += d;
            }
        }
        self.animating = true;
    }
}

/// Finds the control that gets the focus after a key.
fn next_control<'a>(v: &[&'a Node], cur: Option<Id>, k: &Key) -> Option<&'a Node> {
    let same = |a: &Node, b: &Node| a.role == Role::Radio && b.role == Role::Radio && a.group == b.group;
    let groups: Vec<&[&Node]> = v.chunk_by(|a, b| same(a, b)).collect();
    let at = groups.iter().position(|g| g.iter().any(|n| Some(n.id) == cur));
    let dir = match VIRTUAL_KEY(k.vk) {
        VK_TAB => {
            let n = groups.len();
            let to = match (at, k.shift) {
                (Some(i), false) => (i + 1) % n,
                (Some(i), true) => (i + n - 1) % n,
                (None, false) => 0,
                (None, true) => n.checked_sub(1)?,
            };
            let g = groups.get(to)?;
            return g.iter().find(|n| n.on == Some(true)).or(g.first()).copied();
        }
        VK_LEFT => pt(-1.0, 0.0),
        VK_RIGHT => pt(1.0, 0.0),
        VK_UP => pt(0.0, -1.0),
        VK_DOWN => pt(0.0, 1.0),
        _ => return None,
    };
    // The nearest choice of the group in this direction, or else the next one in the list.
    let g = groups[at?];
    let i = g.iter().position(|n| Some(n.id) == cur)?;
    if g[i].role != Role::Radio {
        return None;
    }
    let from = g[i].r.center();
    let cost = |n: &Node| {
        let d = n.r.center() - from;
        let (along, side) = (d.x * dir.x + d.y * dir.y, (d.x * dir.y + d.y * dir.x).abs());
        (along > 1.0).then_some(along + 3.0 * side)
    };
    let near = g.iter().filter_map(|n| Some((cost(n)?, *n))).min_by(|a, b| a.0.total_cmp(&b.0));
    let step = if dir.x + dir.y > 0.0 { i.checked_add(1) } else { i.checked_sub(1) };
    near.map(|n| n.1).or_else(|| g.get(step?).copied())
}

// --- Screen readers ---

/// The message that a window gets when a screen reader wants to operate a control.
pub const WM_ACCESS: u32 = WM_APP + 40;
static REQUESTS: Mutex<Vec<(isize, ActionRequest)>> = Mutex::new(vec![]);
const ROOT: NodeId = NodeId(1);

struct Handler(isize);
impl ActionHandler for Handler {
    fn do_action(&mut self, r: ActionRequest) {
        REQUESTS.lock().unwrap().push((self.0, r));
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as _)), WM_ACCESS, WPARAM(0), LPARAM(0));
        }
    }
}

/// The connection of one window to UI Automation. It does nothing before a program asks.
pub struct Access(accesskit_windows::Adapter);

struct Initial(Option<TreeUpdate>);
impl ActivationHandler for Initial {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.take()
    }
}

impl Access {
    pub fn new(h: HWND) -> Access {
        Access(accesskit_windows::Adapter::new(h, false, Handler(h.0 as isize)))
    }
    /// Answers WM_GETOBJECT. `tree` is the current state of the window.
    pub fn answer(&mut self, wp: WPARAM, lp: LPARAM, tree: TreeUpdate) -> Option<impl Into<LRESULT>> {
        self.0.handle_wm_getobject(wp, lp, &mut Initial(Some(tree)))
    }
    /// Sends the new state. The caller must raise the events when it holds no locks.
    pub fn update(&mut self, tree: impl FnOnce() -> TreeUpdate) -> Option<accesskit_windows::QueuedEvents> {
        self.0.update_if_active(tree)
    }
    pub fn focus(&mut self, on: bool) -> Option<accesskit_windows::QueuedEvents> {
        self.0.update_window_focus_state(on)
    }
}

/// Describes a window. `k` converts drawing units to pixels.
pub fn tree(title: &str, nodes: &[Node], focus: Option<Id>, k: f32) -> TreeUpdate {
    let mut root = accesskit::Node::new(accesskit::Role::Window);
    root.set_label(title);
    root.set_children(nodes.iter().map(|n| NodeId(n.id)).collect::<Vec<_>>());
    let mut out = vec![(ROOT, root)];
    for n in nodes {
        let mut a = accesskit::Node::new(match n.role {
            Role::Button => accesskit::Role::Button,
            Role::Check => accesskit::Role::CheckBox,
            Role::Radio => accesskit::Role::RadioButton,
            Role::Menu => accesskit::Role::ComboBox,
            Role::MenuItem => accesskit::Role::MenuItem,
            Role::Slider => accesskit::Role::Slider,
            Role::Field => accesskit::Role::TextInput,
        });
        a.set_label(n.name.as_str());
        let r = n.r.scale(k);
        a.set_bounds(accesskit::Rect { x0: r.l as f64, y0: r.t as f64, x1: r.r as f64, y1: r.b as f64 });
        if let Some(on) = n.on {
            a.set_toggled(if on { Toggled::True } else { Toggled::False });
        }
        if !n.text.is_empty() {
            a.set_value(n.text.as_str());
        }
        if let Some((v, min, max)) = n.range {
            a.set_numeric_value(v as f64);
            a.set_min_numeric_value(min as f64);
            a.set_max_numeric_value(max as f64);
            a.add_action(Action::Increment);
            a.add_action(Action::Decrement);
            a.add_action(Action::SetValue);
        }
        if n.enabled {
            a.add_action(Action::Focus);
            a.add_action(match n.role {
                Role::Slider | Role::Field => Action::SetValue,
                _ => Action::Click,
            });
            if n.role == Role::Menu {
                a.set_expanded(false);
                a.add_action(Action::Expand);
            }
        } else {
            a.set_disabled();
        }
        out.push((NodeId(n.id), a));
    }
    let focus = focus.filter(|f| nodes.iter().any(|n| n.id == *f)).map_or(ROOT, NodeId);
    TreeUpdate { nodes: out, tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT, focus }
}

impl super::core::Mem {
    /// Takes the waiting requests of screen readers for a window.
    pub fn take_requests(&mut self, h: isize) {
        let all = std::mem::take(&mut *REQUESTS.lock().unwrap());
        let (mine, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.0 == h);
        REQUESTS.lock().unwrap().extend(rest);
        for (_, r) in mine {
            let id = r.target_node.0;
            match r.action {
                Action::Click | Action::Expand => self.act = Some(id),
                Action::Focus if self.nodes_last.iter().any(|n| n.id == id && n.role == Role::Field) => self.focus_next = Some(id),
                Action::Focus => (self.focus, self.kb) = (None, Some(id)),
                Action::Increment => self.nudge = Some((id, Nudge::Steps(1.0))),
                Action::Decrement => self.nudge = Some((id, Nudge::Steps(-1.0))),
                Action::SetValue => match r.data {
                    Some(ActionData::NumericValue(v)) => self.nudge = Some((id, Nudge::To(v as f32))),
                    Some(ActionData::Value(s)) => self.typed = Some((id, s.to_string())),
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: Id, role: Role, x: f32, y: f32, on: bool) -> Node {
        let r = rect(x, y, 10.0, 10.0);
        Node { id, r, role, name: String::new(), on: Some(on), range: None, text: String::new(), enabled: true, tab: true, layer: 0, group: 0, area: None }
    }

    #[test]
    fn keys_move_the_focus() {
        // A button, a grid of four choices with the last one selected, and a slider.
        let v = [
            node(1, Role::Button, 0.0, 0.0, false),
            node(2, Role::Radio, 0.0, 20.0, false),
            node(3, Role::Radio, 20.0, 20.0, false),
            node(4, Role::Radio, 0.0, 40.0, false),
            node(5, Role::Radio, 20.0, 40.0, true),
            node(6, Role::Slider, 0.0, 60.0, false),
        ];
        let v: Vec<&Node> = v.iter().collect();
        let go = |cur: Option<Id>, vk: VIRTUAL_KEY, shift: bool| {
            next_control(&v, cur, &Key { vk: vk.0, ctrl: false, shift, alt: false, repeat: false }).map(|n| n.id)
        };
        assert_eq!(go(None, VK_TAB, false), Some(1));
        assert_eq!(go(None, VK_TAB, true), Some(6));
        assert_eq!(go(Some(1), VK_TAB, false), Some(5));
        assert_eq!(go(Some(3), VK_TAB, false), Some(6));
        assert_eq!(go(Some(6), VK_TAB, false), Some(1));
        assert_eq!(go(Some(5), VK_UP, false), Some(3));
        assert_eq!(go(Some(5), VK_LEFT, false), Some(4));
        assert_eq!(go(Some(3), VK_RIGHT, false), Some(4));
        assert_eq!(go(Some(2), VK_LEFT, false), None);
        assert_eq!(go(Some(6), VK_LEFT, false), None);
        assert_eq!(go(Some(1), VK_DOWN, false), None);
    }
}
