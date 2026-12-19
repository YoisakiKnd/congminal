//! 标签栏、侧栏与状态栏的画面编排和交互。
use super::{LeftPage, MAX_PANES, Path, Rect, RightPage, Style, Workspace, config, files, remote};
use std::hash::{Hash, Hasher};

impl Workspace {
    pub(super) fn sidebar_stamp(&self) -> u64 {
        let mut hash = crate::hash::Fnv::default();
        self.selected.hash(&mut hash);
        self.driver.session.term.shell.phase.hash(&mut hash);
        if let Some(directory) = &self.driver.session.term.shell.directory {
            directory.host().hash(&mut hash);
            directory.path().hash(&mut hash);
        }
        self.driver.selected_command.hash(&mut hash);
        self.driver.notifications.revision().hash(&mut hash);
        self.driver.notifications.system_error.hash(&mut hash);
        self.git.revision().hash(&mut hash);
        self.monitor.revision().hash(&mut hash);
        self.right_page.hash(&mut hash);
        hash.finish()
    }
    pub(super) fn chrome(&mut self) {
        let (cw, h) = self.driver.renderer.panel_cell();
        self.paint_tabs();
        let status = self.footer(cw);
        let style = if self.pending_close.is_some() {
            Style::Warning
        } else if self.panes[self.loaded].ended {
            Style::Error
        } else {
            Style::Footer
        };
        self.driver.renderer.panel(&mut self.frame, [0, self.height.saturating_sub(h), self.width, h], &status, style);
        if self.driver.theme_preview.is_some() && self.pending_close.is_none() && self.width > cw * 68 {
            for i in 1..=6 {
                self.frame.fill_rect(
                    self.width - (8 - i) * cw * 2,
                    self.height.saturating_sub(3 * h / 4),
                    cw,
                    h / 2,
                    self.driver.config.colors.palette[i],
                );
            }
        }
        if self.left_rect.visible() {
            let r = self.left_rect;
            self.driver.renderer.panel(&mut self.frame, [r.x, r.y, r.w, r.h], "", Style::Surface);
            let third = r.w / 3;
            for (i, (page, text)) in
                [(LeftPage::Sessions, "会话"), (LeftPage::Connections, "连接"), (LeftPage::Files, "文件")]
                    .into_iter()
                    .enumerate()
            {
                let width = if i == 2 { r.w - 2 * third } else { third };
                self.driver.renderer.panel(
                    &mut self.frame,
                    [r.x + i * third, r.y, width, h.min(r.h)],
                    if r.h >= h { text } else { "" },
                    Style::Tab(self.left_page == page),
                );
            }
            if self.left_page == LeftPage::Files {
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                let remote_painted = self.sftp_paint(r, h);
                #[cfg(not(any(test, feature = "sftp")))]
                let remote_painted = false;
                if !remote_painted {
                    let third = r.w / 3;
                    for (i, text) in ["上级", "刷新", if self.local_files.hidden { "隐藏 ✓" } else { "隐藏" }]
                        .into_iter()
                        .enumerate()
                    {
                        if r.h >= 2 * h {
                            self.driver.renderer.panel(
                                &mut self.frame,
                                [r.x + i * third, r.y + h, third, h],
                                text,
                                Style::Button { enabled: true, primary: false },
                            );
                        }
                    }
                    // 路径太长时保留尾部：目录名比开头的 `/home/<user>` 有用。
                    let cells = r.w.saturating_sub(3) / cw.max(1);
                    let path = crate::term::clip_tail(self.local_files.path_label().unwrap_or("本地目录"), cells);
                    if r.h >= 3 * h {
                        self.driver.renderer.panel_row(&mut self.frame, [r.x, r.y + 2 * h, r.w, h], &path, false);
                    }
                    let message = self.local_files.error.map(files::Error::message).unwrap_or_else(|| {
                        if self.local_files.loading {
                            "正在读取…"
                        } else {
                            self.local_files
                                .listing
                                .as_ref()
                                .map_or("点击刷新重试", |listing| listing.summary.as_str())
                        }
                    });
                    if r.h >= 4 * h {
                        self.driver.renderer.panel_row(
                            &mut self.frame,
                            [r.x, r.y + 3 * h, r.w, h],
                            message,
                            self.local_files.error.is_some()
                                || self.local_files.listing.as_ref().is_some_and(|listing| listing.limited),
                        );
                    }
                    if let Some(listing) = &self.local_files.listing {
                        for (index, entry) in listing
                            .entries
                            .iter()
                            .enumerate()
                            .skip(self.local_files.offset)
                            .take((r.h / h).saturating_sub(4))
                        {
                            let y = r.y + (index - self.local_files.offset + 4) * h;
                            self.driver.renderer.panel_row(
                                &mut self.frame,
                                [r.x, y, r.w, h],
                                &entry.label,
                                self.local_files.selected == Some(index),
                            );
                        }
                    }
                }
            } else if self.left_page == LeftPage::Connections && self.forwards_paint(r, h) {
                // 转发页接管左栏：按钮行 + 规则列表。
            } else if self.left_page == LeftPage::Connections && self.connections_empty() {
                self.connections_guide(r, h);
            } else if self.left_page == LeftPage::Connections {
                let profiles = &self.driver.config.connections;
                if profiles.is_empty() && r.h >= 3 * h {
                    self.driver.renderer.panel_row(&mut self.frame, [r.x, r.y + 2 * h, r.w, h], "尚未配置连接", false);
                }
                if r.h >= 2 * h {
                    // 三槽：重连 / 取消 / 转发（转发页编辑当前窗格配置档的 -L 规则）。
                    let slot = (r.w / 3).max(1);
                    self.driver.renderer.panel(
                        &mut self.frame,
                        [r.x, r.y + h, slot, h],
                        "重连",
                        Style::Button { enabled: self.panes[self.loaded].remote.is_some(), primary: false },
                    );
                    self.driver.renderer.panel(
                        &mut self.frame,
                        [r.x + slot, r.y + h, slot, h],
                        "取消",
                        Style::Button { enabled: self.ssh.pending(), primary: false },
                    );
                    self.driver.renderer.panel(
                        &mut self.frame,
                        [r.x + 2 * slot, r.y + h, slot, h],
                        "转发",
                        Style::Button { enabled: true, primary: false },
                    );
                }
                let visible = (r.h / h).saturating_sub(2);
                self.profiles_offset = self.profiles_offset.min(profiles.len().saturating_sub(visible));
                for (index, profile) in profiles.iter().enumerate().skip(self.profiles_offset).take(visible) {
                    let kind = match profile.connection {
                        config::profiles::Connection::Local(_) => "本地",
                        config::profiles::Connection::Ssh(_) => "SSH",
                    };
                    // 已经用这个配置档连过的窗格把当前阶段写在名字后面：启动中/活动/断开/失败。
                    let phase =
                        self.profile_phase(index).map(|phase| format!(" · {}", phase.label())).unwrap_or_default();
                    // 跳板机也写在这一行，省得去翻配置才知道这条连接经过谁。
                    let (jump, forwards) = match &profile.connection {
                        config::profiles::Connection::Ssh(ssh) => (ssh.jump.as_deref(), ssh.forwards.len()),
                        config::profiles::Connection::Local(_) => (None, 0),
                    };
                    let separator = if profile.group.is_empty() { "" } else { " / " };
                    // 跳板机与转发条数写在这一行，省得去翻配置才知道这条连接怎么走。
                    let mut text = format!("{kind} · {}{separator}{}{phase}", profile.group, profile.name);
                    if let Some(jump) = jump {
                        text.push_str(" · 经 ");
                        text.push_str(jump);
                    }
                    if forwards > 0 {
                        text.push_str(&format!(" · 转发 {forwards} 条"));
                    }
                    self.driver.renderer.panel_row(
                        &mut self.frame,
                        [r.x, r.y + (index - self.profiles_offset + 2) * h, r.w, h],
                        &text,
                        false,
                    );
                }
                // 缺 ssh 程序时把原因写在左栏最后一行：连接页本身要能说明为什么点不动，
                // 不能只让状态页去报。列表占满时不挤掉已有行。
                if self.ssh_program_missing() {
                    // 留出最后一行给状态栏：侧栏矩形包含它，画在同一行会被盖住。
                    let last = (r.h / h).saturating_sub(2);
                    if last >= 3 {
                        // 侧栏只有 24 列上下：先按显示列裁一次，别让提示被切在半个词上。
                        // 侧栏右缘的分隔线盖住最后一列，留 1 列余量。
                        let columns = (r.w / self.driver.renderer.panel_cell().0).saturating_sub(1);
                        let hint = crate::term::clip("缺 ssh 程序 · 见状态页", columns);
                        self.driver.renderer.panel_row(&mut self.frame, [r.x, r.y + last * h, r.w, h], &hint, true);
                    }
                }
                // 配置档之后列出 ~/.ssh/config 里的别名：点一下就按这个别名新建连接。
                let aliases = &self.driver.config.ssh.aliases;
                let start = self.connection_alias_start(h);
                if !aliases.is_empty() {
                    let rows = (r.h / h).saturating_sub(start);
                    if rows >= 2 {
                        self.driver.renderer.panel_row(
                            &mut self.frame,
                            [r.x, r.y + start * h, r.w, h],
                            "SSH 别名 · 来自 ssh 配置",
                            false,
                        );
                        for (index, alias) in aliases.iter().take(rows - 1).enumerate() {
                            let text = format!("别名 · {alias}");
                            self.driver.renderer.panel_row(
                                &mut self.frame,
                                [r.x, r.y + (start + 1 + index) * h, r.w, h],
                                &text,
                                false,
                            );
                        }
                    }
                }
            } else {
                self.paint_sessions(r, h);
            }
        }
        if self.right_rect.visible() {
            let r = self.right_rect;
            self.driver.renderer.panel(&mut self.frame, [r.x, r.y, r.w, r.h], "", Style::Surface);
            #[cfg(any(test, feature = "sftp"))]
            let transfer_painted = self.transfer_list_paint(r, h);
            #[cfg(not(any(test, feature = "sftp")))]
            let transfer_painted = false;
            if !transfer_painted {
                self.right_tabs_paint(r, h);
                match self.right_page {
                    RightPage::Git => self.git_paint(r, h),
                    RightPage::Monitor => self.monitor_paint(r, h),
                    RightPage::Status => self.status_paint(r, h),
                }
            }
        }
        let colors = self.driver.renderer.panel_colors();
        for r in self.dividers.iter().map(|d| d.rect).chain([self.left_edge, self.right_edge]) {
            if !r.visible() {
                continue;
            }
            self.frame.fill_rect(r.x, r.y, r.w, r.h, colors.surface);
            let thickness = (self.driver.scale.round() as usize).clamp(1, super::DIVIDER);
            let (w, h) = if r.w == super::DIVIDER { (thickness, r.h) } else { (r.w, thickness.min(r.h)) };
            self.frame.fill_rect(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h, colors.border);
        }
        self.focus_outline();
    }

