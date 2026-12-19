//! 窗口工作区。窗格独立拥有 Session/界面/画布；唯一 Renderer 共享字体及字形缓存。
//! UI 线程逐个借入窗格状态，后台线程从不访问这个借用槽。
use super::*;
use crate::render::{ChromeStyle as Style, ViewState};
use geometry::{Axis, Divider, Node, Rect};
use panes::{Frozen, Pane};
use persistence::RestoreLayout;
use std::hash::{Hash, Hasher};

mod actions;
#[cfg(any(test, feature = "sftp"))] // auth-workspace
mod authentication;
mod chrome;
mod closing;
mod connections;
mod events;
mod files;
mod focus;
mod forwards;
mod frame;
mod geometry;
mod git_panel;
mod interaction;
mod layout;
mod monitor_panel;
mod palette;
mod pane_edit;
mod panes;
mod persistence;
mod picker;
mod placement;
mod program_title;
pub(crate) mod projects;
mod remote;
#[cfg(any(test, feature = "sftp"))] // auth-workspace
mod remote_files;
mod session_list;
mod settings;
mod sidebar;
mod tab_bar;
mod tabs;

pub const MAX_PANES: usize = 8;
const HISTORY_POOL: usize = 64 * 1024 * 1024;
const MAX_PIXELS: usize = 8 * 1024 * 1024;
const MAX_GRID_CELLS: usize = 64 * 1024;
const DIVIDER: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LeftPage {
    #[default]
    Sessions,
    Connections,
    Files,
}
/// 右栏页：状态（会话/通知）、Git、监控。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum RightPage {
    #[default]
    Status,
    Git,
    Monitor,
}
enum Drag {
    Split(Divider),
    Left,
    Right,
    Tab(usize),
}
pub struct Workspace {
    driver: Congminal,
    settings_undo: Option<settings::Undo>,
    pending_close: Option<closing::Target>,
    paste_review: Option<(u64, Event)>,
    enabled: bool,
    panes: Vec<Pane>,
    tabs: Vec<Node>,
    tab_focus: [u64; MAX_PANES],
    /// 数值越小越近期。固定容量，重排时跟随标签，布局文件不持久化使用顺序。
    tab_rank: [usize; MAX_PANES],
    bar: tab_bar::Bar,
    picker: Option<picker::Picker>,
    session_offset: usize,
    tab_state: [tabs::TabState; MAX_PANES],
    tab: usize,
    /// 当前借给 driver 的窗格下标，遍历时可以与 selected 不同。
    loaded: usize,
    /// 输入焦点的稳定窗格 ID，删除其他窗格不改变此 ID。
    selected: u64,
    next_id: u64,
    frame: Framebuffer<'static>,
    width: usize,
    height: usize,
    generation: u64,
    dividers: Vec<Divider>,
    drag: Option<Drag>,
    capture: Option<u64>,
    paste_target: Option<u64>,
    left: bool,
    left_page: LeftPage,
    profiles_offset: usize,
    profiles_scroll: f64,
    ssh: remote::Connector,
    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    authentication: Option<authentication::Overlay>,
    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    auth_paste_barrier: bool,
    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    sftp: Option<remote_files::State>,
    #[cfg(feature = "sftp")]
    sftp_entry: remote_files::Entry,
    local_files: files::Browser,
    git: git_panel::Panel,
    monitor: monitor_panel::Panel,
    /// 连接页的转发规则页；打开时左栏改画规则列表。
    forwards: Option<forwards::Page>,
    /// 本次运行临时改过的转发规则（配置档下标 + 规则）。只对之后新建的连接生效。
    forwards_override: Option<(usize, config::profiles::Forwards)>,
    right_page: RightPage,
    /// 状态页里来自通知中心的行：行号 → 来源，用于点击定位。
    notice_rows: Vec<(usize, crate::notifications::Source)>,
    /// 打开远端文件时启动的系统程序；每帧回收已退出的，数量有上限。
    open_children: Vec<std::process::Child>,
    /// 状态页“清空通知”那一行；没有通知时为 None。
    clear_row: Option<usize>,
    /// 外部程序探测结果与它对应的程序清单；清单变了就重算，条数有上限。
    tools: Option<(u64, crate::tools::Report)>,
    right: bool,
    left_width: usize,
    right_width: usize,
    left_rect: Rect,
    right_rect: Rect,
    left_edge: Rect,
    right_edge: Rect,
    layout_due: Option<Instant>,
    chrome_dirty: bool,
    full: bool,
    last_draw: Instant,
    window_focus: bool,
    multiple: bool,
    quit: bool,
    capture_closing: bool,
    capture_recovery: Option<crate::tasks::LatestTask<(), ()>>,
    capture_recovery_at: Option<Instant>,
    capture_exit_notice: bool,
    status: Option<String>,
    round_robin: usize,
    pending_sweep: bool,
    resize_slot: Option<u64>,
    resize_cursor: usize,
    history_reclaim_goal: usize,
    history_reclaim_cursor: usize,
    right_stamp: u64,
    layout_store: Option<layout::Store>,
    layout_seen: Option<layout::Layout>,
    layout_dirty: bool,
    save_due: Option<Instant>,
    reading_layout: bool,
    allow_restore: bool,
    restoring: Option<RestoreLayout>,
}
impl Workspace {
    pub fn new(driver: Congminal) -> Result<Self, String> {
        let (width, height) = driver.renderer.pixel_size(driver.config.window.columns, driver.config.window.rows);
        let scale = driver.scale;
        let mut app = Self {
            enabled: false,
            generation: driver.renderer.generation(),
            driver,
            settings_undo:None,
            pending_close: None,
            paste_review:None,
            panes: vec![Pane {
                #[cfg(any(test, feature = "sftp"))] // auth-workspace
                auth_generation: 0,
                id: 1,
                state: None,
                rect: Rect::default(),
                title: "终端 1".into(),
                program: Default::default(),
                profile: None,
                remote: None,
                ended: false,
                unread: false,
                result: None,
                generation: 0,
            }],
            tabs: vec![Node::Leaf(1)],
            tab_focus: [1, 0, 0, 0, 0, 0, 0, 0],
            tab_rank: std::array::from_fn(|i| i),
            bar: Default::default(),
            picker:None,session_offset:0,
            tab_state: Default::default(),
            tab: 0,
            loaded: 0,
            selected: 1,
            next_id: 2,
            frame: Framebuffer::new(0, 0),
            width: width as usize,
            height: height as usize,
            dividers: Vec::new(),
            drag: None,
            capture: None,
            paste_target: None,
            left: false,
            left_page: LeftPage::Sessions,
            profiles_offset: 0,
            profiles_scroll: 0.0,
            ssh: remote::Connector::default(),
            #[cfg(any(test, feature = "sftp"))] // auth-workspace
            authentication: None,
            #[cfg(any(test, feature = "sftp"))] // auth-workspace
            auth_paste_barrier: false,
            #[cfg(any(test, feature = "sftp"))] // auth-workspace
            sftp: None,
            #[cfg(feature = "sftp")]
            sftp_entry: remote_files::Entry::default(),
            local_files: files::Browser::default(),
            git: git_panel::Panel::new(),
            monitor: monitor_panel::Panel::new(),
            forwards: None,
            forwards_override: None,
            right_page: RightPage::Status,
            notice_rows: Vec::new(),
            open_children: Vec::new(),
            clear_row: None,
            tools: None,
            right: false,
            left_width: (220.0 * scale) as usize,
            right_width: (280.0 * scale) as usize,
            left_rect: Rect::default(),
            right_rect: Rect::default(),
            left_edge: Rect::default(),
            right_edge: Rect::default(),
            layout_due: None,
            chrome_dirty: true,
            full: true,
            last_draw: Instant::now() - FRAME_INTERVAL,
            window_focus: true,
            multiple: false,
            quit: false,
            capture_closing: false,
            capture_recovery: None,
            capture_recovery_at: None,
            capture_exit_notice: false,
            status: None,
            round_robin: 0,
            pending_sweep: false,
            resize_slot: None,
            resize_cursor: 0,
            history_reclaim_goal: 0,
            history_reclaim_cursor: 0,
            right_stamp: 0,
            layout_store: None,
            layout_seen: None,
            layout_dirty: false,
            save_due: None,
            reading_layout: false,
            allow_restore: true,
            restoring: None,
        };
        if !app.driver.resize(app.width as u32, app.height as u32) {
            return Err("初始画布分配失败".into());
        }
        app.panes[0].rect = Rect { x: 0, y: 0, w: app.width, h: app.height };
        if app.driver.config.restore_layout {
            let store = app
                .driver
                .config_path
                .as_deref()
                .ok_or_else(|| "未找到配置路径，无法保存布局".to_string())
                .and_then(layout::path)
                .and_then(|path| {
                    layout::Store::start(path, app.driver.notify.clone()).map_err(|e| format!("无法启动布局任务：{e}"))
                });
            match store {
                Ok(store) => {
                    app.layout_seen = Some(app.layout_snapshot());
                    app.layout_store = Some(store);
                    app.reading_layout = true;
                }
                Err(e) => app.notice(&e),
            }
        }
        Ok(app)
    }
    fn enable(&mut self) -> bool {
        if self.enabled {
            return true;
        }
        if self.width * self.height > MAX_PIXELS {
            self.driver.show_warnings(&["当前窗口超过工作区画布预算，请先缩小窗口".into()]);
            return false;
        }
        match self.relayout() {
            Ok(()) => {
                self.enabled = true;
                self.layout_dirty = true;
                true
            }
            Err(error) => {
                self.restore();
                self.driver.show_warnings(&[error]);
                false
            }
        }
    }
    fn capture_exit_gate(&mut self, keep: bool) -> bool {
        if keep && !self.capture_closing {
            return true;
        }
        if !self.capture_closing {
            self.capture_closing = true;
            self.git.stop_for_exit();
            self.monitor.stop_for_exit();
        }
        let unknown = crate::ssh::capture::unconfirmed_in(&self.git.pool) != 0;
        if unknown && self.capture_recovery_at.is_none_or(|at| Instant::now() >= at) {
            if self.capture_recovery.is_none() {
                let pool = self.git.pool.clone();
                self.capture_recovery =
                    crate::tasks::LatestTask::new_named("capture-cleanup", self.driver.notify.clone(), move |(), _| {
                        crate::ssh::capture::retry_cleanup_in(&pool);
                        Ok(())
                    })
                    .ok();
            }
            if let Some(task) = &self.capture_recovery {
                let _ = task.take();
                if !task.stats().running {
                    let _ = task.try_submit(());
                }
            }
            self.capture_recovery_at = Some(Instant::now() + Duration::from_secs(1));
        }
        let recovering = self.capture_recovery.as_ref().is_some_and(|task| {
            let s = task.stats();
            s.running || s.pending
        });
        let pending = self.git.exit_pending()
            || self.monitor.exit_pending()
            || crate::ssh::capture::active_in(&self.git.pool) != 0
            || recovering;
        if pending {
            if !self.capture_exit_notice {
                self.notice("正在结束 Git/监控后台任务；清理未确认时窗口会保留");
                self.capture_exit_notice = true;
            }
            return true;
        }
        false
    }
    fn notice(&mut self, message: &str) {
        if !self.enabled {
            self.driver.show_warnings(&[message.chars().take(256).collect()]);
            return;
        }
        self.status = Some(message.chars().take(256).collect());
        self.chrome_dirty = true;
    }

