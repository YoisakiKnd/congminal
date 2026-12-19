//! 选择目标使用稳定 ID。loaded 只是当前向驱动借出会话的数组下标，遍历结束后必须 restore。
#[cfg(any(test, feature = "sftp"))]
use super::remote_files;
use super::{Event, Workspace};
use crate::platform::App;

impl Workspace {
    pub(super) fn terminal_focused(&self) -> bool {
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if self.authentication.is_some() {
            return false;
        }
        #[cfg(any(test, feature = "sftp"))]
        if self.sftp.as_ref().is_some_and(remote_files::State::transfer_input_active) {
            return false;
        }
        self.window_focus
    }
    pub(super) fn composing(&self) -> bool {
        !self.driver.session.preedit.is_empty() || !self.driver.search.preedit().is_empty()
    }
    pub(super) fn select(&mut self, id: u64) -> bool {
        self.restore();
        if self.selected == id {
            return true;
        }
        if self.composing() || self.capture.is_some() {
            return false;
        }
        let Some(index) = self.index(id) else {
            return false;
        };
        let old_tab = self.tab;
        let was_visible = self.panes[index].rect.visible();
        self.driver.event(Event::Focus(false));
        self.status = None;
        self.notice_rows.clear();
        self.clear_row = None;
        self.selected = id;
        self.panes[index].unread = false;
        self.panes[index].result = None;
        self.tab = self.tabs.iter().position(|t| t.contains(id)).unwrap_or(self.tab);
        self.tab_focus[self.tab] = id;
        self.remember_tab();
        self.layout_dirty = true;
        self.load(index);
        self.driver.event(Event::Focus(self.terminal_focused()));
        self.chrome_dirty = true;
        if old_tab != self.tab || !was_visible {
            self.full = true;
            if let Err(e) = self.relayout() {
                self.status = Some(e);
            }
        }
        true
    }
}

impl Workspace {
    /// 只考虑有共同投影的可见邻居。先比间隙，再比重叠长度、中心偏差和位置。
    pub(super) fn neighbor(&self, direction: crate::action::Direction) -> Option<u64> {
        use crate::action::Direction::*;
        let project = |r: super::Rect| match direction {
            Left | Right => (r.x, r.x + r.w, r.y, r.y + r.h),
            Up | Down => (r.y, r.y + r.h, r.x, r.x + r.w),
        };
        let source = self.panes[self.index(self.selected)?].rect;
        if !source.visible() {
            return None;
        }
        let (start, end, a, b) = project(source);
        self.panes
            .iter()
            .filter(|p| p.rect.visible() && p.id != self.selected)
            .filter_map(|p| {
                let (from, to, c, d) = project(p.rect);
                let gap = match direction {
                    Left | Up => start.checked_sub(to)?,
                    Right | Down => from.checked_sub(end)?,
                };
                let overlap = b.min(d).saturating_sub(a.max(c));
                (overlap > 0).then_some((gap, std::cmp::Reverse(overlap), (a + b).abs_diff(c + d), c, p.id))
            })
            .min()
            .map(|t| t.4)
    }
}
