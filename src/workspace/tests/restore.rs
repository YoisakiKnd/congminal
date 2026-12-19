use super::*;

#[test]
fn persisted_layout_restores_structure_focus_and_quotas_without_old_text() {
    let dir = layout::TestDir::new();
    let mut source = workspace();
    source.add(Some(Axis::Across));
    source.add(Some(Axis::Down));
    source.select(2);
    source.tabs[0].ratio(&[], 637);
    source.add(None);
    source.action(Action::ToggleLeftSidebar);
    source.action(Action::ToggleRightSidebar);
    source.left_width = 193;
    source.right_width = 247;
    source.action(Action::MoveTabLeft);
    vt::Parser::new().advance(&mut source.driver.session.term, b"PRIVATE_COMMAND_SECRET\x1b]2;PRIVATE_TITLE\x07");
    let saved = source.layout_snapshot();
    let bytes = saved.encode().unwrap();
    assert!(!bytes.contains("PRIVATE"));
    std::fs::write(layout_file(&dir), &bytes).unwrap();
    drop(source);
    let mut app = persisted(&dir);
    wait(&mut app, |a| !a.reading_layout && a.restoring.is_none());
    assert_eq!(app.layout_snapshot(), saved);
    assert_eq!(app.panes.len(), 4);
    assert!(app.multiple && app.enabled);
    assert_eq!(app.selected, 4);
    app.action(Action::NextTab);
    assert_eq!(app.selected, 2);
    let mut history = 0;
    for i in 0..app.panes.len() {
        assert!(!text(&app, app.panes[i].id).contains("PRIVATE"));
        app.load(i);
        vt::Parser::new()
            .advance(&mut app.driver.session.term, format!("{}\r\n", "x".repeat(79)).repeat(12000).as_bytes());
        let bytes = app.driver.session.term.history().used_bytes();
        assert!(bytes <= HISTORY_POOL / 4);
        history += bytes;
    }
    assert!(history <= HISTORY_POOL);
    app.restore();
    app.finish_persistence();
    // 显式切换标签被保存，但标题/输出不会进入文件。
    let after = std::fs::read_to_string(layout_file(&dir)).unwrap();
    assert!(!after.contains("PRIVATE"));
    assert_eq!(layout::Layout::parse(&after).unwrap().active, 1);
}
#[test]
fn input_before_load_or_during_staged_restore_cancels_without_rewriting_file() {
    for staged in [false, true] {
        let dir = layout::TestDir::new();
        let bytes = saved_tabs(8).encode().unwrap();
        std::fs::write(layout_file(&dir), &bytes).unwrap();
        let mut app = persisted(&dir);
        if staged {
            wait(&mut app, |a| a.restoring.is_some());
            assert_eq!(app.restoring.as_ref().unwrap().sessions.len(), 1);
            assert_eq!(app.panes.len(), 1);
        }
        app.event(Event::Text("CURRENT_INPUT".into()));
        wait(&mut app, |a| !a.reading_layout && text(a, 1).contains("CURRENT_INPUT"));
        assert_eq!(app.panes.len(), 1);
        assert!(app.restoring.is_none());
        assert!(!app.enabled);
        app.finish_persistence();
        assert_eq!(std::fs::read_to_string(layout_file(&dir)).unwrap(), &*bytes);
    }
}
#[test]
fn cancelled_restore_with_manual_layout_change_saves_only_current_layout() {
    let dir = layout::TestDir::new();
    std::fs::write(layout_file(&dir), saved_tabs(8).encode().unwrap()).unwrap();
    let mut app = persisted(&dir);
    app.event(Event::Key { key: Key::Char('d'), mods: primary() });
    assert_eq!(app.panes.len(), 2);
    wait(&mut app, |a| !a.reading_layout);
    assert_eq!(app.panes.len(), 2);
    assert!(app.save_due.is_some());
    let expected = app.layout_snapshot();
    app.finish_persistence(); // 不等 400 ms，直接退出仍提交最后变化。
    assert_eq!(layout::Layout::parse(&std::fs::read_to_string(layout_file(&dir)).unwrap()).unwrap(), expected);
}
#[test]
fn corrupted_or_failed_restore_keeps_initial_terminal_and_existing_file() {
    for corrupt in [false, true] {
        let dir = layout::TestDir::new();
        let bytes = if corrupt { "corrupt file".into() } else { saved_tabs(4).encode().unwrap().to_string() };
        std::fs::write(layout_file(&dir), &bytes).unwrap();
        let mut app = persisted(&dir);
        if !corrupt {
            app.driver.config.shell.program = Some("/congminal-no-such-shell".into());
        }
        wait(&mut app, |a| !a.reading_layout && a.restoring.is_none());
        assert_eq!(app.panes.len(), 1);
        assert!(!app.enabled);
        assert!(app.save_due.is_none());
        app.event(Event::Text("STILL_USABLE".into()));
        wait(&mut app, |a| text(a, 1).contains("STILL_USABLE"));
        app.finish_persistence();
        assert_eq!(std::fs::read_to_string(layout_file(&dir)).unwrap(), &*bytes);
    }
}
#[test]
fn restore_is_one_spawn_per_tick_and_commits_only_after_all_sessions_exist() {
    let dir = layout::TestDir::new();
    let saved = saved_tabs(8);
    std::fs::write(layout_file(&dir), saved.encode().unwrap()).unwrap();
    let mut app = persisted(&dir);
    wait(&mut app, |a| a.restoring.is_some());
    for expected in 1..7 {
        assert_eq!(app.panes.len(), 1);
        assert_eq!(app.restoring.as_ref().unwrap().sessions.len(), expected);
        assert!(app.deadline().is_some_and(|at| at <= Instant::now()));
        assert!(app.tick());
    }
    assert!(app.restoring.is_none());
    assert_eq!(app.layout_snapshot(), saved);
    assert_eq!(app.panes.len(), 8);
    assert!(app.panes.iter().filter(|p| p.rect.visible()).count() == 1);
    assert!(app.save_due.is_none());
    app.finish_persistence();
}
#[test]
fn failure_after_a_staged_spawn_drops_new_sessions_and_keeps_original_input() {
    let dir = layout::TestDir::new();
    let bytes = saved_tabs(8).encode().unwrap();
    std::fs::write(layout_file(&dir), &bytes).unwrap();
    let mut app = persisted(&dir);
    wait(&mut app, |a| a.restoring.is_some());
    assert_eq!(app.restoring.as_ref().unwrap().sessions.len(), 1);
    app.driver.config.shell.program = Some("/congminal-no-such-shell".into());
    assert!(app.tick());
    assert!(app.restoring.is_none());
    assert_eq!(app.panes.len(), 1);
    app.event(Event::Text("ORIGINAL_INPUT".into()));
    wait(&mut app, |a| text(a, 1).contains("ORIGINAL_INPUT"));
    app.finish_persistence();
    assert_eq!(std::fs::read_to_string(layout_file(&dir)).unwrap(), &*bytes);
}
#[test]
fn default_mode_does_not_read_or_write_any_layout_or_start_a_store() {
    let dir = layout::TestDir::new();
    let bytes = saved_tabs(8).encode().unwrap();
    std::fs::write(layout_file(&dir), &bytes).unwrap();
    let mut driver = crate::integration_tests::app("");
    driver.config_path = Some(dir.0.join("test.toml"));
    let mut app = Workspace::new(driver).unwrap();
    app.add(Some(Axis::Across));
    app.tick();
    app.finish_persistence();
    assert!(app.layout_store.is_none());
    assert_eq!(std::fs::read_to_string(layout_file(&dir)).unwrap(), &*bytes);
}
#[test]
fn restore_preflight_refuses_grid_over_budget_before_starting_a_session() {
    let dir = layout::TestDir::new();
    let bytes = saved_tabs(8).encode().unwrap();
    std::fs::write(layout_file(&dir), &bytes).unwrap();
    let mut app = persisted(&dir);
    // 在 8M 像素内仍可能超过逻辑格子预算，预先拒绝，不启动另外 7 个 PTY。
    app.width = 4096;
    app.height = 2048;
    app.driver.config.font.size = 4.0;
    app.driver.renderer = Renderer::new(&app.driver.config, 1.0);
    wait(&mut app, |a| !a.reading_layout);
    assert_eq!(app.panes.len(), 1);
    assert!(app.restoring.is_none());
    assert!(!app.enabled);
    app.finish_persistence();
    assert_eq!(std::fs::read_to_string(layout_file(&dir)).unwrap(), &*bytes);
}
#[test]
fn terminal_traffic_keeps_layout_observation_and_save_deadline_idle() {
    let dir = layout::TestDir::new();
    let mut app = persisted(&dir);
    wait(&mut app, |a| !a.reading_layout);
    for _ in 0..100 {
        app.event(Event::Key { key: Key::Char('x'), mods: Mods::default() });
        app.event(Event::MouseMove { x: 20.0, y: 20.0, mods: Mods::default() });
        app.tick();
        assert!(!app.layout_dirty);
        assert!(app.save_due.is_none());
    }
    app.finish_persistence();
    assert!(!layout_file(&dir).exists());
}
#[test]
fn restore_preflight_also_checks_hidden_tabs_before_spawning() {
    let mut app = workspace();
    app.driver.config.font.size = 4.0;
    app.driver.renderer = Renderer::new(&app.driver.config, 1.0);
    let (w, h) = app.driver.renderer.pixel_size(400, 240);
    app.width = w as usize;
    app.height = h as usize;
    let mut tree = Node::Leaf(1);
    assert!(tree.split(1, 2, Axis::Across));
    let mut saved = layout::Layout::new(true, false, false, 223, 281, 0);
    saved.push_tree(&tree, 1, |id| id).unwrap();
    assert!(app.layout_fits(&saved)); // 分屏后每个窗格在格子预算内。
    saved.push_tree(&Node::Leaf(3), 3, |id| id).unwrap();
    assert!(!app.layout_fits(&saved)); // 隐藏的整页窗格仍须经过准入。
}