    /// 工作区级事件（Git、监控、远程写操作）进通知中心：先按来源静音、限速与同类合并过滤，
    /// 只有真正入列的通知才会再走系统横幅的 10 秒闸门。
    fn submit_notice(
        &mut self,
        source: crate::notifications::Source,
        category: crate::notifications::Category,
        detail: &'static str,
        outcome: crate::shell::Outcome,
        host: Option<&str>,
    ) -> bool {
        let notice = crate::notifications::Notice {
            id: 0,
            category,
            elapsed: std::time::Duration::ZERO,
            outcome,
            source,
            detail,
            repeat: 1,
        };
        let Some(notice) = self.driver.notifications.submit(
            notice,
            &self.driver.config.notifications,
            host,
            std::time::Instant::now(),
        ) else {
            return false;
        };
        self.driver.notify_notice(notice);
        self.chrome_dirty = true;
        true
    }
    fn resources(&mut self) {
        let mut totals = [0usize; 6];
        for i in 0..self.panes.len() {
            self.load(i);
            let (grid, history, marks) = self.driver.session.term.resource_bytes();
            let (input, output) = self.driver.session.resource_bytes();
            totals[0] += grid;
            totals[1] += history;
            totals[2] += marks;
            totals[3] += input + output;

            totals[5] += self.driver.session.term.shell.resource_bytes()
                + self.driver.session.term.link_bytes()
                + self.driver.search.resource_bytes()
                + self.driver.notifications.resource_bytes()
                + self.driver.output_copy.as_ref().map_or(0, shell::CopyOutput::resource_bytes);
        }
        self.restore();
        totals[5] +=
            self.local_files.bytes() + self.git.bytes() + self.monitor.bytes() + self.driver.config.connections.bytes();
        let (_, glyphs) = self.driver.renderer.resource_bytes(&self.driver.framebuffer);
        self.driver.show_warnings(&[format!("工作区资源（分项字节，非 RSS）：sessions={}/8 grid={} history={}/{} marks={} queues={} canvases={} metadata={} glyphs={} font-files={}；{}",self.panes.len(),totals[0],totals[1],HISTORY_POOL,totals[2],totals[3],totals[4]+self.frame.pixels.capacity()*4,totals[5],glyphs,Fonts::file_bytes(),crate::resources::current().snapshot().describe())]);
    }
    /// 活动会话的工作目录：优先 shell 通过 OSC 7 报告的真实目录，其次配置的启动目录。
    /// 远程窗格的读取通道：用配置档里的 ssh 程序在远端跑只读 git。
    /// 主机密钥与认证都交给 OpenSSH 自己处理，应用不代替用户接受密钥、也不弹密码框。
    fn git_remote(&self) -> Option<crate::git::Remote> {
        let pane = &self.panes[self.loaded];
        pane.remote.as_ref()?;
        let (profiles, index) = pane.profile.as_ref()?;
        let config::profiles::Connection::Ssh(ssh) = &profiles[*index].connection else { return None };
        Some(crate::git::Remote {
            program: PathBuf::from(crate::ssh::program(ssh)),
            host: ssh.host.clone(),
            user: ssh.user.clone(),
            port: ssh.port,
            identity: ssh.identity_file.clone(),
            jump: ssh.jump.clone(),
        })
    }

