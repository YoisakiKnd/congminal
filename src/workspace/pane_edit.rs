//! 只编辑布局树，不重建 PTY。尺寸预检失败时恢复原来的树、标签顺序与焦点。
use super::{Action, Axis, Node, Workspace};
use crate::action::Direction;

impl Node {
    fn spans(&self, axis: Axis) -> u16 {
        match self {
            Self::Split { axis: a, left, right, .. } if *a == axis => left.spans(axis) + right.spans(axis),
            _ => 1,
        }
    }

    fn balance(&mut self) {
        if let Self::Split { axis, ratio, left, right } = self {
            let a = left.spans(*axis);
            let b = right.spans(*axis);
            *ratio = ((1000 * a + (a + b) / 2) / (a + b)).clamp(150, 850);
            left.balance();
            right.balance();
        }
    }

    fn adjust(&mut self, id: u64, direction: Direction) -> bool {
        let Self::Split { axis, ratio, left, right } = self else { return false };
        let child = if left.contains(id) { left } else { right };
        if child.adjust(id, direction) {
            return true;
        }
        let horizontal = matches!(direction, Direction::Left | Direction::Right);
        if horizontal != (*axis == Axis::Across) {
            return false;
        }
        let delta = if matches!(direction, Direction::Left | Direction::Up) { -50 } else { 50 };
        *ratio = ratio.saturating_add_signed(delta).clamp(150, 850);
        true
    }

    fn exchange(&mut self, a: u64, b: u64) {
        match self {
            Self::Leaf(id) if *id == a => *id = b,
            Self::Leaf(id) if *id == b => *id = a,
            Self::Leaf(_) => (),
            Self::Split { left, right, .. } => {
                left.exchange(a, b);
                right.exchange(a, b);
            }
        }
    }
}

impl Workspace {
    fn transfer_pane(&mut self, forward: bool) {
        let count = self.tabs.len();
        let source = self.tab;
        let dest = (source + if forward { 1 } else { count - 1 }) % count;
        let next = self.tabs[source].sibling_leaf(self.selected);
        self.tabs[dest].split(self.tab_focus[dest], self.selected, Axis::Across);
        self.tab_focus[dest] = self.selected;
        self.tab_state[dest].zoomed = false;
        if let Some(tree) = self.tabs[source].clone().remove(self.selected) {
            self.tabs[source] = tree;
            self.tab_focus[source] = next.unwrap_or_else(|| self.tabs[source].first());
            self.tab_state[source].zoomed = false;
            self.tab = dest;
        } else {
            self.remove_tab();
            self.tab = dest - usize::from(source < dest);
        }
        self.remember_tab();
    }

    pub(super) fn edit_panes(&mut self, action: Action) {
        let transfer = matches!(action, Action::MovePaneNextTab | Action::MovePanePreviousTab);
        if self.composing() || !self.enabled {
            return;
        }
        if transfer && self.tab_state[self.tab].pinned && matches!(self.tabs[self.tab], Node::Leaf(_)) {
            self.notice("请先取消固定标签");
            return;
        }
        if transfer && self.tabs.len() < 2 {
            self.notice("请先新建一个目标标签");
            return;
        }
        if !transfer && matches!(self.tabs[self.tab], Node::Leaf(_)) {
            return;
        }
        let previous = (self.tabs.clone(), self.tab_focus, self.tab_rank, self.tab_state.clone(), self.tab);
        let state = &mut self.tab_state[self.tab];
        let tree = &mut self.tabs[self.tab];
        match action {
            Action::TogglePaneZoom => state.zoomed = !state.zoomed,
            Action::BalancePanes => {
                state.zoomed = false;
                tree.balance();
            }
            Action::ResizePane(direction) => {
                if !tree.adjust(self.selected, direction) {
                    return;
                }
                state.zoomed = false;
            }
            Action::SwapPane => {
                let mut leaves = Vec::new();
                tree.leaves(&mut leaves);
                let at = leaves.iter().position(|&id| id == self.selected).unwrap();
                tree.exchange(self.selected, leaves[(at + 1) % leaves.len()]);
                state.zoomed = false;
            }
            Action::MovePaneNextTab | Action::MovePanePreviousTab => {
                self.transfer_pane(action == Action::MovePaneNextTab)
            }
            _ => return,
        }
        let mut placed = Vec::new();
        let tree = &self.tabs[self.tab];
        tree.layout(self.center(), self.selected, self.minimum(), &mut Vec::new(), &mut placed, &mut Vec::new());
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        let layout = if !matches!(action, Action::TogglePaneZoom) && placed.len() != leaves.len() {
            Err("空间不足，保留原布局".to_owned())
        } else {
            self.relayout()
        };
        if let Err(error) = layout {
            (self.tabs, self.tab_focus, self.tab_rank, self.tab_state, self.tab) = previous;
            self.notice(&error);
        } else {
            self.layout_dirty = true;
        }
    }
}
