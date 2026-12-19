//! 工作区按键动作。未消费的动作由当前窗格处理。
use super::{Action, Axis, Key, Mods, RightPage, Workspace};

impl Workspace {
    /// 单会话快速路径和多窗格共用同一入口。未消费的键再交给单窗格驱动。
    pub(super) fn dispatch_workspace_key(&mut self, key: Key, mods: Mods) -> bool {
        let focused = if self.enabled { self.window_focus } else { self.driver.focus.active };
        if !focused || self.composing() {
            return false;
        }
        let Some(action) = self.driver.config.bindings.action(key, mods) else {
            return false;
        };
        if self.enabled && *action == Action::ShowResources {
            self.resources();
            return true;
        }
        // 先判断归属，避免在这里复制可能很长的 SendText。
        Self::workspace_action(action) && self.action(action.clone())
    }

    fn workspace_action(action: &Action) -> bool {
        matches!(
            action,
            Action::NewTab
                | Action::RenameTab
                | Action::PinTab
                | Action::DuplicateTab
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
                | Action::ShowMonitorPanel
                | Action::ClearNotifications
        )
    }
    pub(super) fn action(&mut self, action: Action) -> bool {
        if !Self::workspace_action(&action) {
            return false;
        }
        if self.drag.is_some() || self.capture.is_some() {
            return true;
        }
        self.layout_dirty = true;
        if matches!(
            action,
            Action::NewTab
                | Action::SaveProject
                | Action::Projects
                | Action::Settings
                | Action::Connections
                | Action::GitFind
                | Action::TaskNotices
                | Action::SaveTemplate
                | Action::RenameTab
                | Action::PinTab
                | Action::DuplicateTab
                | Action::SearchSessions
                | Action::CommandPalette
                | Action::QuickSwitch
                | Action::SearchAcross
                | Action::FoldSessions
                | Action::SplitRight
                | Action::SplitDown
                | Action::ToggleLeftSidebar
                | Action::ToggleRightSidebar
                | Action::ShowGitPanel
                | Action::ShowMonitorPanel
        ) && !self.enable()
        {
            return true;
        }
        match action {
            Action::Connections => self.connections_menu(),
            Action::GitFind => self.git_find(),
            Action::TaskNotices => self.task_notices(),
            Action::Settings => self.settings(),
            Action::SaveProject => self.name_project(false),
            Action::SaveTemplate => self.name_project(true),
            Action::Projects => self.projects(),
            Action::OpenLocation => self.open_location(),
            Action::ClearHistory | Action::ClearScreen => {
                self.driver.session.term.clear_display(action == Action::ClearHistory);
                self.driver.session.selection = None;
                self.driver.search.restart(&self.driver.session.term);
                self.driver.renderer.invalidate();
                self.driver.dirty = true;
            }
            Action::SearchAcross => self.search_across(),
            Action::QuickSwitch => self.quick_switch(),
            Action::CommandPalette => self.command_palette(),
            Action::SearchSessions => self.search_sessions(),
            Action::FoldSessions => self.fold_sessions(self.tab),
            Action::RenameTab => self.rename_tab(),
            Action::PinTab => self.pin_tab(),
            Action::DuplicateTab => self.duplicate_tab(),
            Action::NewTab => self.add(None),
            Action::ClosePane | Action::CloseTab => {
                use super::closing::Target;
                if self.tab_state[self.tab].pinned
                    && (action == Action::CloseTab || matches!(self.tabs[self.tab], super::Node::Leaf(_)))
                {
                    self.notice("请先取消固定标签");
                    return true;
                }
                let target =
                    if action == Action::CloseTab { Target::Tab(self.selected) } else { Target::Pane(self.selected) };
                if !self.defer_close(target) {
                    self.finish_close(target);
                }
            }
            Action::SplitRight => self.add(Some(Axis::Across)),
            Action::SplitDown => self.add(Some(Axis::Down)),
            Action::GoToTab(n) => {
                if (1..=self.tabs.len()).contains(&usize::from(n)) {
                    self.select(self.tab_focus[usize::from(n) - 1]);
                }
            }
            Action::RecentTab => {
                if let Some(index) = self.tab_rank[..self.tabs.len()].iter().position(|&r| r == 1) {
                    self.select(self.tab_focus[index]);
                }
            }
            Action::NextTab | Action::PreviousTab => self.cycle_tab(action == Action::NextTab),
            Action::MoveTabLeft | Action::MoveTabRight => {
                let next = if action == Action::MoveTabLeft {
                    self.tab.saturating_sub(1)
                } else {
                    (self.tab + 1).min(self.tabs.len() - 1)
                };
                self.move_tab(self.tab, next);
            }
            Action::TogglePaneZoom
            | Action::BalancePanes
            | Action::ResizePane(_)
            | Action::SwapPane
            | Action::MovePaneNextTab
            | Action::MovePanePreviousTab => self.edit_panes(action),
            Action::FocusPane(direction) => {
                if let Some(id) = self.neighbor(direction) {
                    self.select(id);
                }
            }
            Action::NextPane | Action::PreviousPane => {
                let mut leaves = Vec::new();
                self.tabs[self.tab].leaves(&mut leaves);
                let current = leaves.iter().position(|id| *id == self.selected).unwrap_or(0);
                let next = if action == Action::NextPane {
                    (current + 1) % leaves.len()
                } else {
                    (current + leaves.len() - 1) % leaves.len()
                };
                self.select(leaves[next]);
            }
            Action::ToggleLeftSidebar => {
                self.left = !self.left;
                if let Err(e) = self.relayout() {
                    self.notice(&e);
                }
            }
            Action::ToggleRightSidebar => {
                self.right = !self.right;
                if let Err(e) = self.relayout() {
                    self.notice(&e);
                }
            }
            Action::ShowGitPanel => {
                self.right = true;
                self.right_page = RightPage::Git;
                let opened = self.git.open();
                self.chrome_dirty |= opened;
                if let Err(e) = self.relayout() {
                    self.notice(&e);
                }
            }
            Action::ShowMonitorPanel => {
                self.right = true;
                self.right_page = RightPage::Monitor;
                let opened = self.monitor.open();
                self.chrome_dirty |= opened;
                if let Err(e) = self.relayout() {
                    self.notice(&e);
                }
            }
            Action::ClearNotifications => {
                self.driver.notifications.clear();
                self.chrome_dirty = true;
            }
            _ => return false,
        }
        true
    }
}