    /// 远端窗格的监控目标：与 Git 用同一套 SSH 配置档，读的是同一台主机。
    fn monitor_target(&self) -> Option<crate::monitor::remote::Target> {
        let pane = &self.panes[self.loaded];
        pane.remote.as_ref()?;
        let (profiles, index) = pane.profile.as_ref()?;
        let config::profiles::Connection::Ssh(ssh) = &profiles[*index].connection else { return None };
        Some(crate::monitor::remote::Target {
            program: PathBuf::from(crate::ssh::program(ssh)),
            host: ssh.host.clone(),
            user: ssh.user.clone(),
            port: ssh.port,
            identity: ssh.identity_file.clone(),
            jump: ssh.jump.clone(),
        })
    }

    /// 当前窗格的 Git 目标：远端会话返回远端目录（可能还没报告），本地返回本地目录。
    fn git_directory(&self) -> Option<PathBuf> {
        let pane = &self.panes[self.loaded];
        if pane.remote.is_some() {
            // 远端目录来自 shell 的 OSC 7 报告；还没报告时由面板显示“远程目录未知”。
            return self
                .driver
                .session
                .term
                .shell
                .directory
                .as_ref()
                .map(|directory| PathBuf::from(directory.path()))
                .filter(|path| !path.as_os_str().is_empty());
        }
        if let Some(directory) = &self.driver.session.term.shell.directory {
            let path = PathBuf::from(directory.path());
            if !path.as_os_str().is_empty() {
                return Some(path);
            }
        }
        pane.profile
            .as_ref()
            .and_then(|(profiles, index)| match &profiles[*index].connection {
                config::profiles::Connection::Local(shell) => shell.working_directory.clone(),
                _ => None,
            })
            .or_else(|| self.driver.config.shell.working_directory.clone())
            .or_else(|| std::env::current_dir().ok())
    }
    /// 触发 Git 刷新去抖的输入：窗格、目录、命令与通知变化。
    fn git_key(&self) -> u64 {
        let mut hash = crate::hash::Fnv::default();
        self.selected.hash(&mut hash);
        self.driver.selected_command.hash(&mut hash);
        self.driver.session.term.shell.phase.hash(&mut hash);
        if let Some(directory) = &self.driver.session.term.shell.directory {
            directory.path().hash(&mut hash);
        }
        self.driver.notifications.revision().hash(&mut hash);
        hash.finish()
    }
}
impl App for Workspace {
    fn pointer(&self, x: f64, y: f64) -> crate::platform::Pointer {
        use crate::platform::Pointer;
        if self.pending_close.is_some() || self.picker.is_some() || self.tab_popup_open() || !self.terminal_focused() {
            return Pointer::Arrow;
        }
        if !self.enabled {
            return Pointer::Text;
        }
        if let Some(Drag::Split(d)) = &self.drag {
            return if d.axis == Axis::Across { Pointer::Across } else { Pointer::Down };
        }
        if matches!(self.drag, Some(Drag::Left | Drag::Right))
            || self.left_edge.contains(x, y)
            || self.right_edge.contains(x, y)
        {
            return Pointer::Across;
        }
        if let Some(d) = self.dividers.iter().find(|d| d.rect.contains(x, y)) {
            return if d.axis == Axis::Across { Pointer::Across } else { Pointer::Down };
        }
        if self.tab_at(x, y).is_some() || self.plus_hit(x, y) {
            return Pointer::Hand;
        }
        if self.panes.iter().any(|p| p.rect.contains(x, y)) {
            return Pointer::Text;
        }
        Pointer::Arrow
    }

    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    fn protected_context(&self) -> Option<crate::platform::InputContext> {
        let context = self.authentication_context();
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        let context = context.or_else(|| self.transfer_paths_context());
        context
    }
    #[cfg(any(test, feature = "sftp"))] // auth-workspace
    fn protected_input(&mut self, input: crate::platform::ProtectedInput) -> bool {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        if self.authentication.is_none() && self.sftp.as_ref().is_some_and(remote_files::State::paths_active) {
            self.transfer_paths_input(input);
            return self.sftp_exit_gate(!self.quit);
        }
        self.authentication_input(input);
        self.sftp_exit_gate(!self.quit)
    }
    fn event(&mut self, event: Event) -> bool {
        if let Event::Occluded(occluded) = event {
            self.full = true;
            return self.driver.event(Event::Occluded(occluded));
        }
        if matches!(event, Event::FilesDropped { .. })
            && (!self.terminal_focused()
                || self.tab_popup_open()
                || self.picker.is_some()
                || self.composing()
                || self.driver.theme_preview.is_some())
        {
            return true;
        }
        if matches!(event, Event::CloseRequested) {
            self.cancel_paste();
            self.dismiss_tab_popup();
            self.dismiss_picker();
        }
        if self.handle_close_prompt(&event) {
            let keep = !self.quit;
            #[cfg(any(test, feature = "sftp"))]
            let keep = self.sftp_exit_gate(keep);
            return self.capture_exit_gate(keep);
        }
        if self.capture_closing {
            if matches!(&event, Event::Resize { .. } | Event::Focus(_)) {
                self.event_inner(event);
            }
            return self.capture_exit_gate(false);
        }
        #[cfg(any(test, feature = "sftp"))]
        let exiting = self.sftp_exiting();
        #[cfg(not(any(test, feature = "sftp")))]
        let exiting = false;
        if !exiting && matches!(event, Event::CloseRequested) && self.defer_close(closing::Target::Window) {
            return true;
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if self.sftp_exiting() || (self.sftp.is_some() && matches!(&event, Event::CloseRequested)) {
            let keep = self.sftp_exit_event(event);
            return self.capture_exit_gate(keep);
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        let event = match self.transfer_paths_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        let event = match self.transfer_preparation_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        let event = match self.transfer_review_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let event = match self.authentication_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        #[cfg(any(test, feature = "sftp"))]
        let event = match self.transfer_list_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        #[cfg(any(test, feature = "sftp"))]
        let event = match self.transfer_notifications_event(event) {
            Some(event) => event,
            None => return self.sftp_exit_gate(!self.quit),
        };
        let keep = if self.layout_store.is_some() || self.restoring.is_some() {
            if matches!(
                &event,
                Event::Key { .. }
                    | Event::Text(_)
                    | Event::Preedit(_)
                    | Event::Paste(_)
                    | Event::ManagedPaste(_)
                    | Event::PasteRequest
                    | Event::FilesDropped { .. }
                    | Event::Copy
                    | Event::MouseDown { .. }
                    | Event::Scroll { .. }
            ) {
                self.allow_restore = false;
                if self.restoring.take().is_some() {
                    self.notice("已取消自动布局恢复，保留当前操作");
                }
            }
            let keep = self.event_inner(event);
            self.observe_layout();
            keep
        } else {
            self.event_inner(event)
        };
        if self.local_files.owner != 0
            && (self.local_files.owner != self.selected
                || self.left_page != LeftPage::Files
                || !self.left_rect.visible())
        {
            self.chrome_dirty |= self.local_files.hide();
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let keep = self.sftp_exit_gate(keep);
        self.capture_exit_gate(keep)
    }
    fn tick(&mut self) -> bool {
        if self.capture_closing {
            return self.capture_exit_gate(false);
        }
        // 打开器进程在这里回收：退出后立刻不再占用进程表，也不新增线程。
        crate::open::reap(&mut self.open_children);
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        {
            self.sftp_tick();
            if self.sftp_exiting() {
                let keep = self.sftp_exit_gate(false);
                return self.capture_exit_gate(keep);
            }
        }
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        self.authentication_tick();
        #[cfg(any(test, feature = "sftp"))]
        if self.pending_close.is_some() && self.authentication.is_some() {
            self.cancel_close();
        }
        if self.paste_review.is_some() && !self.terminal_focused() {
            self.cancel_paste();
        }
        self.persistence_tick();
        self.step_cross_search();
        self.reclaim_history_tick();
        if !self.enabled {
            self.driver.session.set_resize_allowed(true);
            let keep = self.driver.tick() || self.restoring.is_some();
            #[cfg(any(test, feature = "sftp"))] // auth-workspace
            let keep = self.sftp_exit_gate(keep);
            return keep;
        }
        self.restore();
        // 共享配置/字体任务仍由一个借用槽管理；每个 PTY 各有分片预算，轮转顺序。
        let count = self.panes.len();
        let foreground = self.index(self.selected).unwrap();
        // 同时只构造/退休一份历史输出；持有槽直到旧行释放，取消完成后轮换。
        let slot =
            self.resize_slot.and_then(|id| self.index(id)).filter(|&i| self.pane_resize_pending(i)).or_else(|| {
                (0..count).map(|n| (self.resize_cursor + n) % count).find(|&i| self.pane_resize_pending(i))
            });
        self.resize_slot = slot.map(|i| self.panes[i].id);
        if let Some(index) = slot {
            self.resize_cursor = (index + 1) % count;
        }
        let mut order = [0usize; MAX_PANES];
        order[0] = foreground;
        let mut used = 1;
        if let Some(index) = slot.filter(|&i| i != foreground) {
            order[used] = index;
            used += 1;
        }
        for offset in 0..count {
            let i = (self.round_robin + offset) % count;
            if i != foreground && Some(i) != slot {
                order[used] = i;
                used += 1;
            }
        }
        let started = Instant::now();
        self.pending_sweep = false;
        for (ordinal, index) in order[..count].iter().copied().enumerate() {
            if ordinal > 0 && Some(index) != slot && started.elapsed() >= Duration::from_millis(4) {
                self.pending_sweep = true;
                break;
            }
            if index != foreground {
                self.round_robin = (index + 1) % count;
            }
            self.load(index);
            self.driver.pane_visible = self.panes[index].rect.visible();
            self.driver.session.set_poll_budget(self.panes[index].id == self.selected && self.window_focus);
            self.driver.session.set_resize_allowed(Some(index) == slot);
            let resize_turn = self.driver.session.resize_turn();
            {
                let bytes = self.driver.session.output_bytes();
                let rules = (self.forwards.is_some() || self.forwards_override.is_some())
                    .then(|| self.driver.config.connections.clone());
                let ticked = self.driver.tick();
                if rules.is_some_and(|old| !old.shares(&self.driver.config.connections)) {
                    self.forwards = None;
                    self.forwards_override = None;
                    self.chrome_dirty = true;
                }
                if index != foreground && bytes != self.driver.session.output_bytes() && !self.panes[index].unread {
                    self.panes[index].unread = true;
                    self.chrome_dirty = true;
                }
                // 有过输出就说明远端已经连上并开始交互：之后的状态才算“活动”。
                if self.driver.session.output_bytes() > 0
                    && let Some(remote) = &mut self.panes[index].remote
                    && remote.phase() == remote::Phase::Starting
                {
                    remote.mark_output();
                    self.chrome_dirty = true;
                }
                // 前台认证覆盖层正在等这个窗格的凭据：状态机据此报“认证中”，不靠输出猜。
                let authenticating = self.authenticating_pane(index);
                if let Some(remote) = &mut self.panes[index].remote {
                    remote.set_authenticating(authenticating);
                }
                if !ticked && !self.panes[index].ended {
                    self.panes[index].ended = true;
                    if let Some(remote) = &mut self.panes[index].remote {
                        remote.finish(self.driver.session.exit_status().flatten());
                    }
                    self.chrome_dirty = true;
                    // 连接结束也进通知中心：远端断开与连接失败要能事后追溯。
                    self.report_ssh_end(index);
                }
                // 完成事件由驱动统一消费，静音状态不影响标签的任务结果。
                if let Some(outcome) = self.driver.tick_outcome.take() {
                    if index != foreground {
                        self.panes[index].result = Some(outcome);
                    }
                    self.chrome_dirty = true;
                }
                if let Some(title) = self.driver.take_title() {
                    let title: String = title.chars().filter(|c| !c.is_control()).take(128).collect();
                    if title != self.panes[index].title {
                        self.panes[index].title = title;
                        self.panes[index].program.title_changed();
                        self.chrome_dirty = true;
                    }
                }
                // 远程窗格的前台总是 ssh，标题交给远端
                let now = Instant::now();
                if !self.panes[index].ended
                    && self.panes[index].remote.is_none()
                    && self.panes[index].program.observe(self.driver.session.output_bytes(), now)
                {
                    let foreground = self.driver.session.foreground();
                    if self.panes[index].program.probed(foreground, now) {
                        self.chrome_dirty = true;
                    }
                }
                if Some(index) == slot && self.driver.session.resize_turn() != resize_turn {
                    self.resize_slot = None;
                }
            }
        }
        self.restore();
        if self.right_rect.visible() || !self.driver.config.notifications.hide_context {
            let stamp = self.sidebar_stamp();
            if stamp != self.right_stamp {
                self.right_stamp = stamp;
                self.chrome_dirty = true;
            }
        }
        let generation = self.driver.renderer.generation();
        if generation != self.generation {
            self.generation = generation;
            if let Err(e) = self.relayout() {
                self.notice(&e);
            }
        }
        if self.layout_due.is_some_and(|at| Instant::now() >= at)
            && let Err(e) = self.relayout()
        {
            self.layout_due = None;
            self.notice(&e);
        }
        self.poll_remote();
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let remote_files = self.sftp_route();
        #[cfg(not(any(test, feature = "sftp")))]
        let remote_files = false;
        if !remote_files
            && self.left_page == LeftPage::Files
            && self.left_rect.visible()
            && self.left_rect.h >= 4 * self.driver.renderer.panel_cell().1
        {
            if self.local_files.owner != self.selected {
                let root = self.panes[self.loaded]
                    .profile
                    .as_ref()
                    .and_then(|(profiles, index)| match &profiles[*index].connection {
                        config::profiles::Connection::Local(shell) => {
                            Some(shell.working_directory.as_deref().unwrap_or(Path::new(".")))
                        }
                        _ => None,
                    })
                    .or(self.driver.config.shell.working_directory.as_deref())
                    .unwrap_or(Path::new("."));
                self.chrome_dirty |= self.local_files.open(self.selected, root, self.driver.notify.clone());
            }
            self.chrome_dirty |= self.local_files.poll(self.selected);
        } else {
            self.chrome_dirty |= self.local_files.hide();
        }
        let git_dir = self.git_directory();
        let git_remote = self.git_remote();
        let git_key = self.git_key();
        let visible = self.right && self.right_rect.visible();
        self.chrome_dirty |= self.git.tick(
            self.selected,
            git_dir.as_deref(),
            git_remote.as_ref(),
            git_key,
            self.driver.notify.clone(),
            visible,
            visible && self.right_page == RightPage::Git,
            self.window_focus,
            &self.driver.config.git,
        );
        let monitor_target = self.monitor_target();
        self.chrome_dirty |= self.monitor.set_target(monitor_target);
        let monitor_visible = visible && self.right_page == RightPage::Monitor && !self.driver.occluded;
        #[cfg(any(test, feature = "sftp"))]
        let monitor_visible =
            monitor_visible && !self.sftp.as_ref().is_some_and(|s| s.task_list_open() || s.transfer_input_active());
        self.chrome_dirty |= self.monitor.tick(
            visible,
            monitor_visible,
            self.terminal_focused(),
            &self.driver.config.monitor,
            self.driver.notify.clone(),
        );
        while let Some((op, ok)) = self.git.take_notice() {
            let outcome = if ok { crate::shell::Outcome::Exit(0) } else { crate::shell::Outcome::Exit(1) };
            self.submit_notice(
                crate::notifications::Source::Git,
                crate::notifications::Category::GitWrite,
                op,
                outcome,
                // Git 面板只读本地仓库，没有主机维度。
                None,
            );
        }
        if self.monitor.take_failure() {
            self.submit_notice(
                crate::notifications::Source::Monitor,
                crate::notifications::Category::MonitorFailed,
                "",
                crate::shell::Outcome::Unknown,
                // 本地采样没有主机维度。
                None,
            );
        }
        if let Some(alert) = self.monitor.take_alert() {
            self.submit_notice(
                crate::notifications::Source::Monitor,
                crate::notifications::Category::MonitorAlert,
                alert.label(),
                crate::shell::Outcome::Unknown,
                None,
            );
        }
        let keep = !self.quit && (self.multiple || !self.panes[0].ended);
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        let keep = self.sftp_exit_gate(keep);
        self.capture_exit_gate(keep)
    }
    fn needs_redraw(&self) -> bool {
        self.frame_pending()
    }
    fn draw(&mut self) -> Option<(&Framebuffer<'static>, Damage)> {
        self.draw_frame()
    }
    fn take_title(&mut self) -> Option<String> {
        if !self.enabled
            && let Some(title) = self.driver.take_title()
        {
            self.panes[0].title = title.chars().filter(|c| !c.is_control()).take(128).collect();
        }
        // The native window keeps its initial application name; OSC titles
        // remain available to tabs/panes without copying them to the caption.
        None
    }
    fn deadline(&self) -> Option<Instant> {
        self.next_deadline()
    }
    fn take_clipboard_request(&mut self) -> Option<ClipboardRequest> {
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if let Some(overlay) = &mut self.authentication {
            return overlay.controller.take_clipboard_request();
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        if self.sftp.as_ref().is_some_and(remote_files::State::paths_active) {
            return self.transfer_paths_clipboard();
        }
        if !self.enabled {
            let request = self.driver.take_clipboard_request();
            if matches!(&request, Some(ClipboardRequest::Paste(_))) {
                if self.paste_target.is_some() {
                    self.notice("正在等待上一次剪贴板读取，请稍后重试");
                    return None;
                }
                self.paste_target = Some(self.selected);
            }
            return request;
        }
        for index in 0..self.panes.len() {
            self.load(index);
            if let Some(request) = self.driver.take_clipboard_request() {
                if matches!(request, ClipboardRequest::Paste(_)) {
                    if self.paste_target.is_some() {
                        self.restore();
                        self.notice("正在等待上一次剪贴板读取，请稍后重试");
                        return None;
                    }
                    self.paste_target = Some(self.panes[index].id);
                }
                self.restore();
                return Some(request);
            }
        }
        self.restore();
        None
    }
    fn ime_cursor_area(&self) -> (u32, u32, u32, u32) {
        #[cfg(any(test, feature = "sftp"))] // auth-workspace
        if let Some(overlay) = &self.authentication {
            return overlay
                .controller
                .caret()
                .map_or((0, 0, 0, 0), |r| (r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32));
        }
        #[cfg(all(any(test, feature = "sftp"), any(target_os = "macos", target_os = "linux", windows)))]
        if self.sftp.as_ref().is_some_and(remote_files::State::paths_active) {
            return self
                .transfer_paths_caret()
                .map_or((0, 0, 0, 0), |r| (r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32));
        }
        if let Some(area) = self.picker_caret() {
            return area;
        }
        if let Some(area) = self.rename_caret() {
            return area;
        }
        if !self.enabled {
            return self.driver.ime_cursor_area();
        }
        let (x, y, w, h) = self.driver.ime_cursor_area();
        let r = self.panes[self.loaded].rect;
        let x = (x + r.x as u32).min(self.width.saturating_sub(1) as u32);
        let y = (y + r.y as u32).min(self.height.saturating_sub(1) as u32);
        (
            x,
            y,
            w.min((self.width as u32).saturating_sub(x)).max(1),
            h.min((self.height as u32).saturating_sub(y)).max(1),
        )
    }

    fn window_opacity(&self) -> Option<f32> {
        // 平台层驱动的是 Workspace（不是外层的 Congminal），所以整窗属性在这里给。
        // 1.0 是默认值：返回 None 让平台层完全不碰窗口属性，避免每轮多一次系统调用。
        let opacity = self.driver.config.opacity;
        (opacity < 0.999).then_some(opacity as f32)
    }
    fn set_recording(&mut self, on: bool) {
        self.driver.set_recording(on);
        let (width, height) = (self.frame.width, self.frame.height);
        if !self.frame.set_recording(on) {
            eprintln!("congminal: 工作区画布分配失败或超过共享额度：{width}×{height}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests;
