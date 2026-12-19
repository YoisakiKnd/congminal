//! 本地交互。路径仅作为参数传递，拖入文件只插入文字，不追加回车。
use super::{
    Action, Event, Key, Mods, Workspace,
    picker::{Choice, Target},
};
use std::path::{Path, PathBuf};

pub(super) const PASTE_PROMPT: &str = "粘贴包含换行，可能执行命令。Enter 粘贴 · Esc 取消";

fn quote_path(path: &str, shell: &str) -> Option<String> {
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    let name = shell.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    Some(match name {
        "powershell" | "pwsh" => format!("'{}'", path.replace('\'', "''")),
        "cmd" if !path.contains(['%', '!', '"']) => format!("\"{path}\""),
        "cmd" => return None,
        "fish" => format!("'{}'", path.replace('\\', "\\\\").replace('\'', "\\'")),
        _ => format!("'{}'", path.replace('\'', "'\\''")),
    })
}

#[derive(Clone)]
pub(super) struct Location {
    path: PathBuf,
    line: Option<u32>,
    col: Option<u32>,
}
fn location(token: &str, base: Option<&Path>) -> Option<Location> {
    let mut file = token.trim_matches(['"', '\'', '(', ')', '[', ']', ',', ';']).trim_end_matches(':');
    if file.contains("://") || file.chars().any(char::is_control) {
        return None;
    }
    let mut number = || {
        let (prefix, suffix) = file.rsplit_once(':')?;
        let n = suffix.parse::<u32>().ok().filter(|&n| n > 0)?;
        file = prefix;
        Some(n)
    };
    let last = number();
    let first = number();
    if file.is_empty() {
        return None;
    }
    let path = Path::new(file);
    let path = if path.is_absolute() { path.to_owned() } else { base?.join(path) };
    if !path.is_absolute() {
        return None;
    }
    Some(Location { path, line: first.or(last), col: first.and(last) })
}

