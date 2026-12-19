//! 工作区的临时选择列表。只保留显示行和目标 ID，退出时归还原窗格焦点。
use super::{Event, Key, MouseButton, Rect, ScrollDelta, Style, Workspace};
use crate::platform::App;

#[derive(Clone)]
pub(super) enum Target {
    Notice(u64, crate::notifications::Source),
    Git(u64, u64, usize),
    Connection(super::connections::Operation),
    Setting(super::settings::Edit),
    Command(super::Action),
    Project(super::projects::Operation),
    Pane(u64),
    SearchHit(u64),
    Edit(super::interaction::Location),
    Profile(crate::config::profiles::Profiles, usize),
    Alias(String),
}
pub(super) struct Choice {
    label: String,
    key: String,
    target: Target,
    pub(super) enabled: bool,
}
impl Choice {
    pub(super) fn new(label: String, target: Target) -> Self {
        let label: String = label.chars().filter(|c| !c.is_control()).take(256).collect();
        Self { key: label.to_lowercase(), label, target, enabled: true }
    }
}
struct Scan {
    query: String,
    options: crate::search::Options,
    ids: Vec<u64>,
    current: Option<crate::search::Search>,
    started: std::time::Instant,
}
pub(super) struct Picker {
    scan: Option<Scan>,
    title: &'static str,
    query: String,
    preedit: String,
    choices: Vec<Choice>,
    matches: Vec<usize>,
    selected: usize,
}
impl Picker {
    fn filter(&mut self) {
        let q = if self.choices.first().is_some_and(|c| {
            matches!(c.target, Target::Project(super::projects::Operation::Save(_)))
                || matches!(&c.target,Target::Setting(e) if e.input())
        }) {
            String::new()
        } else {
            self.query.to_lowercase()
        };
        self.matches.clear();
        self.matches.extend(
            self.choices
                .iter()
                .enumerate()
                .filter(|(_, c)| q.split_whitespace().all(|s| c.key.contains(s)))
                .map(|(i, _)| i),
        );
        self.selected = 0;
    }
    fn first(&self, count: usize) -> usize {
        (self.selected + 1).saturating_sub(count)
    }
    fn step(&mut self, n: isize) {
        if !self.matches.is_empty() {
            self.selected = (self.selected as isize + n).rem_euclid(self.matches.len() as isize) as usize;
        }
    }
}
impl Workspace {
    pub(super) fn open_picker(&mut self, title: &'static str, choices: Vec<Choice>) {
        if self.composing() || !self.window_focus || self.capture.is_some() || self.drag.is_some() {
            return;
        }
        self.driver.event(Event::Focus(false));
        let mut picker = Picker {
            scan: None,
            title,
            query: String::new(),
            preedit: String::new(),
            matches: Vec::new(),
            choices,
            selected: 0,
        };
        picker.filter();
        self.picker = Some(picker);
        self.full = true;
        self.chrome_dirty = true;
    }
    pub(super) fn dismiss_picker(&mut self) {
        if self.picker.take().is_some() {
            self.driver.event(Event::Focus(self.terminal_focused()));
            self.full = true;
            self.chrome_dirty = true;
        }
    }
    fn picker_bounds(&self) -> (Rect, usize, usize) {
        let (cw, h) = self.driver.renderer.panel_cell();
        let width = (cw * 68).min(self.width);
        let rows = (self.height / h.max(1)).clamp(1, 12);
        let height = (rows * h).min(self.height);
        (
            Rect { x: (self.width - width) / 2, y: (self.height - height) / 4, w: width, h: height },
            h,
            rows.saturating_sub(2),
        )
    }
    pub(super) fn picker_caret(&self) -> Option<(u32, u32, u32, u32)> {
        let p = self.picker.as_ref()?;
        let (r, h, _) = self.picker_bounds();
        let cw = self.driver.renderer.panel_cell().0;
        let x = (crate::term::display_width(&p.query) + 3) * cw;
        Some(((r.x + x.min(r.w.saturating_sub(cw))) as u32, (r.y + h) as u32, cw as u32, h as u32))
    }
    pub(super) fn paint_picker(&mut self) {
        let Some(p) = &self.picker else {
            return;
        };
        let (r, h, count) = self.picker_bounds();
        let renderer = &mut self.driver.renderer;
        let frame = &mut self.frame;
        frame.fill_rect(r.x, r.y, r.w, r.h, renderer.panel_colors().surface);
        renderer.panel(
            frame,
            [r.x, r.y, r.w, h],
            &format!("{}   ↑↓ 选择   Enter 打开   Esc 取消", p.title),
            Style::Heading,
        );
        let cw = renderer.panel_cell().0.max(1);
        let query = crate::term::clip_tail(&format!("{}{}▏", p.query, p.preedit), (r.w / cw).saturating_sub(4));
        renderer.panel(frame, [r.x, r.y + h, r.w, h], &format!("> {query}"), Style::Row(true));
        let first = p.first(count);
        if p.matches.is_empty() && count > 0 {
            renderer.panel(frame, [r.x, r.y + 2 * h, r.w, h], "没有匹配项", Style::Muted);
        }
        for (i, &index) in p.matches.iter().skip(first).take(count).enumerate() {
            renderer.panel(
                frame,
                [r.x, r.y + (i + 2) * h, r.w, h],
                &p.choices[index].label,
                if p.choices[index].enabled || first + i == p.selected {
                    Style::Row(first + i == p.selected)
                } else {
                    Style::Muted
                },
            );
        }
        let border = renderer.panel_border();
        frame.fill_rect(r.x, r.y, r.w, 1, border);
        frame.fill_rect(r.x, r.y + r.h.saturating_sub(1), r.w, 1, border);
    }
    pub(super) fn picker_event(&mut self, event: &Event) -> bool {
        if self.picker.is_none() {
            return false;
        }
        let (r, h, count) = self.picker_bounds();
        let p = self.picker.as_mut().unwrap();
        let mut accept = false;
        match event {
            Event::Focus(false) | Event::CloseRequested => {
                self.dismiss_picker();
                return false;
            }
            Event::Focus(true) | Event::Redraw | Event::Resize { .. } | Event::Wake => return false,
            Event::Key { key: Key::Escape, .. } => self.dismiss_picker(),
            Event::Key { key: Key::Up, .. } => p.step(-1),
            Event::Key { key: Key::Down, .. } => p.step(1),
            Event::Key { key: Key::Enter, .. } => accept = p.preedit.is_empty() && count > 0,
            Event::Key { key: Key::Backspace, .. } => {
                p.query.pop();
                p.filter();
            }
            Event::Key { key, mods } if !mods.ctrl && !mods.alt && !mods.logo => {
                if let Some(c) = key.text().filter(|c| !c.is_control())
                    && p.query.chars().count() < 96
                {
                    p.query.push(c);
                    p.filter();
                }
            }
            Event::Preedit(s) => p.preedit = s.chars().filter(|c| !c.is_control()).take(96).collect(),
            Event::Text(s) => {
                p.preedit.clear();
                p.query.extend(s.chars().filter(|c| !c.is_control()).take(96 - p.query.chars().count()));
                p.filter();
            }
            Event::Scroll { delta, .. } => {
                let v = match delta {
                    ScrollDelta::Lines(v) | ScrollDelta::Pixels(v) => *v,
                };
                if v != 0. {
                    p.step(if v > 0. { -1 } else { 1 });
                }
            }
            Event::MouseDown { x, y, .. } if !r.contains(*x, *y) => self.dismiss_picker(),
            Event::MouseDown { button: MouseButton::Left, x, y, .. } if r.contains(*x, *y) => {
                if let Some(row) = ((*y as usize - r.y) / h).checked_sub(2) {
                    let index = p.first(count) + row;
                    if index < p.matches.len() {
                        p.selected = index;
                        accept = true;
                    }
                }
            }
            Event::Paste(_) | Event::ManagedPaste(_) | Event::PasteFailed => self.paste_target = None,
            _ => return true,
        }
        self.chrome_dirty = true;
        if accept {
            let p = self.picker.as_ref().unwrap();
            if let Some(&i) = p.matches.get(p.selected) {
                if !p.choices[i].enabled {
                    return true;
                }
                let target = p.choices[i].target.clone();
                let input = p.query.clone();
                let (query, options) = p.scan.as_ref().map(|s| (s.query.clone(), s.options)).unwrap_or_default();
                self.dismiss_picker();
                match target {
                    Target::Notice(id, source) => self.jump_notice(id, source),
                    Target::Git(owner, revision, index) => self.git_jump(owner, revision, index),
                    Target::Connection(op) => self.connection_action(op),
                    Target::Setting(edit) => self.apply_setting(edit, input.trim()),
                    Target::Project(op) => self.project_action(op, input.trim()),
                    Target::Edit(file) => self.edit_file(file),
                    Target::SearchHit(id) => {
                        if self.select(id) {
                            self.driver.search.options = options;
                            self.driver.search.open(&self.driver.session.term);
                            self.driver.search.replace_query(&query, &self.driver.session.term);
                            self.driver.dirty = true;
                        }
                    }
                    Target::Pane(id) => {
                        self.select(id);
                    }
                    Target::Command(action) => self.run_palette_command(action),
                    Target::Profile(profiles, index) if profiles.shares(&self.driver.config.connections) => {
                        self.add_with_profile(None, Some(index))
                    }
                    Target::Alias(alias) if self.driver.config.ssh.aliases.contains(&alias) => {
                        self.open_ssh_alias(&alias)
                    }
                    Target::Profile(..) | Target::Alias(_) => self.notice("连接配置已变化，请重新选择"),
                }
            }
        }
        true
    }
}

