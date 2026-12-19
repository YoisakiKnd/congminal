//! 单窗格网格调整、绘制时机、状态提示与光标闪烁。
use super::Congminal;
use crate::{
    CURSOR_BLINK_MS, Damage, Duration, FRAME_INTERVAL, Framebuffer, Instant, Point, SYNC_TIMEOUT, session, ui,
};

impl Congminal {
    pub(crate) fn resize(&mut self, width: u32, height: u32) -> bool {
        let (cols, rows) = self.renderer.grid_size(width as usize, height as usize);
        let plan = match self.session.prepare_resize(cols, rows) {
            Ok(plan) => plan,
            Err(_) => {
                self.renderer.reclaim_caches();
                match self.session.prepare_resize(cols, rows) {
                    Ok(plan) => plan,
                    Err(e) => {
                        eprintln!("congminal: 网格/重排准入失败，保留原尺寸：{e}");
                        return false;
                    }
                }
            }
        };
        self.resize_prepared(width, height, plan)
    }

    pub(crate) fn resize_prepared(&mut self, width: u32, height: u32, plan: session::ResizeRequest) -> bool {
        // 字符格子的像素尺寸随字体缩放变化，CSI 14/16 t 的查询按它换算。
        let (cell_w, cell_h) = self.renderer.cell_size();
        self.session.term.set_cell_pixels(cell_w as u32, cell_h as u32);
        if !self.shared_canvas && !self.framebuffer.resize(width as usize, height as usize) {
            self.renderer.reclaim_caches();
            if !self.framebuffer.resize(width as usize, height as usize) {
                eprintln!("congminal: 窗口像素超过帧缓冲/共享额度或分配失败：{width}×{height}");
                return false;
            }
        }
        self.viewport = (width as usize, height as usize);
        self.hover = None;
        self.hover_cell = None;
        if let Err(e) = self.session.commit_resize(plan) {
            eprintln!("调整 PTY 尺寸失败：{e}");
        }
        self.dirty = true;
        true
    }
    /// 最早什么时候可以画下一帧：离上一帧至少隔 FRAME_INTERVAL；程序在同步输出时等它结束（或者超时）
    pub(super) fn next_draw_time(&self) -> Instant {
        let paced = self.last_draw + FRAME_INTERVAL;
        match self.session.sync_since {
            Some(since) => paced.max(since + SYNC_TIMEOUT),
            None => paced,
        }
    }

    /// 状态栏的 Shell 摘要；`notifications.hide-context` 打开时不含主机与工作目录。
    pub(crate) fn shell_status(&self) -> String {
        self.session
            .term
            .shell
            .description_with(self.selected_command, self.config.notifications.hide_context)
            .to_string()
    }

    pub(super) fn update_ui(&mut self) {
        // 状态栏文本要在借用 renderer 之前准备好，并复用缓冲避免每帧分配。
        let status = if self.command_view && !self.search.active && !self.notifications.open {
            self.status_scratch.clear();
            self.status_scratch.push_str(&self.shell_status());
            Some(self.status_scratch.as_str())
        } else {
            None
        };
        let state = self.renderer.ui_state();
        state.begin_matches(&self.search);
        if let Some(range) = self.search.current() {
            state.decorate(ui::Decoration { range, kind: ui::DecorationKind::Current });
        }
        if let Some(hit) = &self.hover {
            state.decorate(ui::Decoration { range: hit.range, kind: ui::DecorationKind::Link });
        }
        if let Some(prompt) = self.close_prompt {
            state.message(format_args!("{prompt}"));
        } else if self.search.active {
            state.search(&self.search, self.session.term.cols());
        } else if self.notifications.open {
            state.message(format_args!("{}", self.notifications.description(self.config.notifications.muted)));
        } else if !self.shared_canvas
            && let Some(preview) = &self.theme_preview
        {
            let theme = crate::config::theme::Theme::at(preview.index);
            state.message(format_args!("主题预览：{}（← → 切换 · Enter 应用 · Esc 取消）", theme.label()));
        } else if let Some(status) = status {
            state.message(format_args!("{status}"));
        } else if let Some(hit) = &self.hover {
            state.message(format_args!("URL: {}", hit.url));
        }
        if !self.focus.active {
            state.unfocus();
        }
    }

    /// 光标该不该闪烁：配置打开、窗口有焦点、且没有搜索/通知浮层抢走光标。
    pub(super) fn cursor_blinking(&self) -> bool {
        self.config.cursor_blink
            && self.focus.active
            && self.session.term.modes().cursor_visible
            && self.session.term.display_offset() == 0
            && !self.search.active
            && !self.notifications.open
    }

    /// 这一帧光标亮不亮。不闪烁时恒为亮。
    pub(crate) fn cursor_on(&self) -> bool {
        if !self.cursor_blinking() {
            return true;
        }
        let phase = self.blink_anchor.elapsed().as_millis() as u64 / CURSOR_BLINK_MS;
        phase.is_multiple_of(2)
    }

    /// 下一次相位翻转的时刻，用来让事件循环按时醒来。
    pub(crate) fn blink_deadline(&self) -> Option<Instant> {
        if !self.cursor_blinking() {
            return None;
        }
        let elapsed = self.blink_anchor.elapsed().as_millis() as u64;
        let next = (elapsed / CURSOR_BLINK_MS + 1) * CURSOR_BLINK_MS;
        Some(self.blink_anchor + Duration::from_millis(next))
    }

    pub(super) fn prepare_draw(&mut self) -> (Option<(Point, Point)>, bool, bool) {
        self.update_ui();
        self.dirty = false;
        self.last_draw = Instant::now();
        let selection = self.session.selection.as_ref().and_then(|s| s.range(&self.session.term));
        let cursor_on = self.cursor_on();
        self.last_cursor_on = cursor_on;
        (selection, self.focus.active && !self.search.active && !self.notifications.open, cursor_on)
    }
    pub(crate) fn draw_into(&mut self, frame: &mut Framebuffer<'_>) -> Option<Damage> {
        let (selection, focused, cursor_on) = self.prepare_draw();
        self.renderer.draw(&self.session.term, &self.session.preedit, selection, focused, cursor_on, frame)
    }
}
