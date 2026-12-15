//! Tabs and splits as a binary tree of panes. Geometry only, no rendering.

pub type PaneId = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.x + self.w)
            && y < f64::from(self.y + self.h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// Panes side by side.
    Horizontal,
    /// Panes stacked.
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug)]
enum Node {
    Pane(PaneId),
    Split { axis: Axis, ratio: f32, children: Box<[Node; 2]> },
}

impl Node {
    /// Applies `f` to the node holding `pane`.
    fn find(&mut self, pane: PaneId, f: &mut dyn FnMut(&mut Node)) -> bool {
        match self {
            Node::Pane(id) if *id == pane => {
                f(self);
                true
            }
            Node::Pane(_) => false,
            Node::Split { children, .. } => children.iter_mut().any(|c| c.find(pane, f)),
        }
    }

    /// Removes `pane`, letting its sibling take the space.
    fn remove(self, pane: PaneId) -> Option<Node> {
        match self {
            Node::Pane(id) => (id != pane).then_some(Node::Pane(id)),
            Node::Split { axis, ratio, children } => {
                let [a, b] = *children;
                match (a.remove(pane), b.remove(pane)) {
                    (Some(a), Some(b)) => {
                        Some(Node::Split { axis, ratio, children: Box::new([a, b]) })
                    }
                    (one, other) => one.or(other),
                }
            }
        }
    }

    fn layout(&self, r: Rect, gap: u32, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Node::Pane(id) => out.push((*id, r)),
            Node::Split { children, .. } => {
                let mut parts = Vec::new();
                self.children_areas(r, gap, &mut parts);
                for (child, area) in children.iter().zip(parts) {
                    child.layout(area, gap, out);
                }
            }
        }
    }

    /// Where the two halves of a split go. Nothing for a single pane.
    fn children_areas(&self, r: Rect, gap: u32, out: &mut Vec<Rect>) {
        let Node::Split { axis, ratio, .. } = self else { return };
        let total = if *axis == Axis::Horizontal { r.w } else { r.h };
        let space = total.saturating_sub(gap);
        let first = (space as f32 * ratio).round() as u32;
        let rest = space - first.min(space);
        let (a, b) = match axis {
            Axis::Horizontal => {
                (Rect { w: first, ..r }, Rect { x: r.x + first + gap, w: rest, ..r })
            }
            Axis::Vertical => (Rect { h: first, ..r }, Rect { y: r.y + first + gap, h: rest, ..r }),
        };
        out.extend([a, b]);
    }

    fn contains(&self, pane: PaneId) -> bool {
        match self {
            Node::Pane(id) => *id == pane,
            Node::Split { children, .. } => children.iter().any(|c| c.contains(pane)),
        }
    }

    /// Visits dividers in order, with the axis, the area they split and the gap
    /// between the panes.
    fn dividers(&self, r: Rect, gap: u32, f: &mut dyn FnMut(Axis, Rect, Rect)) {
        let Node::Split { axis, children, .. } = self else { return };
        let mut parts = Vec::new();
        self.children_areas(r, gap, &mut parts);
        let [a, b] = [parts[0], parts[1]];
        let line = match axis {
            Axis::Horizontal => Rect { x: a.x + a.w, w: gap, ..r },
            Axis::Vertical => Rect { y: a.y + a.h, h: gap, ..r },
        };
        f(*axis, r, line);
        children[0].dividers(a, gap, f);
        children[1].dividers(b, gap, f);
    }

    /// The split that comes `index`th when visited like in `dividers`.
    fn split_at(&mut self, index: &mut usize) -> Option<&mut f32> {
        let Node::Split { ratio, children, .. } = self else { return None };
        if *index == 0 {
            return Some(ratio);
        }
        *index -= 1;
        let [a, b] = &mut **children;
        match a.split_at(index) {
            Some(found) => Some(found),
            None => b.split_at(index),
        }
    }

    /// Moves the nearest divider along `axis` that has `pane` beside it.
    fn resize(&mut self, pane: PaneId, axis: Axis, delta: f32) -> bool {
        let Node::Split { axis: own, ratio, children } = self else { return false };
        let Some(side) = children.iter().position(|c| c.contains(pane)) else { return false };
        if children[side].resize(pane, axis, delta) {
            return true;
        }
        if *own != axis {
            return false;
        }
        *ratio = (*ratio + delta).clamp(0.1, 0.9);
        true
    }
}

#[derive(Debug)]
pub struct Tab {
    root: Node,
    pub focus: PaneId,
    /// Show only the focused pane.
    pub zoomed: bool,
    /// Given by the user; overrides the automatic title.
    pub name: Option<String>,
    /// Index into the application's tab colours; zero is none.
    pub color: u8,
}

/// A line between two panes that can be dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    index: usize,
    pub axis: Axis,
    area: Rect,
}

impl Tab {
    fn new(pane: PaneId) -> Self {
        Self { root: Node::Pane(pane), focus: pane, zoomed: false, name: None, color: 0 }
    }

