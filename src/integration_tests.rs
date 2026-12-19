#[test]
fn configuration_monitor_admission_and_cancel_follow_creator_budget() {
    let pool = crate::resources::Budget::new(8 * 1024 * 1024, 0);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let called = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed = called.clone();
    let cancel = crate::tasks::Cancellation::default();
    cancel.cancel();
    super::watch_config_with(
        "unused".into(),
        cancel,
        || {},
        move |_| {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            None
        },
    )
    .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while pool.snapshot().managed_workers != 0 {
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    }
    assert!(!observed.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(pool.snapshot().used, 0);
    let small = crate::resources::Budget::new(1024, 0);
    let _scope = crate::resources::Scope::enter(small.clone());
    assert!(super::watch_config("unused".into(), crate::tasks::Cancellation::default(), || {}).is_err());
    assert_eq!((small.snapshot().used, small.snapshot().managed_workers), (0, 0));
}

use super::*;

#[test]
fn reloading_config_refreshes_color_query_answers() {
    // 配置重载后，新颜色要立刻生效，不能等下次新建窗格。
    let mut config = Config::default();
    config.colors.background = 0x00_11_22_33;
    let mut term = Terminal::new(20, 4);
    apply_runtime_settings(&config, &mut term);
    vt::Parser::new().advance(&mut term, b"\x1b]11;?\x07");
    assert_eq!(term.take_response(), b"\x1b]11;rgb:1111/2222/3333\x1b\\");
    config.colors.background = 0x00_aa_bb_cc;
    apply_runtime_settings(&config, &mut term);
    vt::Parser::new().advance(&mut term, b"\x1b]11;?\x07");
    assert_eq!(term.take_response(), b"\x1b]11;rgb:aaaa/bbbb/cccc\x1b\\");
}

#[test]
fn grid_preflight_denial_keeps_the_previous_canvas_and_terminal_dimensions() {
    let pool = resources::Budget::new(128 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = resources::Scope::enter(pool.clone());
    let mut app = app("");
    let before = (
        app.framebuffer.width,
        app.framebuffer.height,
        app.session.term.cols(),
        app.session.term.rows(),
        app.session.term.text_stamp(),
    );
    let pixels = app.framebuffer.pixels.to_vec();
    let _hold = pool.lease(resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used).unwrap();
    assert!(!app.resize(before.0 as u32 + 64, before.1 as u32 + 64));
    assert!(
        app.event(Event::Resize { width: before.0 as u32 + 64, height: before.1 as u32 + 64 }),
        "准入失败不能被平台解释成退出窗口"
    );
    assert_eq!(
        (
            app.framebuffer.width,
            app.framebuffer.height,
            app.session.term.cols(),
            app.session.term.rows(),
            app.session.term.text_stamp()
        ),
        before
    );
    assert_eq!(app.framebuffer.pixels, pixels);
}

#[test]
fn ime_rectangle_remains_inside_shrunken_canvas_while_old_grid_is_pending() {
    let mut app = app("");
    vt::Parser::new().advance(&mut app.session.term, &vec![b'x'; 500_000]);
    let old = (app.session.term.cols(), app.session.term.rows());
    let (w, h) = (app.framebuffer.width as u32 / 2, app.framebuffer.height as u32 / 2);
    assert!(app.event(Event::Resize { width: w, height: h }));
    assert!(app.session.resize_pending());
    assert_eq!((app.session.term.cols(), app.session.term.rows()), old);
    app.event(Event::Preedit("中文".into()));
    let (x, y, width, height) = app.ime_cursor_area();
    assert!(x + width <= w && y + height <= h);
    assert!(app.draw().is_some());
    wait_until(&mut app, |a| !a.session.resize_pending());
}

pub(super) fn app(text: &str) -> Congminal {
    let (mut config, warnings) = Config::parse(text);
    assert!(warnings.is_empty(), "{warnings:?}");
    config.shell.program = Some("/bin/sh".into());
    config.shell.args = vec!["-c".into(), "stty -echo -icanon -isig; printf READY; cat".into()];
    let renderer = Renderer::new(&config, 1.0);
    let (width, height) = renderer.pixel_size(80, 24);
    let notify: Notify = Arc::new(|| {});
    let session = Session::spawn(&config, notify.clone()).unwrap();
    let mut app = Congminal::new(config, None, renderer, 1.0, session, Arc::new(AtomicBool::new(false)), notify);
    app.resize(width, height);
    wait_until(&mut app, |app| screen(app).contains("READY"));
    app
}

fn screen(app: &Congminal) -> String {
    (0..app.session.term.rows())
        .flat_map(|row| app.session.term.visible_row(row).cells.iter())
        .filter(|cell| !cell.flags.contains(term::Flags::WIDE_SPACER))
        .map(|cell| cell.c)
        .collect()
}

fn wait_until(app: &mut Congminal, condition: impl Fn(&Congminal) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition(app) {
        assert!(app.tick(), "测试会话意外退出");
        assert!(Instant::now() < deadline, "等待超时");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn occluded_pty_still_parses_and_has_no_blink_or_draw_deadline() {
    let mut app = app("[appearance]\ncursor-blink=true\n");
    app.draw();
    let focused = app.focus.active;
    assert!(app.event(Event::Occluded(true)));
    app.session.write(b"hidden-output\x1b[3J").unwrap();
    wait_until(&mut app, |app| screen(app).contains("hidden-output"));
    assert!(app.tick());
    assert!(!app.needs_redraw());
    assert!(app.deadline().is_none());
    assert_eq!(app.focus.active, focused);
    assert!(!app.session.term.memory_released);
    assert!(app.event(Event::Occluded(false)));
    app.last_draw = Instant::now() - FRAME_INTERVAL;
    assert!(app.needs_redraw());
    assert!(app.draw().is_some());
}

#[test]
fn copy_pressure_clears_pending_request_but_keeps_already_loaned_payload_paid() {
    let pool = resources::Budget::new(256 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = resources::Scope::enter(pool.clone());
    let mut app = app("");
    app.search.open(&app.session.term);
    app.search.insert("borrowed", &app.session.term);
    app.copy();
    let Some(ClipboardRequest::Copy(loaned)) = app.take_clipboard_request() else { panic!("missing copy") };
    assert_eq!(loaned.as_str(), "borrowed");
    app.copy();
    assert!(app.clipboard_request.is_some());
    app.search.insert(" more", &app.session.term);
    let hold = pool.lease(resources::Kind::Queue, pool.snapshot().limit - pool.snapshot().used).unwrap();
    app.copy();
    assert!(app.clipboard_request.is_none());
    assert!(screen(&app).contains("复制资源额度不足"));
    assert_eq!(loaned.as_str(), "borrowed");
    assert_eq!(pool.snapshot().kinds[resources::Kind::Clipboard as usize], loaned.capacity());
    drop((hold, app));
    assert_eq!(pool.snapshot().kinds[resources::Kind::Clipboard as usize], loaned.capacity());
    drop(loaned);
    assert_eq!(pool.snapshot().kinds[resources::Kind::Clipboard as usize], 0);
}
#[test]
fn copy_epoch_exhaustion_cancels_requests_without_reusing_an_old_identity() {
    let mut app = app("");
    app.search.open(&app.session.term);
    app.search.insert("last", &app.session.term);
    app.copy_epoch = u64::MAX - 1;
    app.copy();
    let Some(ClipboardRequest::Copy(last)) = app.take_clipboard_request() else { panic!("missing last copy") };
    assert_eq!(last.epoch(), u64::MAX);
    app.copy();
    assert!(app.copy_exhausted && app.clipboard_request.is_none());
    assert_eq!(app.copy_epoch, u64::MAX);
    assert!(screen(&app).contains("复制序号已耗尽"));
    app.queue_copy(Ok(last));
    assert!(app.take_clipboard_request().is_none());
}
#[test]
fn command_navigation_copy_notifications_and_focus_use_the_same_session() {
    let mut app = app("");
    app.write_to_pty("\x1b[2J\x1b[H\x1b]7;file://local/tmp/project\x07\x1b]133;A\x07$ \x1b]133;B\x07build\n\x1b]133;C\x07编译失败\n\x1b]133;D;7\x07".as_bytes());
    wait_until(&mut app, |a| a.session.term.shell.command(1).is_some());
    let primary = if cfg!(target_os = "macos") {
        Mods { logo: true, ..Mods::default() }
    } else {
        Mods { ctrl: true, shift: true, ..Mods::default() }
    };
    app.event(Event::Key { key: Key::Up, mods: primary });
    assert_eq!(app.selected_command, Some(1));
    app.event(Event::Key { key: Key::F(8), mods: primary });
    wait_until(&mut app, |a| a.output_copy.is_none());
    let Some(ClipboardRequest::Copy(text)) = app.take_clipboard_request() else { panic!("no copy request") };
    assert_eq!(text.as_str(), "编译失败\n");
    app.event(Event::Key { key: Key::F(10), mods: primary });
    assert!(app.notifications.open);
    assert!(app.notifications.describe(false).contains("退出码 7"));
    let before = app.session.term.text_stamp();
    app.event(Event::Text("secret".into()));
    app.event(Event::Paste("secret".into()));
    app.event(Event::Preedit("secret".into()));
    app.event(Event::Key { key: Key::Enter, mods: Mods::default() });
    // 回车定位到这条通知对应的命令输出，并关掉浮层。
    assert!(!app.notifications.open);
    assert_eq!(app.selected_command, Some(1));
    assert!(app.session.selection.is_some());
    app.tick();
    assert_eq!(before, app.session.term.text_stamp());
    assert!(!app.notifications.describe(false).contains("project"));
    assert!(!app.notifications.describe(false).contains("编译"));
    assert!(app.system_notifier.is_none());
    app.draw();
    if let Some(path) = std::env::var_os("CONGMINAL_M3_PREVIEW_PATH") {
        let frame = &app.framebuffer;
        let mut ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
        for &pixel in &frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    app.event(Event::Key { key: Key::Escape, mods: Mods::default() });
    assert!(!app.notifications.open);
    app.event(Event::Key { key: Key::F(11), mods: primary });
    assert!(app.config.notifications.muted);
    app.event(Event::Key { key: Key::Escape, mods: Mods::default() });
    app.session.resize(40, 20).unwrap();
    app.tick();
    assert!(app.selected_command.is_none() && app.session.selection.is_none());
}

#[test]
fn hidden_context_and_clear_notifications_follow_the_configuration() {
    let mut app = app("[notifications]\nhide-context = true\n[keybindings]\nF5 = 'clear-notifications'\n");
    assert!(app.config.notifications.hide_context);
    app.write_to_pty(
        "\x1b[2J\x1b[H\x1b]7;file://secret-host/very/private\x07\x1b]133;A\x07$ \x1b]133;B\x07build\n\x1b]133;C\x07ok\n\x1b]133;D;7\x07".as_bytes(),
    );
    wait_until(&mut app, |a| a.session.term.shell.command(1).is_some());
    // `Primary+F9`：macOS 只有 Cmd，其他平台是 Ctrl+Shift；多带 Shift 在 macOS 上不匹配。
    app.event(Event::Key {
        key: Key::F(9),
        mods: if cfg!(target_os = "macos") {
            Mods { logo: true, ..Mods::default() }
        } else {
            Mods { ctrl: true, shift: true, ..Mods::default() }
        },
    });
    assert!(app.command_view);
    let status = app.shell_status();
    assert!(status.contains("目录已隐藏"), "{status}");
    assert!(!status.contains("secret-host") && !status.contains("private"), "{status}");
    // 关掉选项后目录重新可见，便于对照。
    app.config.notifications.hide_context = false;
    let shown = app.shell_status();
    assert!(shown.contains("secret-host:/very/private"), "{shown}");
    // 命令失败的通知已在记录里，F5 按名字绑定到清空动作。
    assert!(!app.notifications.is_empty());
    assert!(app.notifications.describe(false).contains("退出码 7"));
    app.event(Event::Key { key: Key::F(5), mods: Mods::default() });
    assert!(app.notifications.is_empty());
}

#[test]
fn notices_from_a_muted_host_are_dropped() {
    let mut app = app("[notifications]\nmute-hosts = [\"secret-host\"]\n");
    assert_eq!(app.config.notifications.mute_hosts, vec!["secret-host".to_string()]);
    app.write_to_pty(
        "\x1b[2J\x1b[H\x1b]7;file://secret-host/very/private\x07\x1b]133;A\x07$ \x1b]133;B\x07build\n\x1b]133;C\x07ok\n\x1b]133;D;7\x07".as_bytes(),
    );
    wait_until(&mut app, |a| a.session.term.shell.command(1).is_some());
    // 同一台主机：命令失败的通知被主机规则拦掉。
    assert!(app.notifications.is_empty());
    // 换一台主机后同一条事件照常产生通知。
    app.write_to_pty(
        "\x1b]7;file://other-host/tmp\x07\x1b]133;A\x07$ \x1b]133;B\x07build\n\x1b]133;C\x07ok\n\x1b]133;D;3\x07"
            .as_bytes(),
    );
    wait_until(&mut app, |a| a.session.term.shell.command(2).is_some());
    assert!(!app.notifications.is_empty());
}

#[test]
fn search_ime_copy_and_link_gestures_do_not_leak_keys_or_open_on_output() {
    let mut app = app("[keybindings]\nF6={action='send-text',text='Z'}\n");
    let mut parser = vt::Parser::new();
    parser.advance(
        &mut app.session.term,
        "\x1b[2J\x1b[H中文 example 中文\r\n\x1b]8;;https://example.com/real\x07label\x1b]8;;\x07".as_bytes(),
    );
    let primary = if cfg!(target_os = "macos") {
        Mods { logo: true, ..Mods::default() }
    } else {
        Mods { ctrl: true, shift: true, ..Mods::default() }
    };
    app.event(Event::Key { key: Key::Char('f'), mods: primary });
    assert!(app.search.active);
    app.event(Event::Preedit("界".repeat(100_000)));
    assert!(app.search.preedit_capacity() <= search::QUERY_LIMIT);
    app.event(Event::Preedit("中".into()));
    assert!(app.search.query().is_empty());
    app.event(Event::Text("中文".into()));
    wait_until(&mut app, |app| !app.search.pending());
    assert_eq!(app.search.matches().count(), 2);
    app.draw();
    if let Some(path) = std::env::var_os("CONGMINAL_PREVIEW_PATH") {
        let frame = &app.framebuffer;
        let mut ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
        for &pixel in &frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    let search_rect = app.ime_cursor_area();
    assert!(search_rect.1 > app.renderer.cursor_rect(&app.session.term).1);
    app.event(Event::Key { key: Key::Char('c'), mods: primary });
    assert!(matches!(app.take_clipboard_request(), Some(ClipboardRequest::Copy(s)) if s.as_str()=="中文"));
    app.event(Event::Key { key: Key::F(6), mods: Mods::default() });
    assert_eq!(app.search.query(), "中文Z");
    assert!(!screen(&app).contains('Z'));
    // 数字小键盘敲出的数字同样进搜索框，而不是送给终端。
    app.event(Event::Key { key: Key::Keypad(crate::input::Keypad::Digit(7)), mods: Mods::default() });
    assert_eq!(app.search.query(), "中文Z7");
    assert!(!screen(&app).contains('7'));
    app.event(Event::Key { key: Key::Escape, mods: Mods::default() });
    app.tick();
    app.draw();
    assert!(!app.search.active);
    parser.advance(&mut app.session.term, b"\x1b[2;1H");
    assert!(app.link_point(0.0, 0.0).is_none());
    let rect = app.renderer.cursor_rect(&app.session.term);
    let (x, y) = (rect.0 as f64 + 2.0, rect.1 as f64 + 2.0);
    app.event(Event::MouseMove { x, y, mods: Mods::default() });
    assert!(app.hover.is_some());
    assert!(app.opener.is_none());
    let copy = Mods { shift: true, ..primary };
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: copy });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: copy });
    assert!(
        matches!(app.take_clipboard_request(),Some(ClipboardRequest::Copy(s)) if s.as_str()=="https://example.com/real")
    );
    assert!(app.opener.is_none() && app.session.reported_button.is_none());
    parser.advance(&mut app.session.term, b"\x1b[?1000h\x1b[?1006h");
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.session.reported_button, Some(MouseButton::Left));
    app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.session.reported_button, None);
    assert!(app.opener.is_none());
    parser.advance(&mut app.session.term, b"\x1b[2;1Hxxxxx");
    app.open_hovered_link();
    assert!(app.opener.is_none());
}

#[test]
#[ignore = "手动 M3 命令/通知/复制/重排资源压力；CONGMINAL_STRESS_SECS 控制时长"]
fn stress_commands_and_notifications() {
    let seconds = std::env::var("CONGMINAL_STRESS_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut app = app("");
    app.session.term.set_scrollback_limit(1_000_000);
    let mut parser = vt::Parser::new();
    parser.advance(&mut app.session.term, format!("{}\r\n", "x".repeat(79)).repeat(50000).as_bytes());
    let started = Instant::now();
    let mut report = Instant::now();
    let mut cycles = 0;
    let mut max_tick = Duration::ZERO;
    while started.elapsed() < Duration::from_secs(seconds) {
        parser.advance(
            &mut app.session.term,
            "\x1b]133;A\x07$ \x1b]133;B\x07build\r\n\x1b]133;C\x07编译输出 cafe\u{301}\r\n\x1b]133;D;7\x07".as_bytes(),
        );
        app.selected_command = app.session.term.shell.navigate(None, false);
        if cycles % 32 == 0 {
            app.command_output(true);
        }
        let time = Instant::now();
        assert!(app.tick());
        max_tick = max_tick.max(time.elapsed());
        app.clipboard_request = None;
        app.notifications.open = cycles % 4 == 0;
        app.command_view = true;
        if cycles % 257 == 0 {
            let (cols, rows) = (if cycles % 514 == 0 { 79 } else { 80 }, 24);
            app.session.resize(cols, rows).unwrap();
        }
        app.dirty = true;
        app.draw();
        cycles += 1;
        if report.elapsed() >= Duration::from_secs(5) {
            eprintln!(
                "M3STRESS t={} cycles={cycles} history={} shell={} notifications={} max_tick_us={}",
                started.elapsed().as_secs(),
                app.session.term.history().used_bytes(),
                app.session.term.shell.resource_bytes(),
                app.notifications.resource_bytes(),
                max_tick.as_micros()
            );
            report = Instant::now();
        }
    }
    assert!(app.system_notifier.is_none());
    assert!(app.session.term.shell.resource_bytes() < 256 * 1024);
    assert!(app.notifications.resource_bytes() < 16 * 1024);
    assert!(app.session.term.history().used_bytes() <= 64 * 1024 * 1024);
    eprintln!("M3STRESS done cycles={cycles} max_tick_us={}", max_tick.as_micros());
}

#[test]
#[ignore = "手动连续搜索/取消/链接压力；CONGMINAL_STRESS_SECS 可调整时长"]
fn stress_search_and_links() {
    let seconds = std::env::var("CONGMINAL_STRESS_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut app = app("");
    app.session.term.set_scrollback_limit(1_000_000);
    let mut parser = vt::Parser::new();
    parser.advance(&mut app.session.term, format!("{}\r\n", "x".repeat(79)).repeat(50_000).as_bytes());
    let started = Instant::now();
    let mut cycles = 0;
    let mut report = Instant::now();
    let mut max_slice = Duration::ZERO;
    while started.elapsed() < Duration::from_secs(seconds) {
        parser.advance(
            &mut app.session.term,
            format!("\x1b]8;;https://{cycles}.example/path\x07link\x1b]8;;\x07 new x\r\n").as_bytes(),
        );
        app.search.replace_query(if cycles % 2 == 0 { "x" } else { "missing needle" }, &app.session.term);
        app.search.open(&app.session.term);
        for _ in 0..8 {
            let time = Instant::now();
            app.search.step(&app.session.term);
            max_slice = max_slice.max(time.elapsed());
            app.event(Event::Key { key: Key::Left, mods: Mods::default() });
        }
        if let Some((point, _)) = app.search.current() {
            app.session.term.reveal_line(point.line);
        }
        app.dirty = true;
        app.draw();
        app.search.close();
        app.session.term.prune_links();
        cycles += 1;
        if report.elapsed() >= Duration::from_secs(5) {
            eprintln!(
                "STRESS t={} cycles={cycles} history={} search={} links={} max_slice_us={}",
                started.elapsed().as_secs(),
                app.session.term.history().used_bytes(),
                app.search.resource_bytes(),
                app.session.term.link_bytes(),
                max_slice.as_micros()
            );
            report = Instant::now();
        }
    }
    assert!(app.session.term.history().used_bytes() <= 64 * 1024 * 1024);
    assert!(app.search.resource_bytes() < 4096 && app.session.term.link_bytes() < 2 * 1024 * 1024);
    assert!(app.opener.is_none());
    eprintln!("STRESS done cycles={cycles} max_slice_us={}", max_slice.as_micros());
}

#[test]
#[ignore = "手动性能基线：1000 个按键，计量处理至入队，不包含原生显示/PTY echo 延迟"]
fn bench_input_dispatch() {
    let mut app = app("");
    let mut samples = Vec::with_capacity(1000);
    for n in 0..1000 {
        let (key, mods) = match n % 3 {
            0 => (Key::Char('a'), Mods::default()),
            1 => (Key::Down, Mods::default()),
            _ => (Key::Char('c'), Mods { ctrl: true, shift: true, ..Mods::default() }),
        };
        let start = Instant::now();
        std::hint::black_box(app.event(Event::Key { key, mods }));
        samples.push(start.elapsed().as_nanos());
    }
    samples.sort_unstable();
    eprintln!("INPUT: p50={}ns p95={}ns p99={}ns n={}", samples[499], samples[949], samples[989], samples.len());
}

#[test]
fn theme_preview_shows_each_theme_before_committing() {
    let mut app = app("");
    let primary = if cfg!(target_os = "macos") {
        Mods { logo: true, ..Mods::default() }
    } else {
        Mods { ctrl: true, shift: true, ..Mods::default() }
    };
    let original = app.config.theme;
    let background = |app: &mut Congminal| {
        app.draw();
        app.framebuffer.pixels[2 * app.framebuffer.width + 2]
    };
    let original_pixel = background(&mut app);
    // 打开预览：主题先不变，状态栏给出提示
    app.event(Event::Key { key: Key::F(5), mods: primary });
    assert!(app.theme_preview.is_some());
    assert_eq!(app.config.theme, original);
    assert_eq!(background(&mut app), original_pixel);
    // 方向键换主题，窗口配色立刻跟着变
    app.event(Event::Key { key: Key::Right, mods: Mods::default() });
    let next = crate::config::theme::Theme::at(original.index() + 1);
    assert_eq!(app.config.theme, next);
    assert_eq!(background(&mut app), next.colors().background);
    assert_ne!(background(&mut app), original_pixel);
    // 预览期间打字不会进 shell
    let before = app.session.term.text_stamp();
    app.event(Event::Text("secret".into()));
    app.event(Event::Key { key: Key::Char('x'), mods: Mods::default() });
    app.tick();
    assert_eq!(before, app.session.term.text_stamp());
    // Esc 退回原来的主题
    app.event(Event::Key { key: Key::Escape, mods: Mods::default() });
    assert!(app.theme_preview.is_none());
    assert_eq!(app.config.theme, original);
    assert_eq!(background(&mut app), original_pixel);
    // 再预览一次，这次回车确认
    app.event(Event::Key { key: Key::F(5), mods: primary });
    app.event(Event::Key { key: Key::Right, mods: Mods::default() });
    app.event(Event::Key { key: Key::Enter, mods: Mods::default() });
    assert!(app.theme_preview.is_none());
    assert_eq!(app.config.theme, next);
    assert_eq!(background(&mut app), next.colors().background);
    // 再按一次预览键也能结束预览（确认），不会困在预览里
    app.event(Event::Key { key: Key::F(5), mods: primary });
    app.event(Event::Key { key: Key::F(5), mods: primary });
    assert!(app.theme_preview.is_none());
    assert_eq!(app.config.theme, next);
}

/// 主题截图回归：三个内置主题各自把背景/前景画到帧上，互相不串色。
/// 设置 `CONGMINAL_THEME_PREVIEW_DIR` 时把每个主题的帧导出成 PPM，供人工比对。
#[test]
fn every_theme_paints_its_own_palette() {
    let mut backgrounds = Vec::new();
    for theme in crate::config::theme::Theme::ALL {
        let mut app = app(&format!("[appearance]\ntheme='{}'\n", theme.name()));
        assert_eq!(app.config.theme, theme);
        // 反显的空格把整格填成对应调色板颜色：字形边缘会与背景混色，整格填充才能按位精确比较。
        // 也不加粗：加粗会把 30+i 映射到亮色（palette[i+8]），这里要的是基础调色板。
        let mut script = format!("\x1b[2J\x1b[H\x1b[1m主题：{}\x1b[0m\r\n", theme.label());
        for index in 1..=6 {
            script.push_str(&format!("\x1b[3{index};7m   \x1b[0m "));
        }
        script.push_str("\r\n主题 ok\r\n");
        crate::vt::Parser::new().advance(&mut app.session.term, script.as_bytes());
        app.draw();
        let bg = app.config.colors.background;
        let fg = app.config.colors.foreground;
        let fb = &app.framebuffer;
        assert!(fb.width > 0 && fb.height > 0);
        let total = fb.pixels.len();
        let painted = fb.pixels.iter().filter(|pixel| **pixel == bg).count();
        assert!(painted * 10 > total, "{}：背景色只占 {painted}/{total}", theme.name());
        assert!(fb.pixels.contains(&fg), "{}：没画出前景色", theme.name());
        // 六个基础色块都要按位出现，说明调色板确实来自主题而不是硬编码。
        for (index, &expected) in app.config.colors.palette.iter().enumerate().take(7).skip(1) {
            assert!(fb.pixels.contains(&expected), "{}：调色板 {index}（{expected:06x}）没有画出来", theme.name());
        }
        if let Some(dir) = std::env::var_os("CONGMINAL_THEME_PREVIEW_DIR") {
            let mut ppm = format!("P6\n{} {}\n255\n", fb.width, fb.height).into_bytes();
            for &pixel in &fb.pixels {
                ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
            }
            let path = std::path::PathBuf::from(dir).join(format!("theme-{}.ppm", theme.name()));
            std::fs::write(path, ppm).unwrap();
        }
        backgrounds.push(bg);
    }
    // 三个主题的背景互不相同，浅色主题明显更亮。
    let mut unique = backgrounds.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 3, "主题背景色重复：{backgrounds:?}");
    let luminance = |color: u32| {
        let (r, g, b) = ((color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff);
        (r * 299 + g * 587 + b * 114) / 1000
    };
    let light = crate::config::theme::Theme::Light.index();
    assert!(luminance(backgrounds[light]) > 128, "浅色主题背景应当偏亮");
    for (index, color) in backgrounds.iter().enumerate() {
        if index != light {
            assert!(luminance(*color) < 128, "深色主题背景应当偏暗：{color:06x}");
        }
    }
}

#[test]
fn command_marks_show_each_result_in_the_left_margin() {
    // 应用层：三条命令（成功/失败/中断）在提示行左侧各画一条结果色条
    let mut app = app("");
    let script = "\r\n\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a.txt b.txt\r\n\x1b]133;D;0\x07";
    let script = format!("{script}\x1b]133;A\x07$ \x1b]133;B\x07make\r\n\x1b]133;C\x07error: boom\r\n\x1b]133;D;2\x07");
    let script = format!("{script}\x1b]133;A\x07$ \x1b]133;B\x07sleep 9\r\n\x1b]133;C\x07\x1b]133;D;130\x07");
    crate::vt::Parser::new().advance(&mut app.session.term, script.as_bytes());
    app.draw();
    if let Some(path) = std::env::var_os("CONGMINAL_MARKS_PREVIEW_PATH") {
        let fb = &app.framebuffer;
        let mut ppm = format!("P6\n{} {}\n255\n", fb.width, fb.height).into_bytes();
        for &pixel in &fb.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 左侧 4 列里每种结果色的纵向范围，按出现顺序应当依次是成功、失败、中断
    let fb = &app.framebuffer;
    let mut bands = Vec::new();
    for color in [app.config.colors.palette[2], app.config.colors.palette[1], app.config.colors.palette[3]] {
        let rows: Vec<usize> =
            (0..fb.height).filter(|y| (0..4).any(|x| fb.pixels[y * fb.width + x] == color)).collect();
        assert!(!rows.is_empty(), "左侧应当有结果色条");
        bands.push((*rows.first().unwrap(), *rows.last().unwrap()));
    }
    assert!(bands[0].1 < bands[1].0 && bands[1].1 < bands[2].0, "{bands:?}");
}

#[test]
fn reset_theme_action_restores_the_configured_theme() {
    // 轮换按多了以后能一键回到配置里写的主题（按动作名绑定，不占默认键位）。
    let mut app = app("[appearance]\ntheme='midnight'\n[keybindings]\nF5='reset-theme'\nF6='next-theme'\n");
    assert_eq!(app.config.theme, crate::config::theme::Theme::Midnight);
    app.event(Event::Key { key: Key::F(6), mods: Mods::default() });
    assert_ne!(app.config.theme, crate::config::theme::Theme::Midnight);
    let cycled = app.config.colors.background;
    app.event(Event::Key { key: Key::F(5), mods: Mods::default() });
    assert_eq!(app.config.theme, crate::config::theme::Theme::Midnight);
    // 复位真的换了配色，不只是改了个字段
    assert_ne!(app.config.colors.background, cycled);
}

#[test]
fn cursor_blink_phase_follows_configuration_and_input() {
    let mut app = app("");
    // 默认关：光标常亮，也没有额外的唤醒时刻
    app.dirty = false;
    app.last_draw = Instant::now();
    assert!(app.cursor_on());
    assert!(app.blink_deadline().is_none());
    assert!(!app.needs_redraw());

    app.config.cursor_blink = true;
    assert!(app.cursor_on()); // 刚有过活动，处在“亮”相位
    let deadline = app.blink_deadline().expect("闪烁时要有唤醒时刻");
    assert!(deadline > Instant::now());

    // 相位翻到“灭”：需要重绘，且只由闪烁触发（dirty 为假）
    app.blink_anchor = Instant::now() - Duration::from_millis(CURSOR_BLINK_MS + 10);
    assert!(!app.cursor_on());
    assert!(app.needs_redraw());

    // 敲键立刻点亮，并重新计时
    app.event(Event::Key { key: Key::Char('x'), mods: Mods::default() });
    assert!(app.cursor_on());
    assert!(app.blink_deadline().is_some_and(|d| d > Instant::now()));

    // 失焦或打开浮层时停止闪烁
    app.focus.active = false;
    assert!(app.cursor_on());
    assert!(app.blink_deadline().is_none());
}

#[test]
fn hidden_cursor_and_scrollback_do_not_schedule_blink_redraws() {
    let mut app = app("");
    app.config.cursor_blink = true;
    assert!(app.blink_deadline().is_some());
    vt::Parser::new().advance(&mut app.session.term, b"\x1b[?25l");
    assert!(app.blink_deadline().is_none());
    vt::Parser::new().advance(&mut app.session.term, b"\x1b[?25h");
    assert!(app.blink_deadline().is_some());
    vt::Parser::new().advance(&mut app.session.term, &b"line\r\n".repeat(50));
    app.session.term.scroll_display(1);
    assert!(app.blink_deadline().is_none());
    app.session.term.scroll_display(-1);
    assert!(app.blink_deadline().is_some());
}

#[test]
fn kitty_keyboard_flags_follow_the_session_terminal() {
    // 程序用 CSI > u 申请扩展键盘协议，输入编码必须跟着它走，弹栈后回到传统编码。
    let mut app = app("");
    assert_eq!(app.key_flags().kitty, 0);
    app.write_to_pty(b"\x1b[>1u");
    wait_until(&mut app, |app| app.session.term.keyboard_flags() == 1);
    assert_eq!(app.key_flags().kitty, 1);
    app.write_to_pty(b"\x1b[<u");
    wait_until(&mut app, |app| app.session.term.keyboard_flags() == 0);
    assert_eq!(app.key_flags().kitty, 0);
}

#[test]
fn keyboard_focus_ime_theme_zoom_and_pty_work_together() {
    let mut app = app("[keybindings]\nF6={action='send-text',text='Z'}\n");
    let before_files = Fonts::file_bytes();
    for _ in 0..300 {
        assert!(app.shortcut(Key::F(6), Mods { logo: true, ..Mods::default() }));
    }
    assert!(app.font_task.is_none()); // 未匹配的 Command 键不会误触发或发送到 shell。
    app.event(Event::Preedit("中文".into()));
    app.event(Event::Key { key: Key::F(6), mods: Mods::default() });
    app.event(Event::Text("中".into()));
    wait_until(&mut app, |app| screen(app).contains('中'));
    assert!(!screen(&app).contains('Z'));
    app.event(Event::Focus(false));
    app.event(Event::Key { key: Key::F(6), mods: Mods::default() });
    app.event(Event::Focus(true));
    app.event(Event::Key { key: Key::F(6), mods: Mods::default() });
    wait_until(&mut app, |app| screen(app).contains('Z'));

    let font = app.loaded_font.clone();
    for _ in 0..300 {
        app.config.cycle_theme();
        app.renderer.apply_style(&app.config, app.scale);
    }
    assert!(app.font_task.is_none());
    assert_eq!(app.loaded_font, font);
    assert!(app.draw().is_some());
    assert_eq!(app.framebuffer.pixels[0], app.config.colors.background);

    // 连续缩放只保留最后的字号；复位在防抖窗口内直接取消，不必启动线程。
    for _ in 0..300 {
        app.change_zoom(1.0);
    }
    assert_eq!(app.effective_font().size, 200.0);
    app.zoom = 0.0;
    app.schedule_fonts();
    assert!(app.font_deadline.is_none() && app.font_task.is_none());
    for _ in 0..12 {
        app.change_zoom(2.0);
        let size = app.effective_font().size;
        wait_until(&mut app, |app| app.loaded_font.size == size);
        let rect = app.ime_cursor_area();
        assert!(rect.0 < app.framebuffer.width as u32 && rect.1 < app.framebuffer.height as u32);
        app.zoom = 0.0;
        app.schedule_fonts();
        wait_until(&mut app, |app| app.loaded_font == font);
    }
    let stats = app.font_task.as_ref().unwrap().stats();
    assert!(!stats.running && !stats.pending && !stats.result);
    let snapshot = resources::Snapshot::collect(&app.session, &app.renderer, &app.framebuffer, stats);
    assert!(snapshot.output <= pty::flow::OUTPUT_LIMIT + pty::flow::READ_CHUNK);
    assert!(snapshot.input <= INPUT_LIMIT);
    // 字体文件通过弱缓存共享；重复字号切换不累积旧映射。
    // 并行测试也加载字体，精确的释放量在单线程运行中检查。
    term::trace(format_args!("M1 资源：before-font-files={before_files} {}", snapshot.describe()));
    app.event(Event::Key { key: Key::Char('x'), mods: Mods::default() });
    wait_until(&mut app, |app| screen(app).contains('x'));
}

#[test]
#[ignore = "需要本机 nvim 或 tmux，设置 CONGMINAL_TEST_TUI 为对应的可执行文件路径"]
fn native_tui_chinese_commit() {
    let program = std::env::var("CONGMINAL_TEST_TUI").unwrap();
    let nvim = program.ends_with("nvim");
    let mut app = app("");
    app.config.shell.program = Some(program);
    app.config.shell.args = if nvim {
        ["-u", "NONE", "-i", "NONE", "-n", "-c", "set mouse=a", "-c", "startinsert"].map(String::from).to_vec()
    } else {
        assert!(app.config.shell.program.as_deref().unwrap().ends_with("tmux"));
        vec![
            "-L".into(),
            format!("congminal-{}", std::process::id()),
            "-f".into(),
            "/dev/null".into(),
            "new-session".into(),
            "printf TUIREADY; exec /bin/cat".into(),
        ]
    };
    app.session = Session::spawn(&app.config, app.notify.clone()).unwrap();
    wait_until(&mut app, |a| if nvim { screen(a).contains("INSERT") } else { screen(a).contains("TUIREADY") });
    app.event(Event::Preedit("zhong".into()));
    app.event(Event::Text("中文".into()));
    wait_until(&mut app, |a| screen(a).contains("中文"));
    if nvim {
        assert!(app.reports_mouse(Mods::default()));
        app.session.write(b"\x1b:q!\r").unwrap();
    } else {
        app.session.write(b"\r\x04").unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.tick() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}
