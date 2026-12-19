use super::*;

#[test]
fn multiple_sessions_keep_output_focus_title_search_and_close_independent() {
    let mut app = workspace();
    assert!(!app.enabled);
    app.event(Event::Key { key: Key::Char('d'), mods: primary() });
    assert_eq!(app.panes.len(), 2);
    assert_eq!(app.selected, 2);
    app.event(Event::Text("PANE_TWO".into()));
    wait(&mut app, |a| text(a, 2).contains("PANE_TWO"));
    assert!(!text(&app, 1).contains("PANE_TWO"));
    app.action(Action::SplitDown);
    assert_eq!(app.selected, 3);
    app.event(Event::Text("PANE_THREE".into()));
    wait(&mut app, |a| text(a, 3).contains("PANE_THREE"));
    assert!(app.select(2));
    app.event(Event::Key { key: Key::Char('f'), mods: primary() });
    app.event(Event::Preedit("中".into()));
    assert!(!app.select(1));
    assert_eq!(app.selected, 2);
    app.event(Event::Text("中文".into()));
    assert_eq!(app.driver.search.query(), "中文");
    let expected = app.driver.ime_cursor_area();
    let r = app.panes[app.loaded].rect;
    assert_eq!(app.ime_cursor_area(), (expected.0 + r.x as u32, expected.1 + r.y as u32, expected.2, expected.3));
    key(&mut app, Key::Escape);
    app.action(Action::NewTab);
    assert_eq!(app.selected, 4);
    assert_eq!(app.tabs.len(), 2);
    assert!(app.panes.iter().filter(|p| p.id != 4).all(|p| !p.rect.visible()));
    app.select(1);
    app.action(Action::ClosePane);
    assert_eq!(app.panes.len(), 3);
    assert!(app.select(3));
    assert!(text(&app, 3).contains("PANE_THREE"));
    app.event(Event::Text("\x1b]2;第三窗格\x07".into()));
    wait(&mut app, |a| a.panes[a.loaded].title == "第三窗格");
    assert_eq!(app.take_title(), None);
    assert!(app.select(2));
    assert_eq!(app.driver.search.query(), "中文");
    app.action(Action::NewTab);
    app.action(Action::MoveTabLeft);
    assert_eq!(app.tab, 1);
    app.action(Action::MoveTabRight);
    assert_eq!(app.tab, 2);
}
#[test]
fn tabs_restore_last_focused_pane_after_switch_reorder_and_close() {
    let mut app = workspace();
    app.add(Some(Axis::Across));
    assert_eq!(app.selected, 2);
    app.add(None);
    assert_eq!(app.selected, 3);
    app.action(Action::PreviousTab);
    assert_eq!(app.selected, 2);
    app.action(Action::NextTab);
    assert_eq!(app.selected, 3);
    app.action(Action::MoveTabLeft);
    app.action(Action::NextTab);
    assert_eq!(app.selected, 2);
    app.close();
    assert_eq!(app.selected, 1);
    app.action(Action::PreviousTab);
    assert_eq!(app.selected, 3);
    app.action(Action::NextTab);
    assert_eq!(app.selected, 1);
}