    pub(super) fn focus_outline(&mut self) {
        if self.dividers.is_empty() {
            return;
        }
        let colors = self.driver.renderer.panel_colors();
        for p in &self.panes {
            let r = p.rect;
            if !r.visible() {
                continue;
            }
            let color = if self.selected == p.id && self.window_focus { colors.focus } else { colors.surface };
            let line = (self.driver.scale.round() as usize).clamp(1, 3).min(r.w).min(r.h);
            for x in [r.x, r.x + r.w - line] {
                self.frame.fill_rect(x, r.y, line, r.h, color);
            }
            for y in [r.y, r.y + r.h - line] {
                self.frame.fill_rect(r.x, y, r.w, line, color);
            }
        }
    }

    pub(super) fn footer(&self, cw: usize) -> String {
        if let Some(message) = self.close_message() {
            return message.into();
        }
        if self.driver.theme_preview.is_some() {
            let theme = self.driver.config.theme;
            return format!(
                "主题 {}/{}  {}   ← → 切换   Enter 应用   Esc 取消",
                theme.index() + 1,
                crate::config::theme::Theme::ALL.len(),
                theme.label()
            );
        }
        if let Some(status) = &self.status {
            return status.clone();
        }
        let p = &self.panes[self.loaded];
        let state = if p.ended {
            "已结束"
        } else if p.remote.is_some() {
            "SSH"
        } else {
            "本地"
        };
        let mut line = format!("{state}  {}/{}", self.tab + 1, self.tabs.len());
        let cells = (self.width / cw.max(1)).saturating_sub(2);
        let mut remaining = cells.saturating_sub(line.chars().map(crate::term::char_width).sum::<usize>());
        let mut append = |value: &str, limit: usize| {
            if remaining < 8 || value.is_empty() {
                return;
            }
            let text = crate::term::clip_tail(value, (remaining - 3).min(limit));
            line.push_str(" · ");
            line.push_str(text.as_ref());
            remaining = remaining.saturating_sub(3 + text.chars().map(crate::term::char_width).sum::<usize>());
        };
        if !self.driver.config.notifications.hide_context {
            append(p.program.label(&p.title), (cells / 4).max(8));
            let dir = self.git_directory();
            if let Some(dir) = &dir {
                append(&dir.to_string_lossy(), (cells / 2).max(8));
            }
            if let Some(snapshot) = &self.git.snapshot
                && snapshot.owner == self.selected
                && self.git.owner == self.selected
                && dir.as_deref() == self.git.dir.as_ref().map(|d| d.as_path())
            {
                append(&snapshot.head.describe(), 32);
            }
        }
        append(&format!("会话 {}/{}", self.panes.len(), MAX_PANES), 16);
        line
    }

