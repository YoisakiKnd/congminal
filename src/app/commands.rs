//! 单窗格动作、搜索和通知的按键处理。
use super::Congminal;
use crate::{
    Action, ClipboardRequest, Instant, Key, Kind, LatestTask, Mods, Selection, TaskStats, input, links, notifications,
    platform, resources, shell,
};

impl Congminal {
    /// 组合输入期间由平台输入法处理按键；普通 Ctrl+C 继续交给前台程序。
    pub(crate) fn shortcut(&mut self, key: Key, mods: Mods) -> bool {
        let Some(action) = self.config.bindings.action(key, mods).cloned() else {
            return mods.logo;
        };
        self.perform_action(action)
    }

    pub(crate) fn perform_action(&mut self, action: Action) -> bool {
        let page = self.session.term.rows().saturating_sub(1).max(1) as isize;
        if self.session.term.is_alt_screen()
            && matches!(action, Action::PageUp | Action::PageDown | Action::HistoryTop | Action::HistoryBottom)
        {
            return false;
        }
        match action {
            Action::Search => {
                self.search.open(&self.session.term);
                self.session.selecting = false;
                self.hover = None;
            }
            Action::SearchNext | Action::SearchPrevious => {
                if !self.search.active {
                    self.search.open(&self.session.term);
                    self.hover = None;
                    self.hover_cell = None;
                }
                self.search.navigate(&self.session.term, action == Action::SearchNext);
                if let Some((point, _)) = self.search.current() {
                    self.session.term.reveal_line(point.line);
                }
            }
            Action::OpenLink => self.open_hovered_link(),
            Action::CopyLink => {
                if let Some(hit) = self.hover_cell.and_then(|point| links::at(&self.session.term, point)) {
                    if !self.begin_copy() {
                        return true;
                    }
                    self.queue_copy(Ok(platform::CopyText::from_url(hit.url, self.copy_epoch)));
                }
            }
            Action::CommandPrevious | Action::CommandNext => {
                self.selected_command =
                    self.session.term.shell.navigate(self.selected_command, action == Action::CommandNext);
                self.command_view = true;
                if !self.session.term.is_alt_screen()
                    && let Some(command) = self.selected_command.and_then(|id| self.session.term.shell.command(id))
                {
                    self.session.term.reveal_line(command.prompt.line);
                }
            }
            Action::SelectCommandOutput | Action::CopyCommandOutput => {
                self.command_output(action == Action::CopyCommandOutput)
            }
            Action::ShowShellStatus => self.command_view = !self.command_view,
            Action::ShowNotifications => {
                self.notifications.toggle();
                self.search.close();
            }
            Action::ToggleNotifications => {
                self.config.notifications.muted = !self.config.notifications.muted;
                if self.config.notifications.muted {
                    self.system_notifier = None;
                }
                self.notifications.open = true;
            }
            Action::ClearNotifications => {
                self.notifications.clear();
                self.dirty = true;
            }
            Action::Copy => self.copy(),
            Action::Paste => self.clipboard_request = Some(ClipboardRequest::Paste(Default::default())),
            Action::PageUp => self.session.term.scroll_display(page),
            Action::PageDown => self.session.term.scroll_display(-page),
            Action::HistoryTop => self.session.term.scroll_display(isize::MAX / 2),
            Action::HistoryBottom => self.session.term.scroll_to_bottom(),
            Action::FontIncrease => self.change_zoom(1.0),
            Action::FontDecrease => self.change_zoom(-1.0),
            Action::FontReset => {
                self.zoom = 0.0;
                self.schedule_fonts();
            }
            Action::NextTheme => {
                self.config.cycle_theme();
                self.renderer.apply_style(&self.config, self.scale);
            }
            Action::PreviewThemes => self.preview_themes(),
            Action::ResetTheme => {
                self.config.reset_theme();
                self.renderer.apply_style(&self.config, self.scale);
                self.dirty = true;
            }
            Action::ShowResources => {
                let tasks = self.font_task.as_ref().map_or(TaskStats::default(), LatestTask::stats);
                let snapshot = resources::Snapshot::collect(&self.session, &self.renderer, &self.framebuffer, tasks);
                let extra = format!(
                    "{} search={} links={} shell={} notifications={} copy={} lost_events={} lost_commands={} skipped_system={} dropped_local_notices={}",
                    snapshot.describe(),
                    self.search.resource_bytes(),
                    self.session.term.link_bytes(),
                    self.session.term.shell.resource_bytes(),
                    self.notifications.resource_bytes(),
                    self.output_copy.as_ref().map_or(0, shell::CopyOutput::resource_bytes),
                    self.session.term.shell.lost_events,
                    self.session.term.shell.lost_commands,
                    self.notifications.dropped_system + self.notification_gate.skipped(),
                    self.notifications.dropped_local
                );
                self.show_warnings(&[extra]);
            }
            Action::SendText(text) => {
                self.session.term.scroll_to_bottom();
                self.write_to_pty(text.as_bytes());
            }
            Action::NewTab
            | Action::ClosePane
            | Action::CloseTab
            | Action::NextTab
            | Action::PreviousTab
            | Action::MoveTabLeft
            | Action::MoveTabRight
            | Action::SplitRight
            | Action::SplitDown
            | Action::NextPane
            | Action::PreviousPane
            | Action::TaskNotices
            | Action::GitFind
            | Action::Connections
            | Action::Settings
            | Action::SaveProject
            | Action::Projects
            | Action::SaveTemplate
            | Action::ClearScreen
            | Action::ClearHistory
            | Action::OpenLocation
            | Action::SearchAcross
            | Action::QuickSwitch
            | Action::CommandPalette
            | Action::SearchSessions
            | Action::FoldSessions
            | Action::GoToTab(_)
            | Action::RecentTab
            | Action::RenameTab
            | Action::PinTab
            | Action::DuplicateTab
            | Action::TogglePaneZoom
            | Action::BalancePanes
            | Action::ResizePane(_)
            | Action::SwapPane
            | Action::MovePaneNextTab
            | Action::MovePanePreviousTab
            | Action::FocusPane(_)
            | Action::ToggleLeftSidebar
            | Action::ToggleRightSidebar
            | Action::ShowGitPanel
            | Action::ShowMonitorPanel => return false,
            Action::Ignore => {}
            Action::PassThrough => return false,
        }
        self.dirty = true;
        true
    }

