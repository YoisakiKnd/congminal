//! 调度布局存取，逐个启动新会话，全部就绪后才提交。文件格式与 I/O 见 layout。
use super::{
    DIVIDER, Event, Frozen, HISTORY_POOL, Instant, MAX_GRID_CELLS, MAX_PIXELS, Node, Pane, Rect, Session, Workspace,
    layout, pty,
};
use crate::platform::App;

pub(super) struct RestoreLayout {
    pub(super) layout: layout::Layout,
    pub(super) sessions: Vec<Session>,
    pub(super) details: super::projects::Details,
}
impl Workspace {
    pub(super) fn layout_snapshot(&self) -> layout::Layout {
        let logical = |pixels| ((pixels as f64 / self.driver.scale).round() as u16).clamp(80, 2048);
        let mut layout = layout::Layout::new(
            self.enabled,
            self.left,
            self.right,
            logical(self.left_width),
            logical(self.right_width),
            self.tab,
        );
        for (i, node) in self.tabs.iter().enumerate() {
            layout
                .push_tree(node, self.tab_focus[i], |id| (self.index(id).unwrap() + 1) as u64)
                .expect("bounded workspace tree");
        }
        layout
    }
    pub(super) fn observe_layout(&mut self) {
        if self.layout_store.is_none() || !std::mem::take(&mut self.layout_dirty) {
            return;
        }
        let current = self.layout_snapshot();
        if self.layout_seen.as_ref() != Some(&current) {
            self.allow_restore = false;
            self.restoring = None;
            self.layout_seen = Some(current);
            self.save_due = Some(Instant::now() + layout::SAVE_DELAY);
        }
    }
    pub(super) fn persistence_tick(&mut self) {
        if self.layout_store.is_none() && self.restoring.is_none() {
            return;
        }
        self.observe_layout();
        if let Some(result) = self.layout_store.as_ref().and_then(layout::Store::loaded) {
            self.reading_layout = false;
            match result {
                Ok(Some(layout)) if self.allow_restore => {
                    self.restoring = Some(RestoreLayout { layout, sessions: Vec::new(), details: Default::default() })
                }
                Err(e) => self.notice(&e.to_string()),
                _ => {}
            }
        }
        if let Some(mut restore) = self.restoring.take() {
            if restore.layout.enabled {
                self.driver.renderer.prepare_panels();
            }
            if !self.layout_fits(&restore.layout) {
                self.notice("当前窗口超过布局恢复预算，保留初始终端");
            } else {
                let count = restore.layout.count();
                if restore.sessions.len() + 1 < count {
                    // 每轮至多启动一个，未提交的会话只积累有界 PTY 队列、不解析历史。
                    let config = &self.driver.config;
                    let cols = config.window.columns.min(80);
                    let rows = config.window.rows.min(24);
                    self.reclaim_for(
                        pty::flow::ByteQueue::session_reservation() + crate::term::grid_reservation(cols, rows),
                    );
                    match Session::spawn_with(
                        &self.driver.config,
                        &restore.details.shell(restore.sessions.len() + 1, &self.driver.config),
                        cols,
                        rows,
                        self.driver.notify.clone(),
                    ) {
                        Ok(mut session) => {
                            session.term.set_history_byte_limit(HISTORY_POOL / count);
                            restore.sessions.push(session);
                        }
                        Err(e) => {
                            self.notice(&format!("恢复会话失败，保留初始终端：{e}"));
                            return;
                        }
                    }
                }
                if restore.sessions.len() + 1 == count {
                    self.commit_layout(restore);
                } else {
                    self.restoring = Some(restore);
                }
            }
        }
        if let Some(Err(e)) = self.layout_store.as_ref().and_then(layout::Store::saved) {
            self.notice(&e.to_string());
        }
        if self.save_due.is_some_and(|at| Instant::now() >= at) {
            self.save_due = None;
            if let Err(error) = self.layout_store.as_ref().unwrap().submit(self.layout_snapshot()) {
                self.notice(&error.to_string());
            }
        }
    }
    pub(super) fn layout_fits(&self, layout: &layout::Layout) -> bool {
        if !layout.enabled {
            return true;
        }
        if self.width.checked_mul(self.height).is_none_or(|n| n > MAX_PIXELS)
            || self.width > 16384
            || self.height > 16384
        {
            return false;
        }
        let physical = |value| ((f64::from(value) * self.driver.scale).round() as usize).clamp(80, 8192);
        let left_width = physical(layout.left_width);
        let right_width = physical(layout.right_width);
        let min = self.minimum();
        let (left, right) = self.sidebar_widths(layout.left, layout.right, left_width, right_width);
        let left = left + usize::from(left > 0) * DIVIDER;
        let right = right + usize::from(right > 0) * DIVIDER;
        let (_, h) = self.driver.renderer.panel_cell();
        let area =
            Rect { x: left, y: h, w: self.width.saturating_sub(left + right), h: self.height.saturating_sub(2 * h) };
        layout.fits(area, min, |rect| {
            let (cols, rows) = self.driver.renderer.grid_size(rect.w, rect.h);
            cols * rows <= MAX_GRID_CELLS
        })
    }

