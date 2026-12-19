use super::repositories::git_fixture;
use super::*;

#[test]
fn ssh_cancel_and_late_owner_result_do_not_create_a_session() {
    use std::os::unix::fs::PermissionsExt;
    let dir = layout::TestDir::new();
    let tool = dir.0.join("ssh tool");
    let started = dir.0.join("started");
    let release = dir.0.join("release");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = -G ]; then\n : > '{}'\n while [ ! -e '{}' ]; do sleep 0.01; done\n exit 0\nfi\nprintf LATE_SSH_READY\nexec /bin/cat\n",
        started.display(),
        release.display()
    );
    std::fs::write(&tool, script).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let definitions = format!("[connections.test]\nkind='ssh'\nhost='fixture'\nprogram={:?}\n", tool.to_str().unwrap());
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    let mut app = workspace();
    app.driver.config.connections = config.connections;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    app.add_with_profile(None, Some(0));
    wait(&mut app, |_| started.exists());
    let r = app.left_rect;
    let h = app.driver.renderer.panel_cell().1;
    app.event(Event::MouseDown {
        button: MouseButton::Left,
        // 连接页按钮行是三槽：重连 / 取消 / 转发，取消在中间。
        x: (r.x + r.w / 2) as f64,
        y: (r.y + h + h / 2) as f64,
        mods: Mods::default(),
    });
    assert!(!app.ssh.pending());
    assert_eq!(app.panes.len(), 1);
    std::fs::write(&release, b"").unwrap();
    app.add_with_profile(None, Some(0));
    app.add(None);
    wait(&mut app, |a| !a.ssh.pending());
    assert_eq!(app.panes.len(), 2);
    assert!(app.panes.iter().all(|p| p.remote.is_none()));
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes.len() == 3);
    wait(&mut app, |a| text(a, 3).contains("LATE_SSH_READY"));
}
#[test]
#[ignore = "需 CONGMINAL_TEST_SSH_PROGRAM 指定隔离回环 OpenSSH 包装程序；不使用用户 SSH 文件"]
fn ssh_native_isolated_transport_reconnect_and_cleanup() {
    fn measured_wait(app: &mut Workspace, condition: impl Fn(&Workspace) -> bool) -> Duration {
        let until = Instant::now() + Duration::from_secs(10);
        let mut maximum = Duration::ZERO;
        while !condition(app) {
            let at = Instant::now();
            assert!(app.tick());
            maximum = maximum.max(at.elapsed());
            assert!(Instant::now() < until, "SSH 等待超时");
            std::thread::sleep(Duration::from_millis(2));
        }
        maximum
    }
    let tool = std::env::var("CONGMINAL_TEST_SSH_PROGRAM").expect("隔离 SSH 包装程序路径");
    let pool = crate::resources::Budget::new(256 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let definitions = format!("[connections.native]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n");
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = config.connections;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);
    eprintln!("SSH_NATIVE_LOCAL_READY used={}", pool.snapshot().used);
    std::thread::sleep(Duration::from_millis(500));
    for round in 0..5 {
        let old = app.selected;
        let start = Instant::now();
        if round == 0 {
            app.add_with_profile(None, Some(0));
        } else {
            app.reconnect_remote();
        }
        let submit_us = start.elapsed().as_micros();
        let first_tick = measured_wait(&mut app, |a| a.selected != old);
        let spawn_us = start.elapsed().as_micros();
        let id = app.selected;
        let scenario = std::env::var("CONGMINAL_TEST_SSH_SCENARIO").unwrap_or_default();
        let mut prompt_tick = Duration::ZERO;
        if scenario == "passphrase" {
            prompt_tick =
                measured_wait(&mut app, |a| text(a, id).contains("Enter passphrase") || a.panes[a.loaded].ended);
            assert!(!app.panes[app.loaded].ended);
            app.event(Event::Text("congminal-fixture-passphrase\n".into()));
        } else if scenario == "ask" && round == 0 {
            prompt_tick = measured_wait(&mut app, |a| text(a, id).contains("Are you sure") || a.panes[a.loaded].ended);
            assert!(!app.panes[app.loaded].ended);
            app.event(Event::Text("yes\n".into()));
        }
        let remote_tick =
            measured_wait(&mut app, |a| text(a, id).contains("SSH_NATIVE_READY") || a.panes[a.loaded].ended)
                .max(prompt_tick);
        assert!(
            text(&app, id).contains("SSH_NATIVE_READY"),
            "SSH 未到达测试服务，已结束={}",
            app.panes[app.loaded].ended
        );
        assert!(!text(&app, id).contains("congminal-fixture-passphrase"), "测试密钥口令被回显");
        let ready_us = start.elapsed().as_micros();
        let marker = format!("SSH_NATIVE_ECHO_{round}");
        let start = Instant::now();
        app.event(Event::Text(format!("{marker}\n")));
        let echo_tick = measured_wait(&mut app, |a| text(a, id).contains(&marker));
        let max_tick_us = first_tick.max(remote_tick).max(echo_tick).as_micros();
        let echo_us = start.elapsed().as_micros();
        force_draw(&mut app);
        let snap = pool.snapshot();
        assert_eq!(app.panes.len(), 2);
        assert!(app.panes[app.loaded].remote.as_ref().unwrap().describe().contains("活动"));
        eprintln!(
            "SSH_NATIVE round={round} ready_us={ready_us} echo_us={echo_us} submit_us={submit_us} spawn_us={spawn_us} max_tick_us={max_tick_us} used={} peak={}",
            snap.used, snap.peak
        );
        std::thread::sleep(Duration::from_millis(500));
        app.tick();
    }
    if let Ok(path) = std::env::var("CONGMINAL_SSH_PREVIEW_PATH") {
        let mut bytes = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for pixel in &app.frame.pixels {
            bytes.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(path, bytes).unwrap();
    }
    app.close();
    assert_eq!(app.panes.len(), 1);
    app.event(Event::Text("LOCAL_AFTER_SSH_CLOSE\n".into()));
    wait(&mut app, |a| text(a, 1).contains("LOCAL_AFTER_SSH_CLOSE"));
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    while pool.snapshot().used != 0 || pool.snapshot().mappings != 0 {
        assert!(Instant::now() < until, "SSH 关闭后仍有额度：{}", pool.snapshot().describe());
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("SSH_NATIVE_CLEANUP used=0 mappings=0");
}
#[test]
#[ignore = "需隔离 SSH 服务的中断/恢复控制，由 check_ssh_transport.py 显式调用"]
fn ssh_native_isolated_interrupt_and_manual_reconnect() {
    let tool = std::env::var("CONGMINAL_TEST_SSH_PROGRAM").unwrap();
    let ready = PathBuf::from(std::env::var("CONGMINAL_TEST_SSH_RESTART_READY").unwrap());
    let pool = crate::resources::Budget::new(256 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let definitions = format!("[connections.native]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n");
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    let mut app = workspace();
    app.driver.config.connections = config.connections;
    app.action(Action::ToggleLeftSidebar);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes.len() == 2 || !a.ssh.pending());
    assert_eq!(app.panes.len(), 2, "SSH 启动失败：{:?}", app.status);
    eprintln!("SSH_NATIVE_STARTED");
    wait(&mut app, |a| text(a, 2).contains("SSH_NATIVE_READY") || a.panes[a.loaded].ended);
    assert!(
        text(&app, 2).contains("SSH_NATIVE_READY"),
        "隔离连接未就绪，退出={:?}，测试终端={}",
        app.driver.session.exit_status(),
        text(&app, 2)
    );
    eprintln!("SSH_NATIVE_INTERRUPT_REQUEST");
    wait(&mut app, |a| a.panes[a.loaded].ended);
    assert!(app.panes[app.loaded].remote.as_ref().unwrap().describe().contains("断开"));
    eprintln!("SSH_NATIVE_RESTART_REQUEST");
    wait(&mut app, |_| ready.exists());
    app.reconnect_remote();
    wait(&mut app, |a| a.selected != 2);
    let id = app.selected;
    assert_eq!(app.panes.len(), 2);
    assert!(app.index(2).is_none());
    wait(&mut app, |a| text(a, id).contains("SSH_NATIVE_READY"));
    app.event(Event::Text("SSH_RECOVERED_ECHO\n".into()));
    wait(&mut app, |a| text(a, id).contains("SSH_RECOVERED_ECHO"));
    app.close();
    app.event(Event::Text("LOCAL_AFTER_SSH_RECOVERY\n".into()));
    wait(&mut app, |a| text(a, 1).contains("LOCAL_AFTER_SSH_RECOVERY"));
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    while pool.snapshot().used != 0 || pool.snapshot().mappings != 0 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("SSH_NATIVE_INTERRUPTED_AND_RECOVERED");
    eprintln!("SSH_NATIVE_CLEANUP used=0 mappings=0");
}
#[test]
#[ignore = "需隔离 SSH 工具及失败场景，仅由 check_ssh_transport.py 显式调用"]
fn ssh_native_isolated_rejection_preserves_local_session() {
    let tool = std::env::var("CONGMINAL_TEST_SSH_PROGRAM").unwrap();
    let scenario = std::env::var("CONGMINAL_TEST_SSH_SCENARIO").unwrap();
    let pool = crate::resources::Budget::new(256 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let definitions = format!("[connections.native]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n");
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    let mut app = workspace();
    app.driver.config.connections = config.connections;
    app.action(Action::ToggleLeftSidebar);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes.len() == 2);
    if scenario == "decline" {
        wait(&mut app, |a| text(a, 2).contains("Are you sure") || a.panes[a.loaded].ended);
        assert!(!app.panes[app.loaded].ended);
        app.event(Event::Text("no\n".into()));
    }
    wait(&mut app, |a| a.panes[a.loaded].ended);
    assert!(!text(&app, 2).contains("SSH_NATIVE_READY"));
    assert_eq!(app.driver.session.exit_status(), Some(Some(255)));
    assert!(app.panes[app.loaded].remote.as_ref().unwrap().describe().contains("255"));
    app.close();
    app.event(Event::Text("LOCAL_AFTER_REJECTED_SSH\n".into()));
    wait(&mut app, |a| text(a, 1).contains("LOCAL_AFTER_REJECTED_SSH"));
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    while pool.snapshot().used != 0 || pool.snapshot().mappings != 0 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    eprintln!("SSH_NATIVE_REJECTED exit=255");
    eprintln!("SSH_NATIVE_CLEANUP used=0 mappings=0");
}
#[test]
fn workspace_reports_command_completions_from_every_pane() {
    let mut app = workspace();
    app.add_with_profile(None, None);
    wait(&mut app, |a| a.panes.len() == 2);
    // 后台窗格：往它自己的 PTY 送一段带失败退出码的 OSC 133 序列。
    let background = (0..app.panes.len()).find(|&i| i != app.loaded).unwrap();
    app.panes[background]
        .state
        .as_mut()
        .unwrap()
        .session
        .write(b"\x1b]133;A\x07$ \x1b]133;B\x07build\n\x1b]133;C\x07ok\n\x1b]133;D;5\x07")
        .unwrap();
    wait(&mut app, |a| {
        a.panes[background].state.as_ref().is_some_and(|state| state.session.term.shell.command(1).is_some())
    });
    // 通知落在那个窗格自己的中心里，当前窗格的列表不被后台事件塞满。
    wait(&mut app, |a| a.panes[background].state.as_ref().is_some_and(|state| !state.notifications.is_empty()));
    let texts: Vec<String> = app.panes[background]
        .state
        .as_ref()
        .unwrap()
        .notifications
        .recent_notices()
        .map(|notice| notice.text())
        .collect();
    assert!(texts.iter().any(|text| text.contains("退出码 5")), "{texts:?}");
    // 前台窗格自己的命令也会产生通知：工作区模式下以前完全不会上报。
    app.driver.session.write(b"\x1b]133;A\x07$ \x1b]133;B\x07run\n\x1b]133;C\x07ok\n\x1b]133;D;4\x07").unwrap();
    wait(&mut app, |a| a.driver.session.term.shell.command(1).is_some());
    wait(&mut app, |a| !a.driver.notifications.is_empty());
    let focused_texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(focused_texts.iter().any(|text| text.contains("退出码 4")), "{focused_texts:?}");
}

#[test]
fn ssh_reconnect_changes_identity_and_drops_old_paste_without_losing_old_session_on_failure() {
    use std::os::unix::fs::PermissionsExt;
    let dir = layout::TestDir::new();
    let tool = dir.0.join("ssh tool");
    std::fs::write(
        &tool,
        r#"#!/bin/sh
if [ "$1" = -G ]; then exit 0; fi
printf 'REMOTE_READY Authenticated to fake\n'
exec /bin/cat
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
    let definitions =
        format!("[connections.test]\nkind='ssh'\nhost='fixture-alias'\nprogram={:?}\n", tool.to_str().unwrap());
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    let mut app = workspace();
    app.driver.config.connections = config.connections;
    app.action(Action::ToggleLeftSidebar);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes.len() == 2);
    wait(&mut app, |a| text(a, 2).contains("REMOTE_READY"));
    wait(&mut app, |a| a.panes[a.loaded].remote.as_ref().unwrap().phase() == remote::Phase::Active);
    assert!(app.panes[app.loaded].remote.as_ref().unwrap().describe().contains("活动"));
    app.event(Event::PasteRequest);
    assert!(matches!(app.take_clipboard_request(), Some(ClipboardRequest::Paste(_))));
    assert_eq!(app.paste_target, Some(2));
    let frame_bytes = app.driver.framebuffer.pixels.capacity() * 4;
    app.reconnect_remote();
    wait(&mut app, |a| a.selected != 2);
    let new = app.selected;
    assert_eq!(app.panes.len(), 2);
    assert!(app.index(2).is_none());
    assert_eq!(app.driver.framebuffer.pixels.capacity() * 4, frame_bytes);
    wait(&mut app, |a| text(a, new).contains("REMOTE_READY"));
    app.event(Event::Paste("STALE_PASTE_SHOULD_BE_DROPPED\n".into()));
    for _ in 0..5 {
        app.tick();
    }
    assert!(!text(&app, new).contains("STALE_PASTE"));
    assert!(app.paste_target.is_none());
    std::fs::write(&tool, "#!/bin/sh\nexit 7\n").unwrap();
    app.reconnect_remote();
    wait(&mut app, |a| !a.ssh.pending());
    assert_eq!(app.selected, new);
    assert_eq!(app.panes.len(), 2);
    app.event(Event::Text("STILL_ALIVE_AFTER_RECONNECT_FAILURE\n".into()));
    wait(&mut app, |a| text(a, new).contains("STILL_ALIVE_AFTER_RECONNECT_FAILURE"));
}
/// 假 ssh：`-G` 探测直接成功，交互阶段按脚本输出并退出/常驻，用来观察连接阶段。
#[cfg(unix)]
fn fake_ssh(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\ncase \"$1\" in -G) exit 0;; esac\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn ssh_panes_report_active_and_failed_connections_without_guessing_authentication() {
    let dir = layout::TestDir::new();
    let active = fake_ssh(&dir.0, "fake-ssh-active", "printf 'REMOTE_READY'\nexec /bin/cat\n");
    let failing = fake_ssh(&dir.0, "fake-ssh-fail", "printf 'REMOTE_DENIED'\nexit 3\n");
    let (mut configured, mut warnings) = Config::parse(&format!(
        "[connections.active]\nkind='ssh'\nhost='fixture'\nprogram={active:?}\n\
         [connections.failing]\nkind='ssh'\nhost='fixture'\nprogram={failing:?}\n"
    ));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);
    // 常驻的假 ssh：收到输出后进入“活动”，状态页第一行写清阶段与时长。
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    wait(&mut app, |a| a.profile_phase(0) == Some(remote::Phase::Active));
    let rows = app.status_rows();
    assert!(rows[0].starts_with("SSH 活动 · "), "{}", rows[0]);
    assert!(rows[0].contains("连接 "), "活动会话要写出连接耗时：{}", rows[0]);
    assert_eq!(app.panes[app.loaded].remote.as_ref().unwrap().phase(), remote::Phase::Active);
    assert!(app.panes[app.loaded].remote.as_ref().unwrap().connect_time().is_some());
    if let Ok(path) = std::env::var("CONGMINAL_SSH_PHASE_PREVIEW_PATH") {
        force_draw(&mut app);
        let mut bytes = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for pixel in &app.frame.pixels {
            bytes.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(path, bytes).unwrap();
    }
    // 退出码非零的假 ssh：结束后面板写“失败”并提示去连接页重连。
    app.add_with_profile(None, Some(1));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    wait(&mut app, |a| a.panes[a.loaded].ended);
    let rows = app.status_rows();
    // 认不出特征时写“连接失败”，不推断认证细节；退出码照实写。
    assert!(rows[0].starts_with("SSH 失败 · 连接失败 · 退出码 3"), "{}", rows[0]);
    assert!(rows[0].contains("连接页可重连"), "{}", rows[0]);
    assert_eq!(app.profile_phase(1), Some(remote::Phase::Failed));
}

#[cfg(unix)]
#[test]
fn connection_page_says_why_nothing_works_when_ssh_is_missing() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    app.tick();
    // 默认配置下 ssh 在本机 PATH 上，不显示降级提示。
    assert!(!app.ssh_program_missing());
    // 指向不存在的程序：连接页自己说明缺什么、去哪里改。
    app.driver.config.ssh.program = PathBuf::from("/congminal-nonexistent-ssh");
    assert!(app.ssh_program_missing());
    // 状态页同一件事也点名到具体功能。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    let rows = app.status_rows();
    let tool_row = rows.iter().find(|row| row.starts_with("外部程序")).expect("状态页应有外部程序行");
    assert!(tool_row.contains("缺 congminal"), "{tool_row}");
    // 导出一帧供人工核对提示行的位置与宽度。
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_SSH_MISSING_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 改回可用程序后提示消失（探测结果按程序清单缓存，换清单会重新探测）。
    app.driver.config.ssh.program = PathBuf::from("ssh");
    assert!(!app.ssh_program_missing());
}

#[test]
fn ssh_aliases_from_the_system_config_start_connections_from_the_connection_page() {
    let dir = layout::TestDir::new();
    let fake = fake_ssh(&dir.0, "fake-ssh-alias", "printf 'REMOTE_READY'\nexec /bin/cat\n");
    let ssh_config = dir.0.join("ssh-config");
    std::fs::write(&ssh_config, "Host web-1\n  HostName 10.0.0.9\nHost *.internal\n").unwrap();
    let (mut configured, mut warnings) =
        Config::parse(&format!("[ssh]\nprogram = {fake:?}\nconfig-file = {ssh_config:?}\n"));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.ssh = configured.ssh;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);
    // 别名区接在配置档后面：没有配置档时从第 2 行开始，标题下面才是可点的别名。
    let h = app.driver.renderer.panel_cell().1;
    let start = app.connection_alias_start(h);
    assert_eq!(start, 2, "没有配置档时别名标题就在按钮行下面");
    let rect = app.left_rect;
    let (x, y) = ((rect.x + 4) as f64, (rect.y + (start + 1) * h + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    wait(&mut app, |a| a.panes.len() == 2);
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    // 新建的窗格按别名连：host 就是别名，其余交给 ssh 自己解析。
    let (profiles, index) = app.panes[app.loaded].profile.clone().unwrap();
    match &profiles.get(index).unwrap().connection {
        config::profiles::Connection::Ssh(ssh) => assert_eq!(ssh.host, "web-1"),
        other => panic!("别名应当建成 SSH 连接：{other:?}"),
    }
    assert_eq!(app.driver.config.connections.len(), 0, "临时配置档不写回配置列表");
    wait(&mut app, |a| a.profile_phase(0).is_none());
}

#[cfg(unix)]
#[test]
fn late_alias_results_are_dropped_when_the_alias_disappears() {
    let dir = layout::TestDir::new();
    let fake = fake_ssh(&dir.0, "fake-ssh-alias-gone", "printf 'REMOTE_READY'\nexec /bin/cat\n");
    let ssh_config = dir.0.join("ssh-config");
    std::fs::write(&ssh_config, "Host gone-1\n  HostName 10.0.0.10\n").unwrap();
    let (mut configured, mut warnings) =
        Config::parse(&format!("[ssh]\nprogram = {fake:?}\nconfig-file = {ssh_config:?}\n"));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.ssh = configured.ssh;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);
    let h = app.driver.renderer.panel_cell().1;
    let start = app.connection_alias_start(h);
    let rect = app.left_rect;
    let (x, y) = ((rect.x + 4) as f64, (rect.y + (start + 1) * h + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    // 配置重载后别名没了：这次连接的结果不能再落地，也不能悄悄换成别的配置档。
    app.driver.config.ssh.aliases.clear();
    wait(&mut app, |a| a.status.as_deref() == Some("连接来源已变化，未应用迟到的 SSH 结果"));
    assert_eq!(app.panes.len(), 1);
}

#[cfg(unix)]
#[test]
fn authentication_overlay_marks_the_pane_as_authenticating_before_it_connects() {
    use crate::ssh::auth::{Backend, Kind};
    let dir = layout::TestDir::new();
    // 静默的假 ssh：只等、不输出，这样“还没连上”的阶段可以稳定观察。
    let silent = fake_ssh(&dir.0, "fake-ssh-silent", "sleep 30\n");
    let (mut configured, mut warnings) =
        Config::parse(&format!("[connections.quiet]\nkind='ssh'\nhost='fixture'\nprogram={silent:?}\n"));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    wait(&mut app, |a| a.profile_phase(0) == Some(remote::Phase::Starting));
    // 打开前台认证覆盖层：该窗格报“认证中”，状态页写等待时长而不是猜出来的阶段。
    let (owner, identity) = app.prepare_authentication().unwrap();
    let (mut backend, front) =
        Backend::with_identity(owner, &crate::resources::current(), Arc::new(|| {}), identity).unwrap();
    let _ticket =
        backend.begin(Kind::Secret, b"Complete fixture challenge", &crate::tasks::Cancellation::default()).unwrap();
    app.open_authentication(front).unwrap();
    wait(&mut app, |a| a.profile_phase(0) == Some(remote::Phase::Authenticating));
    let rows = app.status_rows();
    assert!(rows[0].starts_with("SSH 认证中 · 已等待 "), "{}", rows[0]);
    // 取消认证后回到“启动中”：没有输出就不能自称活动。
    app.dismiss_authentication();
    wait(&mut app, |a| a.profile_phase(0) == Some(remote::Phase::Starting));
}

#[cfg(unix)]
#[test]
fn ssh_connection_events_reach_the_notification_center_and_jump_to_the_connection_page() {
    let dir = layout::TestDir::new();
    // 认证被拒：ssh 自己打印的固定特征决定通知措辞。
    let denied =
        fake_ssh(&dir.0, "fake-ssh-denied", "printf 'dev@fixture: Permission denied (publickey).\\n'\nexit 255\n");
    // 正常退出：只写“连接已断开”，不推断原因。
    let closed = fake_ssh(&dir.0, "fake-ssh-closed", "printf 'REMOTE_READY'\nexit 0\n");
    // 配置档按名称排序后进入列表，所以用前缀固定顺序：0 = 认证被拒，1 = 正常退出。
    let (mut configured, mut warnings) = Config::parse(&format!(
        "[connections.a-denied]\nkind='ssh'\nhost='fixture'\nprogram={denied:?}\n\
         [connections.b-closed]\nkind='ssh'\nhost='other'\nprogram={closed:?}\n"
    ));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    force_draw(&mut app);

    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some() && a.panes[a.loaded].ended);
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "SSH · 认证失败"), "{texts:?}");
    assert_eq!(app.profile_phase(0), Some(remote::Phase::Failed));
    // 同一条原因也写进状态页，不用去通知里找。
    let rows = app.status_rows();
    assert!(rows[0].starts_with("SSH 失败 · 认证失败 · 退出码 255"), "{}", rows[0]);

    // 第二个连接要等它真的建出窗格：上一个窗格已经结束，不能拿“已结束”当新窗格就绪。
    app.add_with_profile(None, Some(1));
    wait(&mut app, |a| a.panes.len() == 3);
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some() && a.panes[a.loaded].ended);
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "SSH · 连接已断开"), "{texts:?}");

    // 状态页里的 SSH 通知行点击后跳到连接页，方便直接重连。
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    app.tick();
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let (x, y) = ((r.x + 2) as f64, (r.y + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.right_page, RightPage::Status);
    force_draw(&mut app);
    let row = app
        .notice_rows
        .iter()
        .find(|(_, source)| *source == crate::notifications::Source::Ssh)
        .map(|(row, _)| *row)
        .expect("状态页应有 SSH 通知行");
    app.left_page = LeftPage::Files;
    let (x, y) = ((r.x + 4) as f64, (r.y + row * h + h / 2) as f64);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.left_page, LeftPage::Connections);
}