impl Workspace {
    pub(super) fn needs_paste_review(&self, event: &Event) -> bool {
        let text = match event {
            Event::ManagedPaste(value) => value.text(),
            Event::Paste(v) => v,
            _ => return false,
        };
        if !text.contains(['\n', '\r']) {
            return false;
        }
        let Some(i) = self.index(self.paste_target.unwrap_or(self.selected)) else {
            return false;
        };
        !self.panes[i].ended
            && if i == self.loaded {
                !self.driver.search.active
            } else {
                !self.panes[i].state.as_ref().unwrap().search.active
            }
    }
    pub(super) fn cancel_paste(&mut self) {
        if self.paste_review.take().is_some() {
            self.driver.close_prompt = None;
            self.driver.dirty = true;
            self.chrome_dirty = true;
        }
    }
    pub(super) fn review_paste(&mut self, event: Event) {
        let target = self.paste_target.take().unwrap_or(self.selected);
        if !self.window_focus || self.selected != target {
            self.notice("粘贴目标已切换，已取消多行粘贴");
            return;
        }
        self.paste_review = Some((target, event));
        if !self.enabled {
            self.driver.close_prompt = Some(PASTE_PROMPT);
        }
        self.driver.dirty = true;
        self.chrome_dirty = true;
    }
    pub(super) fn review_key(&mut self, event: &Event) -> bool {
        match event {
            Event::Key { key: Key::Enter, mods }
                if *mods == Mods::default() && self.window_focus && !self.composing() =>
            {
                let (target, value) = self.paste_review.take().unwrap();
                self.driver.close_prompt = None;
                self.driver.dirty = true;
                self.chrome_dirty = true;
                if target == self.selected && !self.panes[self.loaded].ended {
                    crate::platform::App::event(&mut self.driver, value);
                }
            }
            Event::Key { key: Key::Escape, .. } => self.cancel_paste(),
            Event::Focus(false) => {
                self.cancel_paste();
                return false;
            }
            Event::Redraw | Event::Resize { .. } | Event::Focus(true) | Event::Wake => return false,
            _ => (),
        }
        true
    }
    pub(super) fn drop_files(&mut self, paths: &[String], x: f64, y: f64) {
        if self.drag.is_some() || self.capture.is_some() || paths.is_empty() || paths.len() > 32 {
            return;
        }
        let Some(id) = self.point_pane(x, y) else {
            return;
        };
        if !self.select(id) || self.driver.search.active || self.driver.notifications.open {
            return;
        }
        let p = &self.panes[self.loaded];
        if p.remote.is_some() || p.ended {
            self.notice("仅支持拖入本地终端");
            return;
        }
        let shell = p
            .profile
            .as_ref()
            .and_then(|(profiles, i)| match &profiles[*i].connection {
                crate::config::profiles::Connection::Local(s) => Some(s),
                _ => None,
            })
            .unwrap_or(&self.driver.config.shell);
        let shell = shell.program.as_deref().unwrap_or(if cfg!(windows) { "powershell" } else { "sh" });
        let mut input = String::new();
        for path in paths {
            if !Path::new(path).is_absolute() || path.len() > 4096 {
                self.notice("需要本地绝对路径");
                return;
            }
            let Some(quoted) = quote_path(path, shell) else {
                self.notice("路径无法安全插入");
                return;
            };
            if !input.is_empty() {
                input.push(' ');
            }
            input.push_str(&quoted);
        }
        self.driver.paste(&input);
    }
    fn file_at(&self, point: super::Point) -> Option<Location> {
        if self.panes[self.loaded].remote.is_some() {
            return None;
        }
        let row = self.driver.session.term.row_by_id(point.line)?;
        let is_break =
            |i: usize| row.cell(i).c.is_whitespace() && !row.cell(i).flags.contains(crate::term::Flags::WIDE_SPACER);
        let mut a = point.col;
        if a >= row.cells.len() || is_break(a) {
            return None;
        }
        let mut b = a;
        while a > 0 && !is_break(a - 1) {
            a -= 1;
        }
        while b < row.cells.len() && !is_break(b) {
            b += 1;
        }
        let token: String = (a..b)
            .filter(|&i| !row.cell(i).flags.contains(crate::term::Flags::WIDE_SPACER))
            .map(|i| row.cell(i).c)
            .collect();
        location(&token, self.driver.session.working_directory().as_deref())
    }
    pub(super) fn open_location(&mut self) {
        if let Some(file) = self.driver.hover_cell.and_then(|point| self.file_at(point)) {
            self.edit_file(file);
        } else {
            self.notice("请将鼠标移到本地文件路径上");
        }
    }
    pub(super) fn edit_file(&mut self, file: Location) {
        if !file.path.is_file() || crate::open::reap(&mut self.open_children) >= crate::open::MAX_CHILDREN {
            self.notice("文件不存在或打开器正忙");
            return;
        }
        let editor = std::env::var_os("CONGMINAL_EDITOR").unwrap_or_else(|| "code".into());
        let mut path = file.path.into_os_string();
        if let Some(n) = file.line {
            path.push(format!(":{n}"));
            if let Some(c) = file.col {
                path.push(format!(":{c}"));
            }
        }
        match crate::open::spawn(Path::new(&editor), &["--goto"], Path::new(&path)) {
            Ok(child) => self.open_children.push(child),
            Err(_) => self.notice("无法启动编辑器，请设置支持 --goto 的 CONGMINAL_EDITOR"),
        }
    }
    pub(super) fn terminal_menu(&mut self, x: f64, y: f64, mods: Mods) -> bool {
        if self.capture.is_some() || self.drag.is_some() || self.composing() || !self.window_focus {
            return false;
        }
        let Some(id) = self.point_pane(x, y) else {
            return false;
        };
        if !self.select(id) || self.driver.reports_mouse(mods) {
            return false;
        }
        let r = self.panes[self.loaded].rect;
        let file = self.driver.link_point(x - r.x as f64, y - r.y as f64).and_then(|p| self.file_at(p));
        if !self.enable() {
            return true;
        }
        let mut choices = Vec::new();
        if let Some(file) = file.filter(|f| f.line.is_some() || f.path.extension().is_some()) {
            choices.push(Choice::new(format!("编辑器打开  {}", file.path.display()), Target::Edit(file)));
        }
        for (label, action) in [
            ("复制", Action::Copy),
            ("粘贴", Action::Paste),
            ("查找", Action::Search),
            ("向右分屏", Action::SplitRight),
            ("向下分屏", Action::SplitDown),
            ("清屏", Action::ClearScreen),
            ("清除历史", Action::ClearHistory),
        ] {
            let mut item = Choice::new(label.into(), Target::Command(action.clone()));
            item.enabled = self.available(&action);
            choices.push(item);
        }
        self.open_picker("终端操作", choices);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quotes_for_each_shell_and_rejects_controls() {
        assert_eq!(quote_path("a b'c", "/bin/zsh").unwrap(), r"'a b'\''c'");
        assert_eq!(quote_path("a'b", "pwsh.exe").unwrap(), "'a''b'");
        assert_eq!(quote_path("a'b", "fish").unwrap(), r"'a\'b'");
        assert!(quote_path("%TEMP%", "cmd.exe").is_none());
        assert!(quote_path("bad\npath", "sh").is_none());
    }
    #[test]
    fn parses_local_position_from_right() {
        let base = std::env::current_dir().unwrap();
        let x = location("src/应用.rs:34:7:", Some(&base)).unwrap();
        assert_eq!((x.path, x.line, x.col), (base.join("src/应用.rs"), Some(34), Some(7)));
        assert!(location("https://example.org:8080", Some(&base)).is_none());
        assert!(location("relative", None).is_none());
    }
}