#[test]
fn managed_paste_survives_source_close_only_until_result_is_discarded() {
    let pool = resources::Budget::new(256 * 1024 * 1024, 1024 * 1024 * 1024);
    let _scope = resources::Scope::enter(pool.clone());
    let mut app = workspace();
    app.add(None);
    app.event(Event::PasteRequest);
    let Some(ClipboardRequest::Paste(mut request)) = app.take_clipboard_request() else { panic!() };
    let decoded = request.utf8(b"CLOSED_MANAGED_TARGET").unwrap();
    let event = request.finish(Some(decoded));
    let held = pool.snapshot().kinds[resources::Kind::Clipboard as usize];
    assert_eq!(held, b"CLOSED_MANAGED_TARGET".len());
    app.close();
    assert_eq!(pool.snapshot().kinds[resources::Kind::Clipboard as usize], held);
    app.event(event);
    assert_eq!(pool.snapshot().kinds[resources::Kind::Clipboard as usize], 0);
    assert!(!text(&app, app.selected).contains("CLOSED_MANAGED_TARGET"));
}
#[test]
fn paste_returns_to_requesting_pane_and_mouse_capture_stays_with_owner() {
    let mut app = workspace();
    app.add(Some(Axis::Across));
    wait(&mut app, |a| text(a, 2).contains("READY"));
    app.event(Event::PasteRequest);
    let Some(ClipboardRequest::Paste(mut request)) = app.take_clipboard_request() else { panic!() };
    app.select(1);
    let decoded = request.utf8(b"PASTE_TWO");
    app.event(request.finish(decoded));
    wait(&mut app, |a| text(a, 2).contains("PASTE_TWO"));
    assert!(!text(&app, 1).contains("PASTE_TWO"));
    assert_eq!(app.selected, 1);
    let rect = app.panes[app.index(1).unwrap()].rect;
    let (x, y) = (rect.x as f64 + 20.0, rect.y as f64 + 20.0);
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    assert_eq!(app.capture, Some(1));
    let other = app.panes[app.index(2).unwrap()].rect;
    app.event(Event::MouseMove { x: other.x as f64 + 20.0, y: other.y as f64 + 20.0, mods: Mods::default() });
    assert_eq!(app.selected, 1);
    app.event(Event::MouseUp {
        button: MouseButton::Left,
        x: other.x as f64 + 20.0,
        y: other.y as f64 + 20.0,
        mods: Mods::default(),
    });
    assert!(app.capture.is_none());
    let count = app.panes.len();
    app.event(Event::MouseDown { button: MouseButton::Left, x: -1.0, y: -1.0, mods: Mods::default() });
    assert_eq!(app.panes.len(), count);
}
#[test]
fn copy_window_epoch_survives_pane_swaps_and_discards_old_requests_and_jobs() {
    let mut app = workspace();
    app.driver.search.open(&app.driver.session.term);
    app.driver.search.insert("old", &app.driver.session.term);
    app.driver.copy();
    let epoch = app.driver.copy_epoch;
    let old = app.selected;
    app.action(Action::NewTab);
    let newest = app.selected;
    assert_ne!(newest, old);
    assert_eq!(app.driver.copy_epoch, epoch);
    app.driver.search.open(&app.driver.session.term);
    app.driver.search.insert("new", &app.driver.session.term);
    app.driver.copy();
    assert!(app.driver.copy_epoch > epoch);
    app.load(app.index(old).unwrap());
    app.driver.output_copy = Some(
        shell::CopyOutput::new(&app.driver.session.term, (Point::default(), Point { line: 1, col: 0 }))
            .with_epoch(epoch),
    );
    assert!(app.driver.tick());
    assert!(app.driver.output_copy.is_none());
    app.restore();
    let Some(ClipboardRequest::Copy(text)) = app.take_clipboard_request() else { panic!("missing newest copy") };
    assert_eq!(text.as_str(), "new");
    assert_eq!(text.epoch(), app.driver.copy_epoch);
    assert_eq!(app.selected, newest);
    assert!(app.take_clipboard_request().is_none());
}
#[test]
fn clipboard_request_survives_workspace_activation_and_never_retargets_closed_panes() {
    let mut app = workspace();
    app.event(Event::PasteRequest);
    assert!(matches!(app.take_clipboard_request(), Some(ClipboardRequest::Paste(_))));
    app.add(None);
    app.event(Event::PasteRequest);
    assert!(app.take_clipboard_request().is_none());
    assert_eq!(app.paste_target, Some(1));
    app.event(Event::Paste("FIRST_OWNER".into()));
    wait(&mut app, |a| text(a, 1).contains("FIRST_OWNER"));
    assert!(!text(&app, 2).contains("FIRST_OWNER"));
    app.event(Event::PasteRequest);
    assert!(matches!(app.take_clipboard_request(), Some(ClipboardRequest::Paste(_))));
    app.event(Event::PasteFailed);
    assert!(app.paste_target.is_none());
    app.event(Event::PasteRequest);
    assert!(matches!(app.take_clipboard_request(), Some(ClipboardRequest::Paste(_))));
    app.close();
    app.event(Event::Paste("CLOSED_TARGET".into()));
    app.tick();
    assert!(!text(&app, 1).contains("CLOSED_TARGET"));
}

#[test]
fn protected_clipboard_result_never_falls_back_to_any_terminal_or_search() {
    let mut app = workspace();
    let pool = crate::resources::Budget::new(4096, 0);
    for enabled in [false, true] {
        if enabled {
            app.add(Some(Axis::Across));
            wait(&mut app, |a| text(a, 2).contains("READY"));
            assert!(app.enabled);
            let primary = if cfg!(target_os = "macos") {
                Mods { logo: true, ..Mods::default() }
            } else {
                Mods { ctrl: true, shift: true, ..Mods::default() }
            };
            app.event(Event::Key { key: Key::Char('f'), mods: primary });
            assert!(app.driver.search.active);
        }
        let request = crate::platform::PasteRequest::protected(
            crate::platform::protected_input::InputOrigin::new([1, 2, 3, 4, 5]),
            1023,
            &pool,
        )
        .unwrap();
        let decoded = request.policy().utf8(b"PROTECTED_FIXTURE_MUST_NOT_TYPE");
        assert!(app.event(request.finish(decoded)));
        assert_eq!(pool.snapshot().used, 0);
        app.event(Event::Text("VISIBLE_BARRIER".into()));
        if enabled {
            assert!(!app.driver.search.query().contains("PROTECTED_FIXTURE"));
            assert!(app.driver.search.query().contains("VISIBLE_BARRIER"));
        } else {
            wait(&mut app, |a| text(a, 1).contains("VISIBLE_BARRIER"));
        }
        assert!(!text(&app, 1).contains("PROTECTED_FIXTURE"));
    }
}

