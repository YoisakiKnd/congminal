use super::*;

#[test]
fn occlusion_suppresses_drawing_but_preserves_terminal_and_focus() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.relayout().unwrap();
    app.draw();
    let focus = app.window_focus;
    assert!(app.event(Event::Occluded(true)));
    for n in 0..app.panes.len() {
        app.load(n);
        crate::vt::Parser::new().advance(&mut app.driver.session.term, b"still parsed\r\n");
        app.driver.dirty = true;
    }
    app.restore();
    assert!(!app.needs_redraw());
    assert!(app.draw_time().is_none());
    assert_eq!(app.window_focus, focus);
    assert!(app.event(Event::Occluded(false)));
    app.last_draw = Instant::now() - FRAME_INTERVAL;
    app.driver.last_draw = app.last_draw;
    assert!(app.needs_redraw());
    assert!(app.full);
    assert!(app.draw().is_some());
}

#[test]
fn sidebars_preserve_terminal_space_and_layout_admission_matches_paint() {
    let mut app = workspace();
    app.action(Action::ToggleLeftSidebar);
    app.action(Action::ToggleRightSidebar);
    let cw = app.driver.renderer.panel_cell().0;
    for cols in [8, 20, 40, 60, 80, 100, 160] {
        app.width = cols * cw;
        let center = app.center();
        assert!(center.x + center.w <= app.width);
        assert!(center.w >= (40 * cw).min(app.width / 2).max(app.minimum().0.min(app.width)));
        let (left, right) = app.sidebar_widths(true, true, app.left_width, app.right_width);
        assert!(left == 0 || left >= 16 * cw);
        assert!(right == 0 || right >= 16 * cw);
        assert!(app.layout_fits(&app.layout_snapshot()));
    }
    app.width = 80 * cw;
    let (left, right) = app.sidebar_widths(true, true, app.left_width, app.right_width);
    assert!(left > 0 && right > 0, "正常窗口同时保留两栏");
    assert!(app.center().w >= 40 * cw);
}

#[test]
fn connection_guide_copies_valid_configuration_without_sending_terminal_input() {
    let mut app = workspace();
    app.driver.config.connections = config::profiles::Profiles::default();
    app.driver.config.ssh.aliases.clear();
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    app.height = 700;
    app.relayout().unwrap();
    assert!(app.connections_empty());
    let (config, warnings) = config::Config::parse(sidebar::CONNECTION_EXAMPLE);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(config.connections.len(), 1);
    let panes = app.panes.len();
    let epoch = app.driver.copy_epoch;
    app.connections_guide_click(sidebar::COPY_EXAMPLE_ROW);
    assert_eq!(app.driver.copy_epoch, epoch + 1);
    assert!(matches!(app.driver.clipboard_request, Some(ClipboardRequest::Copy(_))));
    assert_eq!(app.panes.len(), panes);
    assert!(!app.ssh.pending());
    app.connections_guide_click(1);
    assert!(app.driver.config_changed.load(std::sync::atomic::Ordering::Acquire));
}

#[test]
fn git_empty_guide_hides_write_controls_and_ignores_body_clicks() {
    let mut app = workspace();
    app.git.error = Some(crate::git::Error::NotRepository);
    assert_eq!(app.git_toolbar().count, 1);
    assert_eq!(app.git_toolbar().rows, 1);
    app.right_page = RightPage::Git;
    assert!(!app.right_click(4, 0));
    assert!(app.git.write.is_none());
    app.git.enabled = false;
    assert_eq!(app.git_toolbar().count, 0);
    assert!(!app.right_click(1, 0));
    assert!(!app.git.loading);
}