    pub(crate) fn command_output(&mut self, copy: bool) {
        self.output_copy = None;
        if copy && !self.begin_copy() {
            return;
        }
        if self.session.term.is_alt_screen() {
            return;
        }
        let id = self.selected_command.or_else(|| self.session.term.shell.navigate(None, false));
        let range = id.and_then(|id| self.session.term.shell.command(id)).and_then(|c| c.output);
        if let Some((start, end)) = range.filter(|(start, _)| start.line >= self.session.term.text_bounds().0) {
            self.selected_command = id;
            let mut selection = Selection::new(start, Kind::Simple);
            selection.update(end);
            self.session.selection = Some(selection);
            self.command_selection = true;
            self.session.selecting = false;
            self.command_view = true;
            if copy {
                self.output_copy =
                    Some(shell::CopyOutput::new(&self.session.term, (start, end)).with_epoch(self.copy_epoch));
            }
        } else {
            self.show_warnings(&["没有可靠的命令输出范围；请启用 Shell 集成，重排或备用屏幕会使范围失效".into()]);
        }
    }
    pub(crate) fn notify_notice(&mut self, notice: notifications::Notice) {
        let busy = self.system_notifier.as_ref().is_some_and(|task| {
            let stats = task.stats();
            stats.running || stats.pending || stats.result
        });
        if !self.notifications.allow_system(&self.config.notifications, busy, Instant::now()) {
            return;
        }
        if self.system_notifier.is_none() {
            let gate = self.notification_gate.clone();
            match LatestTask::new_named("system-notification", self.notify.clone(), move |notice, cancel| {
                gate.send(notice, cancel)
            }) {
                Ok(task) => self.system_notifier = Some(task),
                Err(_) => {
                    self.notifications.system_error = true;
                    return;
                }
            }
        }
        if let Some(task) = &self.system_notifier
            && task.try_submit(notice).is_err()
        {
            self.notifications.system_error = true;
        }
    }
    /// 回车定位：命令通知跳到该命令的输出；工作区面板类通知在单窗口下没有对应页面。
    fn activate_notice(&mut self) {
        let Some(notice) = self.notifications.current() else {
            self.notifications.open = false;
            self.dirty = true;
            return;
        };
        match notice.source {
            notifications::Source::Command(id) => {
                self.notifications.open = false;
                self.selected_command = Some(id);
                self.command_output(false);
                self.dirty = true;
            }
            _ => self.show_warning_refs(["该通知来自工作区面板：在窗口模式下点击状态页里的同一行可跳到对应页"]),
        }
    }
    pub(super) fn notification_key(&mut self, key: Key, mods: Mods) {
        match key {
            Key::Escape => self.notifications.open = false,
            Key::Enter => self.activate_notice(),
            Key::Up | Key::PageUp => self.notifications.move_item(true),
            Key::Down | Key::PageDown => self.notifications.move_item(false),
            Key::Delete => self.notifications.clear(),
            _ => {
                if let Some(Action::ShowNotifications | Action::ToggleNotifications) =
                    self.config.bindings.action(key, mods)
                {
                    self.shortcut(key, mods);
                }
            }
        }
        self.dirty = true;
    }
    pub(super) fn search_key(&mut self, key: Key, mods: Mods) {
        if !self.search.preedit().is_empty() {
            return;
        }
        match key {
            Key::Escape => {
                self.search.remember();
                self.search.close();
            }
            Key::Enter => {
                self.search.remember();
                self.search.navigate(&self.session.term, !mods.shift);
            }
            _ => {
                let action = self.config.bindings.action(key, mods);
                match action {
                    Some(Action::Copy) => self.copy(),
                    Some(Action::Paste) => self.clipboard_request = Some(ClipboardRequest::Paste(Default::default())),
                    Some(Action::SearchNext | Action::SearchPrevious) => {
                        self.search.navigate(&self.session.term, action == Some(&Action::SearchNext))
                    }
                    Some(Action::Search) => {}
                    Some(Action::SendText(text)) => {
                        let text = text.clone();
                        self.search.insert(&text, &self.session.term);
                    }
                    Some(Action::PassThrough | Action::Ignore) => {}
                    Some(_) => {
                        self.shortcut(key, mods);
                    }
                    None if mods == Mods::default() && matches!(key, Key::Up | Key::Down) => {
                        self.search.recall(key == Key::Up, &self.session.term)
                    }
                    None if mods == Mods::default() && matches!(key, Key::F(2) | Key::F(4)) => {
                        if key == Key::F(2) {
                            self.search.options.ignore_case ^= true;
                        } else {
                            self.search.options.whole_word ^= true;
                        }
                        self.search.restart(&self.session.term);
                    }
                    None if self.search.edit_key(key, &self.session.term) => {}
                    None => {
                        // 主键盘字符与数字小键盘都按文字进搜索框。
                        if let Some(c) = key.text()
                            && !mods.ctrl
                            && !mods.alt
                            && !mods.logo
                            && !c.is_control()
                        {
                            self.search.insert(c.encode_utf8(&mut [0; 4]), &self.session.term);
                        }
                    }
                }
            }
        }
        if let Some((point, _)) = self.search.current() {
            self.session.term.reveal_line(point.line);
        }
        self.dirty = true;
    }
    /// 当前终端模式里影响按键编码的两项（方向键/小键盘的应用模式）。
    pub(crate) fn key_flags(&self) -> input::Flags {
        let modes = self.session.term.modes();
        input::Flags {
            app_cursor: modes.app_cursor,
            app_keypad: modes.app_keypad,
            kitty: self.session.term.keyboard_flags(),
        }
    }
}
