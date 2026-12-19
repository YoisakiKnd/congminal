//! 选区、链接、滚轮和终端鼠标上报。
use super::Congminal;
use crate::{
    ClipboardRequest, Instant, Key, Kind, LatestTask, MULTI_CLICK_INTERVAL, Mods, MouseButton, MouseMode, Point,
    ScrollDelta, Selection, input, launcher, links, mouse, platform,
};

impl Congminal {
    pub(crate) fn open_hovered_link(&mut self) {
        let Some(hit) = self
            .hover_cell
            .and_then(|point| links::at(&self.session.term, point))
            .filter(|hit| self.hover.as_ref() == Some(hit))
        else {
            return;
        };
        let url = hit.url;
        if self.opener.is_none() {
            match LatestTask::new_named("url-opener", self.notify.clone(), launcher::open) {
                Ok(task) => self.opener = Some(task),
                Err(error) => {
                    self.io_warning(&error.to_string());
                    return;
                }
            }
        }
        // 一次显式点击只发起一次，不为重复点击堆积系统打开请求。
        let opener = self.opener.as_ref().unwrap();
        let stats = opener.stats();
        if !stats.running
            && !stats.pending
            && !stats.result
            && let Err(error) = opener.try_submit(url)
        {
            self.show_warning_refs([error.message()]);
        }
    }
    pub(super) fn activate_link(&mut self, button: MouseButton, x: f64, y: f64, mods: Mods) -> bool {
        if button != MouseButton::Left
            || self.search.active
            || mods.alt
            || self.session.selecting
            || self.session.reported_button.is_some()
            || !(if cfg!(target_os = "macos") { mods.logo } else { mods.ctrl })
        {
            return false;
        }
        let Some(point) = self.link_point(x, y) else {
            return false;
        };
        let Some(hit) = links::at(&self.session.term, point) else {
            return false;
        };
        self.hover = Some(hit);
        self.hover_cell = Some(point);
        self.link_click = true;
        if mods.shift {
            if !self.begin_copy() {
                return true;
            }
            if let Some(hit) = &self.hover {
                let text = platform::CopyText::copy(&hit.url, self.session.term.resource_budget());
                self.queue_copy(text.map(|text| text.with_epoch(self.copy_epoch)).map_err(|error| error.message()));
            }
        } else {
            self.open_hovered_link();
        }
        self.dirty = true;
        true
    }
    pub(crate) fn link_point(&self, x: f64, y: f64) -> Option<Point> {
        if self.search.active
            || x < 0.0
            || y < 0.0
            || x >= self.viewport.0 as f64
            || y >= self.viewport.1 as f64
            || self.renderer.is_bar(&self.session.term, y)
        {
            return None;
        }
        let (row, col) = self.renderer.hit_cell(x, y, &self.session.term)?;
        Some(Point { line: self.session.term.line_id(row), col })
    }
    pub(super) fn update_hover(&mut self, x: f64, y: f64) {
        if !self.search.active
            && x >= 0.0
            && x < self.viewport.0 as f64
            && y < self.viewport.1 as f64
            && self.renderer.is_bar(&self.session.term, y)
        {
            return;
        }
        let point = self.link_point(x, y);
        if point == self.hover_cell {
            return;
        }
        self.hover_cell = point;
        let hit = point.and_then(|p| links::at(&self.session.term, p));
        if hit != self.hover {
            self.hover = hit;
            self.dirty = true;
        }
    }
    pub(super) fn mouse_down(&mut self, button: MouseButton, x: f64, y: f64) {
        match button {
            MouseButton::Left => {}
            MouseButton::Middle => {
                self.clipboard_request = Some(ClipboardRequest::Paste(Default::default()));
                return;
            }
            MouseButton::Right => return,
        }
        self.command_selection = false;
        let (row, col) = self.renderer.grid_position(x, y, &self.session.term);
        let line = self.session.term.line_id(row);
        let cell = col.floor() as usize;
        // 连击计数：同一个格子上快速点击，1 → 2 → 3 → 1 循环
        let clicks = match self.session.last_click {
            Some((time, l, c, n)) if time.elapsed() < MULTI_CLICK_INTERVAL && l == line && c == cell => n % 3 + 1,
            _ => 1,
        };
        self.session.last_click = Some((Instant::now(), line, cell, clicks));
        let kind = match clicks {
            1 => Kind::Simple,
            2 => Kind::Word,
            _ => Kind::Line,
        };
        self.session.selection = Some(Selection::new(self.selection_point(row, col, kind), kind));
        self.session.selecting = true;
        self.dirty = true;
    }

