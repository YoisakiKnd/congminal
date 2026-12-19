//! 工作区事件路由与鼠标捕获，终端事件按窗格原点转换为局部坐标。
use super::{
    Action, Axis, Drag, Duration, Event, Instant, LeftPage, MAX_PIXELS, Mods, MouseButton, Path, Rect, RightPage,
    ScrollDelta, Workspace, config, mouse,
};
use crate::platform::App;

impl Workspace {
    pub(super) fn point_pane(&self, x: f64, y: f64) -> Option<u64> {
        self.panes.iter().find(|p| p.rect.contains(x, y)).map(|p| p.id)
    }
    fn local_event(event: Event, r: Rect) -> Event {
        let translate = |x: f64, y: f64| (x - r.x as f64, y - r.y as f64);
        match event {
            Event::MouseDown { button, x, y, mods } => {
                let (x, y) = translate(x, y);
                Event::MouseDown { button, x, y, mods }
            }
            Event::MouseUp { button, x, y, mods } => {
                let (x, y) = translate(x, y);
                Event::MouseUp { button, x, y, mods }
            }
            Event::MouseMove { x, y, mods } => {
                let (x, y) = translate(x, y);
                Event::MouseMove { x, y, mods }
            }
            Event::Scroll { delta, x, y, mods } => {
                let (x, y) = translate(x, y);
                Event::Scroll { delta, x, y, mods }
            }
            event => event,
        }
    }
}
impl Workspace {
    pub(super) fn event_inner(&mut self, event: Event) -> bool {
        // 主题是窗口级预览。按键与组合文本不得穿透至后台窗格或触发工作区快捷键。
        if self.driver.theme_preview.is_some() {
            match &event {
                Event::Key { .. } => {
                    self.chrome_dirty = true;
                    return self.driver.event(event);
                }
                Event::Paste(_) | Event::ManagedPaste(_) | Event::PasteFailed => {
                    self.paste_target = None;
                    return true;
                }
                Event::Text(_)
                | Event::Preedit(_)
                | Event::PasteRequest
                | Event::MouseDown { .. }
                | Event::MouseUp { .. }
                | Event::Scroll { .. } => return true,
                _ => (),
            }
        }
        if self.paste_review.is_some() && self.review_key(&event) {
            return true;
        }
        if !self.tab_popup_open() && self.picker.is_none() {
            if self.needs_paste_review(&event) {
                self.review_paste(event);
                return true;
            }
            if let Event::FilesDropped { paths, x, y } = &event {
                self.drop_files(paths, *x, *y);
                return true;
            }
            if let Event::MouseDown { button: MouseButton::Right, x, y, mods } = &event
                && self.terminal_menu(*x, *y, *mods)
            {
                return true;
            }
        }
        if !self.enabled {
            if matches!(&event, Event::Paste(_) | Event::ManagedPaste(_) | Event::PasteFailed) {
                self.paste_target = None;
            }
            if let Event::Key { key, mods } = &event
                && self.dispatch_workspace_key(*key, *mods)
            {
                return !self.quit;
            }
            if let Event::Resize { width, height } = &event {
                if self.driver.resize(*width, *height) {
                    self.width = *width as usize;
                    self.height = *height as usize;
                    self.panes[0].rect = Rect { x: 0, y: 0, w: self.width, h: self.height };
                }
                return true;
            }
            if let Event::Focus(active) = &event {
                self.window_focus = *active;
                return self.driver.event(Event::Focus(self.terminal_focused()));
            }
            return self.driver.event(event);
        }
        self.restore();
        if self.picker_event(&event) || self.tab_popup_event(&event) {
            return !self.quit;
        }
        match event {
            Event::CloseRequested => return false,
            Event::Resize { width, height } => {
                if (width as usize).checked_mul(height as usize).is_none_or(|n| n > MAX_PIXELS)
                    || width > 16384
                    || height > 16384
                {
                    self.notice("窗口超过工作区画布预算，保留现有会话尺寸");
                    return true;
                }
                self.width = width as usize;
                self.height = height as usize;
                self.reveal_tab();
                self.layout_due.get_or_insert(Instant::now() + Duration::from_millis(40));
            }
            Event::Focus(active) => {
                self.chrome_dirty = true;
                if !active {
                    self.capture = None;
                    self.drag = None;
                    self.bar.drop_at = None;
                    self.driver.session.selecting = false;
                    self.driver.link_click = false;
                    if let Some(button) = self.driver.session.reported_button.take()
                        && let Some((row, col)) = self.driver.session.last_report_cell
                    {
                        let modes = self.driver.session.term.modes();
                        if let Some(bytes) = mouse::encode(
                            mouse::Action::Release(button),
                            col,
                            row,
                            Mods::default(),
                            modes.mouse,
                            modes.mouse_encoding,
                        ) {
                            self.driver.write_to_pty(&bytes);
                        }
                    }
                }
                self.window_focus = active;
                self.driver.event(Event::Focus(self.terminal_focused()));
            }
            Event::Key { key, mods } => {
                // 转发页打开时独占键盘：规则输入不能漏到远端终端。
                if self.left && self.left_page == LeftPage::Connections && self.forwards.is_some() {
                    return self.forwards_capture_key(key, mods);
                }
                // SFTP 名称输入与删除确认独占键盘：名称和确认键都不能送到远端终端。
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                if self.left && self.left_page == LeftPage::Files && self.sftp_capturing() {
                    return self.sftp_capture_key(key, mods);
                }
                // Git 提交输入打开时吃掉键盘，字符不会进入终端。
                if self.git.capturing() && self.right && self.right_page == RightPage::Git {
                    self.git.capture_key(key, mods, self.driver.notify.clone());
                    self.chrome_dirty = true;
                    return true;
                }
                if self.dispatch_workspace_key(key, mods) {
                    return !self.quit;
                }
                let action = self.driver.config.bindings.action(key, mods);
                if !self.panes[self.loaded].ended
                    || self.driver.search.active
                    || action.is_some_and(|a| !matches!(a, Action::SendText(_) | Action::PassThrough))
                {
                    self.driver.event(Event::Key { key, mods });
                    self.chrome_dirty |= self.driver.theme_preview.is_some();
                }
            }
            Event::Text(text) => {
                if self.left && self.left_page == LeftPage::Connections && self.forwards_capture_text(&text) {
                    return true;
                }
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                if self.left && self.left_page == LeftPage::Files && self.sftp_capturing() {
                    return self.sftp_capture_text(&text);
                }
                if self.git.capturing() && self.right && self.right_page == RightPage::Git {
                    self.git.capture_text(&text);
                    self.chrome_dirty = true;
                    return true;
                }
                if !self.panes[self.loaded].ended || self.driver.search.active {
                    self.driver.event(Event::Text(text));
                }
            }
            Event::Preedit(text) => {
                if self.left && self.left_page == LeftPage::Connections && self.forwards_capture_preedit(&text) {
                    return true;
                }
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                if self.left && self.left_page == LeftPage::Files && self.sftp_capturing() {
                    return self.sftp_capture_preedit(&text);
                }
                if self.git.capturing() && self.right && self.right_page == RightPage::Git {
                    self.git.capture_preedit(&text);
                    self.chrome_dirty = true;
                    return true;
                }
                if !self.panes[self.loaded].ended || self.driver.search.active {
                    self.driver.event(Event::Preedit(text));
                }
            }
            Event::ProtectedPaste(paste) => {
                // 认证控制器未启用时也不能把受保护的迟到回复送到普通终端。
                drop(paste);
            }
            Event::PasteFailed => {
                self.paste_target = None;
                self.notice("剪贴板无文本、超限、额度不足或读取失败");
            }
            Event::Paste(text) => {
                let target = self.paste_target.take().unwrap_or(self.selected);
                if let Some(index) = self.index(target) {
                    self.load(index);
                    if !self.panes[index].ended || self.driver.search.active {
                        self.driver.event(Event::Paste(text));
                    }
                    self.restore();
                }
            }
            Event::ManagedPaste(text) => {
                let target = self.paste_target.take().unwrap_or(self.selected);
                if let Some(index) = self.index(target) {
                    self.load(index);
                    if !self.panes[index].ended || self.driver.search.active {
                        self.driver.event(Event::ManagedPaste(text));
                    }
                    self.restore();
                }
            }
            Event::MouseDown { button, x, y, mods } => {
                if self.layout_due.is_some()
                    && let Err(error) = self.relayout()
                {
                    self.restore();
                    self.notice(&error);
                    return true;
                }
                if !x.is_finite() || !y.is_finite() {
                    return true;
                }
                if self.tab_press(button, x, y) {
                    return !self.quit;
                }
                if button == MouseButton::Left {
                    if self.capture.is_some() {
                        return true;
                    }
                    if let Some(divider) = self.dividers.iter().find(|d| d.rect.contains(x, y)).cloned() {
                        self.drag = Some(Drag::Split(divider));
                        return true;
                    }
                    if self.left_edge.contains(x, y) {
                        self.drag = Some(Drag::Left);
                        return true;
                    }
                    if self.right_edge.contains(x, y) {
                        self.drag = Some(Drag::Right);
                        return true;
                    }
                    let (_, h) = self.driver.renderer.panel_cell();
                    if self.right_rect.contains(x, y) {
                        let row = (y as usize - self.right_rect.y) / h;
                        // 第 0 行是三页页签；Git 页按钮行按当帧按钮数等分，其余页按三列。
                        let columns = match (row, self.right_page) {
                            (0, _) => 3,
                            (_, RightPage::Git) if row > 0 => self.git_toolbar().columns,
                            _ => 3,
                        };
                        let third =
                            ((x as usize - self.right_rect.x) * columns / self.right_rect.w.max(1)).min(columns - 1);
                        self.chrome_dirty |= self.right_click(row, third);
                        return true;
                    }
                    if self.left_rect.contains(x, y) {
                        let row = (y as usize - self.left_rect.y) / h;
                        if row == 0 {
                            self.left_page =
                                match ((x as usize - self.left_rect.x) * 3 / self.left_rect.w.max(1)).min(2) {
                                    0 => LeftPage::Sessions,
                                    1 => LeftPage::Connections,
                                    _ => LeftPage::Files,
                                };
                            self.chrome_dirty = true;
                        } else if self.left_page == LeftPage::Connections && self.connections_empty() {
                            self.connections_guide_click(row);
                            self.chrome_dirty = true;
                        } else if self.left_page == LeftPage::Files {
                            #[cfg(any(test, feature = "sftp"))] // auth-workspace
                            {
                                // 操作行有七个按钮槽位（含打开）、第一行四个（上级/刷新/隐藏/排序），
                                // 其余行沿用三列；列号按行换算后交给面板。
                                let slots = if row == 3 {
                                    crate::workspace::remote_files::OPS_SLOTS
                                } else if row == 1 {
                                    4
                                } else {
                                    3
                                };
                                let column = (x as usize - self.left_rect.x) * slots / self.left_rect.w.max(1);
                                if self.sftp_click(row, column.min(slots - 1)) {
                                    return true;
                                }
                            }
                            let notify = self.driver.notify.clone();
                            if row == 1 {
                                match ((x as usize - self.left_rect.x) * 3 / self.left_rect.w.max(1)).min(2) {
                                    0 => self.chrome_dirty |= self.local_files.up(notify),
                                    1 => {
                                        let refreshed = self.local_files.refresh(false, notify.clone());
                                        self.chrome_dirty |= refreshed;
                                        if !refreshed && !self.local_files.loading {
                                            let root = self.panes[self.loaded]
                                                .profile
                                                .as_ref()
                                                .and_then(|(profiles, index)| match &profiles[*index].connection {
                                                    config::profiles::Connection::Local(shell) => {
                                                        shell.working_directory.as_deref()
                                                    }
                                                    _ => None,
                                                })
                                                .or(self.driver.config.shell.working_directory.as_deref())
                                                .unwrap_or(Path::new("."));
                                            self.chrome_dirty |= self.local_files.open(self.selected, root, notify);
                                        }
                                    }
                                    _ => self.chrome_dirty |= self.local_files.refresh(true, notify),
                                }
                            } else if row >= 4 {
                                self.chrome_dirty |=
                                    self.local_files.activate(self.local_files.offset + row - 4, notify);
                            }
                        } else if self.left_page == LeftPage::Connections {
                            let slot = (self.left_rect.w / 3).max(1);
                            let third = ((x as usize).saturating_sub(self.left_rect.x) / slot).min(2);
                            if self.forwards.is_some() {
                                self.forwards_click(row, third);
                            } else if row == 1 {
                                match third {
                                    0 => self.reconnect_remote(),
                                    1 => {
                                        if self.ssh.cancel() {
                                            self.notice("已取消待启动的 SSH，已有会话继续运行");
                                        }
                                    }
                                    _ => {
                                        self.open_forwards();
                                    }
                                }
                            } else if let Some(index) = row.checked_sub(2) {
                                let visible = (self.left_rect.h / h).saturating_sub(2);
                                let offset = self
                                    .profiles_offset
                                    .min(self.driver.config.connections.len().saturating_sub(visible));
                                let profiles = self.driver.config.connections.len();
                                let drawn = profiles.saturating_sub(offset).min(visible);
                                if index < drawn {
                                    self.add_with_profile(None, Some(offset + index));
                                } else if let Some(alias) = row
                                    .checked_sub(self.connection_alias_start(h) + 1)
                                    .and_then(|i| self.driver.config.ssh.aliases.get(i).cloned())
                                {
                                    self.open_ssh_alias(&alias);
                                }
                            }
                        } else {
                            self.session_click(row, h);
                        }
                        return true;
                    }
                }
                if let Some(id) = self.point_pane(x, y)
                    && self.select(id)
                {
                    self.capture = Some(id);
                    let rect = self.panes[self.loaded].rect;
                    self.driver.event(Self::local_event(Event::MouseDown { button, x, y, mods }, rect));
                }
            }
            Event::MouseMove { x, y, mods } => {
                if !x.is_finite() || !y.is_finite() {
                    return true;
                }
                self.tab_hover(x, y);
                if let Some(drag) = &self.drag {
                    self.layout_dirty = true;
                    match drag {
                        Drag::Split(divider) => {
                            let pos = if divider.axis == Axis::Across {
                                x - divider.area.x as f64
                            } else {
                                y - divider.area.y as f64
                            };
                            let length = if divider.axis == Axis::Across { divider.area.w } else { divider.area.h };
                            let ratio = (pos.max(0.0) * 1000.0 / length.max(1) as f64).clamp(150.0, 850.0) as u16;
                            self.tabs[self.tab].ratio(&divider.path, ratio);
                        }
                        Drag::Left => {
                            let min = 16 * self.driver.renderer.panel_cell().0.max(1);
                            self.left_width = (x.max(0.0) as usize).clamp(min, (self.width / 2).max(min));
                        }
                        Drag::Right => {
                            let min = 16 * self.driver.renderer.panel_cell().0.max(1);
                            self.right_width =
                                (self.width.saturating_sub(x.max(0.0) as usize)).clamp(min, (self.width / 2).max(min))
                        }
                        Drag::Tab(old) => {
                            self.bar.drop_at = self
                                .tab_at(x, y)
                                .filter(|&i| i != *old && self.tab_state[i].pinned == self.tab_state[*old].pinned);
                            self.chrome_dirty = true;
                            return true;
                        }
                    }
                    self.layout_due.get_or_insert(Instant::now() + Duration::from_millis(40));
                } else if let Some(id) =
                    self.capture.or_else(|| self.point_pane(x, y).filter(|id| *id == self.selected))
                {
                    if let Some(index) = self.index(id) {
                        self.load(index);
                        let rect = self.panes[index].rect;
                        self.driver.event(Self::local_event(Event::MouseMove { x, y, mods }, rect));
                        self.restore();
                    }
                } else {
                    if self.driver.hover.take().is_some() {
                        self.driver.dirty = true;
                    }
                    self.driver.hover_cell = None;
                }
            }
            Event::MouseUp { button, x, y, mods } => {
                if let Some(drag) = self.drag.take() {
                    if let Drag::Tab(old) = drag {
                        self.finish_tab_drag(old, x, y);
                        if let Some(new) = self.tab_at(x, y)
                            && old != new
                        {
                            self.move_tab(old, new);
                            self.layout_dirty = true;
                        }
                        return true;
                    }
                    self.layout_dirty = true;
                    if let Err(e) = self.relayout() {
                        self.notice(&e);
                    }
                    return true;
                }
                if let Some(id) = self.capture.take()
                    && let Some(index) = self.index(id)
                {
                    self.load(index);
                    let rect = self.panes[index].rect;
                    self.driver.event(Self::local_event(Event::MouseUp { button, x, y, mods }, rect));
                    self.restore();
                }
            }
            Event::Scroll { delta, x, y, mods } => {
                if self.scroll_tabs(delta, x, y) {
                    return true;
                }
                if self.left_page == LeftPage::Sessions && self.left_rect.contains(x, y) {
                    self.scroll_sessions(delta);
                    return true;
                }
                if self.left_page == LeftPage::Connections && self.left_rect.contains(x, y) {
                    let h = self.driver.renderer.panel_cell().1;
                    let lines = match delta {
                        ScrollDelta::Lines(v) => v * 3.0,
                        ScrollDelta::Pixels(v) => v / h as f64,
                    };
                    if lines.is_finite() {
                        self.profiles_scroll -= lines.clamp(-16.0, 16.0);
                        let movement = self.profiles_scroll.trunc() as isize;
                        self.profiles_scroll -= movement as f64;
                        let maximum = self
                            .driver
                            .config
                            .connections
                            .len()
                            .saturating_sub((self.left_rect.h / h).saturating_sub(2));
                        let offset = self.profiles_offset.saturating_add_signed(movement).min(maximum);
                        self.chrome_dirty |= offset != self.profiles_offset;
                        self.profiles_offset = offset;
                    }
                    return true;
                }
                if self.right_rect.contains(x, y) && self.right_page == RightPage::Git {
                    let h = self.driver.renderer.panel_cell().1;
                    let lines = match delta {
                        ScrollDelta::Lines(lines) => lines * 3.0,
                        ScrollDelta::Pixels(pixels) => pixels / h as f64,
                    };
                    self.chrome_dirty |=
                        self.git_scroll(lines, (self.right_rect.h / h).saturating_sub(self.git_list_top()));
                    return true;
                }
                if self.left_page == LeftPage::Files && self.left_rect.contains(x, y) {
                    let h = self.driver.renderer.panel_cell().1;
                    let lines = match delta {
                        ScrollDelta::Lines(lines) => lines * 3.0,
                        ScrollDelta::Pixels(pixels) => pixels / h as f64,
                    };
                    #[cfg(any(test, feature = "sftp"))] // auth-workspace
                    if self.sftp_scroll(lines, (self.left_rect.h / h).saturating_sub(4)) {
                        return true;
                    }
                    self.chrome_dirty |= self.local_files.scroll(lines, (self.left_rect.h / h).saturating_sub(4));
                    return true;
                }
                if let Some(id) = self.point_pane(x, y)
                    && let Some(index) = self.index(id)
                {
                    self.load(index);
                    let rect = self.panes[index].rect;
                    self.driver.event(Self::local_event(Event::Scroll { delta, x, y, mods }, rect));
                    self.restore();
                }
            }
            Event::Redraw => {
                self.full = true;
                self.chrome_dirty = true;
                for i in 0..self.panes.len() {
                    self.load(i);
                    self.driver.renderer.invalidate();
                    self.driver.dirty = true;
                }
                self.restore();
            }
            event => {
                self.driver.event(event);
            }
        }
        !self.quit
    }
}