#[test]
fn disk_mount_is_dropped_when_the_line_would_not_fit() {
    let mut app = workspace();
    app.monitor = monitor_panel::Panel::with_source(std::sync::Arc::new(|| {
        Box::new(ProcessSource(std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0))))
            as Box<dyn monitor::Sampling>
    }));
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| a.monitor.samples() > 0);
    // 多卷时磁盘行会附上挂载点，宽面板放得下就写全。
    app.monitor.mount = Some("/boot/efi".into());
    let wide = app.monitor.view(60);
    let line = wide.headline.iter().find(|line| line.starts_with("磁盘")).expect("磁盘行");
    assert!(line.contains("/boot/efi"), "{line}");
    // 面板窄到放不下时去掉挂载点，数字不能被挤出边界。
    let narrow = app.monitor.view(28);
    let line = narrow.headline.iter().find(|line| line.starts_with("磁盘")).expect("磁盘行");
    assert!(!line.contains("/boot/efi"), "{line}");
    assert!(crate::term::display_width(line) <= 28, "{line}");
    // 根挂载点本来就不写。
    app.monitor.mount = Some("/".into());
    let wide = app.monitor.view(60);
    let line = wide.headline.iter().find(|line| line.starts_with("磁盘")).expect("磁盘行");
    assert!(!line.contains(" · /"), "{line}");
}

#[test]
fn monitor_shows_the_busiest_processes_and_refreshes_them_slower() {
    let mut app = workspace();
    let refreshes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = refreshes.clone();
    app.monitor = monitor_panel::Panel::with_source(std::sync::Arc::new(move || {
        Box::new(ProcessSource(counter.clone())) as Box<dyn monitor::Sampling>
    }));
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| a.monitor.samples() > 0);
    let view = app.monitor.view(30);
    assert!(view.content.iter().any(|line| line == "进程（按 CPU）"), "{:?}", view.content);
    assert!(view.content.iter().any(|line| line.starts_with("busy-worker 42%")), "{:?}", view.content);
    // 每行都裁到右栏宽度内，不挤到下一行。
    assert!(view.content.iter().all(|line| crate::term::display_width(line) <= 30), "{:?}", view.content);
    // 进程表 5 秒才刷一次：1 秒节奏下连续采样不会重复读全部进程。
    let first = refreshes.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(first, 1, "首轮采样应刷新一次进程列表");
    let seen = app.monitor.samples();
    wait(&mut app, |a| a.monitor.samples() > seen);
    assert_eq!(refreshes.load(std::sync::atomic::Ordering::SeqCst), first, "冷却期内不应重复刷新进程");
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_MONITOR_PROC_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
}

/// 配置里关掉进程列表后：不再向采样源要进程，也不把旧列表留在侧栏里。
#[test]
fn monitor_processes_can_be_switched_off_from_the_configuration() {
    let mut app = workspace();
    let refreshes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = refreshes.clone();
    app.monitor = monitor_panel::Panel::with_source(std::sync::Arc::new(move || {
        Box::new(ProcessSource(counter.clone())) as Box<dyn monitor::Sampling>
    }));
    app.width = 1200;
    app.height = 700;
    app.driver.config.monitor.processes = false;
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| a.monitor.samples() > 1);
    assert_eq!(refreshes.load(std::sync::atomic::Ordering::SeqCst), 0, "关掉后不该刷新进程表");
    let view = app.monitor.view(30);
    assert!(!view.content.iter().any(|line| line.starts_with("进程")), "{:?}", view.content);
    // 打开后立刻恢复：不用等满一个 5 秒周期。
    app.driver.config.monitor.processes = true;
    wait(&mut app, |a| a.monitor.processes.len() == 2);
    assert!(refreshes.load(std::sync::atomic::Ordering::SeqCst) >= 1);
}

#[test]
fn monitor_target_switching_clears_history_and_slows_the_interval() {
    let mut panel = monitor_panel::Panel::new();
    let target = monitor::remote::Target {
        program: PathBuf::from("/bin/true"),
        host: "fixture".into(),
        user: Some("dev".into()),
        port: None,
        identity: None,
        jump: None,
    };
    assert!(panel.set_target(Some(target.clone())));
    // 远端要起 ssh：间隔抬到 2 秒，不能按本地的 1 Hz 跑。
    assert_eq!(panel.interval(), monitor::REMOTE_MIN_INTERVAL);
    // 同一个目标重复设置不算变化，不会反复清历史。
    assert!(!panel.set_target(Some(target)));
    assert!(panel.set_target(None));
    assert_eq!(panel.interval(), monitor::MIN_INTERVAL);
    assert!(panel.target.is_none());
}