/// 假 ssh 同时充当终端与 Git 通道：`-G` 探测成功、终端模式报告远端目录后常驻、
/// Git 模式（`-- host git …`）在本机执行，用来端到端验证远程只读 Git。
#[cfg(unix)]
fn fake_ssh_with_directory(dir: &std::path::Path, name: &str, remote: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"-G\" ]; then exit 0; fi\n\
         while [ $# -gt 0 ] && [ \"$1\" != \"--\" ]; do shift; done\n\
         shift\n\
         shift\n\
         case \"$1\" in \"exec env \"*) exec /bin/sh -c \"$*\";; esac\n\
         if [ \"$1\" = \"cat\" ]; then\n\
         cat <<'STAT'\n\
         cpu  120 30 60 800 10 0 5 0 0 0\n\
         cpu0 60 15 30 400 5 0 2 0 0 0\n\
         cpu1 60 15 30 400 5 0 3 0 0 0\n\
         MemTotal:        8000000 kB\n\
         MemAvailable:    3000000 kB\n\
         STAT\n\
         exit 0\n\
         fi\n\
         if [ \"$1\" = \"df\" ]; then\n\
         cat <<'DF'\n\
         Filesystem 1024-blocks Used Available Capacity Mounted on\n\
         /dev/root 10000000 4000000 6000000 40% /\n\
         DF\n\
         exit 0\n\
         fi\n\
         printf '\\033]7;file://fixture{0}\\007REMOTE_READY'\n\
         exec /bin/cat\n",
        remote.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn remote_panes_read_git_through_ssh_and_stay_read_only() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let tool = fake_ssh_with_directory(&dir.0, "fake-ssh-git", &repo);
    let (mut configured, mut warnings) =
        Config::parse(&format!("[connections.remote]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n"));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.width = 1200;
    app.height = 700;
    // 先打开右栏 Git 页让工作区完成布局，再连远端窗格。
    app.action(Action::ShowGitPanel);
    assert!(app.right && app.right_page == RightPage::Git);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    // 远端 shell 用 OSC 7 报告目录后，右栏 Git 页经 ssh 读远端仓库。
    let expected_root = repo.canonicalize().unwrap();
    wait(&mut app, |a| {
        a.git.remote.is_some() && a.git.snapshot.as_ref().is_some_and(|snapshot| snapshot.root == expected_root)
    });
    let root = app.git.snapshot.as_ref().expect("远端快照").root.clone();
    assert_eq!(root, repo.canonicalize().unwrap());
    assert_eq!(app.git.snapshot.as_ref().unwrap().counts.unstaged, 1);
    assert!(app.git.remote.is_some(), "面板应记住远端通道");
    let view = app.git.view(12, 0);
    assert!(view.headline[1].starts_with("远程 · "), "{:?}", view.headline);
    // 只读：按钮只有刷新与差异，暂存被拒并说明原因。
    assert_eq!(view.buttons, vec!["刷新", "差异"]);
    assert!(app.git.toggle_stage(app.driver.notify.clone()));
    assert_eq!(app.git.write_note.as_deref(), Some("远程仓库暂只支持只读查看"));
    // 关闭右栏后远端通道与快照一起释放。
    app.action(Action::ToggleRightSidebar);
    assert!(!app.right);
    assert!(app.tick());
    assert!(app.git.remote.is_none());
    assert!(app.git.snapshot.is_none());
}

