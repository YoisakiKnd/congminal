//! 命令面板与快捷键共用动作表和分发入口。不会列出 send-text 的用户内容。
use super::{
    Action, MAX_PANES, Node, Workspace,
    picker::{Choice, Target},
};

fn label(name: &str) -> &str {
    match name {
        "copy" => "复制",
        "paste" => "粘贴",
        "page-up" => "向上翻页",
        "page-down" => "向下翻页",
        "history-top" => "历史顶部",
        "history-bottom" => "历史底部",
        "font-increase" => "放大字体",
        "font-decrease" => "缩小字体",
        "font-reset" => "重置字号",
        "next-theme" => "切换主题",
        "preview-themes" => "预览主题",
        "reset-theme" => "重置主题",
        "show-resources" => "资源统计",
        "search" => "搜索终端",
        "search-next" => "下一个匹配",
        "search-previous" => "上一个匹配",
        "open-link" => "打开链接",
        "copy-link" => "复制链接",
        "command-previous" => "上一条命令",
        "command-next" => "下一条命令",
        "select-command-output" => "选择命令输出",
        "copy-command-output" => "复制命令输出",
        "show-shell-status" => "Shell 状态",
        "show-notifications" => "通知中心",
        "toggle-notifications" => "切换通知静音",
        "clear-notifications" => "清空通知",
        "new-tab" => "新建标签",
        "close-pane" => "关闭窗格",
        "close-tab" => "关闭整个标签",
        "next-tab" => "下一个标签",
        "previous-tab" => "上一个标签",
        "move-tab-left" => "标签左移",
        "move-tab-right" => "标签右移",
        "split-right" => "向右分屏",
        "split-down" => "向下分屏",
        "next-pane" => "下一个窗格",
        "previous-pane" => "上一个窗格",
        "clear-screen" => "清屏",
        "clear-history" => "清除历史",
        "open-location" => "编辑器打开文件位置",
        "search-across" => "跨窗格搜索",
        "quick-switch" => "快速切换",
        "search-sessions" => "搜索会话",
        "fold-sessions" => "折叠或展开会话",
        "recent-tab" => "最近标签",
        "rename-tab" => "重命名标签",
        "pin-tab" => "固定或取消固定标签",
        "duplicate-tab" => "复制启动环境",
        "toggle-pane-zoom" => "最大化或还原窗格",
        "balance-panes" => "均分窗格",
        "swap-pane" => "交换窗格",
        "move-pane-previous-tab" => "移至上一标签",
        "move-pane-next-tab" => "移至下一标签",
        "resize-pane-left" => "左移分隔线",
        "resize-pane-right" => "右移分隔线",
        "resize-pane-up" => "上移分隔线",
        "resize-pane-down" => "下移分隔线",
        "focus-pane-left" => "聚焦左侧窗格",
        "focus-pane-right" => "聚焦右侧窗格",
        "focus-pane-up" => "聚焦上方窗格",
        "focus-pane-down" => "聚焦下方窗格",
        "connections" => "SSH 连接管理",
        "git-find" => "搜索 Git 面板",
        "task-notices" => "跨窗格任务通知",
        "settings" => "设置与诊断",
        "projects" => "最近项目与模板",
        "save-project" => "保存命名工作区",
        "save-template" => "保存布局模板",
        "toggle-left-sidebar" => "切换左侧栏",
        "toggle-right-sidebar" => "切换右侧栏",
        "show-git-panel" => "Git 面板",
        "show-monitor-panel" => "监控面板",
        _ if name.starts_with("go-to-tab-") => "切换标签",
        _ => name,
    }
}
impl Workspace {
    pub(super) fn available(&self, command: &Action) -> bool {
        let split = !matches!(self.tabs[self.tab], Node::Leaf(_));
        let multi = self.tabs.len() > 1;
        let pinned = self.tab_state[self.tab].pinned;
        match command {
            Action::GoToTab(n) => usize::from(*n) <= self.tabs.len(),
            Action::NewTab | Action::SplitRight | Action::SplitDown | Action::DuplicateTab => {
                self.panes.len() < MAX_PANES
            }
            Action::MoveTabLeft => self.tab > 0 && self.tab_state[self.tab - 1].pinned == pinned,
            Action::MoveTabRight => self.tab + 1 < self.tabs.len() && self.tab_state[self.tab + 1].pinned == pinned,
            Action::MovePaneNextTab | Action::MovePanePreviousTab => multi && (split || !pinned),
            Action::NextTab | Action::PreviousTab | Action::RecentTab => multi,
            Action::SwapPane
            | Action::BalancePanes
            | Action::TogglePaneZoom
            | Action::NextPane
            | Action::PreviousPane
            | Action::ResizePane(_) => split,
            Action::FocusPane(d) => self.neighbor(*d).is_some(),
            Action::ClosePane => split || !pinned,
            Action::CloseTab => !pinned,
            Action::PageUp | Action::PageDown | Action::HistoryTop | Action::HistoryBottom => {
                !self.driver.session.term.is_alt_screen()
            }
            Action::Copy => self.driver.session.selection.is_some(),
            Action::Paste => !self.panes[self.loaded].ended,
            Action::OpenLink | Action::CopyLink => self.driver.hover.is_some(),
            Action::CommandPrevious | Action::CommandNext | Action::SelectCommandOutput | Action::CopyCommandOutput => {
                self.driver.session.term.shell.navigate(None, false).is_some()
            }
            _ => true,
        }
    }
    pub(super) fn command_palette(&mut self) {
        let mut choices = Vec::new();
        for (name, command) in crate::action::NAMES {
            if matches!(command, Action::Ignore | Action::PassThrough | Action::CommandPalette) {
                continue;
            }
            let enabled = self.available(command);
            let keys = self.driver.config.bindings.shortcuts(command);
            let mark = if enabled { "" } else { "[不可用] " };
            let mut choice =
                Choice::new(format!("{mark}{}   {keys}   {name}", label(name)), Target::Command(command.clone()));
            choice.enabled = enabled;
            choices.push(choice);
        }
        choices.sort_by_key(|c| !c.enabled);
        self.open_picker("命令面板", choices);
    }
    pub(super) fn run_palette_command(&mut self, action: Action) {
        if !self.available(&action) {
            self.notice("当前状态下不可用");
            return;
        }
        if action == Action::ShowResources {
            self.resources();
        } else if !self.action(action.clone()) {
            self.driver.perform_action(action);
        }
    }
}