#[test]
fn protected_native_input_default_cannot_type_into_terminal_or_search() {
    use crate::platform::{InputContext, protected_input::InputKind};
    let mut app = workspace();
    let pool = crate::resources::Budget::new(4096, 0);
    let source = InputContext::new(crate::platform::protected_input::InputOrigin::new([1, 2, 3, 4, 5]), pool.clone());
    for enabled in [false, true] {
        if enabled {
            app.add(Some(Axis::Across));
            wait(&mut app, |a| text(a, 2).contains("READY"));
            let primary = if cfg!(target_os = "macos") {
                Mods { logo: true, ..Mods::default() }
            } else {
                Mods { ctrl: true, shift: true, ..Mods::default() }
            };
            app.event(Event::Key { key: Key::Char('f'), mods: primary });
            assert!(app.driver.search.active);
        }
        assert!(app.protected_context().is_none());
        for kind in [InputKind::Commit, InputKind::Preedit, InputKind::Rejected] {
            assert!(app.protected_input(source.utf8_input(kind, b"PROTECTED_NATIVE_FIXTURE").unwrap()));
            assert_eq!(pool.snapshot().used, 0);
        }
        app.event(Event::Text("NATIVE_VISIBLE_BARRIER".into()));
        if enabled {
            assert!(!app.driver.search.query().contains("PROTECTED_NATIVE_FIXTURE"));
            assert!(app.driver.search.query().contains("NATIVE_VISIBLE_BARRIER"));
            assert!(app.driver.search.preedit().is_empty());
        } else {
            wait(&mut app, |a| text(a, 1).contains("NATIVE_VISIBLE_BARRIER"));
        }
        assert!(!text(&app, 1).contains("PROTECTED_NATIVE_FIXTURE"));
    }
}

#[test]
fn divider_and_sidebars_only_resize_affected_pty_and_narrow_window_hides_canvases() {
    let mut app = workspace();
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    app.load(app.index(1).unwrap());
    let epoch = app.driver.session.term.text_stamp().0;
    app.restore();
    let divider = app.dividers.iter().find(|d| d.axis == Axis::Down).unwrap().clone();
    let x = divider.rect.x as f64 + 1.0;
    let y = divider.rect.y as f64 + 1.0;
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    app.event(Event::MouseMove { x, y: y + 20.0, mods: Mods::default() });
    app.event(Event::MouseUp { button: MouseButton::Left, x, y: y + 20.0, mods: Mods::default() });
    app.load(app.index(1).unwrap());
    assert_eq!(app.driver.session.term.text_stamp().0, epoch);
    app.restore();
    app.action(Action::ToggleLeftSidebar);
    app.action(Action::ToggleRightSidebar);
    assert!(app.left_rect.visible() && app.right_rect.visible());
    app.event(Event::Resize { width: 100, height: 80 });
    app.layout_due = Some(Instant::now());
    app.tick();
    assert_eq!(app.visible_ids(), vec![app.selected]);
    for i in 0..app.panes.len() {
        if !app.panes[i].rect.visible() {
            app.load(i);
            assert!(app.driver.framebuffer.pixels.is_empty());
        }
    }
    app.restore();
    app.event(Event::Resize { width: 1200, height: 700 });
    app.layout_due = Some(Instant::now());
    app.tick();
    assert_eq!(app.visible_ids().len(), 3);
}

#[test]
fn tab_strip_blank_space_and_releases_outside_never_reorder() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.select(1);
    app.width = 1000;
    app.relayout().unwrap();
    let w = app.tab_width() as f64;
    let h = app.driver.renderer.panel_cell().1 as f64;
    assert_eq!(app.tab_at(0., 0.), Some(0));
    assert_eq!(app.tab_at(w - 0.01, h - 0.01), Some(0));
    assert_eq!(app.tab_at(w, 0.), Some(1));
    let press = |app: &mut Workspace, x, y| {
        app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() });
    };
    let release = |app: &mut Workspace, x, y| {
        app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() });
    };
    press(&mut app, 2. * w, 1.);
    assert!(app.drag.is_none());
    assert_eq!(app.selected, 1);
    release(&mut app, 2. * w, 1.);
    for (x, y) in [(2. * w, 1.), (w, h), (-1., 0.), (w, -1.), (f64::NAN, 0.), (w, f64::INFINITY)] {
        assert_eq!(app.tab_at(x, y), None);
        press(&mut app, 1., 1.);
        release(&mut app, x, y);
        assert!(app.drag.is_none());
        assert_eq!((app.tab, app.selected), (0, 1));
        assert_eq!(&app.tab_focus[..2], &[1, 2]);
    }
    press(&mut app, 1., 1.);
    release(&mut app, w + 1., 1.);
    assert_eq!((app.tab, app.selected), (1, 1));
    assert_eq!(&app.tab_focus[..2], &[2, 1]);
    app.width = 225;
    assert_eq!(app.tab_at(112., 0.), Some(1));
    assert_eq!(app.tab_at(224., 0.), None);
}