    /// Visible panes and where they go inside `area`.
    pub fn layout(&self, area: Rect, gap: u32) -> Vec<(PaneId, Rect)> {
        if self.zoomed {
            return vec![(self.focus, area)];
        }
        let mut out = Vec::new();
        self.root.layout(area, gap, &mut out);
        out
    }

    /// The divider within `reach` pixels of a point.
    pub fn divider_at(&self, area: Rect, gap: u32, x: f64, y: f64, reach: f64) -> Option<Divider> {
        if self.zoomed {
            return None;
        }
        let mut found = None;
        let mut index = 0;
        self.root.dividers(area, gap, &mut |axis, area, line| {
            let near = |v: f64, start: u32, len: u32| {
                v >= f64::from(start) - reach && v < f64::from(start + len) + reach
            };
            if near(x, line.x, line.w) && near(y, line.y, line.h) && found.is_none() {
                found = Some(Divider { index, axis, area });
            }
            index += 1;
        });
        found
    }

    /// Moves a divider under a point.
    pub fn drag_divider(&mut self, divider: Divider, x: f64, y: f64) {
        let Divider { mut index, axis, area } = divider;
        let (at, start, len) = match axis {
            Axis::Horizontal => (x, area.x, area.w),
            Axis::Vertical => (y, area.y, area.h),
        };
        if let Some(ratio) = self.root.split_at(&mut index) {
            let share = (at - f64::from(start)) / f64::from(len.max(1));
            *ratio = (share as f32).clamp(0.1, 0.9);
        }
    }

    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.root.layout(Rect::default(), 0, &mut out);
        out.into_iter().map(|(id, _)| id).collect()
    }
}

/// All tabs of a window. Holds at least one pane until the last one closes.
#[derive(Debug)]
pub struct Layout {
    tabs: Vec<Tab>,
    active: usize,
}

impl Layout {
    pub fn new(pane: PaneId) -> Self {
        Self { tabs: vec![Tab::new(pane)], active: 0 }
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn focus(&self) -> Option<PaneId> {
        self.active().map(|t| t.focus)
    }

    pub fn add_tab(&mut self, pane: PaneId) {
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(at, Tab::new(pane));
        self.active = at;
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    /// Index of the tab that holds a pane.
    pub fn tab_of(&self, pane: PaneId) -> Option<usize> {
        self.tabs.iter().position(|t| t.root.contains(pane))
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// Moves a tab to another place and selects it.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from < self.tabs.len() && to < self.tabs.len() {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            self.active = to;
        }
    }

    pub fn cycle(&mut self, forward: bool) {
        let n = self.tabs.len().max(1);
        self.active = (self.active + if forward { 1 } else { n - 1 }) % n;
    }

    /// Splits the focused pane; the new pane gets the focus.
    pub fn split(&mut self, axis: Axis, pane: PaneId) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let focus = tab.focus;
        tab.root.find(focus, &mut |node| {
            let children = Box::new([Node::Pane(focus), Node::Pane(pane)]);
            *node = Node::Split { axis, ratio: 0.5, children };
        });
        tab.focus = pane;
        tab.zoomed = false;
    }

    /// Removes a pane, and its tab if that was the last one. Returns `false`
    /// once nothing is left.
    pub fn close(&mut self, pane: PaneId) -> bool {
        let Some(i) = self.tabs.iter().position(|t| t.root.contains(pane)) else {
            return !self.tabs.is_empty();
        };
        let panes = self.tabs[i].panes();
        let mut tab = self.tabs.remove(i);
        if let Some(root) = tab.root.remove(pane) {
            tab.root = root;
            if tab.focus == pane {
                let at = panes.iter().position(|p| *p == pane).unwrap_or(0);
                tab.focus = panes[if at > 0 { at - 1 } else { 1 }];
                tab.zoomed = false;
            }
            self.tabs.insert(i, tab);
        } else if i < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        !self.tabs.is_empty()
    }

