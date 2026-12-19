use super::*;

#[test]
fn caps_and_spawn_failure_leave_existing_sessions_usable_and_history_total_bounded() {
    let mut app = workspace();
    for _ in 1..MAX_PANES {
        app.add(None);
    }
    assert_eq!(app.panes.len(), MAX_PANES);
    let selected = app.selected;
    app.add(None);
    assert_eq!(app.selected, selected);
    assert_eq!(app.panes.len(), MAX_PANES);
    app.event(Event::Text("STILL_RUNNING".into()));
    wait(&mut app, |a| text(a, selected).contains("STILL_RUNNING"));
    let mut bytes = 0;
    for i in 0..app.panes.len() {
        app.load(i);
        let line = format!("{}\r\n", "x".repeat(app.driver.session.term.cols() - 1)).repeat(6000);
        vt::Parser::new().advance(&mut app.driver.session.term, line.as_bytes());
        let used = app.driver.session.term.history().used_bytes();
        assert!(used <= HISTORY_POOL / MAX_PANES);
        assert!(app.driver.session.term.history().len() >= 6000 - app.driver.session.term.rows());
        bytes += used;
    }
    // 相同文本被压缩后不再逼近旧 Cell 容量，仍应完整保留输入并遵守总配额。
    assert!(bytes > 0 && bytes <= HISTORY_POOL);
    app.restore();
    let old = (app.width, app.height);
    app.event(Event::Resize { width: 16384, height: 16384 });
    assert_eq!((app.width, app.height), old);
    app.close();
    app.driver.config.shell.program = Some("/congminal-no-such-shell".into());
    let count = app.panes.len();
    app.add(None);
    assert_eq!(app.panes.len(), count);
}
#[test]
fn shared_queue_pressure_refuses_new_pane_without_changing_focus_layout_or_history_quota() {
    let pool = crate::resources::Budget::new(36 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let mut app = workspace();
    app.add(Some(Axis::Across));
    assert_eq!(app.panes.len(), 2);
    let before = app.layout_snapshot();
    let quota = app.driver.session.term.history().byte_limit();
    let bytes = pool.snapshot().used;
    app.add(None);
    assert_eq!(app.panes.len(), 2);
    assert_eq!(app.layout_snapshot(), before);
    assert_eq!(app.driver.session.term.history().byte_limit(), quota);
    assert_eq!(pool.snapshot().used, bytes);
    app.event(Event::Text("AFTER_DENIAL".into()));
    wait(&mut app, |a| text(a, 2).contains("AFTER_DENIAL"));
    assert!(pool.snapshot().denied > 0);
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    while pool.snapshot().used != 0 || pool.snapshot().mappings != 0 {
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
}

#[test]
fn all_panes_are_preflighted_before_any_grid_canvas_or_rectangle_changes() {
    let pool = crate::resources::Budget::new(128 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let mut app = workspace();
    app.add(Some(Axis::Across));
    assert_eq!(app.panes.len(), 2);
    let before: Vec<_> = (0..app.panes.len())
        .map(|index| {
            app.load(index);
            (
                app.driver.session.term.cols(),
                app.driver.session.term.rows(),
                app.driver.session.term.text_stamp(),
                app.driver.viewport.0,
                app.driver.viewport.1,
                app.panes[index].rect,
            )
        })
        .collect();
    app.restore();
    let composite = (app.frame.width, app.frame.height);
    app.width += 100;
    let mut placed = Vec::new();
    app.tabs[app.tab].layout(app.center(), app.selected, app.minimum(), &mut Vec::new(), &mut placed, &mut Vec::new());
    let mut costs = Vec::new();
    for index in 0..app.panes.len() {
        let rect = placed.iter().find(|(id, _)| *id == app.panes[index].id).unwrap().1;
        let (cols, rows) = app.driver.renderer.grid_size(rect.w, rect.h);
        app.load(index);
        let bytes = pool.snapshot().used;
        let plan = app.driver.session.prepare_resize(cols, rows).unwrap();
        costs.push(pool.snapshot().used - bytes);
        drop(plan);
    }
    app.restore();
    assert!(costs.iter().all(|cost| *cost > 0));
    let remaining = costs.iter().sum::<usize>() - 1;
    let hold = pool.lease(crate::resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used - remaining).unwrap();
    // 绘制过的字形缓存可被回收，提前清空保证恰好卡在第二个窗格。
    app.driver.renderer.reclaim_caches();
    let extra =
        pool.lease(crate::resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used - remaining).unwrap();
    let used = pool.snapshot().used;
    assert!(app.relayout().is_err());
    assert_eq!(pool.snapshot().used, used);
    assert_eq!((app.frame.width, app.frame.height), composite);
    for (index, expected) in before.iter().enumerate() {
        app.load(index);
        assert_eq!(
            (
                app.driver.session.term.cols(),
                app.driver.session.term.rows(),
                app.driver.session.term.text_stamp(),
                app.driver.viewport.0,
                app.driver.viewport.1,
                app.panes[index].rect
            ),
            *expected
        );
    }
    drop(extra);
    drop(hold);
    app.restore();
    app.relayout().unwrap();
}
#[test]
fn finished_pane_retains_text_without_closing_other_sessions() {
    let mut app = workspace();
    app.driver.config.shell.args = vec!["-c".into(), "printf EXITED; exit 7".into()];
    app.add(None);
    wait(&mut app, |a| a.panes.iter().any(|p| p.id == 2 && p.ended));
    assert!(text(&app, 2).contains("EXITED"));
    assert_eq!(app.driver.session.resource_bytes(), (0, 0));
    let stamp = app.driver.session.term.text_stamp();
    app.event(Event::Text("NO_WRITE".into()));
    key(&mut app, Key::Char('x'));
    assert_eq!(app.driver.session.term.text_stamp(), stamp);
    app.event(Event::Key { key: Key::Char('f'), mods: primary() });
    app.event(Event::Text("EXITED".into()));
    wait(&mut app, |a| !a.driver.search.pending());
    assert_eq!(app.driver.search.matches().count(), 1);
    key(&mut app, Key::Escape);
    app.select(1);
    app.event(Event::Text("ALIVE_ONE".into()));
    wait(&mut app, |a| text(a, 1).contains("ALIVE_ONE"));
    assert!(app.tick());
    app.select(2);
    app.close();
    assert_eq!(app.panes.len(), 1);
    assert_eq!(app.selected, 1);
}

#[test]
fn pressure_reclaims_inactive_history_in_steps_without_touching_selected_text() {
    let pool = crate::resources::Budget::new(128 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    for i in 0..app.panes.len() {
        app.load(i);
        vt::Parser::new().advance(&mut app.driver.session.term, &vec![b'x'; 250_000]);
        app.driver.session.term.reconcile_history_memory();
    }
    app.restore();
    let selected = app.selected;
    let before = (app.driver.session.term.text_stamp(), app.driver.session.term.history().len(), text(&app, selected));
    let _hold = pool.lease(crate::resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used).unwrap();
    pool.request_history_reclaim(512 * 1024);
    app.reclaim_history_tick();
    assert!(app.history_reclaim_goal > 0);
    assert!(app.deadline().unwrap() <= Instant::now());
    let mut turns = 1;
    while app.history_reclaim_goal != 0 {
        app.reclaim_history_tick();
        turns += 1;
        assert!(turns < 100);
    }
    assert!(turns > 1 && pool.snapshot().limit - pool.snapshot().used >= 512 * 1024);
    assert_eq!(
        (app.driver.session.term.text_stamp(), app.driver.session.term.history().len(), text(&app, selected)),
        before
    );
    let mut dropped = 0;
    for i in 0..app.panes.len() {
        app.load(i);
        if app.panes[i].id != selected {
            dropped += app.driver.session.term.history().dropped();
        }
    }
    app.restore();
    assert!(dropped > 0);
}
#[test]
fn pressure_waits_for_resize_source_and_stops_when_no_inactive_history_exists() {
    let pool = crate::resources::Budget::new(128 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = crate::resources::Scope::enter(pool.clone());
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    let inactive = if app.selected == 1 { 2 } else { 1 };
    app.load(app.index(inactive).unwrap());
    vt::Parser::new().advance(&mut app.driver.session.term, &vec![b'x'; 250_000]);
    app.restore();
    app.width -= 4 * app.driver.renderer.cell_size().0;
    app.relayout().unwrap();
    app.load(app.index(inactive).unwrap());
    let stamp = app.driver.session.term.text_stamp();
    let dropped = app.driver.session.term.history().dropped();
    app.restore();
    let hold = pool.lease(crate::resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used).unwrap();
    pool.request_history_reclaim(128 * 1024);
    app.reclaim_history_tick();
    app.load(app.index(inactive).unwrap());
    assert_eq!(app.driver.session.term.text_stamp(), stamp);
    assert_eq!(app.driver.session.term.history().dropped(), dropped);
    app.restore();
    assert!(app.history_reclaim_goal > 0);
    drop(hold);
    // 额度已经回落时无需继续淘汰；关闭另一个窗格后，活动历史仍受保护。
    app.reclaim_history_tick();
    assert_eq!(app.history_reclaim_goal, 0);
    app.select(inactive);
    app.close();
    let _hold = pool.lease(crate::resources::Kind::Queue, 128 * 1024 * 1024 - pool.snapshot().used).unwrap();
    pool.request_history_reclaim(128 * 1024);
    app.reclaim_history_tick();
    assert_eq!(app.history_reclaim_goal, 0);
    assert!(!pool.history_reclaim_pending());
}

#[test]
#[ignore = "手动测量 1/4/8 个本地会话的实际输出、切换和共享额度"]
fn bench_session_capacity() {
    let pool = resources::Budget::new(512 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = resources::Scope::enter(pool.clone());
    let mut app = workspace();
    assert!(app.enable());
    for n in [1, 4, 8] {
        while app.panes.len() < n {
            let old = app.panes.len();
            app.add(None);
            assert_eq!(app.panes.len(), old + 1);
        }
        wait(&mut app, |a| a.panes.iter().all(|p| text(a, p.id).contains("READY")));
        for i in 0..n {
            app.load(i);
            app.driver.session.write(format!("session-{n}-{i}\n").as_bytes()).unwrap();
        }
        app.restore();
        wait(&mut app, |a| {
            a.panes.iter().enumerate().all(|(i, p)| text(a, p.id).contains(&format!("session-{n}-{i}")))
        });
        let mut samples = Vec::new();
        for _ in 0..64 {
            let start = Instant::now();
            app.cycle_tab(true);
            app.full = true;
            force_draw(&mut app);
            samples.push(start.elapsed().as_micros());
        }
        samples.sort_unstable();
        let stats = pool.snapshot();
        eprintln!(
            "sessions={n} dimensions={}x{} switch_draw_us_p50={} p95={} {}",
            app.width,
            app.height,
            samples[32],
            samples[60],
            stats.describe()
        );
        #[cfg(target_os = "macos")]
        {
            let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
            // SAFETY: 仅在 getrusage 成功写入整个结构后读取该进程的峰值常驻字节数。
            let peak = unsafe {
                assert_eq!(libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()), 0);
                usage.assume_init().ru_maxrss
            };
            eprintln!("sessions={n} peak_rss_bytes={peak}");
        }
    }
    let before = (app.selected, app.tab_focus, app.tab_rank, app.tabs.clone());
    app.action(Action::NewTab);
    app.action(Action::SplitRight);
    assert_eq!(before, (app.selected, app.tab_focus, app.tab_rank, app.tabs.clone()));
    assert_eq!(app.panes.len(), MAX_PANES);
    let start = Instant::now();
    drop(app);
    // 关闭只请求 PTY 退出。回收线程异步交还槽位，等待有明确的上限。
    while pool.snapshot().managed_workers != 0 && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(2));
    }
    eprintln!("release_ms={}", start.elapsed().as_millis());
    let stats = pool.snapshot();
    eprintln!("released managed_workers={} used={}", stats.managed_workers, stats.used);
    assert_eq!(stats.managed_workers, 0);
}
