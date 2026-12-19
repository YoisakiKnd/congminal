use super::*;

#[test]
fn direct_panes_match_owned_canvas_composition_across_layouts_and_partial_updates() {
    for axis in [Axis::Across, Axis::Down] {
        let mut app = workspace();
        app.width = 1000;
        app.height = 720;
        for count in 2..=4 {
            app.add(Some(axis));
            assert_eq!(app.panes.len(), count);
            for index in 0..count {
                app.load(index);
                let rows = app.driver.session.term.rows();
                let input = "ab中e\u{301} \x1b[44mbackground\x1b[m\r\n".repeat(rows * 3);
                vt::Parser::new().advance(&mut app.driver.session.term, input.as_bytes());
                app.driver.search.open(&app.driver.session.term);
                app.driver.search.insert("ab", &app.driver.session.term);
                for _ in 0..8 {
                    app.driver.search.step(&app.driver.session.term);
                }
                app.driver.dirty = true;
            }
            app.restore();
            force_draw(&mut app);
            for step in 0..4 {
                let expected = reference_pane_composition(&mut app);
                same_canvas(&app.frame, &expected, &format!("panes={count} step={step}"));
                drop(expected);
                for index in 0..count {
                    app.load(index);
                    let input: &[u8] = if step % 2 == 0 { b"\x1b[2;1Hchanged" } else { b"\x1b[999;1H\r\nscroll" };
                    vt::Parser::new().advance(&mut app.driver.session.term, input);
                    app.driver.dirty = true;
                }
                app.restore();
                force_draw(&mut app);
            }
            app.event(Event::Resize { width: 620, height: 300 });
            app.relayout().unwrap();
            force_draw(&mut app);
            let expected = reference_pane_composition(&mut app);
            same_canvas(&app.frame, &expected, "旧网格仍可见时也须裁剪到新画布");
            drop(expected);
            app.width = 1000;
            app.height = 720;
            app.relayout().unwrap();
        }
    }
}
#[test]
fn canvas_at_4k() {
    let initial = crate::resources::current().snapshot().kinds[crate::resources::Kind::Canvas as usize];
    let mut app = workspace();
    app.width = 3840;
    app.height = 2160;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.select(1);
    app.add(Some(Axis::Down));
    assert_eq!(app.panes.len(), 4);
    let bytes = crate::resources::current().snapshot().kinds[crate::resources::Kind::Canvas as usize] - initial;
    assert_eq!(app.frame.pixels.capacity() * 4, 3840 * 2160 * 4);
    assert_eq!(app.driver.framebuffer.pixels.capacity(), 0);
    assert_eq!(bytes, app.frame.pixels.capacity() * 4);
    eprintln!("WORKSPACE_CANVAS_4K bytes={bytes}");
}
#[test]
fn workspace_preview_and_mouse_focus_loss_use_real_rendered_pane_coordinates() {
    let mut app = workspace();
    app.width = 1400;
    app.height = 800;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.select(1);
    app.add(Some(Axis::Down));
    app.action(Action::ToggleLeftSidebar);
    app.action(Action::ToggleRightSidebar);
    for i in 0..app.panes.len() {
        app.load(i);
        let id = app.panes[i].id;
        let text = format!(
            "\x1b]2;本地会话 {id}\x07\x1b[2J\x1b[H窗格 {id}\r\n\x1b[32m独立终端输出 cafe\u{301}\x1b[0m\r\n{}",
            "工作区输出测试\r\n".repeat(8)
        );
        vt::Parser::new().advance(&mut app.driver.session.term, text.as_bytes());
    }
    app.restore();
    app.tick();
    app.event(Event::Key { key: Key::Char('f'), mods: primary() });
    app.event(Event::Text("输出".into()));
    wait(&mut app, |a| !a.driver.search.pending());
    force_draw(&mut app);
    assert_eq!(app.visible_ids().len(), 4);
    assert_eq!(app.frame.pixels.len(), 1400 * 800);
    if let Some(path) = std::env::var_os("CONGMINAL_M4_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &p in &app.frame.pixels {
            ppm.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    key(&mut app, Key::Escape);
    vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b[?1000h\x1b[?1006h");
    let r = app.panes[app.loaded].rect;
    let (x, y) = (r.x as f64 + 15.0, r.y as f64 + 15.0);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert!(app.driver.session.reported_button.is_some());
    app.event(Event::Focus(false));
    assert!(app.capture.is_none() && app.driver.session.reported_button.is_none());
    app.event(Event::Resize { width: 1, height: 1 });
    app.layout_due = Some(Instant::now());
    app.tick();
    assert_eq!(app.ime_cursor_area(), (0, 0, 1, 1));
}

#[test]
fn nested_split_keeps_input_grid_and_canvas_in_sync() {
    let mut app = workspace();
    assert!(!app.enabled);
    assert_eq!(app.driver.session.term.cols(), 80);
    assert_eq!(app.driver.session.term.rows(), 24);
    app.action(Action::NewTab);
    app.action(Action::SplitRight);
    app.action(Action::SplitDown);
    assert_eq!(app.selected, 4);
    app.event(Event::Text("FOCUS4".into()));
    wait(&mut app, |a| text(a, 4).contains("FOCUS4"));
    for id in 1..4 {
        assert!(!text(&app, id).contains("FOCUS4"));
    }
    for (width, height) in [(1200, 700), (960, 600)] {
        app.action(Action::ToggleLeftSidebar);
        app.event(Event::Resize { width, height });
        app.layout_due = Some(Instant::now());
        assert!(app.tick());
        wait(&mut app, |a| !resize_busy(a));
        assert_eq!(app.visible_ids(), vec![2, 3, 4]);
        for i in 1..4 {
            let r = app.panes[i].rect;
            app.load(i);
            let term = &app.driver.session.term;
            assert_eq!((term.cols(), term.rows()), app.driver.renderer.grid_size(r.w, r.h));
        }
        app.restore();
        assert_eq!(app.panes[app.loaded].id, 4);
        force_draw(&mut app);
        let expected = reference_pane_composition(&mut app);
        same_canvas(&app.frame, &expected, "nested split");
    }
    app.action(Action::PreviousTab);
    assert_eq!(app.selected, 1);
    app.action(Action::NextTab);
    assert_eq!(app.selected, 4);
    app.action(Action::ClosePane);
    assert!(app.index(4).is_none());
    assert_eq!(app.visible_ids(), vec![2, 3]);
    assert_eq!(app.panes[app.loaded].id, app.selected);
}

#[test]
fn panel_metrics_ignore_terminal_zoom_but_follow_display_scale_and_palette() {
    let mut app = workspace();
    assert!(app.enable());
    let panel = app.driver.renderer.panel_cell();
    let grid = app.driver.renderer.cell_size();
    let mut config = app.driver.config.clone();
    config.font.size = 26.;
    config.font.line_height = 1.45;
    app.driver.renderer.replace_fonts(crate::font::Fonts::load(&config.font, 1., false));
    assert_ne!(grid, app.driver.renderer.cell_size());
    assert_eq!(panel, app.driver.renderer.panel_cell());
    config.colors.foreground = 0x202040;
    config.colors.background = 0xffffff;
    config.colors.palette[6] = 0xffffff;
    app.driver.renderer.apply_style(&config, 2.);
    let colors = app.driver.renderer.panel_colors();
    assert_ne!(colors.surface, colors.focus);
    assert_ne!(colors.disabled, colors.text);
    assert!(app.driver.renderer.panel_cell().1 > panel.1);
    assert_eq!(app.center().y, app.driver.renderer.panel_cell().1);
}

#[test]
fn focus_outline_pointer_and_private_footer_follow_the_selected_pane() {
    use crate::platform::Pointer;
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::SplitDown);
    app.driver.config.notifications.hide_context = false;
    vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b[?25l\x1b]7;file:///tmp/secret-project\x07");
    app.panes[app.loaded].title = "private-program".into();
    let cw = app.driver.renderer.panel_cell().0;
    assert!(app.footer(cw).contains("secret-project"));
    assert!(app.footer(cw).contains("private-program"));
    app.driver.config.notifications.hide_context = true;
    assert!(!app.footer(cw).contains("secret"));
    assert!(!app.footer(cw).contains("private"));
    force_draw(&mut app);
    for divider in &app.dividers {
        let r = divider.rect;
        let expected = if divider.axis == Axis::Across { Pointer::Across } else { Pointer::Down };
        assert_eq!(app.pointer(r.x as f64, r.y as f64), expected);
        assert_eq!(app.pointer((r.x + r.w - 1) as f64, (r.y + r.h - 1) as f64), expected);
    }
    assert_eq!(app.pointer(1., 1.), Pointer::Hand);
    let r = app.panes[app.loaded].rect;
    assert_eq!(app.pointer((r.x + 5) as f64, (r.y + 5) as f64), Pointer::Text);
    let pixel = r.y * app.frame.stride + r.x;
    let focus = app.driver.renderer.panel_colors().focus;
    assert_eq!(app.frame.pixels[pixel], focus);
    app.select(1);
    force_draw(&mut app);
    assert_ne!(app.frame.pixels[pixel], focus);
}

#[test]
fn theme_preview_is_window_wide_and_never_retargets_input() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    let original = app.driver.config.colors.clone();
    let selected = app.selected;
    app.event(Event::Key { key: Key::F(5), mods: primary() });
    assert!(app.driver.theme_preview.is_some());
    key(&mut app, Key::Right);
    app.event(Event::Key { key: Key::Char('t'), mods: primary() });
    assert_eq!(app.tabs.len(), 1);
    app.event(Event::Text("NO_PREVIEW_INPUT".into()));
    assert_eq!(app.selected, selected);
    app.tick();
    force_draw(&mut app);
    assert_ne!(app.driver.config.colors.background, original.background);
    assert!(app.footer(8).contains("浅色"));
    key(&mut app, Key::Escape);
    assert_eq!(app.driver.config.colors, original);
    app.event(Event::Text("AFTER".into()));
    wait(&mut app, |a| text(a, selected).contains("AFTER"));
    assert!(!text(&app, selected).contains("NO_PREVIEW_INPUT"));
}

#[test]
fn theme_matrix_renders_mixed_text_and_custom_overrides_at_multiple_scales() {
    for theme in config::theme::Theme::ALL {
        for scale in [1., 1.5, 2.] {
            let mut app = workspace();
            let config = format!(
                "[appearance]\ntheme='{}'\n[font]\nfamily=['Menlo']\nsize=16\nligatures=true\n[colors]\ncursor='#12ab34'",
                theme.name()
            );
            let (config, warnings) = config::Config::parse(&config);
            assert!(warnings.is_empty(), "{warnings:?}");
            app.driver.config = config;
            app.driver.scale = scale;
            app.driver.renderer = crate::render::Renderer::new(&app.driver.config, scale);
            app.width = 1000;
            app.height = 620;
            app.action(Action::SplitRight);
            vt::Parser::new()
                .advance(&mut app.driver.session.term, "\x1b[2J\x1b[H项目 Rust => != ⚙️ 🚀 cafe\u{301}".as_bytes());
            force_draw(&mut app);
            assert_eq!(app.driver.config.colors.cursor, 0x12ab34);
            assert!(app.frame.pixels.contains(&theme.colors().background));
            let expected = reference_pane_composition(&mut app);
            same_canvas(&app.frame, &expected, theme.name());
        }
    }
}
