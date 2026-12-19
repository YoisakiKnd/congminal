use super::*;

#[test]
fn workspace_keeps_old_search_view_drawable_while_long_resize_is_pending() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    vt::Parser::new().advance(&mut app.driver.session.term, &vec![b'x'; 500_000]);
    let old = app.driver.session.term.cols();
    app.driver.search.open(&app.driver.session.term);
    app.width -= 4 * app.driver.renderer.cell_size().0;
    app.height /= 2;
    app.relayout().unwrap();
    assert!(resize_busy(&app));
    assert_eq!(app.driver.session.term.cols(), old);
    assert!(app.deadline().unwrap() <= Instant::now());
    force_draw(&mut app);
    app.event(Event::Text("x".into()));
    assert_eq!(app.driver.search.query(), "x");
    wait(&mut app, |a| !resize_busy(a));
    assert_ne!(app.driver.session.term.cols(), old);
    force_draw(&mut app);
}
#[test]
fn only_one_pane_owns_resize_output_and_worker_survives_focus_switches() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    app.add(Some(Axis::Down));
    for i in 0..app.panes.len() {
        app.load(i);
        vt::Parser::new().advance(&mut app.driver.session.term, &vec![b'x'; 500_000]);
    }
    app.restore();
    app.width -= 4 * app.driver.renderer.cell_size().0;
    app.relayout().unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    let mut owners = std::collections::HashSet::new();
    let mut turn = 0;
    while resize_busy(&app) {
        let id = app.panes[turn % app.panes.len()].id;
        app.select(id);
        assert!(app.tick());
        if let Some(id) = app.resize_slot {
            owners.insert(id);
        }
        let mut count = 0;
        for i in 0..app.panes.len() {
            app.load(i);
            count += usize::from(app.driver.session.resize_owned_rows() > 0);
        }
        app.restore();
        assert!(count <= 1);
        assert!(Instant::now() < until);
        turn += 1;
    }
    assert_eq!(owners.len(), 3);
}
#[test]
fn closing_resize_worker_allows_other_panes_to_finish() {
    let mut app = workspace();
    app.width = 1200;
    app.height = 700;
    app.add(Some(Axis::Across));
    for i in 0..app.panes.len() {
        app.load(i);
        vt::Parser::new().advance(&mut app.driver.session.term, &vec![b'x'; 500_000]);
    }
    app.restore();
    app.width -= 4 * app.driver.renderer.cell_size().0;
    app.relayout().unwrap();
    assert!(app.tick());
    let id = app.resize_slot.unwrap();
    app.select(id);
    app.close();
    wait(&mut app, |a| !resize_busy(a));
    assert_eq!(app.panes.len(), 1);
}