    /// 某个配置档当前连接的阶段：优先当前窗格，其次第一个用它的窗格。
    /// 认证覆盖层是否正为这个窗格等待口令或主机密钥确认。
    /// 非预览构建没有覆盖层，恒为 false（只有密钥/agent 认证，没有可观察的“认证中”）。
    pub(super) fn authenticating_pane(&self, index: usize) -> bool {
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        {
            self.authentication.as_ref().is_some_and(|overlay| {
                let owner = overlay.controller.owner();
                owner.session == self.panes[index].id && owner.generation == self.panes[index].auth_generation
            })
        }
        #[cfg(not(any(test, feature = "sftp")))]
        {
            let _ = index;
            false
        }
    }
    /// 连接页里别名区的起始行：重连/取消两行之后是配置档，别名接在配置档后面。
    pub(super) fn connection_alias_start(&self, h: usize) -> usize {
        let visible = (self.left_rect.h / h).saturating_sub(2);
        let profiles = self.driver.config.connections.len();
        let offset = self.profiles_offset.min(profiles.saturating_sub(visible));
        let drawn = profiles.saturating_sub(offset).min(visible);
        2 + drawn
    }
    /// 点连接页里的 SSH 别名：按别名临时合成一个配置档后新建远程窗格。
    pub(super) fn open_ssh_alias(&mut self, alias: &str) {
        let program = self.driver.config.ssh.program.clone();
        match config::profiles::Profiles::alias_profile(alias, &program, &crate::resources::current()) {
            Some(profiles) => {
                self.start_remote_alias(profiles, 0, remote::Target::New(self.selected), alias.to_string())
            }
            None => self.notice("这个别名不能直接当主机名使用"),
        }
    }
    pub(super) fn profile_phase(&self, profile: usize) -> Option<remote::Phase> {
        let profiles = &self.driver.config.connections;
        let loaded = self.index(self.selected);
        let mut found = None;
        for (index, pane) in self.panes.iter().enumerate() {
            let Some((owner, at)) = &pane.profile else { continue };
            if *at != profile || !owner.shares(profiles) {
                continue;
            }
            let Some(state) = &pane.remote else { continue };
            if Some(index) == loaded {
                return Some(state.phase());
            }
            found = found.or(Some(state.phase()));
        }
        found
    }

