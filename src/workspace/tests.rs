use super::*;

mod connections;
mod input;
mod panels;
mod pressure;
mod rendering;
mod repositories;
mod resize;
mod restore;

pub(super) fn workspace() -> Workspace {
    Workspace::new(crate::integration_tests::app("")).unwrap()
}

#[test]
fn window_opacity_is_only_reported_when_configured() {
    // 1.0 表示“别碰窗口属性”：平台层拿到 None 就完全不发请求。
    let mut app = workspace();
    assert_eq!(app.window_opacity(), None);
    app.driver.config.opacity = 0.5;
    assert_eq!(app.window_opacity(), Some(0.5));
    // 0.999 以上视为不透明，避免四舍五入后仍是 1.0 却还去设一遍属性。
    app.driver.config.opacity = 0.9995;
    assert_eq!(app.window_opacity(), None);
}

fn text(app: &Workspace, id: u64) -> String {
    let index = app.index(id).unwrap();
    let term = if index == app.loaded {
        &app.driver.session.term
    } else {
        &app.panes[index].state.as_ref().unwrap().session.term
    };
    (0..term.rows()).flat_map(|r| term.visible_row(r).cells.iter().map(|c| c.c)).collect()
}
#[track_caller]
pub(super) fn wait(app: &mut Workspace, condition: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition(app) {
        assert!(app.tick());
        assert!(Instant::now() < deadline, "workspace wait timeout");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn key(app: &mut Workspace, key: Key) {
    app.event(Event::Key { key, mods: Mods::default() });
}
fn primary() -> Mods {
    if cfg!(target_os = "macos") {
        Mods { logo: true, ..Mods::default() }
    } else {
        Mods { ctrl: true, shift: true, ..Mods::default() }
    }
}
fn persisted(dir: &layout::TestDir) -> Workspace {
    let mut driver = crate::integration_tests::app("");
    driver.config.restore_layout = true;
    driver.config_path = Some(dir.0.join("test.toml"));
    Workspace::new(driver).unwrap()
}
fn layout_file(dir: &layout::TestDir) -> PathBuf {
    layout::path(&dir.0.join("test.toml")).unwrap()
}
#[test]
fn panes_learn_the_cell_size_for_pixel_queries() {
    // CSI 14/16 t 的回复要按字符格子的像素尺寸换算，窗格必须知道当前格子多大。
    let mut app = workspace();
    let (cell_w, cell_h) = app.driver.renderer.cell_size();
    let expected = (cell_w as u32, cell_h as u32);
    assert_eq!(app.driver.session.term.cell_pixels(), expected);
    // 进入工作区后由重排写入，拆窗格后每个窗格都有
    assert!(app.enable());
    app.add(None);
    // 当前载入的窗格把会话借给了 driver，其余窗格自己持有
    wait(&mut app, |a| a.panes.len() == 2 && (0..2).all(|i| i == a.loaded || a.panes[i].state.is_some()));
    for index in 0..app.panes.len() {
        let term = if index == app.loaded {
            &app.driver.session.term
        } else {
            &app.panes[index].state.as_ref().unwrap().session.term
        };
        assert_eq!(term.cell_pixels(), expected, "窗格 {} 缺少格子尺寸", app.panes[index].id);
    }
}

fn saved_tabs(count: usize) -> layout::Layout {
    let mut layout = layout::Layout::new(true, true, false, 223, 281, count - 1);
    for id in 1..=count {
        layout.push_tree(&Node::Leaf(id as u64), id as u64, |id| id).unwrap();
    }
    layout
}
#[test]
#[ignore = "手动布局持久化输入/序列化/逐轮恢复成本"]
fn bench_layout_persistence() {
    let dir = layout::TestDir::new();
    let mut off = workspace();
    let mut on = persisted(&dir);
    wait(&mut on, |a| !a.reading_layout);
    for round in 0..6 {
        for label in if round % 2 == 0 { ["off", "on"] } else { ["on", "off"] } {
            let app = if label == "off" { &mut off } else { &mut on };
            let mut samples = Vec::new();
            for _ in 0..1000 {
                let start = Instant::now();
                app.event(Event::Key { key: Key::Char('a'), mods: Mods::default() });
                samples.push(start.elapsed().as_nanos());
            }
            samples.sort_unstable();
            eprintln!(
                "LAYOUT_INPUT round={round} mode={label} p50_ns={} p95_ns={} p99_ns={}",
                samples[499], samples[949], samples[989]
            );
            // 计时外让真实 PTY/写线程消化输入，避免测成队列满后的拒绝/提示成本。
            std::thread::sleep(Duration::from_millis(5));
            app.tick();
        }
    }
    on.finish_persistence();
    drop(off);
    drop(on);
    let saved = saved_tabs(8);
    let bytes = saved.encode().unwrap();
    let start = Instant::now();
    for _ in 0..10000 {
        std::hint::black_box(layout::Layout::parse(&bytes).unwrap().encode().unwrap());
    }
    eprintln!("LAYOUT_FORMAT panes=8 bytes={} roundtrip_mean_ns={}", bytes.len(), start.elapsed().as_nanos() / 10000);
    std::fs::write(layout_file(&dir), &bytes).unwrap();
    for round in 0..6 {
        let mut app = persisted(&dir);
        let mut ticks = 0;
        let mut spawn_ns = Vec::new();
        let started = Instant::now();
        loop {
            let before = app.restoring.as_ref().map_or(0, |r| r.sessions.len());
            let at = Instant::now();
            assert!(app.tick());
            let elapsed = at.elapsed().as_nanos();
            if app.restoring.as_ref().is_some_and(|r| r.sessions.len() > before) || app.panes.len() == 8 {
                spawn_ns.push(elapsed);
            }
            ticks += 1;
            if !app.reading_layout && app.restoring.is_none() {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(5));
            if app.reading_layout {
                std::thread::yield_now();
            }
        }
        spawn_ns.sort_unstable();
        eprintln!(
            "LAYOUT_RESTORE round={round} panes={} total_us={} ticks={ticks} spawn_tick_p50_us={} spawn_tick_max_us={}",
            app.panes.len(),
            started.elapsed().as_micros(),
            spawn_ns[spawn_ns.len() / 2] / 1000,
            spawn_ns.last().unwrap() / 1000
        );
        app.finish_persistence();
    }
}
pub(super) fn force_draw(app: &mut Workspace) {
    for i in 0..app.panes.len() {
        app.load(i);
        app.driver.last_draw = Instant::now() - FRAME_INTERVAL;
    }
    app.restore();
    app.last_draw = Instant::now() - FRAME_INTERVAL;
    app.draw();
}
fn same_canvas(actual: &Framebuffer<'_>, expected: &Framebuffer<'_>, label: &str) {
    assert_eq!((actual.width, actual.height), (expected.width, expected.height));
    if let Some(at) = actual.pixels.iter().zip(expected.pixels.iter()).position(|(a, b)| a != b) {
        panic!(
            "{label}: pixel ({},{}) actual={:x} expected={:x}",
            at % actual.width,
            at / actual.width,
            actual.pixels[at],
            expected.pixels[at]
        );
    }
}
fn reference_pane_composition(app: &mut Workspace) -> Framebuffer<'static> {
    let fresh = Framebuffer::new(app.frame.width, app.frame.height);
    let actual = std::mem::replace(&mut app.frame, fresh);
    app.frame.pixels.fill(app.driver.config.colors.background);
    for index in 0..app.panes.len() {
        let rect = app.panes[index].rect;
        if !rect.visible() {
            continue;
        }
        app.load(index);
        let mut pane = Framebuffer::new(rect.w, rect.h);
        app.driver.renderer.invalidate();
        app.driver.draw_into(&mut pane);
        let width = rect.w.min(app.frame.width.saturating_sub(rect.x));
        let height = rect.h.min(app.frame.height.saturating_sub(rect.y));
        if width > 0 {
            for row in 0..height {
                let start = (rect.y + row) * app.frame.stride + rect.x;
                app.frame.pixels[start..start + width]
                    .copy_from_slice(&pane.pixels[row * pane.stride..row * pane.stride + width]);
            }
        }
    }
    app.restore();
    app.chrome();
    std::mem::replace(&mut app.frame, actual)
}
#[test]
#[ignore = "手动工作区入口输入/四窗格绘制成本"]
fn bench_workspace_input_and_composition() {
    let mut app = workspace();
    let mut samples = Vec::new();
    for n in 0..1000 {
        let (key, mods) = match n % 3 {
            0 => (Key::Char('a'), Mods::default()),
            1 => (Key::Down, Mods::default()),
            _ => (Key::Char('c'), Mods { ctrl: true, shift: true, ..Mods::default() }),
        };
        let time = Instant::now();
        app.event(Event::Key { key, mods });
        samples.push(time.elapsed().as_nanos());
    }
    samples.sort_unstable();
    eprintln!(
        "WORKSPACE_INPUT p50={}ns p95={}ns p99={}ns n={}",
        samples[499],
        samples[949],
        samples[989],
        samples.len()
    );
    app.width = 1600;
    app.height = 900;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.select(1);
    app.add(Some(Axis::Down));
    for i in 0..app.panes.len() {
        app.load(i);
        let rows = app.driver.session.term.rows();
        let line = format!("{}\r\n", "窗格 output ".repeat(8)).repeat(rows);
        vt::Parser::new().advance(&mut app.driver.session.term, line.as_bytes());
    }
    app.restore();
    force_draw(&mut app);
    let mut full = Duration::ZERO;
    let mut partial = Duration::ZERO;
    for n in 0..100 {
        for i in 0..app.panes.len() {
            app.load(i);
            app.driver.renderer.invalidate();
            app.driver.dirty = true;
            app.driver.last_draw = Instant::now() - FRAME_INTERVAL;
        }
        app.restore();
        app.last_draw = Instant::now() - FRAME_INTERVAL;
        let time = Instant::now();
        app.draw();
        full += time.elapsed();
        vt::Parser::new().advance(&mut app.driver.session.term, format!("\x1b[1;1Hupdate {n}").as_bytes());
        app.driver.dirty = true;
        app.driver.last_draw = Instant::now() - FRAME_INTERVAL;
        app.last_draw = Instant::now() - FRAME_INTERVAL;
        let time = Instant::now();
        app.draw();
        partial += time.elapsed();
    }
    let canvases = app.frame.pixels.capacity() * 4 + app.driver.framebuffer.pixels.capacity() * 4;
    eprintln!(
        "WORKSPACE_FRAME panes=4 pixels=1600x900 full_us={} partial_us={} canvases={}B",
        full.as_micros() / 100,
        partial.as_micros() / 100,
        canvases
    );
}
fn resize_busy(app: &Workspace) -> bool {
    app.driver.session.resize_pending()
        || app.panes.iter().filter_map(|p| p.state.as_ref()).any(|p| p.session.resize_pending())
}
#[test]
#[ignore = "手动 UI 分片重排/真实 PTY 响应；CONGMINAL_UI_ROUNDS 控制轮数"]
fn bench_ui_resize() {
    let rounds: usize = std::env::var("CONGMINAL_UI_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
    assert!((1..=1000).contains(&rounds));
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.select(1);
    app.add(Some(Axis::Down));
    wait(&mut app, |a| !resize_busy(a));
    for i in 0..app.panes.len() {
        app.load(i);
        app.driver.session.term.set_scrollback_limit(1_000_000);
        let width = app.driver.session.term.cols();
        let content = if i.is_multiple_of(2) {
            "x".repeat(1_500_000)
        } else {
            format!("{}\r\n", "x".repeat(width - 1)).repeat(20000)
        };
        vt::Parser::new().advance(&mut app.driver.session.term, content.as_bytes());
    }
    app.restore();
    let mut tick_hist = [0u32; 2001];
    let mut tick_max = 0;
    let mut key_hist = [0u32; 2001];
    let mut key_max = 0;
    let mut paint_max = 0;
    let mut pending_turns = 0;
    let mut tick_count = 0;
    let mut output_peak = 0;
    let total = Instant::now();
    for round in 0..rounds {
        app.select(app.panes[round % 4].id);
        let old_cols = app.driver.session.term.cols();
        app.width = if app.width == 1200 { 1200 - 4 * app.driver.renderer.cell_size().0 } else { 1200 };
        let start = Instant::now();
        app.relayout().unwrap();
        let request_us = start.elapsed().as_micros();
        let marker = format!("ECHO_{round:04}");
        let key = Instant::now();
        app.event(Event::Text(format!("\r\n{marker}\r\n")));
        let key_ns = key.elapsed().as_nanos() as usize;
        key_hist[(key_ns / 50000).min(2000)] += 1;
        key_max = key_max.max(key_ns);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if resize_busy(&app) {
                pending_turns += 1;
            }
            let time = Instant::now();
            assert!(app.tick());
            let ns = time.elapsed().as_nanos() as usize;
            tick_hist[(ns / 50000).min(2000)] += 1;
            tick_max = tick_max.max(ns);
            tick_count += 1;
            let time = Instant::now();
            if app.needs_redraw() {
                app.draw();
            }
            paint_max = paint_max.max(time.elapsed().as_nanos() as usize);
            for i in 0..app.panes.len() {
                app.load(i);
                output_peak = output_peak.max(app.driver.session.resource_bytes().1);
            }
            app.restore();
            if !resize_busy(&app) && text(&app, app.selected).contains(&marker) {
                break;
            }
            assert!(Instant::now() < deadline, "UI 缩放/真实 PTY 回显超时");
        }
        assert_ne!(old_cols, app.driver.session.term.cols());
        eprintln!(
            "UI_RESIZE round={round} request_us={request_us} complete_us={} used={} peak={}",
            start.elapsed().as_micros(),
            crate::resources::current().snapshot().used,
            crate::resources::current().snapshot().peak
        );
        if round.is_multiple_of(2) {
            app.add(None);
            app.close();
            wait(&mut app, |a| !resize_busy(a));
        }
    }
    assert!(output_peak <= pty::flow::OUTPUT_LIMIT + pty::flow::READ_CHUNK);
    eprintln!(
        "UI_TURNS ticks={tick_count} pending_turns={pending_turns} max_tick_ns={tick_max} max_key_ns={key_max} max_paint_ns={paint_max} output_peak={output_peak} total_us={}",
        total.elapsed().as_micros()
    );
    eprintln!("UI_TICK_HIST {:?}", tick_hist);
    eprintln!("UI_KEY_HIST {:?}", key_hist);
    assert_eq!(crate::resources::current().snapshot().kinds[6], 0);
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    let budget = crate::resources::current();
    while budget.snapshot().used != 0 || budget.snapshot().mappings != 0 {
        assert!(Instant::now() < until);
        std::thread::yield_now();
    }
    eprintln!("BUDGET done used=0 mappings=0");
}

#[test]
#[ignore = "手动 4 窗格切换/重排/重复启停资源压力；CONGMINAL_STRESS_SECS 控制时长"]
fn stress_workspace_sessions() {
    let seconds = std::env::var("CONGMINAL_STRESS_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.select(1);
    app.add(Some(Axis::Down));
    for i in 0..app.panes.len() {
        app.load(i);
        app.driver.session.term.set_scrollback_limit(1_000_000);
        let line = format!("{}\r\n", "x".repeat(app.driver.session.term.cols() - 1)).repeat(20000);
        vt::Parser::new().advance(&mut app.driver.session.term, line.as_bytes());
    }
    app.restore();
    let started = Instant::now();
    let mut report = Instant::now();
    let mut cycles = 0;
    let mut max_tick = Duration::ZERO;
    let mut max_key = Duration::ZERO;
    while started.elapsed() < Duration::from_secs(seconds) {
        let index = cycles % 4;
        let id = app.panes[index].id;
        app.select(id);
        let time = Instant::now();
        key(&mut app, Key::Left);
        max_key = max_key.max(time.elapsed());
        vt::Parser::new().advance(&mut app.driver.session.term, b"stress line\r\n");
        if cycles % 67 == 0 {
            app.width = if app.width == 1200 { 1190 } else { 1200 };
            app.relayout().unwrap();
        }
        if cycles % 257 == 0 {
            app.add(None);
            app.close();
        }
        let time = Instant::now();
        assert!(app.tick());
        max_tick = max_tick.max(time.elapsed());
        // 此旧压力用例直接写终端，下一轮前先完成异步缩放；UI 响应使用 bench_ui_resize 测量。
        wait(&mut app, |a| !resize_busy(a));
        force_draw(&mut app);
        cycles += 1;
        if report.elapsed() >= Duration::from_secs(5) {
            let mut history = 0;
            let mut grids = 0;
            let mut canvases = app.frame.pixels.capacity() * 4;
            for i in 0..app.panes.len() {
                app.load(i);
                history += app.driver.session.term.history().used_bytes();
                grids += app.driver.session.term.resource_bytes().0;
                canvases += app.driver.framebuffer.pixels.capacity() * 4;
            }
            app.restore();
            assert!(history <= HISTORY_POOL);
            assert!(canvases <= MAX_PIXELS * 10);
            let budget = crate::resources::current().snapshot();
            assert!(budget.used <= budget.limit && budget.peak <= budget.limit);
            assert_eq!(budget.kinds[0], canvases);
            assert!(grids <= budget.kinds[5]);
            assert_eq!(budget.kinds[6], 0);
            assert_eq!(
                budget.used,
                budget.kinds.iter().enumerate().filter(|(i, _)| *i != 4).map(|(_, bytes)| bytes).sum::<usize>()
            );
            assert!(budget.kinds[4] <= budget.mapped_limit && budget.mappings <= 128);
            eprintln!(
                "BUDGET t={} used={} peak={} canvas={} queue={} glyph={} font_owned={} mapped={} mappings={} denied={} grid_reserved={} grid_actual={} resize_reserved={} history_reserved={}",
                started.elapsed().as_secs(),
                budget.used,
                budget.peak,
                budget.kinds[0],
                budget.kinds[1],
                budget.kinds[2],
                budget.kinds[3],
                budget.kinds[4],
                budget.mappings,
                budget.denied,
                budget.kinds[5],
                grids,
                budget.kinds[6],
                budget.kinds[7]
            );
            eprintln!(
                "M4STRESS t={} cycles={cycles} panes={} history={} canvases={} max_tick_us={} max_key_us={}",
                started.elapsed().as_secs(),
                app.panes.len(),
                history,
                canvases,
                max_tick.as_micros(),
                max_key.as_micros()
            );
            report = Instant::now();
        }
    }
    eprintln!("M4STRESS done cycles={cycles} max_tick_us={} max_key_us={}", max_tick.as_micros(), max_key.as_micros());
    drop(app);
    let until = Instant::now() + Duration::from_secs(5);
    let budget = crate::resources::current();
    while budget.snapshot().used > 0 || budget.snapshot().mappings > 0 {
        assert!(Instant::now() < until, "工作区销毁后额度未归还");
        std::thread::yield_now();
    }
    eprintln!("BUDGET done used=0 mappings=0");
}