#[test]
fn status_page_reports_missing_external_programs() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.action(Action::ToggleRightSidebar);
    app.tick();
    // 默认配置下 git 在本机 PATH 上，状态页只说一句就绪。
    let rows = app.status_rows();
    let tool_row = rows.iter().find(|row| row.starts_with("外部程序")).expect("状态页应有外部程序行");
    assert!(tool_row.ends_with("就绪"), "{tool_row}");
    // 配置指向不存在的程序：点名受影响的功能，且行宽不超右栏。
    app.driver.config.git.program = Some(PathBuf::from("/congminal-nonexistent-git"));
    let rows = app.status_rows();
    let tool_row = rows.iter().find(|row| row.starts_with("外部程序")).expect("状态页应有外部程序行");
    assert!(tool_row.starts_with("外部程序：Git 页缺 congminal"), "{tool_row}");
    assert!(crate::term::display_width(tool_row) <= 30, "{tool_row}");
    // 程序清单变化后重新探测：改回默认又变成就绪。
    app.driver.config.git.program = None;
    let rows = app.status_rows();
    assert!(rows.iter().any(|row| row.starts_with("外部程序") && row.ends_with("就绪")), "{rows:?}");
}

#[test]
fn status_page_notice_rows_jump_to_the_related_page_and_monitor_failure_is_reported_once() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    app.tick();
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    // 回到状态页，模拟一次 Git 写操作成功与一次监控采样失败。
    let (x, y) = ((r.x + 2) as f64, (r.y + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.right_page, RightPage::Status);
    assert!(app.submit_notice(
        crate::notifications::Source::Git,
        crate::notifications::Category::GitWrite,
        "提交",
        crate::shell::Outcome::Exit(0),
        None
    ));
    app.monitor.failure_notice = true;
    app.tick();
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "Git · 提交完成"), "{texts:?}");
    assert!(texts.iter().any(|text| text.starts_with("监控 · 采样失败")), "{texts:?}");
    // 第二次 tick 不会重复上报同一次失败。
    app.tick();
    assert_eq!(
        app.driver.notifications.recent_notices().filter(|n| n.source == crate::notifications::Source::Monitor).count(),
        1
    );
    // 状态页画出通知行后，点击 Git 那条就切到 Git 页并重新打开面板。
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_NOTICE_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    let row = app
        .notice_rows
        .iter()
        .find(|(_, source)| *source == crate::notifications::Source::Git)
        .map(|(row, _)| *row)
        .expect("状态页应有 Git 通知行");
    let (x, y) = ((r.x + 4) as f64, (r.y + row * h + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.right_page, RightPage::Git);
    assert!(app.git.bytes() > 0);
    // 回到状态页：第一行是“通知 N 条 · 点击清空”，点它就清空记录。
    let (x, y) = ((r.x + 2) as f64, (r.y + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    force_draw(&mut app);
    let row = app.clear_row.expect("状态页应有清空行");
    let (x, y) = ((r.x + 4) as f64, (r.y + row * h + h / 2) as f64);
    assert!(app.driver.notifications.len() >= 2);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert!(app.driver.notifications.is_empty());
    assert!(app.notice_rows.is_empty() && app.clear_row.is_none());
}

#[test]
fn monitor_failure_notice_fires_once_per_failure_and_rearms_after_recovery() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowMonitorPanel);
    app.monitor.fail(monitor::Error::Worker);
    assert!(app.monitor.take_failure());
    assert!(!app.monitor.take_failure(), "同一轮失败只上报一次");
    // 失败持续时不再重复上报；恢复后再次失败才重新置位。
    app.monitor.fail(monitor::Error::Worker);
    assert!(!app.monitor.take_failure());
    app.monitor.error = None;
    app.monitor.fail(monitor::Error::Worker);
    assert!(app.monitor.take_failure());
}