    /// 状态页文本行：远程会话、本地 shell/命令、任务数、最近通知。
    /// 同时记下通知行号与来源，点击就能跳到对应页面。
    pub(super) fn status_rows(&mut self) -> Vec<String> {
        self.notice_rows.clear();
        self.clear_row = None;
        let mut rows = Vec::new();
        if let Some(remote) = &self.panes[self.loaded].remote {
            rows.push(remote.describe());
            // 重连在准备阶段失败时旧会话还在，单独一行说明，不覆盖当前阶段。
            if let Some(error) = remote.retry_error() {
                rows.push(format!("重连失败 · {error}"));
            }
        }
        rows.push(
            self.driver
                .session
                .term
                .shell
                .description_with(self.driver.selected_command, self.driver.config.notifications.hide_context)
                .to_string(),
        );
        let remote = self.panes.iter().filter(|pane| pane.remote.is_some()).count();
        rows.push(format!("会话 {} 个 · 远程 {} 个", self.panes.len(), remote));
        let tools = self.tools().summary();
        rows.push(tools);
        if !self.driver.notifications.is_empty() {
            // 第 0 行是页签，内容行从 1 开始。
            self.clear_row = Some(rows.len() + 1);
            rows.push(format!("通知 {} 条 · 点击清空", self.driver.notifications.len()));
        }
        for notice in self.driver.notifications.recent_notices() {
            // 第 0 行是页签，内容行从 1 开始。
            self.notice_rows.push((rows.len() + 1, notice.source));
            rows.push(notice.text());
        }
        rows
    }

