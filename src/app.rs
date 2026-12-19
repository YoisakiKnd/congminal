//! 单窗格驱动。工作区按需借入会话，平台事件通过 App 进入。
use crate::{
    App, Arc, AtomicBool, Cancellation, ClipboardRequest, Config, Damage, Duration, Event, Focus, FocusTarget,
    FontConfig, Fonts, Framebuffer, Instant, Key, LatestTask, MouseButton, Notify, Ordering, PathBuf, Point, Renderer,
    Session, input, links, mouse, notifications, platform, search, shell,
};

mod clipboard;
mod commands;
mod paint;
mod pointer;
pub(super) mod settings;

/// 主线程持有单份渲染器。切换会话时只交换 Frozen 中列出的字段。
pub(super) struct Congminal {
    pub(super) session: Session,
    pub(super) close_prompt: Option<&'static str>,
    pub(super) renderer: Renderer,
    pub(super) framebuffer: Framebuffer<'static>,
    pub(super) viewport: (usize, usize),
    pub(super) shared_canvas: bool,
    // 本轮 poll 内最后一项命令结果，工作区读取后不跨会话保留。
    pub(super) tick_outcome: Option<shell::Outcome>,
    pub(super) config_changed: Arc<AtomicBool>,
    pub(super) last_io_notice: Option<Instant>,
    wake_pending: Arc<AtomicBool>,
    pub(super) config: Config,
    pub(super) config_path: Option<PathBuf>,
    pub(super) scale: f64,
    pub(super) clipboard_request: Option<ClipboardRequest>,
    // 窗口级复制代次，不随 PaneState 交换；旧窗格的晚到结果不能覆盖新复制。
    pub(super) copy_epoch: u64,
    pub(super) copy_exhausted: bool,
    pub(super) focus: Focus,
    pub(super) watcher_cancel: Cancellation,
    pub(super) notify: Notify,
    pub(super) font_task: Option<LatestTask<FontConfig, (FontConfig, Fonts)>>,
    pub(super) font_deadline: Option<Instant>,
    pub(super) loaded_font: FontConfig,
    pub(super) zoom: f32,
    pub(super) search: search::Search,
    pub(super) hover: Option<links::Hit>,
    pub(super) hover_cell: Option<Point>,
    pub(super) link_click: bool,
    pub(super) opener: Option<LatestTask<links::Url, ()>>,
    pub(super) system_notifier: Option<LatestTask<notifications::Notice, ()>>,
    pub(super) notification_gate: Arc<notifications::SystemGate>,
    pub(super) notifications: notifications::Center,
    pub(super) command_view: bool,
    pub(super) command_selection: bool,
    pub(super) selected_command: Option<u64>,
    pub(super) output_copy: Option<shell::CopyOutput>,
    pub(super) pane_visible: bool,
    pub(super) occluded: bool,
    pub(super) last_draw: Instant,
    pub(super) dirty: bool,
    /// 状态栏摘要的复用缓冲，避免命令视图每帧新分配字符串。
    status_scratch: String,
    /// 光标闪烁的相位起点；有输入或输出时重置，让光标立刻回到“亮”。
    pub(super) blink_anchor: Instant,
    /// 上一帧光标是不是亮的，用来判断相位翻转要不要重绘。
    pub(super) last_cursor_on: bool,
    /// 主题预览：正在预览时记住原来的主题，取消就退回去。
    pub(super) theme_preview: Option<ThemePreview>,
}

/// 主题预览的临时状态。预览直接改 `config.theme`，所以窗口里看到的就是真效果。
pub(super) struct ThemePreview {
    original: crate::config::theme::Theme,
    index: usize,
}

impl Congminal {
    pub(super) fn new(
        config: Config,
        config_path: Option<PathBuf>,
        renderer: Renderer,
        scale: f64,
        session: Session,
        wake_pending: Arc<AtomicBool>,
        notify: Notify,
    ) -> Self {
        let loaded_font = config.font.clone();
        Self {
            session,
            close_prompt: None,
            renderer,
            framebuffer: Framebuffer::new(0, 0),
            viewport: (0, 0),
            shared_canvas: false,
            tick_outcome: None,
            config_changed: Arc::new(AtomicBool::new(false)),
            last_io_notice: None,
            wake_pending,
            config,
            config_path,
            scale,
            watcher_cancel: Cancellation::default(),
            notify,
            font_task: None,
            font_deadline: None,
            loaded_font,
            zoom: 0.0,
            search: search::Search::default(),
            hover: None,
            hover_cell: None,
            link_click: false,
            opener: None,
            system_notifier: None,
            notification_gate: Arc::new(notifications::SystemGate::default()),
            notifications: notifications::Center::default(),
            command_view: false,
            command_selection: false,
            selected_command: None,
            output_copy: None,
            clipboard_request: None,
            copy_epoch: 0,
            copy_exhausted: false,
            focus: Focus { active: true },
            pane_visible: true,
            occluded: false,
            last_draw: Instant::now(),
            dirty: true,
            status_scratch: String::new(),
            blink_anchor: Instant::now(),
            last_cursor_on: true,
            theme_preview: None,
        }
    }