#[test]
fn title_follows_focus_and_close_prefers_the_split_sibling() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::SplitDown);
    app.panes[1].title = "editor".into();
    app.panes[2].title = "tests".into();
    assert_eq!(app.tab_title(0), "tests");
    app.select(2);
    assert_eq!(app.tab_title(0), "editor");
    app.action(Action::NewTab);
    assert_eq!(app.tab_title(0), "editor");
    app.action(Action::PreviousTab);
    app.close();
    assert_eq!(app.selected, 3);
    assert_eq!(app.tab_title(0), "tests");
}

#[test]
fn close_returns_to_recent_tab_even_after_reorder() {
    let mut app = workspace();
    for _ in 0..3 {
        app.action(Action::NewTab);
    }
    app.select(1);
    app.select(3);
    app.action(Action::MoveTabLeft);
    app.close();
    assert_eq!(app.selected, 1);
    app.close();
    assert_eq!(app.selected, 4);
    app.close();
    assert_eq!(app.selected, 2);
    app.action(Action::NewTab);
    app.close();
    assert_eq!(app.selected, 2);
}

#[test]
fn local_directory_inheritance_uses_the_process_and_respects_explicit_choices() {
    let dir = layout::TestDir::new();
    let child = dir.0.join("work dir 中文");
    std::fs::create_dir(&child).unwrap();
    let child = child.canonicalize().unwrap();
    let fallback = dir.0.canonicalize().unwrap();
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(child.clone());
    app.action(Action::NewTab);
    wait(&mut app, |a| text(a, 2).contains("READY"));
    app.driver.config.shell.working_directory = Some(fallback.clone());
    vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b]7;file://other-host/tmp\x07");
    app.action(Action::SplitRight);
    assert_eq!(app.driver.session.working_directory().as_ref(), Some(&child));
    app.action(Action::NewTab);
    assert_eq!(app.driver.session.working_directory().as_ref(), Some(&fallback));
    app.select(2);
    app.driver.config.inherit_tab_directory = true;
    app.action(Action::NewTab);
    assert_eq!(app.driver.session.working_directory().as_ref(), Some(&child));
    app.driver.config.inherit_split_directory = false;
    app.action(Action::SplitDown);
    assert_eq!(app.driver.session.working_directory().as_ref(), Some(&fallback));
}

#[test]
fn active_command_close_requires_confirmation_and_cancel_keeps_single_view() {
    let mut app = workspace();
    app.driver.session.term.shell.phase = crate::shell::Phase::Running;
    assert!(app.event(Event::CloseRequested));
    assert!(app.driver.close_prompt.is_some());
    assert!(app.event(Event::Text("NO_LEAK".into())));
    key(&mut app, Key::Escape);
    assert!(!app.enabled && !app.quit && app.pending_close.is_none());
    assert!(app.driver.close_prompt.is_none());
    app.event(Event::Text("STILL_ALIVE".into()));
    wait(&mut app, |a| text(a, 1).contains("STILL_ALIVE"));
    assert!(!text(&app, 1).contains("NO_LEAK"));
    assert!(app.event(Event::CloseRequested));
    assert!(!app.event(Event::Key { key: Key::Enter, mods: Mods::default() }));
}

#[test]
fn closing_an_entire_tab_checks_hidden_jobs_and_does_not_touch_other_tabs() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.driver.session.term.shell.phase = crate::shell::Phase::Running;
    app.action(Action::SplitDown);
    app.action(Action::CloseTab);
    assert!(app.pending_close.is_some());
    key(&mut app, Key::Escape);
    assert_eq!(app.panes.len(), 3);
    app.action(Action::CloseTab);
    key(&mut app, Key::Enter);
    assert_eq!(app.panes.len(), 1);
    assert_eq!(app.selected, 1);
    assert!(!app.quit);
}

#[test]
fn idle_and_busy_panes_are_independent_when_closing() {
    let mut app = workspace();
    app.driver.session.term.shell.phase = crate::shell::Phase::Running;
    app.action(Action::SplitDown);
    app.action(Action::ClosePane);
    assert_eq!(app.panes.len(), 1);
    assert!(app.pending_close.is_none());
    app.action(Action::ClosePane);
    assert!(app.pending_close.is_some());
    app.event(Event::Focus(false));
    assert!(!app.quit && app.pending_close.is_none());
}

