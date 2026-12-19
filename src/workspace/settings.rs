//! 配置快照只用于按值更新与一次撤销。外部保存后旧菜单不能覆盖新文件。
use super::{
    Config, Workspace, layout,
    picker::{Choice, Target},
};
use crate::{config::toml, resources};
use std::{path::Path, sync::Arc};

pub(super) struct Document {
    text: Option<String>,
    _memory: resources::Lease,
}
impl Document {
    fn read(path: &Path) -> Result<Arc<Self>, String> {
        let memory = resources::current()
            .lease(resources::Kind::Ui, toml::MAX_CONFIG_BYTES + 1)
            .map_err(|_| "配置快照额度不足")?;
        let text = layout::read_text(path, toml::MAX_CONFIG_BYTES).map_err(|e| e.to_string())?;
        toml::parse(text.as_deref().unwrap_or("")).map_err(|e| e.to_string())?;
        Ok(Arc::new(Self { text, _memory: memory }))
    }
}
pub(super) struct Undo {
    before: Arc<Document>,
    after: String,
    _memory: resources::Lease,
}
#[derive(Clone)]
pub(super) enum Edit {
    Set(Arc<Document>, String, &'static str, String),
    Ask(Arc<Document>, String, &'static str),
    Enter(Arc<Document>, String, &'static str),
    Undo,
}
impl Edit {
    pub(super) fn input(&self) -> bool {
        matches!(self, Self::Enter(..))
    }
}
fn option(label: impl Into<String>, edit: Edit) -> Choice {
    Choice::new(label.into(), Target::Setting(edit))
}
fn info(label: String) -> Choice {
    let mut c = option(label, Edit::Undo);
    c.enabled = false;
    c
}
impl Workspace {
    pub(super) fn config_document(&self) -> Result<Arc<Document>, String> {
        Document::read(self.driver.config_path.as_deref().ok_or("无配置路径")?)
    }
    pub(super) fn settings(&mut self) {
        let doc = match self.config_document() {
            Ok(doc) => doc,
            Err(e) => return self.notice(&e),
        };
        let (cfg, warnings) = Config::parse(doc.text.as_deref().unwrap_or(""));
        let mut rows = vec![];
        let set = |section: &str, key, value| Edit::Set(doc.clone(), section.to_owned(), key, value);
        if self.settings_undo.is_some() {
            rows.push(option("撤销上次保存", Edit::Undo))
        }
        rows.push(option(
            format!("主题 · {} → {}", cfg.theme.label(), cfg.theme.next().label()),
            set("appearance", "theme", format!("{:?}", cfg.theme.next().name())),
        ));
        rows.push(option(
            format!("字体 · {}  修改首选字体…", cfg.font.families.join(", ")),
            Edit::Ask(doc.clone(), "font".into(), "family"),
        ));
        for (label, change) in [("增大字号", 1.), ("减小字号", -1.)] {
            let next = (cfg.font.size + change).clamp(4., 200.);
            rows.push(option(format!("{label} · {} → {next}", cfg.font.size), set("font", "size", next.to_string())));
        }
        for (name, key, enabled) in [
            ("自动布局（重启生效）", "restore-layout", cfg.restore_layout),
            ("分屏继承目录", "inherit-split-directory", cfg.inherit_split_directory),
            ("新标签继承目录", "inherit-tab-directory", cfg.inherit_tab_directory),
            ("项目保存和读取本地目录", "project-directories", cfg.project_directories),
            ("项目保存和读取标签名", "project-names", cfg.project_names),
        ] {
            rows.push(option(
                format!("{name} · {} → {}", if enabled { "开" } else { "关" }, if enabled { "关" } else { "开" }),
                set("workspace", key, (!enabled).to_string()),
            ))
        }
        let shell = &self.driver.session.term.shell;
        rows.push(info(format!(
            "Shell 集成 · 标记 {:?} · 目录上报 {}",
            shell.phase,
            if shell.directory.is_some() { "有" } else { "无" }
        )));
        let issues: Vec<_> = warnings.iter().filter(|s| s.contains("keybindings")).collect();
        rows.push(info(format!("快捷键 · {} 项冲突或无效绑定", issues.len())));
        for issue in issues {
            rows.push(info(issue.clone()))
        }
        for (name, action) in crate::action::NAMES {
            let keys = cfg.bindings.shortcuts(action);
            if !keys.is_empty() {
                rows.push(info(format!("{name}  {keys}")))
            }
        }
        self.open_picker("设置 · Enter 保存 · Esc 退出", rows)
    }
    fn write_setting(&mut self, doc: Arc<Document>, section: &str, key: &str, value: &str) -> Result<(), String> {
        let path = self.driver.config_path.as_deref().ok_or("无配置路径")?;
        let old = doc.text.as_deref().unwrap_or("");
        let parts = section.splitn(2, '.').collect::<Vec<_>>();
        let next = toml::edit(old, &parts, key, value)?;
        let old_warnings = Config::parse(old).1;
        let (_, warnings) = Config::parse(&next);
        if warnings.iter().any(|w| !old_warnings.contains(w)) {
            return Err("配置校验失败，已保留原文件".into());
        }
        let memory =
            resources::current().lease(resources::Kind::Ui, next.capacity()).map_err(|_| "撤销额度不足，未保存")?;
        layout::update_config(path, &next, doc.text.as_deref()).map_err(|e| format!("未写入配置：{e}"))?;
        self.settings_undo = Some(Undo { before: doc, after: next, _memory: memory });
        Ok(())
    }
    fn undo_setting(&mut self) -> Result<(), String> {
        let undo = self.settings_undo.as_ref().ok_or("没有可撤销的设置")?;
        let path = self.driver.config_path.as_deref().ok_or("无配置路径")?;
        if let Some(old) = &undo.before.text {
            layout::update_config(path, old, Some(&undo.after)).map_err(|e| e.to_string())?;
        } else {
            if layout::read_text(path, toml::MAX_CONFIG_BYTES).map_err(|e| e.to_string())?.as_ref() != Some(&undo.after)
            {
                return Err("配置已在外部修改，无法撤销".into());
            }
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
        self.settings_undo = None;
        Ok(())
    }
    pub(super) fn apply_setting(&mut self, edit: Edit, input: &str) {
        let result = match edit {
            Edit::Undo => self.undo_setting(),
            Edit::Set(doc, section, key, value) => self.write_setting(doc, &section, key, &value),
            Edit::Ask(doc, section, key) => {
                return self.open_picker(
                    "输入新值 · Enter 写入配置",
                    vec![option(format!("{section}.{key}"), Edit::Enter(doc, section, key))],
                );
            }
            Edit::Enter(doc, section, key) => {
                if input.is_empty() {
                    return self.notice("新值不能为空");
                }
                let value = if key == "port" {
                    let Ok(port) = input.parse::<u16>() else { return self.notice("端口应为 1 到 65535") };
                    port.to_string()
                } else if key == "family" {
                    let mut families = Config::parse(doc.text.as_deref().unwrap_or("")).0.font.families;
                    if families.is_empty() {
                        families.push(input.into())
                    } else {
                        families[0] = input.into()
                    }
                    format!("{families:?}")
                } else {
                    format!("{input:?}")
                };
                self.write_setting(doc, &section, key, &value)
            }
        };
        match result {
            Ok(()) => {
                self.driver.config_changed.store(true, std::sync::atomic::Ordering::Release);
                self.notice("配置已更新 · 自动布局和启动参数需重启")
            }
            Err(e) => self.notice(&e),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn settings_preserve_comments_and_reject_stale_edits_and_undo() {
        let dir = layout::TestDir::new();
        let path = dir.0.join("settings.toml");
        let text = "\u{feff}# 注释\r\n[font] # extra\r\n'size' = 14  # px\r\nextra='保留'\r\n";
        std::fs::write(&path, text).unwrap();
        let mut app = super::super::tests::workspace();
        app.driver.config_path = Some(path.clone());
        let doc = app.config_document().unwrap();
        app.write_setting(doc.clone(), "font", "size", "16").unwrap();
        let read = || std::fs::read_to_string(&path).unwrap();
        assert_eq!(read(), text.replace("14", "16"));
        assert!(app.write_setting(doc, "font", "size", "18").is_err());
        app.undo_setting().unwrap();
        assert_eq!(read(), text);
        let doc = app.config_document().unwrap();
        app.write_setting(doc, "workspace", "restore-layout", "true").unwrap();
        assert!(read().ends_with("[workspace]\r\nrestore-layout = true\r\n"));
        std::fs::write(&path, "# external").unwrap();
        assert!(app.undo_setting().is_err());
        assert_eq!(read(), "# external");
    }
    #[test]
    fn settings_create_undo_bad_syntax_and_write_failure() {
        let dir = layout::TestDir::new();
        let path = dir.0.join("settings.toml");
        let mut app = super::super::tests::workspace();
        app.driver.config_path = Some(path.clone());
        let doc = app.config_document().unwrap();
        app.write_setting(doc.clone(), "font", "size", "16").unwrap();
        app.undo_setting().unwrap();
        assert!(!path.exists());
        std::fs::create_dir(&path).unwrap();
        assert!(app.write_setting(doc, "font", "size", "16").is_err());
        assert!(path.is_dir());
        assert!(toml::edit("[font", "font".split('.').collect::<Vec<_>>().as_slice(), "size", "16").is_err());
        assert_eq!(toml::edit("font.size=14 # old", &["font"], "size", "18").unwrap(), "font.size=18 # old");
    }
}