impl Choice {
    pub(super) fn keywords(mut self, parts: &[&str]) -> Self {
        for part in parts {
            self.key.push(' ');
            self.key.extend(part.chars().take(3072).flat_map(char::to_lowercase));
        }
        self
    }
}

impl Workspace {
    pub(super) fn search_scanning(&self) -> bool {
        self.picker.as_ref().and_then(|p| p.scan.as_ref()).is_some_and(|s| !s.ids.is_empty())
    }
    pub(super) fn search_across(&mut self) {
        if self.driver.search.query().is_empty() {
            self.driver.perform_action(super::Action::Search);
            self.notice("输入查询后再次调用跨窗格搜索");
            return;
        }
        let scan = Scan {
            query: self.driver.search.query().to_owned(),
            options: self.driver.search.options,
            ids: self.panes.iter().rev().map(|p| p.id).collect(),
            current: None,
            started: std::time::Instant::now(),
        };
        self.open_picker("跨窗格搜索中", Vec::new());
        if let Some(p) = &mut self.picker {
            p.scan = Some(scan);
        }
    }
    /// 每轮只前进一个窗格的一个搜索时间片，不切换驱动，也不影响原窗格的选区。
    pub(super) fn step_cross_search(&mut self) {
        if !self.search_scanning() {
            return;
        }
        let p = self.picker.as_mut().unwrap();
        let scan = p.scan.as_mut().unwrap();
        let id = *scan.ids.last().unwrap();
        if scan.started.elapsed() > std::time::Duration::from_secs(15) {
            scan.ids.clear();
            scan.current = None;
            p.title = "搜索超时 · 仅显示已完成项";
            self.chrome_dirty = true;
            return;
        }
        if let Some(i) = self.panes.iter().position(|pane| pane.id == id) {
            let pane = &self.panes[i];
            let term =
                if i == self.loaded { &self.driver.session.term } else { &pane.state.as_ref().unwrap().session.term };
            let search = scan.current.get_or_insert_with(|| {
                let mut s = crate::search::Search::default();
                s.options = scan.options;
                s.open(term);
                s.replace_query(&scan.query, term);
                s
            });
            search.step(term);
            if search.pending() {
                return;
            }
            if search.limited() {
                scan.ids.clear();
                scan.current = None;
                p.title = "搜索额度不足 · 仅显示已完成项";
                self.chrome_dirty = true;
                return;
            }
            if let Some((point, _)) = search.current() {
                let (a, b) = search.match_slices();
                let count = a.len() + b.len();
                let more = if count >= crate::search::MATCH_LIMIT { "+" } else { "" };
                p.choices.push(Choice::new(
                    format!(
                        "#{id}   {count}{more} 项   L{}:{}   {}",
                        point.line.saturating_add(1),
                        point.col + 1,
                        pane.program.label(&pane.title)
                    ),
                    Target::SearchHit(id),
                ));
            }
        }
        scan.ids.pop();
        scan.current = None;
        if scan.ids.is_empty() {
            p.title = "跨窗格搜索";
        }
        let before = p.selected;
        p.filter();
        p.selected = before.min(p.matches.len().saturating_sub(1));
        self.chrome_dirty = true;
    }
}