#[test]
fn directional_keys_use_geometry_and_do_not_wrap() {
    use crate::action::Direction::*;
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::SplitDown);
    assert_eq!(app.neighbor(Left), Some(1));
    assert_eq!(app.neighbor(Right), None);
    let mods = Mods { alt: true, ..primary() };
    for (key, expected) in [(Key::Up, 2), (Key::Up, 2), (Key::Down, 3), (Key::Left, 1)] {
        app.event(Event::Key { key, mods });
        assert_eq!(app.selected, expected);
    }
    app.action(Action::SplitDown);
    assert_eq!(app.neighbor(Right), Some(3));
    app.action(Action::FocusPane(Right));
    assert_eq!(app.selected, 3);
    app.action(Action::NextPane);
    assert_eq!(app.selected, 1);
    app.action(Action::NewTab);
    assert_eq!(app.neighbor(Left), None);
}

#[test]
fn directional_tie_prefers_upper_then_longest_overlap() {
    use crate::action::Direction::Right;
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::SplitDown);
    app.select(1);
    app.panes[0].rect = Rect { x: 0, y: 0, w: 100, h: 204 };
    app.panes[1].rect = Rect { x: 104, y: 0, w: 100, h: 100 };
    app.panes[2].rect = Rect { x: 104, y: 104, w: 100, h: 100 };
    assert_eq!(app.neighbor(Right), Some(2));
    app.panes[1].rect.h = 90;
    assert_eq!(app.neighbor(Right), Some(3));
    app.panes[2].rect.y = 204;
    assert_eq!(app.neighbor(Right), Some(2));
}

#[test]
fn pane_edit_zoom_preserves_tree_across_tabs_and_hidden_output() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::ResizePane(crate::action::Direction::Left));
    let tree = app.tabs[0].clone();
    let rects: Vec<_> = app.panes.iter().map(|p| p.rect).collect();
    app.select(1);
    app.event(Event::Text("ZOOM_BACKGROUND".into()));
    app.select(2);
    app.event(Event::Key { key: Key::Char('z'), mods: Mods { alt: true, ..primary() } });
    assert_eq!(app.visible_ids(), [2]);
    assert_eq!(app.panes[1].rect, app.center());
    app.action(Action::NewTab);
    wait(&mut app, |a| text(a, 1).contains("ZOOM_BACKGROUND"));
    app.action(Action::PreviousTab);
    assert_eq!(app.visible_ids(), [2]);
    app.action(Action::TogglePaneZoom);
    assert_eq!(app.tabs[0], tree);
    assert_eq!(app.panes.iter().take(2).map(|p| p.rect).collect::<Vec<_>>(), rects);
    assert_eq!(app.selected, 2);
}

#[test]
fn pane_edit_balance_resize_and_swap_keep_session_and_history() {
    use crate::action::Direction::*;
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::SplitRight);
    app.action(Action::BalancePanes);
    let widths: Vec<_> = app.panes.iter().map(|p| p.rect.w).collect();
    assert!(widths.iter().max().unwrap() - widths.iter().min().unwrap() <= 4);
    app.action(Action::ResizePane(Left));
    assert_eq!(app.panes[0].rect.w, widths[0]);
    assert!(app.panes[2].rect.w > widths[2]);
    wait(&mut app, |a| text(a, 3).contains("READY") && !a.pane_resize_pending(2));
    vt::Parser::new().advance(&mut app.driver.session.term, &b"history\r\n".repeat(120));
    app.driver.session.term.scroll_display(25);
    let previous = app.driver.session.term.display_offset();
    assert_eq!(previous, 25);
    app.action(Action::SwapPane);
    assert_eq!(app.selected, 3);
    assert_eq!(app.panes[2].rect.x, app.center().x);
    wait(&mut app, |a| !a.pane_resize_pending(2));
    assert_eq!(app.driver.session.term.display_offset(), previous);
}

#[test]
fn pane_edit_move_to_other_tab_keeps_session_and_rolls_back_if_too_narrow() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::NewTab);
    app.select(2);
    let before = (app.tabs.clone(), app.tab_rank, app.tab_focus, app.tab);
    let w = app.width;
    app.width = app.minimum().0;
    app.action(Action::MovePaneNextTab);
    assert_eq!((app.tabs.clone(), app.tab_rank, app.tab_focus, app.tab), before);
    app.width = w;
    app.action(Action::MovePaneNextTab);
    assert_eq!((app.selected, app.tab, app.panes.len()), (2, 1, 3));
    assert_eq!(app.visible_ids(), [2, 3]);
    app.event(Event::Text("MOVED_PANE".into()));
    wait(&mut app, |a| text(a, 2).contains("MOVED_PANE"));
    assert!(!text(&app, 3).contains("MOVED_PANE"));
    app.action(Action::PreviousTab);
    assert_eq!(app.selected, 1);
    app.action(Action::MovePanePreviousTab);
    assert_eq!((app.selected, app.tab, app.tabs.len()), (1, 0, 1));
    assert_eq!(app.visible_ids(), [1, 2, 3]);
    assert_eq!(app.tab_focus[0], 1);
}