    pub(super) fn write_to_pty(&mut self, bytes: &[u8]) {
        if let Err(e) = self.session.write(bytes) {
            self.io_warning(&e.to_string());
        }
    }

    pub(super) fn io_warning(&mut self, message: &str) {
        eprintln!("congminal: {message}");
        if self.last_io_notice.is_none_or(|time| time.elapsed() >= Duration::from_secs(1)) {
            self.last_io_notice = Some(Instant::now());
            self.show_warnings(&[message.to_string()]);
        }
    }

    /// 配置里的问题用黄色文字显示在终端里（GUI 程序的 stderr 用户通常看不到）
    pub(super) fn show_warnings(&mut self, warnings: &[String]) {
        self.show_warning_refs(warnings.iter().map(String::as_str));
    }
    pub(super) fn show_warning_refs<'a>(&mut self, warnings: impl IntoIterator<Item = &'a str>) {
        for warning in warnings {
            eprintln!("congminal: {warning}");
            self.session.warning(warning);
        }
        self.dirty = true;
    }
}
impl App for Congminal {
    fn event(&mut self, event: Event) -> bool {
        if matches!(event, Event::Key { .. } | Event::Text(_) | Event::Preedit(_) | Event::Paste(_)) {
            // 有输入就把光标立刻点亮，别让用户在自己刚敲字时看不见光标。
            self.blink_anchor = Instant::now();
            self.last_cursor_on = true;
        }
        match event {
            Event::Wake => {
                // 唤醒只标记待办；实际解析每轮只做一次，避免原生事件队列一直清不空。
                self.wake_pending.store(false, Ordering::SeqCst);
            }
            Event::Key { key, mods } => {
                if self.focus.active && self.notifications.open {
                    self.notification_key(key, mods);
                    return true;
                }
                if self.focus.active && self.theme_preview.is_some() {
                    self.theme_preview_key(key, mods);
                    return true;
                }
                if key == Key::Escape && self.command_view && !self.search.active {
                    self.command_view = false;
                    self.output_copy = None;
                    self.dirty = true;
                    return true;
                }
                let target = if self.focus.active && self.search.active {
                    FocusTarget::Search
                } else {
                    self.focus.target(&self.session.preedit)
                };
                if target == FocusTarget::Search {
                    self.search_key(key, mods);
                    return true;
                }
                if target != FocusTarget::Terminal {
                    return true;
                }
                if self.shortcut(key, mods) {
                    return true;
                }
                // 打字时回到最底下
                if self.session.term.display_offset() > 0 {
                    self.session.term.scroll_to_bottom();
                    self.dirty = true;
                }
                let bytes = input::encode(key, mods, self.key_flags());
                if !bytes.is_empty() {
                    self.write_to_pty(&bytes);
                }
            }
            Event::Text(text) => {
                if self.notifications.open {
                    return true;
                }
                if self.search.active {
                    self.search.clear_preedit();
                    self.search.insert(&text, &self.session.term);
                    self.dirty = true;
                    return true;
                }
                self.session.preedit.clear();
                self.session.term.scroll_to_bottom();
                self.dirty = true;
                self.write_to_pty(text.as_bytes());
            }
            Event::MouseDown { .. } if self.notifications.open => {}
            Event::MouseDown { x, y, .. } if self.search.active && self.renderer.is_bar(&self.session.term, y) => {
                let _ = x;
            }
            Event::MouseDown { button, x, y, mods } if self.activate_link(button, x, y, mods) => {}
            Event::MouseDown { button, x, y, mods } if self.reports_mouse(mods) => {
                self.session.reported_button = Some(button);
                self.report_mouse(mouse::Action::Press(button), x, y, mods);
            }
            Event::MouseDown { button, x, y, .. } => self.mouse_down(button, x, y),
            // 按下发给了程序，抬起也要发给程序，否则它会以为按键一直没松开
            Event::MouseUp { button: MouseButton::Left, .. } if self.link_click => {
                self.link_click = false;
            }
            Event::MouseUp { button, x, y, mods } if self.session.reported_button == Some(button) => {
                self.session.reported_button = None;
                self.report_mouse(mouse::Action::Release(button), x, y, mods);
            }
            Event::MouseUp { button: MouseButton::Left, .. } => {
                self.session.selecting = false;
                if self.session.selection.as_ref().is_some_and(|s| s.range(&self.session.term).is_none()) {
                    self.session.selection = None;
                }
            }
            Event::MouseUp { .. } => {}
            Event::MouseMove { x, y, .. } if self.session.selecting => self.mouse_move(x, y),
            Event::MouseMove { x, y, mods } => {
                self.update_hover(x, y);
                if self.reports_mouse(mods) {
                    self.report_mouse(mouse::Action::Move(self.session.reported_button), x, y, mods);
                }
            }
            Event::Scroll { delta, x, y, mods } => self.scroll(delta, x, y, mods),
            Event::Occluded(occluded) => {
                if self.occluded != occluded {
                    self.occluded = occluded;
                    crate::term::trace(format_args!("occluded={occluded}"));
                    if occluded {
                        self.renderer.reclaim_caches();
                        platform::return_memory();
                    } else {
                        self.renderer.invalidate();
                        self.dirty = true;
                    }
                }
            }
            Event::Focus(focused) => {
                self.focus.active = focused;
                if !focused {
                    self.session.preedit.clear();
                    self.search.clear_preedit();
                    self.session.scroll_remainder = 0.0;
                }
                if self.session.term.modes().focus_events {
                    self.write_to_pty(if focused { b"\x1b[I" } else { b"\x1b[O" });
                }
                self.dirty = true;
            }
            Event::Copy => self.copy(),
            Event::PasteRequest => self.clipboard_request = Some(ClipboardRequest::Paste(Default::default())),
            Event::Paste(text) => self.paste(&text),
            Event::ManagedPaste(text) => self.paste_in(text.text(), text.budget().clone()),
            Event::PasteFailed => self.show_warning_refs(["剪贴板无文本、超限、额度不足或读取失败"]),
            Event::CopyFailed => self.show_warning_refs(["剪贴板复制失败，请重试"]),
            Event::ProtectedPaste(paste) => drop(paste),
            Event::Preedit(text) => {
                if self.notifications.open {
                    return true;
                }
                let mut end = text.len().min(search::QUERY_LIMIT);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                // 搜索复用已准入缓冲；终端只复制有界片段，不保留超大事件的capacity。
                if self.search.active {
                    self.search.set_preedit(&text[..end]);
                } else {
                    self.session.preedit = text[..end].to_owned();
                }
                self.dirty = true;
            }
            Event::Resize { width, height } => {
                self.resize(width, height);
            }
            // 窗口被遮挡后重新露出来：屏幕上的内容已经不可信，整屏重画
            Event::Redraw => {
                self.renderer.invalidate();
                self.dirty = true;
            }
            Event::FilesDropped { .. } => {}
            Event::CloseRequested => return false,
        }
        true
    }