/// 可控采样源：不读真实 /proc，便于断言节奏与暂停行为。
struct FakeSource(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl monitor::Sampling for FakeSource {
    fn sample(&mut self, disk: bool, _cancel: &crate::tasks::Cancellation) -> Result<monitor::Raw, monitor::Error> {
        let step = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) as u32;
        Ok(monitor::Raw {
            cpu: (step % 100) as f32,
            cores: 4,
            mem_used: 1 << 30,
            mem_total: 2 << 30,
            // 只有真正刷新磁盘的那一轮才带磁盘读数，和真实适配层一致。
            disk_used: if disk { 5 << 30 } else { 0 },
            disk_total: if disk { 10 << 30 } else { 0 },
            // 假采样源也按“第二次采样才有速率”给出（第一轮 step = 0 只有基线）。
            net_down: (step >= 1).then_some(2048),
            net_up: (step >= 1).then_some(512),
        })
    }
    fn mount(&self) -> Option<String> {
        Some("/".into())
    }
}
fn fake_monitor(app: &mut Workspace) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let source = counter.clone();
    app.monitor = monitor_panel::Panel::with_source(std::sync::Arc::new(move || {
        Box::new(FakeSource(source.clone())) as Box<dyn monitor::Sampling>
    }));
    counter
}
/// 带进程列表的采样源，用来验证进程行的显示与降频。
struct ProcessSource(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl monitor::Sampling for ProcessSource {
    fn sample(&mut self, _disk: bool, _cancel: &crate::tasks::Cancellation) -> Result<monitor::Raw, monitor::Error> {
        Ok(monitor::Raw {
            cpu: 10.0,
            cores: 2,
            mem_used: 1 << 30,
            mem_total: 4 << 30,
            disk_used: 1,
            disk_total: 2,
            net_down: None,
            net_up: None,
        })
    }
    fn processes(&mut self) -> Vec<monitor::Proc> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        vec![
            monitor::Proc { pid: 42, name: "busy-worker".into(), cpu: 42.0, memory: 64 << 20 },
            monitor::Proc { pid: 7, name: "quiet".into(), cpu: 1.0, memory: 8 << 20 },
        ]
    }
}

/// 读数恒定偏高的采样源，用来验证阈值告警。
struct HighSource;
impl monitor::Sampling for HighSource {
    fn sample(&mut self, disk: bool, _cancel: &crate::tasks::Cancellation) -> Result<monitor::Raw, monitor::Error> {
        Ok(monitor::Raw {
            cpu: 95.0,
            cores: 4,
            mem_used: 9,
            mem_total: 10,
            disk_used: if disk { 96 } else { 0 },
            disk_total: if disk { 100 } else { 0 },
            net_down: None,
            net_up: None,
        })
    }
    fn mount(&self) -> Option<String> {
        Some("/".into())
    }
}
fn high_monitor(app: &mut Workspace) {
    app.monitor =
        monitor_panel::Panel::with_source(std::sync::Arc::new(|| Box::new(HighSource) as Box<dyn monitor::Sampling>));
}
fn monitor_notices(app: &Workspace) -> Vec<String> {
    app.driver
        .notifications
        .recent_notices()
        .map(|notice| notice.text())
        .filter(|text| text.starts_with("监控 · "))
        .collect()
}

#[test]
fn monitor_alerts_fire_once_per_cooldown_and_respect_disabled_thresholds() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    high_monitor(&mut app);
    app.driver.config.monitor.alert_cpu = 90;
    app.driver.config.monitor.alert_memory = 80;
    app.driver.config.monitor.alert_disk = 95;
    app.driver.config.monitor.alert_seconds = 30.0;
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| !monitor_notices(a).is_empty());
    assert_eq!(monitor_notices(&app), vec!["监控 · CPU 超过阈值".to_string()]);
    // 冷却期内继续采样也不再发第二条。
    let samples = app.monitor.samples();
    wait(&mut app, |a| a.monitor.samples() >= samples + 2);
    assert_eq!(monitor_notices(&app).len(), 1);
    // 停用监控来源后连阈值告警也不再进通知中心。
    app.driver.config.notifications.monitor = false;
    app.monitor.alert_at = Some(Instant::now() - Duration::from_secs(60));
    let before = monitor_notices(&app).len();
    let samples = app.monitor.samples();
    wait(&mut app, |a| a.monitor.samples() >= samples + 2);
    assert_eq!(monitor_notices(&app).len(), before);
}