    /// 需要探测的外部程序：Git 用的那个加上各 SSH 配置档用的 ssh（去重，条数有上限）。
    /// 配置里的 ssh 程序在 PATH 上找不到：连接页要自己说明为什么点不动。
    pub(super) fn ssh_program_missing(&mut self) -> bool {
        let program = self.driver.config.ssh.program.to_string_lossy().into_owned();
        let report = self.tools();
        report.tools.iter().any(|tool| tool.name == program && !tool.available())
    }

    fn tool_programs(&self) -> Vec<(String, &'static str)> {
        let config = &self.driver.config;
        let mut programs: Vec<(String, &'static str)> = Vec::new();
        let git =
            config.git.program.as_ref().map_or_else(|| "git".to_string(), |path| path.to_string_lossy().into_owned());
        programs.push((git, "Git 页"));
        // `[ssh] program` 是别名与未指定 program 的配置档共用的程序，单独列一条：
        // 连接页要能说明“缺 ssh”，不能只在有 SSH 配置档时才探测。
        let ssh = config.ssh.program.to_string_lossy().into_owned();
        if !programs.iter().any(|(name, _)| *name == ssh) {
            programs.push((ssh, "SSH/SFTP"));
        }
        for profile in config.connections.iter() {
            if programs.len() == crate::tools::MAX_TOOLS {
                break;
            }
            if let crate::config::profiles::Connection::Ssh(ssh) = &profile.connection {
                let program = ssh
                    .program
                    .clone()
                    .unwrap_or_else(|| if cfg!(windows) { "ssh.exe".to_string() } else { "ssh".to_string() });
                if !programs.iter().any(|(name, _)| *name == program) {
                    programs.push((program, "SSH/SFTP"));
                }
            }
        }
        programs.truncate(crate::tools::MAX_TOOLS);
        programs
    }

    /// 外部程序探测：只在需要时算一次，配置里的程序清单变了再算一次。
    pub(super) fn tools(&mut self) -> &crate::tools::Report {
        let mut stamp = std::collections::hash_map::DefaultHasher::new();
        self.driver.config.git.program.hash(&mut stamp);
        self.driver.config.ssh.program.hash(&mut stamp);
        for profile in self.driver.config.connections.iter() {
            if let config::profiles::Connection::Ssh(ssh) = &profile.connection {
                ssh.program.hash(&mut stamp);
            }
        }
        let key = stamp.finish();
        if self.tools.as_ref().is_none_or(|(old, _)| *old != key) {
            let programs = self.tool_programs();
            let report = crate::tools::Report::detect(&programs, &crate::tools::Report::search_path());
            self.tools = Some((key, report));
        }
        &self.tools.as_ref().unwrap().1
    }

    fn status_paint(&mut self, r: Rect, h: usize) {
        let rows = self.status_rows();
        let mut row = 2;
        self.panel_line(r, h, 1, "当前会话", Style::Heading);
        let notices = self.notice_rows.clone();
        let clear = self.clear_row;
        self.notice_rows.clear();
        self.clear_row = None;
        for (i, text) in rows.iter().enumerate() {
            if text.starts_with("外部程序") {
                row += 1;
                self.panel_line(r, h, row, "工具环境", Style::Heading);
                row += 1;
                // At most four tools; borrow the cached report without rebuilding its key strings.
                let tools = &self.tools.as_ref().unwrap().1.tools;
                for tool in tools {
                    let name = Path::new(&tool.name).file_name().and_then(|name| name.to_str()).unwrap_or(&tool.name);
                    let text = format!("{} · {}", name, if tool.available() { "就绪" } else { "未安装" });
                    if (row + 1) * h <= r.h {
                        self.driver.renderer.panel(&mut self.frame, [r.x, r.y + row * h, r.w, h], &text, Style::Text);
                    }
                    row += 1;
                }
                row += 1;
                continue;
            }
            let style = if clear == Some(i + 1) {
                self.clear_row = Some(row);
                Style::Button { enabled: true, primary: false }
            } else if let Some((_, source)) = notices.iter().find(|(original, _)| *original == i + 1) {
                self.notice_rows.push((row, *source));
                Style::Text
            } else {
                Style::Muted
            };
            if text.starts_with("Shell 状态未知") || text.starts_with("Shell状态未知") {
                self.panel_line(r, h, row, "等待 Shell 状态", style);
                row += 1;
                self.panel_paragraph(r, h, row, 3, "bash / zsh 支持 Shell 集成，\n可显示命令耗时和工作目录。");
                row += 3;
            } else {
                self.panel_line(r, h, row, text, style);
                row += 1;
            }
        }
        #[cfg(any(test, feature = "sftp"))]
        self.transfer_notifications_paint(r, h, row);
    }

    /// 画右栏三页页签：状态、Git、监控。
    fn right_tabs_paint(&mut self, r: Rect, h: usize) {
        let third = r.w / 3;
        for (index, (page, text)) in
            [(RightPage::Status, "状态"), (RightPage::Git, "Git"), (RightPage::Monitor, "监控")].into_iter().enumerate()
        {
            let width = if index == 2 { r.w - 2 * third } else { third };
            self.driver.renderer.panel(
                &mut self.frame,
                [r.x + index * third, r.y, width, h.min(r.h)],
                text,
                Style::Tab(self.right_page == page),
            );
        }
    }

    /// 右栏点击：第 0 行切页，其余按当前页分发。
    /// 切到右栏某一页；打开面板时才申请额度。
    fn show_right_page(&mut self, page: RightPage) -> bool {
        if page == self.right_page {
            return false;
        }
        self.right_page = page;
        match page {
            RightPage::Git => self.git.open(),
            RightPage::Monitor => self.monitor.open(),
            RightPage::Status => true,
        }
    }

    pub(super) fn task_notices(&mut self) {
        use super::picker::{Choice, Target};
        let mut rows = vec![];
        for (i, pane) in self.panes.iter().enumerate() {
            let center =
                if self.loaded == i { &self.driver.notifications } else { &pane.state.as_ref().unwrap().notifications };
            for n in center.recent_notices() {
                rows.push(Choice::new(format!("窗格 #{} · {}", pane.id, n.text()), Target::Notice(pane.id, n.source)));
            }
        }
        if rows.is_empty() {
            return self.notice("暂无任务通知");
        }
        self.open_picker("任务通知 · 每窗格最近 8 条", rows);
    }
    pub(super) fn jump_notice(&mut self, id: u64, source: crate::notifications::Source) {
        if !self.select(id) {
            return self.notice("通知所属会话已关闭");
        }
        if matches!(source, crate::notifications::Source::Git | crate::notifications::Source::Monitor) && !self.right {
            self.action(crate::Action::ToggleRightSidebar);
        }
        self.activate_source(source);
        self.chrome_dirty = true;
    }
    /// 状态页里点击某条通知：按来源跳到 Git、监控或文件页。
    fn notice_click(&mut self, row: usize) -> bool {
        if self.clear_row == Some(row) {
            self.driver.notifications.clear();
            self.notice_rows.clear();
            self.clear_row = None;
            self.chrome_dirty = true;
            return true;
        }
        let Some(source) = self.notice_rows.iter().find(|(r, _)| *r == row).map(|(_, s)| *s) else {
            return false;
        };
        self.activate_source(source)
    }
    fn activate_source(&mut self, source: crate::notifications::Source) -> bool {
        match source {
            crate::notifications::Source::Git => self.show_right_page(RightPage::Git),
            crate::notifications::Source::Monitor => self.show_right_page(RightPage::Monitor),
            crate::notifications::Source::Sftp | crate::notifications::Source::Transfers => {
                #[cfg(any(test, feature = "sftp"))]
                if source == crate::notifications::Source::Transfers && self.sftp.is_some() {
                    self.show_transfer_list();
                    return true;
                }
                if !self.left {
                    self.action(crate::Action::ToggleLeftSidebar);
                }
                if self.left_page == LeftPage::Files {
                    return false;
                }
                self.left_page = LeftPage::Files;
                self.chrome_dirty = true;
                true
            }
            crate::notifications::Source::Ssh => {
                if !self.left {
                    self.action(crate::Action::ToggleLeftSidebar);
                }
                if self.left_page == LeftPage::Connections {
                    return false;
                }
                self.left_page = LeftPage::Connections;
                self.chrome_dirty = true;
                true
            }
            crate::notifications::Source::Command(id) => {
                self.driver.selected_command = Some(id);
                self.driver.command_output(false);
                self.driver.dirty = true;
                true
            }
            crate::notifications::Source::Session => false,
        }
    }

    pub(super) fn right_click(&mut self, row: usize, third: usize) -> bool {
        if row == 0 {
            return self.show_right_page(match third {
                0 => RightPage::Status,
                1 => RightPage::Git,
                _ => RightPage::Monitor,
            });
        }
        match self.right_page {
            RightPage::Git => {
                let toolbar = self.git_toolbar();
                if row <= toolbar.rows {
                    toolbar.index(row, third).is_some_and(|index| {
                        if self.git.guide().is_some() {
                            self.tools = None;
                        }
                        self.git_click(1, index)
                    })
                } else if self.git.guide().is_some() {
                    false
                } else {
                    self.git_click(row - (toolbar.rows - 1), third)
                }
            }
            RightPage::Monitor => self.monitor_click(row),
            RightPage::Status => self.notice_click(row),
        }
    }
}
