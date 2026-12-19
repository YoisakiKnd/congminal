//! 标签顺序与每个标签的焦点一起移动。
use super::Workspace;

#[derive(Clone, Default)]
pub(super) struct TabState {
    pub(super) zoomed: bool,
    pub(super) pinned: bool,
    pub(super) folded: bool,
    pub(super) name: String,
}

impl Workspace {
    pub(super) fn tab_title(&self, index: usize) -> &str {
        if !self.tab_state[index].name.is_empty() {
            return &self.tab_state[index].name;
        }
        self.index(self.tab_focus[index])
            .map(|i| {
                let p = &self.panes[i];
                p.program.label(&p.title)
            })
            .unwrap_or("终端")
    }

    pub(super) fn remember_tab(&mut self) {
        let rank = self.tab_rank[self.tab];
        for previous in &mut self.tab_rank[..self.tabs.len()] {
            if *previous < rank {
                *previous += 1;
            }
        }
        self.tab_rank[self.tab] = 0;
        self.reveal_tab();
    }

    pub(super) fn remove_tab(&mut self) {
        let old = self.tab;
        let removed_rank = self.tab_rank[old];
        self.tabs.remove(old);
        let count = self.tabs.len();
        self.tab_focus.copy_within(old + 1..=count, old);
        self.tab_focus[count] = 0;
        self.tab_state[old..=count].rotate_left(1);
        self.tab_state[count] = TabState::default();
        self.tab_rank.copy_within(old + 1..=count, old);
        self.tab_rank[count] = count;
        for rank in &mut self.tab_rank[..count] {
            if *rank > removed_rank {
                *rank -= 1;
            }
        }
        self.tab = self.tab_rank[..count].iter().position(|&r| r == 0).expect("remaining tab");
    }

    /// 标签的范围为左闭右开区间。空白部分和窗口外不属于末尾标签。
    pub(super) fn tab_at(&self, x: f64, y: f64) -> Option<usize> {
        let height = self.driver.renderer.panel_cell().1;
        if !(0.0..self.width as f64).contains(&x) || !(0.0..height as f64).contains(&y) {
            return None;
        }
        let slot = x as usize / self.tab_width();
        (slot < self.tab_slots()).then(|| slot + self.tab_offset())
    }

    pub(super) fn cycle_tab(&mut self, forward: bool) {
        let count = self.tabs.len();
        let next = if forward { (self.tab + 1) % count } else { (self.tab + count - 1) % count };
        self.select(self.tab_focus[next]);
    }

    /// 键盘和拖放重排都必须带上标签最后聚焦的窗格。
    pub(super) fn move_tab(&mut self, old: usize, new: usize) {
        if self.tab_state[old].pinned != self.tab_state[new].pinned {
            return;
        }
        self.reorder_tab(old, new);
    }
    pub(super) fn reorder_tab(&mut self, old: usize, new: usize) {
        if old < new {
            self.tabs[old..=new].rotate_left(1);
            self.tab_focus[old..=new].rotate_left(1);
            self.tab_rank[old..=new].rotate_left(1);
            self.tab_state[old..=new].rotate_left(1);
        } else if new < old {
            self.tabs[new..=old].rotate_right(1);
            self.tab_focus[new..=old].rotate_right(1);
            self.tab_rank[new..=old].rotate_right(1);
            self.tab_state[new..=old].rotate_right(1);
        }
        self.tab = new;
        self.reveal_tab();
        self.chrome_dirty = true;
    }
}