/// 直接驱动面板，避开通知中心的 10 秒限速窗口，专测阈值判定与冷却。
#[test]
fn monitor_thresholds_pick_the_metric_and_honor_cooldown_and_zero() {
    let app = workspace();
    let notify = app.driver.notify.clone();
    let panel =
        monitor_panel::Panel::with_source(std::sync::Arc::new(|| Box::new(HighSource) as Box<dyn monitor::Sampling>));
    let drive = |panel: &mut monitor_panel::Panel, settings: &crate::config::monitor::Settings| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            panel.tick(true, true, true, settings, notify.clone());
            if panel.take_alert().is_some() {
                return true;
            }
            assert!(Instant::now() < deadline, "monitor alert timeout");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    // CPU 优先于内存与磁盘
    let mut panel = panel;
    let settings =
        crate::config::monitor::Settings { alert_cpu: 90, alert_memory: 80, alert_disk: 95, ..Default::default() };
    panel.open();
    let deadline = Instant::now() + Duration::from_secs(5);
    let first = loop {
        panel.tick(true, true, true, &settings, notify.clone());
        if let Some(alert) = panel.take_alert() {
            break alert;
        }
        assert!(Instant::now() < deadline, "monitor alert timeout");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(first, monitor::Alert::Cpu);
    // 冷却期内（默认 300 秒）再采样也不告警
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        panel.tick(true, true, true, &settings, notify.clone());
        assert!(panel.take_alert().is_none(), "冷却期内不应重复告警");
        std::thread::sleep(Duration::from_millis(2));
    }
    // 关掉 CPU 阈值、冷却推到过期后轮到内存
    let memory_only = crate::config::monitor::Settings {
        alert_cpu: 0,
        alert_memory: 80,
        alert_disk: 0,
        alert_seconds: 30.0,
        ..settings.clone()
    };
    panel.alert_at = Some(Instant::now() - Duration::from_secs(60));
    assert!(drive(&mut panel, &memory_only));
    // 三个阈值都为 0 时，冷却过期也不告警
    let off = crate::config::monitor::Settings { alert_cpu: 0, alert_memory: 0, alert_disk: 0, ..settings.clone() };
    panel.alert_at = None;
    let deadline = Instant::now() + Duration::from_millis(200);
    while Instant::now() < deadline {
        panel.tick(true, true, true, &off, notify.clone());
        assert!(panel.take_alert().is_none(), "阈值 0 表示不告警");
        std::thread::sleep(Duration::from_millis(2));
    }
    // 只开磁盘阈值：第一轮带磁盘读数，应当告警
    let disk_only = crate::config::monitor::Settings {
        alert_cpu: 0,
        alert_memory: 0,
        alert_disk: 95,
        alert_seconds: 30.0,
        ..settings
    };
    panel.alert_at = None;
    assert!(drive(&mut panel, &disk_only));
}

#[test]
fn monitor_shows_network_rates_only_after_the_second_sample() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    fake_monitor(&mut app);
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| a.monitor.samples() >= 1);
    // 第一轮只有计数器基线：如实显示未知，不显示 0。
    let first = app.monitor.view(40);
    assert!(first.headline.iter().any(|line| line == "网络 未知"), "{:?}", first.headline);
    // 本机采样没有网络跳，标题里不写往返耗时。
    assert!(!first.headline.iter().any(|line| line.contains("往返")), "{:?}", first.headline);
    wait(&mut app, |a| a.monitor.samples() >= 2);
    let second = app.monitor.view(40);
    assert!(second.headline.iter().any(|line| line == "网络 ↓2 KiB/s ↑512 B/s"), "{:?}", second.headline);
}