    fn tick(&mut self) -> bool {
        self.tick_outcome = None;
        let text_stamp = self.session.term.text_stamp();
        if self.config_changed.swap(false, Ordering::AcqRel) {
            self.reload_config();
        }
        self.poll_fonts();
        let update = self.session.poll();
        if let Some(error) = update.error {
            self.io_warning(&error);
        }
        if self.session.term.text_stamp() != text_stamp {
            self.hover = None;
            self.hover_cell = None;
        }
        if update.changed {
            self.blink_anchor = Instant::now();
            self.last_cursor_on = true;
        }
        self.dirty |= update.changed;
        let notice_revision = self.notifications.revision();
        while let Some(event) = self.session.term.shell.take_event() {
            self.tick_outcome = Some(event.outcome);
            // 主机取自 shell 报告的 OSC 7 目录：状态栏显示的就是它，按主机静音才符合直觉。
            let host = self.session.term.shell.directory.as_ref().map(|d| d.host().to_string());
            if let Some(notice) = self.notifications.complete(
                event,
                &self.config.notifications,
                host.as_deref(),
                self.focus.active,
                Instant::now(),
            ) {
                self.notify_notice(notice);
                self.dirty = true;
            }
        }
        if update.finished
            && let Some(notice) = self.notifications.ended(
                &self.config.notifications,
                self.session.term.shell.directory.as_ref().map(|d| d.host().to_string()).as_deref(),
                self.focus.active,
                Instant::now(),
            )
        {
            self.notify_notice(notice);
        }
        self.dirty |= notice_revision != self.notifications.revision();
        if let Some(result) = self.system_notifier.as_ref().and_then(LatestTask::take) {
            self.system_notifier = None;
            self.notifications.system_error = result.is_err();
            self.dirty = true;
        }
        if self.output_copy.as_ref().is_some_and(|copy| self.copy_exhausted || copy.epoch() != self.copy_epoch) {
            self.output_copy = None;
        }
        if let Some(copy) = &mut self.output_copy {
            match copy.step(&self.session.term) {
                Ok(Some(text)) => {
                    self.queue_copy(Ok(text));
                    self.output_copy = None;
                }
                Err(message) => {
                    self.output_copy = None;
                    self.queue_copy(Err(message));
                }
                Ok(None) => {}
            }
        }
        if self.selected_command.is_some_and(|id| self.session.term.shell.command(id).is_none()) {
            self.selected_command = None;
            self.session.selection = None;
        }
        if self.command_selection
            && self
                .selected_command
                .and_then(|id| self.session.term.shell.command(id))
                .is_none_or(|c| c.output.is_none())
        {
            self.session.selection = None;
            self.command_selection = false;
        }
        let current = self.search.current();
        if self.pane_visible {
            self.dirty |= self.search.step(&self.session.term);
        }
        if self.search.current() != current
            && let Some((point, _)) = self.search.current()
        {
            self.session.term.reveal_line(point.line);
        }
        if let Some(result) = self.opener.as_ref().and_then(LatestTask::take) {
            self.opener = None;
            if let Err(error) = result {
                self.io_warning(&error);
            }
        }
        if self.pane_visible {
            self.update_ui();
        }
        !update.finished
    }

