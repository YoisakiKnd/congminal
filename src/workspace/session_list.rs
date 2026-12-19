//! 列表按标签及分屏树顺序排列，绘制、命中与滚动使用同一组行。
use super::{
    Rect, ScrollDelta, Style, Workspace,
    picker::{Choice, Target},
};

#[derive(Clone, Copy)]
enum Row {
    Tab(usize),
    Pane(usize),
}

impl Workspace {
    fn session_rows(&self) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.panes.len() + self.tabs.len());
        for (i, tree) in self.tabs.iter().enumerate() {
            rows.push(Row::Tab(i));
            if self.tab_state[i].folded {
                continue;
            }
            let mut ids = Vec::new();
            tree.leaves(&mut ids);
            rows.extend(ids.into_iter().filter_map(|id| self.index(id)).map(Row::Pane));
        }
        rows
    }
    pub(super) fn fold_sessions(&mut self, tab: usize) {
        self.tab_state[tab].folded = !self.tab_state[tab].folded;
        self.chrome_dirty = true;
    }
    pub(super) fn search_sessions(&mut self) {
        let mut choices = Vec::new();
        for (i, tree) in self.tabs.iter().enumerate() {
            let mut ids = Vec::new();
            tree.leaves(&mut ids);
            for id in ids {
                let Some(p) = self.index(id).map(|i| &self.panes[i]) else {
                    continue;
                };
                choices.push(Choice::new(
                    format!("{} · {}   #{}  {}", i + 1, self.tab_state[i].name, id, p.program.label(&p.title)),
                    Target::Pane(id),
                ));
            }
        }
        self.open_picker("搜索会话", choices);
    }
    pub(super) fn scroll_sessions(&mut self, delta: ScrollDelta) {
        let h = self.driver.renderer.panel_cell().1.max(1);
        let amount = match delta {
            ScrollDelta::Lines(v) => v,
            ScrollDelta::Pixels(v) => v / h as f64,
        };
        let limit = self.session_rows().len().saturating_sub((self.left_rect.h / h).saturating_sub(2));
        if amount.is_finite() {
            self.session_offset =
                self.session_offset.saturating_add_signed((-amount).round().clamp(-16., 16.) as isize).min(limit);
            self.chrome_dirty = true;
        }
    }
    pub(super) fn session_click(&mut self, row: usize, h: usize) {
        if row >= self.left_rect.h / h {
            return;
        }
        if row == 1 {
            self.search_sessions();
            return;
        }
        let rows = self.session_rows();
        let offset = self.session_offset.min(rows.len().saturating_sub((self.left_rect.h / h).saturating_sub(2)));
        match rows.get(offset + row - 2) {
            Some(Row::Tab(i)) => self.fold_sessions(*i),
            Some(Row::Pane(i)) => {
                self.select(self.panes[*i].id);
            }
            None => (),
        }
    }
    pub(super) fn paint_sessions(&mut self, r: Rect, h: usize) {
        self.panel_line(r, h, 1, "搜索会话…", Style::Button { enabled: true, primary: false });
        let rows = self.session_rows();
        let count = (r.h / h).saturating_sub(2);
        self.session_offset = self.session_offset.min(rows.len().saturating_sub(count));
        let cells = r.w / self.driver.renderer.panel_cell().0.max(1);
        for (line, row) in rows.iter().skip(self.session_offset).take(count).enumerate() {
            let (text, style) = match *row {
                Row::Tab(i) => {
                    let caret = if self.tab_state[i].folded { ">" } else { "−" };
                    (
                        format!("{caret} {}  {}", i + 1, self.tab_title(i)),
                        if i == self.tab { Style::Heading } else { Style::Muted },
                    )
                }
                Row::Pane(i) => {
                    let p = &self.panes[i];
                    let mark = if p.ended {
                        "已结束"
                    } else if p.unread {
                        "•"
                    } else {
                        ""
                    };
                    let title = crate::term::clip_tail(
                        p.program.label(&p.title),
                        cells.saturating_sub(8 + crate::term::display_width(mark)),
                    );
                    (format!("  {}  {title} {mark}", p.id), Style::Row(p.id == self.selected))
                }
            };
            self.panel_line(r, h, line + 2, &text, style);
        }
    }
}

impl Workspace {
    pub(super) fn quick_switch(&mut self) {
        let mut choices = Vec::new();
        let private = self.driver.config.notifications.hide_context;
        let mut order: Vec<_> = (0..self.tabs.len()).collect();
        order.sort_by_key(|&i| (i == self.tab, self.tab_rank[i]));
        for i in order {
            let mut ids = Vec::new();
            self.tabs[i].leaves(&mut ids);
            ids.sort_by_key(|&id| (id == self.selected, id != self.tab_focus[i]));
            for id in ids {
                let Some(index) = self.index(id) else {
                    continue;
                };
                let p = &self.panes[index];
                let session =
                    if index == self.loaded { &self.driver.session } else { &p.state.as_ref().unwrap().session };
                let directory = if private {
                    None
                } else {
                    session.term.shell.directory.as_ref().map(|d| d.path().to_owned()).or_else(|| {
                        if p.remote.is_some() || p.ended {
                            return None;
                        }
                        session.working_directory().map(|path| path.to_string_lossy().into_owned())
                    })
                };
                let title = p.program.label(&p.title);
                let tab = &self.tab_state[i].name;
                let directory = directory.as_deref().unwrap_or("");
                let short = crate::term::clip_tail(directory, 32);
                let label = format!(
                    "标签 {}  #{}  {}  {}  {}",
                    i + 1,
                    id,
                    crate::term::clip_tail(tab, 18),
                    crate::term::clip_tail(title, 24),
                    short
                );
                choices.push(Choice::new(label, Target::Pane(id)).keywords(&[directory, tab, title]));
            }
        }
        let profiles = &self.driver.config.connections;
        for (i, profile) in profiles.iter().enumerate() {
            let (kind, extra) = match &profile.connection {
                crate::config::profiles::Connection::Ssh(ssh) => ("SSH", ssh.host.as_str()),
                crate::config::profiles::Connection::Local(shell) => {
                    ("本地", shell.working_directory.as_deref().and_then(|p| p.to_str()).unwrap_or(""))
                }
            };
            let extra = if private { "" } else { extra };
            let label = format!("新建 {kind}  {}  {}  [{}]  {extra}", profile.group, profile.name, profile.id);
            choices.push(Choice::new(label, Target::Profile(profiles.clone(), i)));
        }
        for alias in &self.driver.config.ssh.aliases {
            choices.push(Choice::new(format!("新建 SSH 别名  {alias}"), Target::Alias(alias.clone())));
        }
        self.open_picker("快速切换", choices);
    }
}