#[test]
fn monitor_panel_samples_pauses_on_focus_loss_and_releases_when_closed() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    let counter = fake_monitor(&mut app);
    app.driver.config.monitor.disk_seconds = 5.0;
    app.action(Action::ShowMonitorPanel);
    assert!(app.right && app.right_page == RightPage::Monitor);
    assert!(app.monitor.deadline().is_some());
    wait(&mut app, |a| a.monitor.samples() >= 1);
    assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 1);
    // 下一轮按 1 秒节奏排定，不会忙轮询。
    let next = app.monitor.deadline().unwrap();
    assert!(next.saturating_duration_since(std::time::Instant::now()) <= std::time::Duration::from_secs(1));
    assert!(app.monitor.bytes() >= monitor::RESERVED);
    // 磁盘只在第一轮刷新，之后沿用上一轮读数。
    assert!(app.monitor.last_disk.is_some());
    let view = app.monitor.view(40);
    assert_eq!(view.buttons, vec!["刷新"]);
    assert!(view.headline[0].contains("CPU"), "{:?}", view.headline);
    assert!(view.headline[1].contains("内存"), "{:?}", view.headline);
    assert!(view.headline[2].starts_with("磁盘"), "{:?}", view.headline);
    assert!(view.headline[2].contains("5.0 GiB"), "{:?}", view.headline);
    // 假采样源第二次采样才有速率；这里只核对未知与速率两种文案都能画出来。
    assert!(view.headline[3].starts_with("网络 "), "{:?}", view.headline);
    assert!(view.headline[4].contains("每 1 秒"), "{:?}", view.headline);
    assert_eq!(view.content.len(), 3, "{:?}", view.content);
    // 标签按显示宽度对齐（中文占两列），三条曲线都铺满剩下的 35 列。
    assert!(view.content[0].starts_with("CPU"));
    assert!(view.content[1].starts_with("内存"));
    assert!(view.content[2].starts_with("磁盘"));
    for (line, label) in view.content.iter().zip(["CPU", "内存", "磁盘"]) {
        let curve = line.trim_start_matches(label).trim_start();
        assert_eq!(curve.chars().count(), 35, "{line:?}");
    }
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_MONITOR_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 失焦：停止采样、保留历史、释放采样线程，deadline 归空。
    let samples = app.monitor.samples();
    app.window_focus = false;
    app.tick();
    assert!(app.monitor.paused);
    assert!(app.monitor.task.is_none());
    assert!(app.monitor.deadline().is_none());
    assert_eq!(app.monitor.samples(), samples);
    let paused = app.monitor.view(40);
    // 状态行始终是最后一行：多出的网络行只插在它前面。
    assert!(paused.headline.last().is_some_and(|line| line.contains("已暂停")), "{:?}", paused.headline);
    // 回到前台：立刻补一次采样，之后回到 1 秒节奏。
    app.window_focus = true;
    app.tick();
    assert!(!app.monitor.paused);
    assert!(app.monitor.deadline().is_some());
    wait(&mut app, |a| a.monitor.samples() > samples);
    let resumed = app.monitor.samples();
    // “刷新”按钮不等排定时间，立刻采样一次。
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let (x, y) = ((r.x + 2) as f64, (r.y + h + h / 2) as f64);
    assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
    assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    wait(&mut app, |a| a.monitor.samples() > resumed);
    // 切到状态页：停止采样、释放采样线程，但保留历史曲线（切回来接着画）。
    let kept = app.monitor.samples();
    let (x, y) = ((r.x + 2) as f64, (r.y + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.right_page, RightPage::Status);
    app.tick();
    // 状态页仍给出会话、任务数与通知，不因切页丢内容。
    let rows = app.status_rows();
    assert!(rows.iter().any(|row| row.starts_with("会话 ") && row.contains("远程 ")), "{rows:?}");
    assert!(app.monitor.paused);
    assert!(app.monitor.task.is_none());
    assert!(app.monitor.deadline().is_none());
    assert_eq!(app.monitor.samples(), kept);
    assert!(app.monitor.bytes() > 0);
    // 切回监控页：立刻续采，历史还在。
    let (x, y) = ((r.x + 2 * (r.w / 3) + 4) as f64, (r.y + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.right_page, RightPage::Monitor);
    assert!(app.monitor.deadline().is_some());
    wait(&mut app, |a| a.monitor.samples() > kept);
    // 关右栏：取消任务、释放历史与额度。
    app.action(Action::ToggleRightSidebar);
    assert!(!app.right);
    app.tick();
    assert_eq!(app.monitor.bytes(), 0);
    assert!(app.monitor.history.is_none());
    assert!(app.monitor.deadline().is_none());
}
#[test]
fn monitor_panel_reports_disabled_config_without_starting_work() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    let counter = fake_monitor(&mut app);
    app.driver.config.monitor.enabled = false;
    app.action(Action::ShowMonitorPanel);
    app.tick();
    let view = app.monitor.view(20);
    assert!(view.headline[0].contains("已停用"), "{:?}", view.headline);
    assert!(view.buttons.is_empty());
    assert!(view.content.is_empty());
    assert_eq!(app.monitor.bytes(), 0);
    assert!(app.monitor.deadline().is_none());
    assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn session_sidebar_folds_by_tab_and_search_reaches_hidden_panes() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::NewTab);
    app.action(Action::ToggleLeftSidebar);
    app.panes[0].title = "编辑器".into();
    app.panes[1].title = "单元测试".into();
    let h = app.driver.renderer.panel_cell().1;
    app.session_click(2, h);
    assert!(app.tab_state[0].folded);
    app.session_click(3, h);
    assert!(app.tab_state[1].folded);
    app.action(Action::FoldSessions);
    assert!(!app.tab_state[1].folded);
    app.session_click(1, h);
    assert!(!app.driver.focus.active);
    app.event(Event::Preedit("dan".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 3);
    app.event(Event::Text("单元".into()));
    force_draw(&mut app);
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 2);
    assert!(app.driver.focus.active && app.picker.is_none());
    assert!(!text(&app, 3).contains("单元"));
}