fn tab_click(app: &mut Workspace, button: MouseButton, x: f64, y: f64) {
    app.event(Event::MouseDown { button, x, y, mods: Mods::default() });
    app.event(Event::MouseUp { button, x, y, mods: Mods::default() });
}

#[test]
fn tab_bar_rename_menu_and_pinning_move_with_session() {
    let mut app = workspace();
    app.action(Action::NewTab);
    let w = app.tab_width() as f64;
    tab_click(&mut app, MouseButton::Left, w + 1., 1.);
    tab_click(&mut app, MouseButton::Left, w + 1., 1.);
    assert!(app.tab_popup_open());
    app.event(Event::Preedit("xiang".into()));
    key(&mut app, Key::Enter);
    assert!(app.tab_popup_open());
    app.event(Event::Text("项目\nA".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.tab_title(1), "项目A");
    tab_click(&mut app, MouseButton::Right, w + 1., 1.);
    assert!(app.tab_popup_open());
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert_eq!((app.tab, app.selected), (0, 2));
    assert!(app.tab_state[0].pinned);
    app.action(Action::MoveTabRight);
    app.action(Action::CloseTab);
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(app.tab_title(0), "项目A");
    app.action(Action::PinTab);
    app.action(Action::RenameTab);
    app.event(Event::Text("discard".into()));
    key(&mut app, Key::Escape);
    assert_eq!(app.tab_title(0), "项目A");
    app.event(Event::Text("TYPED".into()));
    wait(&mut app, |a| text(a, 2).contains("TYPED"));
    assert!(!text(&app, 2).contains("项目"));
}

#[test]
fn tab_bar_buttons_drag_indicator_and_overflow_hit_only_drawn_tabs() {
    let mut app = workspace();
    app.action(Action::NewTab);
    let plus = app.width as f64 - 2.;
    tab_click(&mut app, MouseButton::Left, plus, 1.);
    assert_eq!(app.tabs.len(), 3);
    let w = app.tab_width() as f64;
    app.event(Event::MouseDown { button: MouseButton::Left, x: 1., y: 1., mods: Mods::default() });
    app.event(Event::MouseMove { x: w + 1., y: 1., mods: Mods::default() });
    assert_eq!(app.bar.drop_at, Some(1));
    app.event(Event::MouseUp { button: MouseButton::Left, x: w + 1., y: 1., mods: Mods::default() });
    assert_eq!(app.bar.drop_at, None);
    assert_eq!(app.tab, 1);
    tab_click(&mut app, MouseButton::Left, 2. * w - 2., 1.);
    assert_eq!(app.tabs.len(), 2);
    app.width = app.driver.renderer.panel_cell().0 * 11;
    app.relayout().unwrap();
    assert_eq!(app.tab_slots(), 1);
    for (delta, expected) in [(1., 0), (-1., 1)] {
        app.event(Event::Scroll { delta: ScrollDelta::Lines(delta), x: 1., y: 1., mods: Mods::default() });
        assert_eq!(app.tab_at(1., 1.), Some(expected));
        assert_eq!(app.tab_at(app.width as f64 - 1., 1.), None);
    }
}

#[test]
fn tab_bar_duplicate_starts_new_shell_without_replaying_text() {
    let mut app = workspace();
    app.event(Event::Text("NEVER_REPLAY".into()));
    wait(&mut app, |a| text(a, 1).contains("NEVER_REPLAY"));
    app.action(Action::DuplicateTab);
    wait(&mut app, |a| text(a, 2).contains("READY"));
    assert!(!text(&app, 2).contains("NEVER_REPLAY"));
    assert_eq!(app.tabs.len(), 2);
}

#[test]
fn tab_shortcuts_jump_by_position_and_toggle_recent_after_reordering() {
    let mut app = workspace();
    app.action(Action::NewTab);
    app.action(Action::NewTab);
    app.action(Action::MoveTabLeft);
    for (digit, id) in [('1', 1), ('3', 2), ('8', 2)] {
        app.event(Event::Key { key: Key::Char(digit), mods: primary() });
        assert_eq!(app.selected, id);
    }
    for id in [1, 2, 1] {
        app.event(Event::Key { key: Key::Char('m'), mods: Mods { alt: true, ..primary() } });
        assert_eq!(app.selected, id);
    }
    let table = crate::config::toml::parse("\"Primary+2\"='none'\nF6='go-to-tab-2'").unwrap();
    assert!(app.driver.config.bindings.configure(&table).is_empty());
    app.event(Event::Key { key: Key::Char('2'), mods: primary() });
    assert_eq!(app.selected, 1);
    key(&mut app, Key::F(6));
    assert_eq!(app.selected, 3);
}

#[test]
fn tab_badge_tracks_output_and_completion_until_the_right_pane_gets_focus() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    app.action(Action::NewTab);
    app.panes[0].state.as_mut().unwrap().session.write(b"BACKGROUND").unwrap();
    wait(&mut app, |a| a.tab_badge(0) == "•");
    app.panes[0]
        .state
        .as_mut()
        .unwrap()
        .session
        .write(b"\x1b]133;A\x07$ \x1b]133;B\x07test\n\x1b]133;C\x07ok\n\x1b]133;D;5\x07")
        .unwrap();
    wait(&mut app, |a| a.tab_badge(0) == "!");
    assert_eq!(app.selected, 3);
    app.select(2);
    assert_eq!(app.tab_badge(0), "!");
    app.select(1);
    assert_eq!(app.tab_badge(0), "");
}