#[test]
fn projects_restart_two_snapshots_and_delete_only_on_confirmation() {
    let dir = layout::TestDir::new();
    let path = dir.0.join("example.toml");
    let mut a = workspace();
    a.driver.config_path = Some(path.clone());
    a.driver.config.project_names = true;
    for (key, template) in [("p-项目甲", false), ("t-模板乙", true)] {
        a.action(if template { Action::NewTab } else { Action::SplitRight });
        a.tab_state[0].name = "前端".into();
        a.action(if template { Action::SaveTemplate } else { Action::SaveProject });
        a.event(Event::Text(key[2..].into()));
        key_enter(&mut a);
        let expected = a.layout_snapshot();
        let mut b = workspace();
        b.driver.config.project_names = true;
        projects::Project::load(Some(&path), key, &b.driver.config).unwrap().stage(&mut b);
        wait(&mut b, |w| w.restoring.is_none());
        assert_eq!(b.layout_snapshot(), expected);
        assert_eq!(b.tab_state[0].name, if template { "" } else { "前端" });
        assert_eq!(a.selected, b.selected);
    }
    a.project_action(projects::Operation::Delete("p-项目甲".into()), "");
    key(&mut a, Key::Escape);
    assert!(projects::Project::load(Some(&path), "p-项目甲", &a.driver.config).is_ok());
    a.project_action(projects::Operation::Delete("p-项目甲".into()), "");
    key_enter(&mut a);
    assert!(projects::Project::load(Some(&path), "p-项目甲", &a.driver.config).is_err());
    assert!(projects::Project::load(Some(&path), "t-模板乙", &a.driver.config).is_ok());
    fn key_enter(a: &mut Workspace) {
        key(a, Key::Enter)
    }
}

