//! 应用配置热更新、字体任务和主题预览。
use super::{Congminal, ThemePreview};
use crate::{
    Action, Cancellation, Config, Duration, FontConfig, Fonts, Instant, Key, LatestTask, Mods, Path, PathBuf, Terminal,
    config, resources, term,
};

impl Congminal {
    pub(super) fn reload_config(&mut self) {
        let (mut config, mut warnings) = Config::load(self.config_path.as_deref());
        config.admit_connections(&mut warnings);
        let warnings: Vec<String> = warnings.iter().map(|w| format!("配置文件：{w}")).collect();
        self.show_warnings(&warnings);

        let font_changed = config.font != self.config.font;
        let layout_changed = config.window.padding != self.config.window.padding;
        self.hover = None;
        self.hover_cell = None;
        self.renderer.apply_style(&config, self.scale);
        apply_runtime_settings(&config, &mut self.session.term);
        if config.notifications.muted || !config.notifications.system {
            self.system_notifier = None;
        }
        self.config = config;
        if font_changed {
            self.schedule_fonts();
        }
        if layout_changed {
            self.resize(self.viewport.0 as u32, self.viewport.1 as u32);
        }
        self.dirty = true;
        term::trace(format_args!("已重新加载配置"));
    }

    pub(crate) fn effective_font(&self) -> FontConfig {
        let mut font = self.config.font.clone();
        font.size = (font.size + self.zoom).clamp(4.0, 200.0);
        font
    }

    pub(crate) fn change_zoom(&mut self, delta: f32) {
        let size = (self.config.font.size + self.zoom + delta).clamp(4.0, 200.0);
        self.zoom = size - self.config.font.size;
        self.schedule_fonts();
    }

    pub(crate) fn schedule_fonts(&mut self) {
        if let Some(task) = &self.font_task {
            task.invalidate();
        }
        self.font_deadline =
            (self.effective_font() != self.loaded_font).then(|| Instant::now() + Duration::from_millis(40));
    }

    pub(super) fn poll_fonts(&mut self) {
        if self.font_deadline.is_some_and(|time| Instant::now() >= time) {
            self.font_deadline = None;
            if self.font_task.is_none() {
                let scale = self.scale;
                match LatestTask::new(self.notify.clone(), move |font: FontConfig, cancel| {
                    if cancel.is_cancelled() {
                        return Err("字体加载已取消".into());
                    }
                    let started = Instant::now();
                    let fonts = Fonts::load(&font, scale, font.families != config::DEFAULT_FONT_FAMILIES);
                    if cancel.is_cancelled() {
                        return Err("字体加载已取消".into());
                    }
                    term::trace(format_args!("后台字体加载用时 {:?}", started.elapsed()));
                    Ok((font, fonts))
                }) {
                    Ok(task) => self.font_task = Some(task),
                    Err(error) => {
                        self.io_warning(&format!("无法创建字体加载线程：{error}"));
                        return;
                    }
                }
            }
            let font = self.effective_font();
            if let Err(error) = self.font_task.as_ref().unwrap().try_submit(font) {
                self.show_warning_refs([error.message()]);
            }
        }
        if let Some(result) = self.font_task.as_ref().and_then(LatestTask::take) {
            match result {
                Ok((font, mut fonts)) => {
                    let warnings = fonts.take_warnings();
                    self.renderer.replace_fonts(fonts);
                    self.loaded_font = font;
                    self.resize(self.viewport.0 as u32, self.viewport.1 as u32);
                    self.show_warning_refs(warnings.iter());
                    term::trace(format_args!("字体提交：{}px", self.loaded_font.size));
                }
                Err(error) => self.io_warning(&error),
            }
        }
    }

    /// 打开主题预览。不立刻换主题：先记住原来的，取消时原样退回去。
    pub(super) fn preview_themes(&mut self) {
        if self.theme_preview.is_some() {
            // 已经在预览里，再按一次就当确认，避免困在预览状态
            self.preview_finish(true);
            return;
        }
        let original = self.config.theme;
        self.theme_preview = Some(ThemePreview { original, index: original.index() });
        self.dirty = true;
    }
    /// 预览里换到上/下一个主题，直接应用到窗口上，看到的就是真效果。
    fn preview_step(&mut self, delta: isize) {
        let Some(preview) = self.theme_preview.as_mut() else {
            return;
        };
        let count = crate::config::theme::Theme::ALL.len() as isize;
        preview.index = (preview.index as isize + delta).rem_euclid(count) as usize;
        self.apply_preview_theme();
    }
    fn apply_preview_theme(&mut self) {
        let Some(preview) = &self.theme_preview else {
            return;
        };
        self.config.theme = crate::config::theme::Theme::at(preview.index);
        self.config.refresh_theme();
        self.renderer.apply_style(&self.config, self.scale);
        self.dirty = true;
    }
    /// 结束预览：`apply` 为假就退回原来的主题。
    fn preview_finish(&mut self, apply: bool) {
        let Some(preview) = self.theme_preview.take() else {
            return;
        };
        if !apply {
            self.config.theme = preview.original;
            self.config.refresh_theme();
            self.renderer.apply_style(&self.config, self.scale);
        }
        self.dirty = true;
    }
    /// 预览期间的按键：方向键换主题，回车确认，Esc 取消，其它键一律吞掉，
    /// 免得在“看主题”的时候把字符送进 shell。
    pub(super) fn theme_preview_key(&mut self, key: Key, mods: Mods) {
        match key {
            Key::Escape => self.preview_finish(false),
            Key::Enter => self.preview_finish(true),
            Key::Up | Key::Left => self.preview_step(-1),
            Key::Down | Key::Right => self.preview_step(1),
            _ => {
                if matches!(self.config.bindings.action(key, mods), Some(Action::PreviewThemes)) {
                    self.preview_finish(true);
                }
            }
        }
    }
}

/// 不需要重建渲染器、可以直接改的设置
pub(crate) fn apply_runtime_settings(config: &Config, term: &mut Terminal) {
    crate::platform::set_option_as_alt(config.option_as_alt);
    term.set_default_cursor_shape(config.cursor_shape);
    term.set_scrollback_limit(config.scrollback);
    term.set_palette(palette_from(config));
}

/// OSC 4/10/11/12 的颜色查询按配置里的调色板回答。这里只拷值，
/// 终端模块不持有配置，配置重载后再调用一次即可刷新。
pub(crate) fn palette_from(config: &Config) -> term::Palette {
    term::Palette {
        foreground: config.colors.foreground,
        background: config.colors.background,
        cursor: config.colors.cursor,
        palette: config.colors.palette,
    }
}

/// 每秒看一眼配置文件的修改时间，变了就通知主线程
pub(crate) fn watch_config(
    path: PathBuf,
    cancel: Cancellation,
    notify: impl Fn() + Send + 'static,
) -> std::io::Result<()> {
    watch_config_with(path, cancel, notify, |path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
}
pub(crate) fn watch_config_with(
    path: PathBuf,
    cancel: Cancellation,
    notify: impl Fn() + Send + 'static,
    mut modified: impl FnMut(&Path) -> Option<std::time::SystemTime> + Send + 'static,
) -> std::io::Result<()> {
    crate::runtime::spawn("config-watcher", &resources::current(), move || {
        if cancel.is_cancelled() {
            return;
        }
        let mut last = modified(&path);
        while !cancel.wait(Duration::from_secs(1)) {
            let now = modified(&path);
            if now != last && !cancel.is_cancelled() {
                last = now;
                notify();
            }
        }
    })
}