#[test]
fn command_palette_uses_bound_keys_and_dispatches_unbound_commands() {
    let mut app = workspace();
    let table =
        crate::config::toml::parse("\"Primary+D\"='none'\nF2='split-right'\nF8={action='send-text',text='PRIVATE'}")
            .unwrap();
    assert!(app.driver.config.bindings.configure(&table).is_empty());
    assert_eq!(app.driver.config.bindings.shortcuts(&Action::SplitRight), "F2");
    app.event(Event::Key { key: Key::Char('p'), mods: primary() });
    app.event(Event::Text("向右 F2".into()));
    key(&mut app, Key::Enter);
    assert_eq!((app.selected, app.panes.len()), (2, 2));
    app.action(Action::CommandPalette);
    app.event(Event::Text("reset-theme".into()));
    key(&mut app, Key::Enter);
    assert!(app.picker.is_none() && app.driver.focus.active);
    app.action(Action::CommandPalette);
    app.event(Event::Text("PRIVATE".into()));
    key(&mut app, Key::Enter);
    assert!(app.picker.is_some());
    key(&mut app, Key::Escape);
    assert!(app.driver.focus.active);
    assert_eq!(app.selected, 2);
}

#[test]
fn command_palette_blocks_unavailable_action_and_cancel_keeps_input_local() {
    let mut app = workspace();
    app.action(Action::CommandPalette);
    app.event(Event::Text("move-pane-next-tab".into()));
    key(&mut app, Key::Enter);
    assert!(app.picker.is_some());
    key(&mut app, Key::Escape);
    app.event(Event::Text("TERMINAL".into()));
    wait(&mut app, |a| text(a, 1).contains("TERMINAL"));
    assert!(!text(&app, 1).contains("move-pane"));
}

#[test]
fn quick_switch_resolves_same_titles_by_directory_and_returns_to_recent_tab() {
    let mut app = workspace();
    app.driver.config.notifications.hide_context = false;
    app.panes[0].title = "editor".into();
    vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b]7;file:///tmp/project-a\x07");
    app.action(Action::NewTab);
    app.panes[1].title = "editor".into();
    app.event(Event::Key { key: Key::Char('k'), mods: primary() });
    app.event(Event::Text("editor project-a".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 1);
    app.action(Action::QuickSwitch);
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 2);
    app.driver.config.notifications.hide_context = true;
    app.action(Action::QuickSwitch);
    app.event(Event::Text("project-a".into()));
    key(&mut app, Key::Enter);
    assert!(app.picker.is_some());
    key(&mut app, Key::Escape);
    assert_eq!(app.selected, 2);
}

#[test]
fn quick_switch_rejects_stale_connection_before_spawning() {
    let mut app = workspace();
    let (mut config, mut warnings) =
        Config::parse("[connections.demo]\nkind='local'\nname='fixture-unique'\nprogram='/bin/sh'\n");
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty());
    app.driver.config.connections = config.connections;
    app.action(Action::QuickSwitch);
    app.event(Event::Text("fixture-unique".into()));
    app.driver.config.connections = Default::default();
    key(&mut app, Key::Enter);
    assert!(app.picker.is_none());
    assert_eq!(app.panes.len(), 1);
    assert!(app.status.as_deref().unwrap().contains("变化"));
}