    pub(super) fn mouse_move(&mut self, x: f64, y: f64) {
        if !self.session.selecting {
            return;
        }
        // 拖到窗口外面时自动滚动
        if y < 0.0 {
            self.session.term.scroll_display(1);
        } else if y > self.viewport.1 as f64 {
            self.session.term.scroll_display(-1);
        }
        let (row, col) = self.renderer.grid_position(x, y, &self.session.term);
        let kind = if let Some(selection) = &self.session.selection { selection.kind() } else { return };
        let point = self.selection_point(row, col, kind);
        if let Some(selection) = &mut self.session.selection {
            selection.update(point);
        }
        self.dirty = true;
    }

    /// 拖动选择用格子之间的边界（四舍五入），双击三击用鼠标所在的格子
    fn selection_point(&self, row: usize, col: f64, kind: Kind) -> Point {
        let col = match kind {
            Kind::Simple => col.round() as usize,
            _ => (col.floor() as usize).min(self.session.term.cols() - 1),
        };
        Point { line: self.session.term.line_id(row), col }
    }

    /// 程序开了鼠标模式、并且没按住 Shift：鼠标操作发给程序。按住 Shift 时还是终端自己选文字。
    pub(crate) fn reports_mouse(&self, mods: Mods) -> bool {
        self.session.term.modes().mouse != MouseMode::Off && !mods.shift
    }

    pub(super) fn report_mouse(&mut self, action: mouse::Action, x: f64, y: f64, mods: Mods) {
        let (row, col) = self.renderer.grid_position(x, y, &self.session.term);
        let col = (col.floor() as usize).min(self.session.term.cols() - 1);
        if matches!(action, mouse::Action::Move(_)) && self.session.last_report_cell == Some((row, col)) {
            return;
        }
        self.session.last_report_cell = Some((row, col));
        let modes = self.session.term.modes();
        if let Some(bytes) = mouse::encode(action, col, row, mods, modes.mouse, modes.mouse_encoding) {
            self.write_to_pty(&bytes);
        }
    }

    pub(crate) fn scroll(&mut self, delta: ScrollDelta, x: f64, y: f64, mods: Mods) {
        let reporting = self.reports_mouse(mods);
        let lines = match delta {
            // 发给程序时一格算一次（程序自己决定滚几行）；终端自己翻历史时一格滚 3 行
            ScrollDelta::Lines(lines) if reporting => lines,
            ScrollDelta::Lines(lines) => lines * 3.0,
            ScrollDelta::Pixels(pixels) => pixels / self.renderer.cell_height() as f64,
        };
        self.session.scroll_remainder += lines;
        let whole = self.session.scroll_remainder.trunc();
        self.session.scroll_remainder -= whole;
        if whole == 0.0 {
            return;
        }
        if reporting {
            let action = if whole > 0.0 { mouse::Action::WheelUp } else { mouse::Action::WheelDown };
            for _ in 0..whole.abs() as usize {
                self.report_mouse(action, x, y, mods);
            }
        } else if self.session.term.is_alt_screen() {
            // 备用屏幕没有历史：把滚轮变成上下方向键，less、vim 里也能用滚轮
            let key = if whole > 0.0 { Key::Up } else { Key::Down };
            let bytes = input::encode(key, Mods::default(), self.key_flags());
            self.write_to_pty(&bytes.repeat(whole.abs() as usize));
        } else {
            self.session.term.scroll_display(whole as isize);
            self.dirty = true;
        }
    }
}