#[cfg(unix)]
#[test]
fn remote_panes_sample_the_remote_host_through_ssh() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let tool = fake_ssh_with_directory(&dir.0, "fake-ssh-monitor", &repo);
    let (mut configured, mut warnings) =
        Config::parse(&format!("[connections.remote]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n"));
    configured.admit_connections(&mut warnings);
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowMonitorPanel);
    assert!(app.right && app.right_page == RightPage::Monitor);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    // 远端读数走 ssh 读 /proc 与 df：首屏标题标明远程主机，数值来自夹具。
    wait(&mut app, |a| a.monitor.samples() > 0 || a.monitor.error.is_some());
    assert_eq!(app.monitor.error, None);
    assert!(app.monitor.target.is_some(), "面板应记住远端目标");
    assert_eq!(app.monitor.interval(), monitor::REMOTE_MIN_INTERVAL);
    let view = app.monitor.view(28);
    // 夹具配置档没写 user，标签就是主机名；同一行追加远端往返耗时。
    assert!(view.headline[0].starts_with("远程 fixture · 往返 "), "{:?}", view.headline);
    assert!(view.headline[0].ends_with(" ms"), "{:?}", view.headline);
    assert!(view.headline.iter().any(|line| line.contains("7.6 GiB")), "{:?}", view.headline);
    // 远端节奏写进状态行，不沿用配置里的 1 秒。
    assert!(view.headline.iter().any(|line| line.contains("每 2 秒")), "{:?}", view.headline);
    // 关闭右栏：取消在途采样、释放历史，但远端目标保留到下次打开。
    app.action(Action::ToggleRightSidebar);
    assert!(app.tick());
    assert_eq!(app.monitor.samples(), 0);
}