    pub fn set_focus(&mut self, pane: PaneId) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.root.contains(pane)
        {
            tab.focus = pane;
        }
    }

    pub fn toggle_zoom(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.zoomed = !tab.zoomed && tab.panes().len() > 1;
        }
    }

    /// Moves focus to the closest pane in a direction.
    pub fn focus_towards(&mut self, dir: Direction, area: Rect, gap: u32) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        tab.zoomed = false;
        let panes = tab.layout(area, gap);
        let Some((_, from)) = panes.iter().find(|(id, _)| *id == tab.focus).copied() else {
            return;
        };
        let overlap = |a: u32, al: u32, b: u32, bl: u32| {
            i64::from((a + al).min(b + bl)) - i64::from(a.max(b))
        };
        let next = panes
            .iter()
            .filter_map(|(id, r)| {
                let (distance, shared) = match dir {
                    Direction::Left => {
                        (from.x.checked_sub(r.x + r.w)?, overlap(from.y, from.h, r.y, r.h))
                    }
                    Direction::Right => {
                        (r.x.checked_sub(from.x + from.w)?, overlap(from.y, from.h, r.y, r.h))
                    }
                    Direction::Up => {
                        (from.y.checked_sub(r.y + r.h)?, overlap(from.x, from.w, r.x, r.w))
                    }
                    Direction::Down => {
                        (r.y.checked_sub(from.y + from.h)?, overlap(from.x, from.w, r.x, r.w))
                    }
                };
                (shared > 0).then_some((distance, -shared, *id))
            })
            .min();
        if let Some((.., id)) = next {
            tab.focus = id;
        }
    }

    pub fn resize(&mut self, dir: Direction, step: f32) {
        let (axis, delta) = match dir {
            Direction::Left => (Axis::Horizontal, -step),
            Direction::Right => (Axis::Horizontal, step),
            Direction::Up => (Axis::Vertical, -step),
            Direction::Down => (Axis::Vertical, step),
        };
        if let Some(tab) = self.tabs.get_mut(self.active) {
            let focus = tab.focus;
            tab.root.resize(focus, axis, delta);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 0, y: 0, w: 101, h: 51 };

    #[test]
    fn split_focus_close() {
        let mut l = Layout::new(1);
        l.split(Axis::Horizontal, 2);
        l.split(Axis::Vertical, 3);
        let tab = l.active().unwrap();
        assert_eq!(tab.panes(), [1, 2, 3]);
        assert_eq!(
            tab.layout(AREA, 1),
            [
                (1, Rect { x: 0, y: 0, w: 50, h: 51 }),
                (2, Rect { x: 51, y: 0, w: 50, h: 25 }),
                (3, Rect { x: 51, y: 26, w: 50, h: 25 }),
            ]
        );
        l.focus_towards(Direction::Left, AREA, 1);
        assert_eq!(l.focus(), Some(1));
        l.focus_towards(Direction::Left, AREA, 1);
        assert_eq!(l.focus(), Some(1));
        l.focus_towards(Direction::Right, AREA, 1);
        l.focus_towards(Direction::Down, AREA, 1);
        assert_eq!(l.focus(), Some(3));
        l.toggle_zoom();
        assert_eq!(l.active().unwrap().layout(AREA, 1), [(3, AREA)]);
        assert!(l.close(3));
        assert_eq!(l.focus(), Some(2));
        assert!(l.close(1));
        assert_eq!(l.active().unwrap().layout(AREA, 1), [(2, AREA)]);
        assert!(!l.close(2));
    }

    #[test]
    fn tabs_keep_a_valid_selection() {
        let mut l = Layout::new(1);
        l.add_tab(2);
        l.add_tab(3);
        assert_eq!(l.active_index(), 2);
        l.cycle(true);
        assert_eq!(l.focus(), Some(1));
        l.select(2);
        assert!(l.close(1));
        assert_eq!(l.focus(), Some(3));
        assert!(l.close(3));
        assert_eq!(l.focus(), Some(2));
        l.select(9);
        assert_eq!(l.focus(), Some(2));
    }

    #[test]
    fn tabs_move_and_keep_their_looks() {
        let mut l = Layout::new(1);
        l.add_tab(2);
        l.add_tab(3);
        l.active_mut().unwrap().color = 4;
        l.move_tab(2, 0);
        assert_eq!((l.active_index(), l.focus()), (0, Some(3)));
        assert_eq!(l.tabs()[0].color, 4);
        assert_eq!((l.tab_of(1), l.tab_of(2), l.tab_of(9)), (Some(1), Some(2), None));
        l.move_tab(0, 7);
        assert_eq!(l.tab_of(3), Some(0));
    }

    #[test]
    fn dividers_can_be_dragged() {
        let mut l = Layout::new(1);
        l.split(Axis::Horizontal, 2);
        l.split(Axis::Vertical, 3);
        let tab = l.active_mut().unwrap();
        assert_eq!(tab.divider_at(AREA, 1, 20.0, 20.0, 3.0), None);
        let side = tab.divider_at(AREA, 1, 52.0, 40.0, 3.0).unwrap();
        assert_eq!(side.axis, Axis::Horizontal);
        tab.drag_divider(side, 30.0, 0.0);
        assert_eq!(tab.layout(AREA, 1)[0].1.w, 30);
        // The nested divider is found where its own half is now.
        let stacked = tab.divider_at(AREA, 1, 80.0, 25.0, 3.0).unwrap();
        assert_eq!(stacked.axis, Axis::Vertical);
        tab.drag_divider(stacked, 0.0, 500.0);
        assert_eq!(tab.layout(AREA, 1)[2].1.h, 5);
        assert_eq!(tab.layout(AREA, 1)[0].1.w, 30);
    }

    #[test]
    fn resize_is_clamped_and_tiny_areas_are_safe() {
        let mut l = Layout::new(1);
        l.split(Axis::Horizontal, 2);
        (0..50).for_each(|_| l.resize(Direction::Right, 0.05));
        assert_eq!(l.active().unwrap().layout(AREA, 1)[0].1.w, 90);
        l.active().unwrap().layout(Rect { w: 0, h: 0, ..AREA }, 4);
    }
}
