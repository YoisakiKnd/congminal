//! 标签栏的绘制、命中和滚动共用槽位尺寸。弹出层独占输入，不把重命名文字发给 PTY。
use super::{Action, Drag, Event, Instant, Key, MouseButton, ScrollDelta, Style, Workspace, remote};
use crate::config::profiles::Connection;

#[derive(Default)]
pub(super) struct Bar {
    first: usize,
    hover: Option<usize>,
    scroll: f64,
    click: Option<(u64, Instant, f64, f64)>,
    popup: Option<Popup>,
    pub(super) drop_at: Option<usize>,
}
enum Popup {
    Rename { text: String, preedit: String },
    Menu { x: usize, row: usize },
}
const ITEMS: [Action; 4] = [Action::RenameTab, Action::PinTab, Action::DuplicateTab, Action::CloseTab];
fn printable(c: char) -> bool {
    !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
}
impl Workspace {
    fn plus_width(&self) -> usize {
        (3 * self.driver.renderer.panel_cell().0).min(self.width / 3)
    }
    pub(super) fn tab_slots(&self) -> usize {
        let room = self.width - self.plus_width();
        (room / (8 * self.driver.renderer.panel_cell().0.max(1))).clamp(1, self.tabs.len())
    }
    pub(super) fn tab_width(&self) -> usize {
        ((self.width - self.plus_width()) / self.tab_slots()).min((240. * self.driver.scale) as usize).max(1)
    }
    pub(super) fn tab_offset(&self) -> usize {
        self.bar.first.min(self.tabs.len() - self.tab_slots())
    }
    pub(super) fn reveal_tab(&mut self) {
        self.bar.first = self.tab_offset().clamp((self.tab + 1).saturating_sub(self.tab_slots()), self.tab);
    }
    fn close_width(&self, index: usize) -> usize {
        if self.tab_state[index].pinned || self.tab_width() < 6 * self.driver.renderer.panel_cell().0 {
            0
        } else {
            3 * self.driver.renderer.panel_cell().0
        }
    }
    pub(super) fn tab_badge(&self, i: usize) -> &'static str {
        use crate::shell::Outcome;
        self.panes
            .iter()
            .filter(|p| self.tabs[i].contains(p.id))
            .map(|p| match p.result {
                Some(Outcome::Exit(0)) => (2, "✓"),
                Some(Outcome::Exit(_)) => (4, "!"),
                Some(Outcome::Unknown) => (3, "?"),
                None if p.unread => (1, "•"),
                None => (0, ""),
            })
            .max()
            .map_or("", |(_, badge)| badge)
    }
    pub(super) fn plus_hit(&self, x: f64, y: f64) -> bool {
        ((self.width - self.plus_width()) as f64..self.width as f64).contains(&x)
            && (0.0..self.driver.renderer.panel_cell().1 as f64).contains(&y)
    }
    pub(super) fn tab_hover(&mut self, x: f64, y: f64) {
        let next = self.tab_at(x, y);
        self.chrome_dirty |= self.bar.hover != next;
        self.bar.hover = next;
    }
    pub(super) fn paint_tabs(&mut self) {
        let (cw, h) = self.driver.renderer.panel_cell();
        let w = self.tab_width();
        let first = self.tab_offset();
        let slots = self.tab_slots();
        self.driver.renderer.panel(&mut self.frame, [0, 0, self.width, h], "", Style::Surface);
        for i in first..first + slots {
            let x = (i - first) * w;
            let close = self.close_width(i);
            let style =
                if self.bar.hover == Some(i) && self.tab != i { Style::TabHover } else { Style::Tab(i == self.tab) };
            let mark = if self.tab_state[i].pinned {
                "*"
            } else if self.tab_state[i].zoomed {
                "↗"
            } else {
                " "
            };
            let badge = self.tab_badge(i);
            let title = crate::term::clip_tail(
                self.tab_title(i),
                (w - close).saturating_div(cw.max(1)).saturating_sub(4 + usize::from(!badge.is_empty())),
            );
            let text = format!("{}{mark}{badge}{title}", i + 1);
            self.driver.renderer.panel(&mut self.frame, [x, 0, w - close, h], &text, style);
            if close > 0 {
                self.driver.renderer.panel(&mut self.frame, [x + w - close, 0, close, h], "×", style);
            }
            if self.bar.drop_at == Some(i) {
                let edge = if i > self.tab { x + w.saturating_sub(3) } else { x };
                self.frame.fill_rect(edge, 0, 3, h, self.driver.config.colors.palette[6]);
            }
        }
        let plus = self.plus_width();
        self.driver.renderer.panel(
            &mut self.frame,
            [self.width - plus, 0, plus, h],
            "+",
            Style::Button { enabled: true, primary: false },
        );
    }
    pub(super) fn scroll_tabs(&mut self, delta: ScrollDelta, x: f64, y: f64) -> bool {
        let h = self.driver.renderer.panel_cell().1.max(1) as f64;
        if !(0.0..h).contains(&y) || !(0.0..self.width as f64).contains(&x) {
            return false;
        }
        let movement = match delta {
            ScrollDelta::Lines(v) => v,
            ScrollDelta::Pixels(v) => v / h,
        };
        if movement.is_finite() {
            self.bar.scroll -= movement.clamp(-8., 8.);
            let step = self.bar.scroll.trunc() as isize;
            self.bar.scroll -= step as f64;
            self.bar.first = self.tab_offset().saturating_add_signed(step).min(self.tabs.len() - self.tab_slots());
            self.chrome_dirty = true;
        }
        true
    }
    pub(super) fn tab_press(&mut self, button: MouseButton, x: f64, y: f64) -> bool {
        if !(0.0..self.driver.renderer.panel_cell().1 as f64).contains(&y) || !(0.0..self.width as f64).contains(&x) {
            return false;
        }
        if self.capture.is_some() || self.drag.is_some() || self.composing() || !self.window_focus {
            return true;
        }
        let click = self.bar.click.take();
        if x as usize >= self.width - self.plus_width() {
            if button == MouseButton::Left {
                self.action(Action::NewTab);
            }
            return true;
        }
        let Some(i) = self.tab_at(x, y) else {
            return true;
        };
        if !self.select(self.tab_focus[i]) {
            return true;
        }
        let close = x as usize % self.tab_width() >= self.tab_width() - self.close_width(i);
        match button {
            MouseButton::Right => {
                self.bar.popup = Some(Popup::Menu { x: x as usize, row: 0 });
                self.chrome_dirty = true;
            }
            MouseButton::Middle => {
                self.action(Action::CloseTab);
            }
            MouseButton::Left if close => {
                self.action(Action::CloseTab);
            }
            MouseButton::Left
                if click.is_some_and(|(id, t, a, b)| {
                    id == self.selected && t.elapsed().as_millis() < 400 && (a - x).abs() < 5. && (b - y).abs() < 5.
                }) =>
            {
                self.rename_tab()
            }
            MouseButton::Left => self.drag = Some(Drag::Tab(i)),
        }
        true
    }
    pub(super) fn finish_tab_drag(&mut self, old: usize, x: f64, y: f64) {
        self.bar.click = (self.tab_at(x, y) == Some(old)).then(|| (self.selected, Instant::now(), x, y));
        self.bar.drop_at = None;
        self.chrome_dirty = true;
    }
    pub(super) fn pin_tab(&mut self) {
        let count = self.tab_state[..self.tabs.len()].iter().take_while(|s| s.pinned).count();
        let pinned = !self.tab_state[self.tab].pinned;
        self.tab_state[self.tab].pinned = pinned;
        self.reorder_tab(self.tab, if pinned { count } else { count - 1 });
    }
    pub(super) fn duplicate_tab(&mut self) {
        if let Some((profiles, index)) = self.panes[self.loaded].profile.clone() {
            if matches!(profiles[index].connection, Connection::Ssh(_)) {
                self.start_remote_edited(profiles, index, remote::Target::New(self.selected));
            } else {
                self.add_prepared(None, profiles, Some(index), None, true);
            }
        } else {
            self.add_prepared(None, self.driver.config.connections.clone(), None, None, true);
        }
    }
    pub(super) fn rename_tab(&mut self) {
        self.bar.popup = Some(Popup::Rename { text: self.tab_state[self.tab].name.clone(), preedit: String::new() });
        self.chrome_dirty = true;
    }
    pub(super) fn tab_popup_open(&self) -> bool {
        self.bar.popup.is_some()
    }
    pub(super) fn dismiss_tab_popup(&mut self) {
        if self.bar.popup.take().is_some() {
            self.full = true;
        }
    }
    fn menu_bounds(&self, x: usize) -> (usize, usize, usize) {
        let (cw, h) = self.driver.renderer.panel_cell();
        let w = (cw * 20).min(self.width);
        (x.min(self.width - w), w, h.max(1))
    }
    pub(super) fn rename_caret(&self) -> Option<(u32, u32, u32, u32)> {
        let Popup::Rename { text, .. } = self.bar.popup.as_ref()? else {
            return None;
        };
        let (cw, h) = self.driver.renderer.panel_cell();
        let cells = text.chars().map(crate::term::char_width).sum::<usize>() + 7;
        Some(((cells * cw).min(self.width.saturating_sub(cw)) as u32, 0, cw as u32, h as u32))
    }
    pub(super) fn paint_tab_popup(&mut self) {
        match &self.bar.popup {
            Some(Popup::Rename { text, preedit }) => {
                let (cw, h) = self.driver.renderer.panel_cell();
                let value = format!("{text}{preedit}▏");
                let label =
                    format!("名称  {}", crate::term::clip_tail(&value, (self.width / cw.max(1)).saturating_sub(8)));
                self.driver.renderer.panel(&mut self.frame, [0, 0, self.width, h], &label, Style::Row(true));
            }
            Some(Popup::Menu { x, row }) => {
                let (x, w, h) = self.menu_bounds(*x);
                let pin = if self.tab_state[self.tab].pinned { "取消固定" } else { "固定标签" };
                for (i, label) in ["重命名", pin, "复制启动环境", "关闭标签"].iter().enumerate() {
                    self.driver.renderer.panel(&mut self.frame, [x, (i + 1) * h, w, h], label, Style::Row(*row == i));
                }
            }
            _ => (),
        }
    }
    pub(super) fn tab_popup_event(&mut self, event: &Event) -> bool {
        let Some(mut popup) = self.bar.popup.take() else {
            return false;
        };
        if matches!(event, Event::Focus(false) | Event::CloseRequested) {
            self.full = true;
            return false;
        }
        if matches!(event, Event::Focus(true) | Event::Wake | Event::Resize { .. } | Event::Redraw) {
            self.bar.popup = Some(popup);
            return false;
        }
        if matches!(event, Event::Paste(_) | Event::ManagedPaste(_) | Event::PasteFailed) {
            self.paste_target = None;
        }
        self.chrome_dirty = true;
        let mut dismiss = matches!(event, Event::Key { key: Key::Escape, .. } | Event::MouseDown { .. });
        let mut run = None;
        match &mut popup {
            Popup::Rename { text, preedit } => match event {
                Event::Text(s) => {
                    preedit.clear();
                    text.extend(s.chars().filter(|&c| printable(c)).take(64 - text.chars().count()));
                }
                Event::Preedit(s) => *preedit = s.chars().filter(|&c| printable(c)).take(64).collect(),
                Event::Key { key: Key::Enter, .. } if preedit.is_empty() => {
                    self.tab_state[self.tab].name = text.trim().to_owned();
                    dismiss = true;
                }
                Event::Key { key: Key::Backspace, .. } => {
                    text.pop();
                }
                Event::Key { key, mods } if !mods.ctrl && !mods.logo && !mods.alt && text.chars().count() < 64 => {
                    if let Some(c) = key.text().filter(|&c| printable(c)) {
                        text.push(c);
                    }
                }
                _ => (),
            },
            Popup::Menu { x, row } => {
                let (left, w, h) = self.menu_bounds(*x);
                match event {
                    Event::Key { key: Key::Up, .. } => *row = (*row + ITEMS.len() - 1) % ITEMS.len(),
                    Event::Key { key: Key::Down, .. } => *row = (*row + 1) % ITEMS.len(),
                    Event::Key { key: Key::Enter, .. } => run = Some(*row),
                    Event::MouseMove { x, y, .. } | Event::MouseDown { x, y, .. }
                        if (left as f64..(left + w) as f64).contains(x)
                            && (h as f64..((ITEMS.len() + 1) * h) as f64).contains(y) =>
                    {
                        *row = *y as usize / h - 1;
                        if matches!(event, Event::MouseDown { button: MouseButton::Left, .. }) {
                            run = Some(*row);
                        }
                    }
                    _ => (),
                }
            }
        }
        if dismiss || run.is_some() {
            self.full = true;
        } else {
            self.bar.popup = Some(popup);
        }
        if let Some(i) = run {
            self.action(ITEMS[i].clone());
        }
        true
    }
}
