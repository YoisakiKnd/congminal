//! 窗格的会话所有权、创建、关闭与资源回收。所有预检通过后才替换现有布局。
use super::{
    Axis, ClipboardRequest, Congminal, Duration, Event, Focus, HISTORY_POOL, Instant, LatestTask, MAX_GRID_CELLS,
    MAX_PANES, Node, Point, Rect, Session, ViewState, Workspace, config, links, notifications, program_title, pty,
    remote, search, shell,
};
use crate::platform::App;

// 当前借出窗格的状态住在 Congminal 内；切换只 swap 所有权，不复制网格/输出/字体。
pub(super) struct Frozen {
    pub(super) session: Session,
    pub(super) viewport: (usize, usize),
    last_io_notice: Option<Instant>,
    pub(super) clipboard_request: Option<ClipboardRequest>,
    pub(super) focus: Focus,
    pub(super) search: search::Search,
    pub(super) hover: Option<links::Hit>,
    pub(super) hover_cell: Option<Point>,
    pub(super) link_click: bool,
    pub(super) opener: Option<LatestTask<links::Url, ()>>,
    pub(super) system_notifier: Option<LatestTask<notifications::Notice, ()>>,
    pub(super) notifications: notifications::Center,
    command_view: bool,
    command_selection: bool,
    pub(super) selected_command: Option<u64>,
    pub(super) output_copy: Option<shell::CopyOutput>,
    pub(super) last_draw: Instant,
    pub(super) dirty: bool,
    pub(super) view: ViewState,
}
impl Frozen {
    pub(super) fn new(session: Session) -> Self {
        Self {
            session,
            viewport: (0, 0),
            last_io_notice: None,
            clipboard_request: None,
            focus: Focus { active: false },
            search: search::Search::default(),
            hover: None,
            hover_cell: None,
            link_click: false,
            opener: None,
            system_notifier: None,
            notifications: notifications::Center::default(),
            command_view: false,
            command_selection: false,
            selected_command: None,
            output_copy: None,
            last_draw: Instant::now(),
            dirty: true,
            view: ViewState::default(),
        }
    }
    pub(super) fn exchange(&mut self, app: &mut Congminal) {
        std::mem::swap(&mut self.session, &mut app.session);
        std::mem::swap(&mut self.viewport, &mut app.viewport);
        std::mem::swap(&mut self.last_io_notice, &mut app.last_io_notice);
        std::mem::swap(&mut self.clipboard_request, &mut app.clipboard_request);
        std::mem::swap(&mut self.focus, &mut app.focus);
        std::mem::swap(&mut self.search, &mut app.search);
        std::mem::swap(&mut self.hover, &mut app.hover);
        std::mem::swap(&mut self.hover_cell, &mut app.hover_cell);
        std::mem::swap(&mut self.link_click, &mut app.link_click);
        std::mem::swap(&mut self.opener, &mut app.opener);
        std::mem::swap(&mut self.system_notifier, &mut app.system_notifier);
        std::mem::swap(&mut self.notifications, &mut app.notifications);
        std::mem::swap(&mut self.command_view, &mut app.command_view);
        std::mem::swap(&mut self.command_selection, &mut app.command_selection);
        std::mem::swap(&mut self.selected_command, &mut app.selected_command);
        std::mem::swap(&mut self.output_copy, &mut app.output_copy);
        std::mem::swap(&mut self.last_draw, &mut app.last_draw);
        std::mem::swap(&mut self.dirty, &mut app.dirty);
        app.renderer.swap_view(&mut self.view);
    }
}
pub(super) struct Pane {
    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    pub(super) auth_generation: u64,
    pub(super) id: u64,
    pub(super) state: Option<Frozen>,
    pub(super) rect: Rect,
    pub(super) title: String,
    pub(super) program: program_title::ProgramTitle,
    pub(super) profile: Option<(config::profiles::Profiles, usize)>,
    pub(super) remote: Option<remote::State>,
    pub(super) ended: bool,
    pub(super) unread: bool,
    pub(super) result: Option<shell::Outcome>,
    pub(super) generation: u64,
}
impl Workspace {
    pub(super) fn index(&self, id: u64) -> Option<usize> {
        self.panes.iter().position(|p| p.id == id)
    }
    /// 交换会话和视图状态。调用方完成临时遍历后须 restore，避免输入送往最后遍历的窗格。
    pub(super) fn load(&mut self, index: usize) {
        if index == self.loaded {
            return;
        }
        let mut state = self.panes[index].state.take().expect("pane is already borrowed");
        state.exchange(&mut self.driver);
        self.panes[self.loaded].state = Some(state);
        self.loaded = index;
    }
    pub(super) fn restore(&mut self) {
        if let Some(index) = self.index(self.selected) {
            self.load(index);
        }
    }
    pub(super) fn history_quotas(&mut self) {
        let quota = HISTORY_POOL / self.panes.len();
        for index in 0..self.panes.len() {
            self.load(index);
            self.driver.session.term.set_history_byte_limit(quota);
        }
        self.restore();
    }
    pub(super) fn pane_resize_pending(&self, index: usize) -> bool {
        if index == self.loaded {
            self.driver.session.resize_pending()
        } else {
            self.panes[index].state.as_ref().unwrap().session.resize_pending()
        }
    }
    pub(super) fn reclaim_for(&mut self, bytes: usize) {
        let pool = crate::resources::current();
        let memory = pool.snapshot();
        if bytes > memory.limit.saturating_sub(memory.used) {
            self.driver.renderer.reclaim_caches();
            let memory = pool.snapshot();
            if bytes > memory.limit.saturating_sub(memory.used) {
                pool.request_history_reclaim(bytes);
                self.reclaim_history_tick();
            }
        }
    }
    pub(super) fn reclaim_history_tick(&mut self) {
        let pool = crate::resources::current();
        self.history_reclaim_goal = self.history_reclaim_goal.max(pool.take_history_reclaim());
        if self.history_reclaim_goal == 0 {
            return;
        }
        let state = pool.snapshot();
        self.history_reclaim_goal = self.history_reclaim_goal.min(state.limit);
        let mut wanted = self.history_reclaim_goal.saturating_sub(state.limit - state.used);
        if wanted == 0 {
            self.history_reclaim_goal = 0;
            return;
        }
        let started = Instant::now();
        let count = self.panes.len();
        let mut waiting = false;
        let mut eligible = false;
        let mut changed = false;
        for offset in 0..count {
            if started.elapsed() >= Duration::from_micros(500) {
                eligible = true;
                break;
            }
            let index = (self.history_reclaim_cursor + offset) % count;
            if self.panes[index].id == self.selected {
                continue;
            }
            if self.pane_resize_pending(index) {
                waiting = true;
                continue;
            }
            self.load(index);
            let (released, evicted) = self.driver.session.term.reclaim_history(wanted, 4096);
            self.driver.dirty |= evicted;
            changed |= evicted;
            wanted = wanted.saturating_sub(released);
            eligible |= self.driver.session.term.history().reserved_bytes() > 0;
            if wanted == 0 {
                break;
            }
        }
        self.history_reclaim_cursor = (self.history_reclaim_cursor + 1) % count;
        self.restore();
        if wanted == 0 || (!waiting && !eligible) {
            self.history_reclaim_goal = 0;
        }
        if changed {
            self.status = Some("内存压力：已回收非活动会话的旧历史".into());
            self.chrome_dirty = true;
        }
    }
    pub(super) fn add(&mut self, axis: Option<Axis>) {
        self.add_with_profile(axis, None);
    }
    pub(super) fn add_with_profile(&mut self, axis: Option<Axis>, profile_index: Option<usize>) {
        let profiles = self.driver.config.connections.clone();
        if let Some(index) = profile_index
            .filter(|&i| profiles.get(i).is_some_and(|p| matches!(p.connection, config::profiles::Connection::Ssh(_))))
        {
            // 转发页临时改过规则：用改过的副本发起连接，原配置与已有窗格都不动。
            if let Some((edited, forwards)) = &self.forwards_override
                && *edited == index
                && let Some(patched) = profiles.with_forwards(index, forwards, &crate::resources::current())
            {
                self.start_remote_edited(patched, index, remote::Target::New(self.selected));
                return;
            }
            self.start_remote(profiles, index, remote::Target::New(self.selected));
            return;
        }
        self.add_prepared(axis, profiles, profile_index, None, false);
    }
    pub(super) fn add_prepared(
        &mut self,
        axis: Option<Axis>,
        profiles: config::profiles::Profiles,
        profile_index: Option<usize>,
        launch: Option<crate::ssh::Launch>,
        duplicate: bool,
    ) {
        let profile = profile_index.and_then(|index| profiles.get(index));
        if profile_index.is_some() && profile.is_none() {
            return;
        }
        // 覆盖配置覆盖项、PTY Command 及平台参数转换的有界临时副本。
        let _launch_memory = if profile.is_some() {
            match crate::resources::current().lease(crate::resources::Kind::Profiles, 128 * 1024) {
                Ok(memory) => Some(memory),
                Err(_) => {
                    self.notice("连接启动额度不足，保留已有会话");
                    return;
                }
            }
        } else {
            None
        };

        if !self.enable() {
            return;
        }
        self.restore();
        if self.panes.len() >= MAX_PANES {
            self.notice("已达到 8 个会话上限，现有会话继续运行");
            return;
        }
        if self.composing() {
            return;
        }
        let id = self.next_id;
        let mut tree = if axis.is_some() { self.tabs[self.tab].clone() } else { Node::Leaf(id) };
        if let Some(axis) = axis {
            tree.split(self.selected, id, axis);
        }
        let area = self.center();
        let min = self.minimum();
        let mut planned = Vec::new();
        let mut lines = Vec::new();
        tree.layout(area, id, min, &mut Vec::new(), &mut planned, &mut lines);
        if axis.is_some() && planned.len() < self.visible_ids().len() + 1 {
            self.notice("窗口过窄，请放大窗口或新建标签");
            return;
        }
        let rect = planned.iter().find(|(p, _)| *p == id).map(|(_, r)| *r).unwrap_or(area);
        let (cols, rows) = self.driver.renderer.grid_size(rect.w, rect.h);
        if cols * rows > MAX_GRID_CELLS {
            self.notice("新窗格超过网格预算");
            return;
        }
        self.reclaim_for(pty::flow::ByteQueue::session_reservation() + crate::term::grid_reservation(cols, rows));
        let local = match profile {
            Some(config::profiles::Profile { connection: config::profiles::Connection::Local(shell), .. }) => {
                Some(shell)
            }
            _ => None,
        };
        let shell = launch.as_ref().map(|launch| &launch.shell.data).or(local).unwrap_or(&self.driver.config.shell);
        let inherit = if axis.is_some() {
            self.driver.config.inherit_split_directory
        } else {
            self.driver.config.inherit_tab_directory
        };
        let current = &self.panes[self.loaded];
        let directory = if (duplicate || (inherit && profile.is_none()))
            && launch.is_none()
            && current.remote.is_none()
            && !current.ended
        {
            self.driver.session.working_directory()
        } else {
            None
        };
        let session = match Session::spawn_in(
            &self.driver.config,
            shell,
            cols,
            rows,
            self.driver.notify.clone(),
            directory.as_deref(),
        ) {
            Ok(s) => s,
            Err(e) => {
                self.notice(&e);
                return;
            }
        };
        self.driver.event(Event::Focus(false));
        let previous = (self.tabs.clone(), self.tab_focus, self.tab, self.selected, self.multiple, self.next_id);
        let was_zoomed = self.tab_state[self.tab].zoomed;
        let state = Frozen::new(session);
        self.panes.push(Pane {
            #[cfg(any(test, feature = "sftp"))] // auth-workspace
            auth_generation: 0,
            id,
            state: Some(state),
            rect: Rect::default(),
            title: format!("终端 {id}"),
            program: Default::default(),
            profile: profile_index.map(|index| (profiles, index)),
            remote: launch.as_ref().map(|launch| remote::State::new(launch.check_elapsed)),
            ended: false,
                unread:false,result:None,
            generation: 0,
        });
        if axis.is_some() {
            self.tabs[self.tab] = tree;
        } else {
            self.tabs.push(tree);
            self.tab = self.tabs.len() - 1;
        }
        self.tab_state[self.tab].zoomed = false;
        self.tab_focus[self.tab] = id;
        self.next_id += 1;
        self.layout_dirty = true;
        self.multiple = true;
        self.selected = id;
        self.load(self.panes.len() - 1);
        self.driver.event(Event::Focus(self.terminal_focused()));
        if let Err(e) = self.relayout() {
            self.driver.event(Event::Focus(false));
            self.load(self.index(previous.3).unwrap());
            self.panes.pop();
            (self.tabs, self.tab_focus, self.tab, self.selected, self.multiple, self.next_id) = previous;
            self.tab_state[self.tab].zoomed = was_zoomed;
            self.driver.event(Event::Focus(self.terminal_focused()));
            let _ = self.relayout();
            self.notice(&e);
        } else {
            self.remember_tab();
            // 准入成功后才缩减旧历史配额，失败不因多算一个会话淘汰旧历史。
            self.history_quotas();
        }
    }
    pub(super) fn close(&mut self) {
        if self.composing() {
            return;
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        self.cancel_authentication();
        if self.panes.len() == 1 {
            self.quit = true;
            return;
        }
        let removed = self.selected;
        self.layout_dirty = true;
        let adjacent = self.tabs[self.tab].sibling_leaf(removed);
        let old = std::mem::replace(&mut self.tabs[self.tab], Node::Leaf(removed));
        if let Some(tree) = old.remove(removed) {
            self.tabs[self.tab] = tree;
            self.tab_state[self.tab].zoomed = false;
            self.tab_focus[self.tab] = adjacent.unwrap_or_else(|| self.tabs[self.tab].first());
        } else {
            self.remove_tab();
        }
        let next = self.tab_focus[self.tab];
        self.driver.event(Event::Focus(false));
        self.load(self.index(next).unwrap());
        let index = self.index(removed).unwrap();
        self.panes.remove(index);
        crate::platform::return_memory();
        if index < self.loaded {
            self.loaded -= 1;
        }
        self.selected = next;
        self.panes[self.loaded].unread = false;
        self.panes[self.loaded].result = None;
        self.reveal_tab();
        self.capture = None;
        self.drag = None;
        self.driver.event(Event::Focus(self.terminal_focused()));
        self.history_quotas();
        if let Err(e) = self.relayout() {
            self.notice(&e);
        }
    }
    pub(super) fn visible_ids(&self) -> Vec<u64> {
        self.panes.iter().filter(|p| p.rect.visible()).map(|p| p.id).collect()
    }
}