#[cfg(unix)]
#[test]
fn failed_reconnect_keeps_the_running_session_and_reports_why() {
    let dir = layout::TestDir::new();
    let tool = fake_ssh(&dir.0, "fake-ssh-vanish", "printf 'REMOTE_READY'\nexec /bin/cat\n");
    let (mut configured, mut warnings) =
        Config::parse(&format!("[connections.vanish]\nkind='ssh'\nhost='fixture'\nprogram={tool:?}\n"));
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut app = workspace();
    app.driver.config.connections = configured.connections;
    app.action(Action::ToggleLeftSidebar);
    app.add_with_profile(None, Some(0));
    wait(&mut app, |a| a.panes[a.loaded].remote.is_some());
    wait(&mut app, |a| a.profile_phase(0) == Some(remote::Phase::Active));
    let id = app.selected;
    // 程序在连接后消失：重连的准备阶段就会失败，旧会话必须继续可用。
    std::fs::remove_file(&tool).unwrap();
    app.reconnect_remote();
    wait(&mut app, |a| a.panes[a.loaded].remote.as_ref().is_some_and(|r| r.retry_error().is_some()));
    assert_eq!(app.selected, id, "重连失败不应替换会话");
    assert_eq!(app.profile_phase(0), Some(remote::Phase::Active));
    let rows = app.status_rows();
    assert!(rows[0].starts_with("SSH 活动 · "), "{}", rows[0]);
    assert_eq!(rows[1], "重连失败 · 找不到 SSH 程序，请检查程序路径");
    // 重连失败同样进通知中心，带主机维度以便事后排查。
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "SSH · 重连失败"), "{texts:?}");
    // 旧会话仍能收发。
    app.event(Event::Text("STILL_ALIVE\n".into()));
    wait(&mut app, |a| text(a, id).contains("STILL_ALIVE"));
}