    fn commit_layout(&mut self, restore: RestoreLayout) {
        let old = self.layout_snapshot();
        let layout = restore.layout;
        self.driver.event(Event::Focus(false));
        for (i, session) in restore.sessions.into_iter().enumerate() {
            let id = i as u64 + 2;
            self.panes.push(Pane {
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                auth_generation: 0,
                id,
                state: Some(Frozen::new(session)),
                rect: Rect::default(),
                title: format!("终端 {id}"),
                program: Default::default(),
                profile: None,
                remote: None,
                ended: false,
                unread: false,
                result: None,
                generation: 0,
            });
        }
        self.tabs.clear();
        self.tab_focus.fill(0);
        self.tab_state = Default::default();
        for (i, (node, focus)) in layout.trees().enumerate() {
            self.tabs.push(node);
            self.tab_focus[i] = focus;
        }
        self.tab = layout.active;
        for (tab, name) in self.tab_state.iter_mut().zip(restore.details.names) {
            tab.name = name;
        }
        self.tab_rank = std::array::from_fn(|i| i);
        self.remember_tab();
        self.selected = self.tab_focus[self.tab];
        self.enabled = layout.enabled;
        self.driver.shared_canvas = self.enabled;
        self.multiple = self.panes.len() > 1;
        self.left = layout.left;
        self.right = layout.right;
        self.left_width = ((f64::from(layout.left_width) * self.driver.scale).round() as usize).clamp(80, 8192);
        self.right_width = ((f64::from(layout.right_width) * self.driver.scale).round() as usize).clamp(80, 8192);
        self.next_id = self.panes.len() as u64 + 1;
        self.restore();
        let result = if self.enabled { self.relayout() } else { Ok(()) };
        if let Err(e) = result {
            // 原子提交失败时关闭所有新 PTY，原终端文本及历史配额保留。
            self.load(0);
            self.panes.truncate(1);
            self.tabs = vec![Node::Leaf(1)];
            self.tab_state = Default::default();
            self.tab_focus = [1, 0, 0, 0, 0, 0, 0, 0];
            self.tab = 0;
            self.tab_rank = std::array::from_fn(|i| i);
            self.selected = 1;
            self.next_id = 2;
            self.enabled = old.enabled;
            self.driver.shared_canvas = self.enabled;
            self.multiple = false;
            self.left = old.left;
            self.right = old.right;
            self.left_width = (f64::from(old.left_width) * self.driver.scale).round() as usize;
            self.right_width = (f64::from(old.right_width) * self.driver.scale).round() as usize;
            self.frame.release();
            self.driver.resize(self.width as u32, self.height as u32);
            self.panes[0].rect = Rect { x: 0, y: 0, w: self.width, h: self.height };
            self.notice(&format!("恢复布局失败，保留初始终端：{e}"));
        } else if self.enabled {
            self.history_quotas();
        }
        self.driver.event(Event::Focus(self.terminal_focused()));
        self.layout_seen = Some(self.layout_snapshot());
        self.layout_dirty = false;
        self.allow_restore = false;
    }
    pub fn finish_persistence(&mut self) {
        self.restoring = None;
        self.observe_layout();
        if self.save_due.take().is_some()
            && let Err(error) = self.layout_store.as_ref().unwrap().submit(self.layout_snapshot())
        {
            self.notice(&error.to_string());
        }
        if let Some(store) = self.layout_store.take()
            && let Err(e) = store.finish()
        {
            eprintln!("congminal: {e}");
        }
    }
}
