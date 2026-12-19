//! 命名快照和模板是独立文件。仅显式操作访问目录，不改自动布局。
use super::{
    Config, Workspace, layout,
    persistence::RestoreLayout,
    picker::{Choice, Target},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
const LIMIT: usize = 48 * 1024;
const COUNT: usize = 64;
const INVALID: &str = "项目格式无效，保留新终端";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone)]
pub(super) enum Operation {
    Save(bool),
    Open(String),
    Delete(String),
    Confirm(String),
}
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && name.trim() == name
        && name.chars().all(|c| c.is_alphanumeric() || " -_".contains(c))
}
fn root(config: Option<&Path>) -> Result<PathBuf> {
    let mut name = layout::path(config.ok_or("未找到配置路径")?)?.into_os_string();
    name.push(".projects");
    let dir = PathBuf::from(name);
    if let Ok(meta) = fs::symlink_metadata(&dir)
        && !meta.is_dir()
    {
        return Err("工作区目录无效".into());
    }
    Ok(dir)
}
fn file(dir: &Path, key: &str) -> Result<PathBuf> {
    if !key.strip_prefix("p-").or_else(|| key.strip_prefix("t-")).is_some_and(valid) {
        return Err("名称限中英文、数字、空格、连字符或下划线，最多 96 字节".into());
    }
    Ok(dir.join(format!("{key}.cgm")))
}
fn entries(dir: &Path) -> Result<Vec<String>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut list = Vec::new();
    for e in fs::read_dir(dir).map_err(|e| e.to_string())?.take(256).flatten() {
        let Some(key) = e.file_name().to_str().and_then(|n| n.strip_suffix(".cgm")).map(str::to_owned) else {
            continue;
        };
        if file(dir, &key).is_ok()
            && let Ok(meta) = e.metadata()
            && meta.is_file()
        {
            list.push((meta.modified().ok(), key));
        }
    }
    list.sort_unstable_by(|a, b| b.cmp(a));
    Ok(list.into_iter().map(|(_, k)| k).collect())
}
#[derive(Default)]
pub(super) struct Details {
    pub(super) names: Vec<String>,
    dirs: Vec<Option<PathBuf>>,
}
impl Details {
    pub(super) fn shell(&self, index: usize, config: &Config) -> crate::config::ShellConfig {
        let mut shell = config.shell.clone();
        if let Some(Some(dir)) = self.dirs.get(index)
            && dir.is_dir()
        {
            shell.working_directory = Some(dir.clone());
        }
        shell
    }
}
pub(crate) struct Project {
    trusted: bool,
    layout: layout::Layout,
    details: Details,
}
impl Project {
    fn parse(text: &str, config: &Config, template: bool) -> Result<Self> {
        let mut details = Details::default();
        let (body, extra) = if let Some(s) = text.strip_prefix("congminal-project 1\n") {
            s.split_once("\n--\n").ok_or(INVALID)?
        } else {
            (text, "")
        };
        if body.len() > 4096 {
            return Err(INVALID.into());
        }
        let layout = layout::Layout::parse(body).map_err(|_| INVALID)?;
        for row in extra.lines() {
            let (kind, value) = row.split_once(' ').ok_or(INVALID)?;
            if template || value.chars().any(char::is_control) {
                return Err(INVALID.into());
            }
            match kind {
                "tab" if details.names.len() < layout.trees().count() && value.len() <= 384 => {
                    details.names.push(if config.project_names { value.to_owned() } else { String::new() });
                }
                "dir"
                    if details.dirs.len() < layout.count()
                        && value.len() <= 4096
                        && (value.is_empty() || Path::new(value).is_absolute()) =>
                {
                    details.dirs.push((config.project_directories && !value.is_empty()).then(|| PathBuf::from(value)));
                }
                _ => return Err(INVALID.into()),
            }
        }
        Ok(Self { layout, details, trusted: false })
    }
    pub(crate) fn load(config_path: Option<&Path>, key: &str, config: &Config) -> Result<Self> {
        let path = file(&root(config_path)?, key)?;
        let text = layout::read_text(&path, LIMIT).map_err(|e| e.to_string())?.ok_or("找不到项目")?;
        let mut project = Self::parse(&text, config, key.starts_with("t-"))?;
        project.trusted =
            config.project_start.as_ref().is_some_and(|(name, _)| key.strip_prefix("p-") == Some(name.as_str()));
        Ok(project)
    }
    pub(crate) fn first_shell(&self, config: &Config) -> crate::config::ShellConfig {
        // 启动命令仅来自用户配置。名称、目录均须匹配，模板和普通自动恢复永不进入此分支。
        if self.trusted
            && let Some((_, id)) = &config.project_start
            && let Some(Some(directory)) = self.details.dirs.first()
            && let Some(profile) = config.connections.iter().find(|p| p.id == *id)
            && let crate::config::profiles::Connection::Local(shell) = &profile.connection
            && shell.program.as_deref().is_some_and(|p| Path::new(p).is_absolute())
            && shell.working_directory.as_ref() == Some(directory)
            && directory.is_dir()
        {
            return shell.clone();
        }
        self.details.shell(0, config)
    }
    pub(crate) fn stage(self, app: &mut Workspace) {
        app.restoring = Some(RestoreLayout { layout: self.layout, sessions: vec![], details: self.details });
    }
}
fn item(label: String, op: Operation) -> Choice {
    Choice::new(label, Target::Project(op))
}
impl Workspace {
    pub(super) fn name_project(&mut self, template: bool) {
        self.open_picker(
            if template { "输入模板名称" } else { "输入项目名称" },
            vec![item("Enter 保存为新快照 · Esc 取消".into(), Operation::Save(template))],
        )
    }
    pub(super) fn projects(&mut self) {
        let keys = match root(self.driver.config_path.as_deref()).and_then(|d| entries(&d)) {
            Ok(v) => v,
            Err(e) => return self.notice(&e),
        };
        let mut rows = vec![];
        for key in &keys {
            let kind = if key.starts_with("t-") { "模板" } else { "项目" };
            rows.push(item(format!("新窗口 · {kind}  {}", &key[2..]), Operation::Open(key.clone())));
        }
        for key in keys {
            rows.push(item(format!("删除  {key}…"), Operation::Delete(key)))
        }
        if rows.is_empty() {
            self.notice("暂无项目，请先用命令面板保存命名工作区或模板");
            return;
        }
        self.open_picker("最近项目与模板", rows)
    }
    fn save_project(&self, path: &Path, template: bool) -> Result<()> {
        let mut text =
            format!("congminal-project 1\n{}--\n", &*self.layout_snapshot().encode().map_err(|e| e.to_string())?);
        if !template && self.driver.config.project_names {
            for tab in &self.tab_state[..self.tabs.len()] {
                if tab.name.chars().any(char::is_control) || tab.name.len() > 384 {
                    return Err(INVALID.into());
                }
                text.push_str(&format!("tab {}\n", tab.name));
            }
        }
        if !template && self.driver.config.project_directories {
            for (i, p) in self.panes.iter().enumerate() {
                let dir = if p.remote.is_some() || p.ended {
                    None
                } else if i == self.loaded {
                    self.driver.session.working_directory()
                } else {
                    p.state.as_ref().and_then(|s| s.session.working_directory())
                };
                let path = dir
                    .as_deref()
                    .and_then(Path::to_str)
                    .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
                    .unwrap_or("");
                text.push_str(&format!("dir {path}\n"));
            }
        }
        if text.len() > LIMIT {
            return Err(INVALID.into());
        }
        layout::write_text(path, &text, false).map_err(|e| format!("未保存，请检查重名、权限和文件系统：{e}"))
    }
    pub(super) fn project_action(&mut self, op: Operation, name: &str) {
        let result = (|| -> Result<()> {
            let config = self.driver.config_path.as_deref();
            let dir = root(config)?;
            match op {
                Operation::Save(template) => {
                    if entries(&dir)?.len() >= COUNT {
                        return Err("已达 64 个工作区上限，请先删除旧快照".into());
                    }
                    let path = file(&dir, &format!("{}-{name}", if template { "t" } else { "p" }))?;
                    self.save_project(&path, template)?;
                    self.notice("已保存 · 从最近项目与模板打开");
                }
                Operation::Delete(key) => self
                    .open_picker("确认删除快照？Esc 取消", vec![item(format!("删除 {key}"), Operation::Confirm(key))]),
                Operation::Confirm(key) => {
                    fs::remove_file(file(&dir, &key)?).map_err(|e| e.to_string())?;
                    self.notice("已删除快照");
                }
                Operation::Open(key) => {
                    Project::load(config, &key, &self.driver.config)?;
                    if crate::open::reap(&mut self.open_children) >= crate::open::MAX_CHILDREN {
                        return Err("窗口启动器正忙".into());
                    }
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    let mut command = std::process::Command::new(exe);
                    command.arg("--project").arg(&key);
                    if let Some(path) = config.filter(|p| p.is_file()) {
                        command.arg("--config").arg(path);
                    }
                    let _guard = crate::process_launch::guard();
                    let child = command.spawn().map_err(|e| e.to_string())?;
                    self.open_children.push(child);
                    if let Ok(f) = fs::OpenOptions::new().write(true).open(file(&dir, &key)?) {
                        let _ = f.set_modified(std::time::SystemTime::now());
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.notice(&e)
        }
    }
}