#[test]
fn search_across_cancels_and_selects_hidden_matches_without_modifying_other_queries() {
    let mut app = workspace();
    vt::Parser::new().advance(&mut app.driver.session.term, b"\r\nUniqueNeedle\r\n");
    app.action(Action::NewTab);
    app.event(Event::Key { key: Key::Char('f'), mods: primary() });
    app.event(Event::Text("uniqueneedle".into()));
    key(&mut app, Key::F(2));
    key(&mut app, Key::F(4));
    app.action(Action::SearchAcross);
    assert!(app.search_scanning());
    key(&mut app, Key::Escape);
    assert!(!app.search_scanning() && app.selected == 2);
    app.action(Action::SearchAcross);
    wait(&mut app, |a| !a.search_scanning());
    key(&mut app, Key::Enter);
    assert_eq!(app.selected, 1);
    wait(&mut app, |a| a.driver.search.current().is_some());
    assert_eq!(app.driver.search.query(), "uniqueneedle");
    assert!(app.driver.search.options.whole_word);
    app.select(2);
    assert_eq!(app.driver.search.query(), "uniqueneedle");
}

#[test]
fn multiline_review_keeps_target_and_cancels_on_blur_or_escape() {
    let mut app = workspace();
    for cancel in [Event::Focus(false), Event::Key { key: Key::Escape, mods: Mods::default() }] {
        app.event(Event::Paste("CANCEL\rX".into()));
        assert!(app.paste_review.is_some());
        app.event(cancel);
        assert!(app.paste_review.is_none());
        app.event(Event::Focus(true));
    }
    app.event(Event::Paste("ACCEPT\nNEXT".into()));
    assert!(app.paste_review.is_some());
    key(&mut app, Key::Enter);
    wait(&mut app, |a| text(a, 1).contains("NEXT"));
    assert!(!text(&app, 1).contains("CANCEL"));
}
#[test]
fn local_file_drop_and_application_mouse_mode() {
    let mut app = workspace();
    app.event(Event::FilesDropped { paths: vec!["/tmp/a b'c".into()], x: 20., y: 20. });
    wait(&mut app, |a| text(a, 1).contains(r"'/tmp/a b'\''c'"));
    let right = || Event::MouseDown { button: MouseButton::Right, x: 20., y: 20., mods: Mods::default() };
    crate::vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b[?1000h");
    app.event(right());
    assert!(app.picker.is_none());
    app.event(Event::MouseUp { button: MouseButton::Right, x: 20., y: 20., mods: Mods::default() });
    crate::vt::Parser::new().advance(&mut app.driver.session.term, b"\x1b[?1000l");
    app.event(right());
    assert!(app.picker.is_some());
}
#[test]
fn clear_screen_and_scrollback_are_separate() {
    let mut app = workspace();
    crate::vt::Parser::new().advance(&mut app.driver.session.term, &b"line\r\n".repeat(60));
    let n = app.driver.session.term.history().len();
    assert!(n > 0);
    app.action(Action::ClearScreen);
    assert_eq!(app.driver.session.term.history().len(), n);
    assert!(!text(&app, 1).contains("line"));
    crate::vt::Parser::new().advance(&mut app.driver.session.term, b"KEPT");
    app.action(Action::ClearHistory);
    assert_eq!(app.driver.session.term.history().len(), 0);
    assert!(text(&app, 1).contains("KEPT"));
}

#[test]
fn split_ime_anchor_focus_and_pixel_selection() {
    let mut app = workspace();
    app.action(Action::SplitRight);
    wait(&mut app, |a| text(a, 2).contains("READY"));
    app.event(Event::Preedit("zhong".into()));
    let rect = app.panes[app.loaded].rect;
    let (x, y, w, h) = app.ime_cursor_area();
    assert!(rect.contains(x as f64, y as f64));
    assert!((x + w) as usize <= rect.x + rect.w && (y + h) as usize <= rect.y + rect.h);
    assert!(!app.select(1));
    app.event(Event::Focus(false));
    app.event(Event::Focus(true));
    assert!(!app.composing());
    app.event(Event::Preedit("zhong".into()));
    app.event(Event::Text("中".into()));
    wait(&mut app, |a| text(a, 2).contains('中'));
    assert!(!text(&app, 1).contains('中'));
    let x = rect.x as f64 + 8.;
    let y = rect.y as f64 + 8.;
    let mods = Mods::default();
    app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods });
    app.event(Event::MouseMove { x: x + 32., y, mods });
    app.event(Event::MouseUp { button: MouseButton::Left, x: x + 32., y, mods });
    assert!(app.driver.session.selection.is_some());
    crate::vt::Parser::new().advance(&mut app.driver.session.term, &b"line\r\n".repeat(60));
    let delta = ScrollDelta::Pixels(app.driver.renderer.cell_height() as f64 / 2.);
    for expected in [0, 1] {
        app.event(Event::Scroll { delta, x, y, mods });
        assert_eq!(app.driver.session.term.display_offset(), expected);
    }
}