    fn needs_redraw(&self) -> bool {
        if self.occluded {
            return false;
        }
        (self.dirty && Instant::now() >= self.next_draw_time())
            // 闪烁相位翻转时也要重画：只重画光标所在行（行指纹含光标状态）。
            || (self.cursor_blinking() && self.cursor_on() != self.last_cursor_on)
    }

    fn deadline(&self) -> Option<Instant> {
        let draw = (self.dirty && !self.occluded).then(|| self.next_draw_time());
        let deadline = draw
            .into_iter()
            .chain(self.font_deadline)
            .chain((!self.occluded).then(|| self.blink_deadline()).flatten())
            .min();
        if self.session.resize_pending()
            || self.session.output_pending
            || self.search.pending()
            || self.output_copy.is_some()
        {
            Some(Instant::now())
        } else {
            deadline
        }
    }

    fn draw(&mut self) -> Option<(&Framebuffer<'static>, Damage)> {
        let (selection, focused, cursor_on) = self.prepare_draw();
        let damage = self.renderer.draw(
            &self.session.term,
            &self.session.preedit,
            selection,
            focused,
            cursor_on,
            &mut self.framebuffer,
        )?;
        Some((&self.framebuffer, damage))
    }

    fn take_title(&mut self) -> Option<String> {
        self.session.term.take_title()
    }

    fn set_recording(&mut self, on: bool) {
        // 工作区模式下这份画布已释放（0×0），切换只换存储方式
        let (width, height) = (self.framebuffer.width, self.framebuffer.height);
        if !self.framebuffer.set_recording(on) {
            eprintln!("congminal: 窗口像素超过帧缓冲/共享额度或分配失败：{width}×{height}");
        }
    }
    fn take_clipboard_request(&mut self) -> Option<ClipboardRequest> {
        let request = self.clipboard_request.take();
        if let Some(ClipboardRequest::Copy(text)) = &request
            && (self.copy_exhausted || text.epoch() != self.copy_epoch)
        {
            return None;
        }
        request.map(|request| match request {
            ClipboardRequest::Paste(request) => {
                ClipboardRequest::Paste(request.admit(self.session.term.resource_budget()))
            }
            request => request,
        })
    }

    fn ime_cursor_area(&self) -> (u32, u32, u32, u32) {
        let (x, y, w, h) = self
            .renderer
            .bar_cursor_rect(&self.session.term)
            .unwrap_or_else(|| self.renderer.cursor_rect(&self.session.term));
        // 准备新布局时旧光标可能落在已经缩小的画布之外。
        let (width, height) = (self.viewport.0.max(1) as u32, self.viewport.1.max(1) as u32);
        let (x, y) = (x.min(width - 1), y.min(height - 1));
        (x, y, w.min(width - x).max(1), h.min(height - y).max(1))
    }
}

impl Drop for Congminal {
    fn drop(&mut self) {
        self.watcher_cancel.cancel();
    }
}