#[test]
fn connection_profiles_launch_local_tabs_and_keep_old_settings_across_reload() {
    let mut app = workspace();
    let (mut configured, mut warnings) = Config::parse(
        r#"
[connections.local]
kind="local"
name="独立配置"
group="测试"
program="/bin/sh"
args=["-c","printf PROFILE_READY; exec /bin/cat"]
working-directory="/tmp"
[connections.remote]
kind="ssh"
host="example.invalid"
program="/definitely/missing/congminal-ssh"
[connections.missing]
kind="local"
program="/definitely/missing/congminal-shell"
"#,
    );
    configured.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    app.driver.config.connections = configured.connections;
    app.width = 1200;
    app.height = 700;
    app.action(Action::ToggleLeftSidebar);
    let r = app.left_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, row: usize| {
        app.event(Event::MouseDown {
            button: MouseButton::Left,
            x: (r.x + r.w / 2) as f64,
            y: (r.y + row * h + h / 2) as f64,
            mods: Mods::default(),
        });
    };
    click(&mut app, 0);
    assert_eq!(app.left_page, LeftPage::Connections);
    let before = app.driver.session.term.text_stamp();
    click(&mut app, 3);
    wait(&mut app, |a| !a.ssh.pending());
    assert_eq!(app.panes.len(), 1);
    assert_eq!(app.driver.session.term.text_stamp(), before);
    assert!(app.status.as_ref().is_some_and(|v| v.contains("SSH")));
    click(&mut app, 4);
    assert_eq!(app.panes.len(), 1);
    click(&mut app, 2);
    assert_eq!(app.panes.len(), 2);
    wait(&mut app, |a| text(a, 2).contains("PROFILE_READY"));
    assert!(!text(&app, 1).contains("PROFILE_READY"));
    let (profiles, index) = app.panes[app.loaded].profile.as_ref().unwrap();
    assert_eq!(profiles[*index].name, "独立配置");
    app.status = None;
    force_draw(&mut app);
    if let Ok(path) = std::env::var("CONGMINAL_PROFILES_PREVIEW_PATH") {
        let mut bytes = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for pixel in &app.frame.pixels {
            bytes.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]);
        }
        std::fs::write(path, bytes).unwrap();
    }
    app.driver.config.connections = Default::default();
    assert_eq!(app.panes[app.loaded].profile.as_ref().unwrap().0[0].name, "独立配置");
    app.left_page = LeftPage::Files;
    wait(&mut app, |a| a.local_files.listing.is_some());
    assert_eq!(app.local_files.listing.as_ref().unwrap().path, Path::new("/tmp"));
}
#[test]
fn connection_profile_scroll_reaches_last_entry_in_a_short_sidebar() {
    let mut app = workspace();
    let definitions =
        (0..15).map(|i| format!("[connections.p{i}]\nkind='ssh'\nhost='example.invalid'\n")).collect::<String>()
            + "[connections.last]\nkind='local'\nprogram='/bin/sh'\nargs=['-c','printf LAST_PROFILE; exec /bin/cat']\n";
    let (mut config, mut warnings) = Config::parse(&definitions);
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    app.driver.config.connections = config.connections;
    app.driver.config.shell.working_directory = Some(PathBuf::from("/not-the-local-profile-directory"));
    app.width = 1200;
    app.height = 200;
    app.action(Action::ToggleLeftSidebar);
    app.left_page = LeftPage::Connections;
    let r = app.left_rect;
    let h = app.driver.renderer.panel_cell().1;
    let before = app.driver.session.term.text_stamp();
    app.event(Event::Scroll {
        delta: ScrollDelta::Lines(-100.0),
        x: (r.x + 10) as f64,
        y: (r.y + h) as f64,
        mods: Mods::default(),
    });
    force_draw(&mut app);
    assert!(app.profiles_offset > 0);
    assert_eq!(app.driver.session.term.text_stamp(), before);
    let row = (r.h / h).saturating_sub(1);
    app.event(Event::MouseDown {
        button: MouseButton::Left,
        x: (r.x + 10) as f64,
        y: (r.y + row * h + h / 2) as f64,
        mods: Mods::default(),
    });
    assert_eq!(app.panes.len(), 2);
    wait(&mut app, |a| text(a, 2).contains("LAST_PROFILE"));
    app.left_page = LeftPage::Files;
    wait(&mut app, |a| a.local_files.listing.is_some());
    assert_eq!(app.local_files.listing.as_ref().unwrap().path, PathBuf::from(std::env::var_os("HOME").unwrap()));
}
#[test]
fn local_files_sidebar_navigates_without_terminal_input_and_releases_when_hidden() {
    let dir = layout::TestDir::new();
    std::fs::create_dir(dir.0.join("folder")).unwrap();
    std::fs::write(dir.0.join("readme.txt"), b"not loaded by the browser").unwrap();
    std::fs::write(dir.0.join(".hidden"), b"").unwrap();
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(dir.0.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ToggleLeftSidebar);
    assert_eq!(app.local_files.owner, 0);
    assert_eq!(app.local_files.bytes(), 0);
    let r = app.left_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        app.event(Event::MouseDown {
            button: MouseButton::Left,
            x: x as f64,
            y: (r.y + row * h + h / 2) as f64,
            mods: Mods::default(),
        });
    };
    click(&mut app, r.x + 3 * r.w / 4, 0);
    wait(&mut app, |a| a.local_files.listing.is_some());
    assert_eq!(app.left_page, LeftPage::Files);
    assert_eq!(app.local_files.listing.as_ref().unwrap().entries.len(), 2);
    let before = app.driver.session.term.text_stamp();
    click(&mut app, r.x + 10, 5);
    assert_eq!(app.local_files.selected, Some(1));
    assert_eq!(app.driver.session.term.text_stamp(), before);
    click(&mut app, r.x + 10, 4);
    wait(&mut app, |a| a.local_files.listing.as_ref().is_some_and(|l| l.path.ends_with("folder")));
    click(&mut app, r.x + r.w / 6, 1);
    wait(&mut app, |a| a.local_files.listing.as_ref().is_some_and(|l| l.path == dir.0));
    click(&mut app, r.x + 5 * r.w / 6, 1);
    wait(&mut app, |a| a.local_files.hidden && a.local_files.listing.as_ref().is_some_and(|l| l.entries.len() == 3));
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_FILES_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    assert!(app.local_files.bytes() > 0);
    app.action(Action::ToggleLeftSidebar);
    app.tick();
    assert_eq!(app.local_files.owner, 0);
    assert_eq!(app.local_files.bytes(), 0);
    app.action(Action::ToggleLeftSidebar);
    wait(&mut app, |a| a.local_files.listing.is_some());
    app.add(None);
    let selected = app.selected;
    wait(&mut app, |a| a.local_files.listing.as_ref().is_some_and(|l| l.owner == selected));
    app.event(Event::Resize { width: 100, height: 80 });
    app.layout_due = Some(Instant::now());
    app.tick();
    assert!(!app.left_rect.visible());
    assert_eq!(app.local_files.owner, 0);
}

#[test]
fn connection_manager_filters_group_edits_quoted_id_and_rejects_stale_profile() {
    let dir = layout::TestDir::new();
    let path = dir.0.join("connections.toml");
    let source = "[connections.'a.dev']\nkind='ssh'\nhost='fixture'\ngroup='测试' # keep\n";
    std::fs::write(&path, source).unwrap();
    let mut app = workspace();
    app.driver.config_path = Some(path.clone());
    app.driver.config.connections = Config::parse(source).0.connections;
    let old = app.driver.config.connections.clone();
    app.action(Action::Connections);
    app.event(Event::Text("测试".into()));
    key(&mut app, Key::Enter);
    app.event(Event::Text("分组".into()));
    key(&mut app, Key::Enter);
    app.event(Event::Text("开发".into()));
    key(&mut app, Key::Enter);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("group=\"开发\" # keep"), "{saved}");
    assert!(app.tick());
    app.connection_action(crate::workspace::connections::Operation::Manage(old, 0));
    assert!(app.picker.is_none());
    assert!(!app.ssh.pending());
}