#[test]
fn session_sidebar_search_cancel_and_empty_list_do_not_send_keys() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.width = 180;
    app.action(Action::ToggleLeftSidebar);
    assert!(!app.left_rect.visible());
    app.event(Event::Key { key: Key::Char('f'), mods: Mods { alt: true, ..primary() } });
    app.event(Event::Text("UNMATCHED".into()));
    key(&mut app, Key::Enter);
    assert!(app.picker.is_some());
    key(&mut app, Key::Escape);
    assert!(app.driver.focus.active && app.picker.is_none());
    app.event(Event::Text("END".into()));
    wait(&mut app, |a| text(a, 2).contains("END"));
    assert!(!text(&app, 2).contains("UNMATCHED"));
    app.action(Action::SearchSessions);
    app.event(Event::Focus(false));
    assert!(app.picker.is_none() && !app.driver.focus.active);
}

#[test]
fn occlusion_suspends_monitor_without_an_idle_timer() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    fake_monitor(&mut app);
    app.action(Action::ShowMonitorPanel);
    wait(&mut app, |a| a.monitor.samples() > 0);
    app.event(Event::Occluded(true));
    assert!(app.tick());
    assert!(!app.monitor.active);
    assert!(app.monitor.deadline().is_none());
    app.event(Event::Occluded(false));
    assert!(app.tick());
    assert!(app.monitor.active);
}
#[test]
fn task_pick_returns_to_command_owner_and_closed_owner_is_never_retargeted() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.driver.session.write(b"\x1b]133;A\x07$ \x1b]133;B\x07run\n\x1b]133;C\x07result\n\x1b]133;D;4\x07").unwrap();
    wait(&mut app, |a| !a.driver.notifications.is_empty());
    app.select(1);
    app.action(Action::TaskNotices);
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 2);
    assert_eq!(app.driver.selected_command, Some(1));
    assert!(app.driver.session.selection.is_some());
    app.close();
    app.jump_notice(2, crate::notifications::Source::Command(1));
    assert_eq!(app.selected, 1);
    assert!(app.driver.selected_command.is_none());
}