#[test]
fn project_legacy_collision_corruption_and_input_cancel() {
    let dir = layout::TestDir::new();
    let path = dir.0.join("test.toml");
    let mut a = workspace();
    a.driver.config_path = Some(path.clone());
    a.project_action(projects::Operation::Save(false), "dev");
    let snapshot = dir.0.join("test.toml.workspace.projects/p-dev.cgm");
    let old = saved_tabs(4).encode().unwrap();
    std::fs::write(&snapshot, &old).unwrap();
    a.project_action(projects::Operation::Save(false), "dev");
    assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), &*old);
    projects::Project::load(Some(&path), "p-dev", &a.driver.config).unwrap().stage(&mut a);
    a.tick();
    assert!(a.restoring.is_some());
    a.event(Event::Text("CANCEL_PROJECT".into()));
    wait(&mut a, |a| text(a, 1).contains("CANCEL_PROJECT"));
    assert_eq!(a.panes.len(), 1);
    assert!(a.restoring.is_none());
    std::fs::write(&snapshot, "corrupt").unwrap();
    assert!(projects::Project::load(Some(&path), "p-dev", &a.driver.config).is_err());
    assert!(projects::Project::load(Some(&path), "p-../dev", &a.driver.config).is_err());
}

#[test]
fn project_privacy_and_trust_require_matching_local_profile_directory() {
    let dir = layout::TestDir::new();
    let path = dir.0.join("test.toml");
    let mut a = workspace();
    a.driver.config_path = Some(path.clone());
    a.tab_state[0].name = "PRIVATE_TAB".into();
    vt::Parser::new().advance(&mut a.driver.session.term, b"PRIVATE_TEXT\x1b]2;PRIVATE_TITLE\x07");
    a.project_action(projects::Operation::Save(false), "plain");
    let folder = dir.0.join("test.toml.workspace.projects");
    let plain = std::fs::read_to_string(folder.join("p-plain.cgm")).unwrap();
    assert!(!plain.contains("PRIVATE") && !plain.contains("dir "));
    let cwd = a.driver.session.working_directory().unwrap();
    a.driver.config.project_names = true;
    a.driver.config.project_directories = true;
    a.project_action(projects::Operation::Save(false), "dev");
    let saved = std::fs::read_to_string(folder.join("p-dev.cgm")).unwrap();
    assert!(saved.contains("PRIVATE_TAB") && saved.contains(cwd.to_str().unwrap()));
    assert!(!saved.contains("PRIVATE_TITLE") && !saved.contains("PRIVATE_TEXT") && !saved.contains("stty"));
    let (mut config, mut warnings) = Config::parse(&format!(
        "[workspace]\nproject-directories=true\ntrusted-project='dev'\nstartup-profile='local'\n[connections.local]\nkind='local'\nprogram='/bin/sh'\nargs=['-l']\nworking-directory='{}'",
        cwd.display()
    ));
    config.admit_connections(&mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let first = |c: &Config| projects::Project::load(Some(&path), "p-dev", c).unwrap().first_shell(c);
    assert_eq!(first(&config).args, ["-l"]);
    config.project_directories = false;
    assert_eq!(first(&config), config.shell);
    config.project_directories = true;
    config.project_start.as_mut().unwrap().0 = "other".into();
    assert_ne!(first(&config).args, ["-l"]);
    config.project_start.as_mut().unwrap().0 = "dev".into();
    std::fs::write(folder.join("p-dev.cgm"), saved.replace(cwd.to_str().unwrap(), "/nonexistent/congminal-invalid"))
        .unwrap();
    assert_eq!(first(&config), config.shell);
}
