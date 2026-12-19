use super::*;

/// 造一个带未暂存改动与未跟踪文件的真实仓库；测试依赖本机 git。
pub(super) fn git_fixture() -> layout::TestDir {
    let dir = layout::TestDir::new();
    let repo = dir.0.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            // Windows 上没有 /dev/null；屏蔽用户 git 配置以免影响夹具。
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_SYSTEM", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .expect("Git 面板测试需要本机 git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q", "."]);
    // 仓库级身份：CI 主机名不带点，git 无法自动推断邮箱，面板里的 commit 会失败。
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@t"]);
    std::fs::write(repo.join("tracked.txt"), b"one\n").unwrap();
    git(&["add", "tracked.txt"]);
    git(&["commit", "-qm", "init"]);
    std::fs::write(repo.join("tracked.txt"), b"one\nchanged\n").unwrap();
    std::fs::write(repo.join("new file.txt"), b"x\n").unwrap();
    dir
}
// Accept semantic toolbar indices/list rows; send real pointer events to the wrapped grid.
fn git_pointer(app: &Workspace, r: Rect, x: usize, row: usize, h: usize) -> (f64, f64) {
    let toolbar = app.git_toolbar();
    let (x, row) = if row == 1 {
        let count = app.git.button_count().max(1);
        let index = (x / (r.w / count).max(1)).min(count - 1);
        ((index % toolbar.columns) * (r.w / toolbar.columns) + 4, 1 + index / toolbar.columns)
    } else if row >= git_panel::LIST_TOP {
        (x, row + toolbar.rows - 1)
    } else {
        (x, row)
    };
    ((r.x + x) as f64, (r.y + row * h + h / 2) as f64)
}
fn git_row(index: usize) -> usize {
    git_panel::LIST_TOP + index
}

/// 有真实冲突的仓库：两个分支改同一个文件后合并失败。
fn git_conflict_fixture() -> layout::TestDir {
    let dir = layout::TestDir::new();
    let repo = dir.0.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let run = |args: &[&str], expect_success: bool| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_SYSTEM", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("Git 面板测试需要本机 git");
        if expect_success {
            assert!(output.status.success(), "git {args:?}");
        } else {
            assert!(!output.status.success(), "git {args:?} 应当失败");
        }
        output
    };
    run(&["init", "-q", "."], true);
    run(&["config", "user.name", "t"], true);
    run(&["config", "user.email", "t@t"], true);
    std::fs::write(repo.join("tracked.txt"), b"base\n").unwrap();
    run(&["add", "tracked.txt"], true);
    run(&["commit", "-qm", "init"], true);
    let branch = String::from_utf8_lossy(&run(&["symbolic-ref", "--short", "HEAD"], true).stdout).trim().to_string();
    run(&["checkout", "-q", "-b", "feature"], true);
    std::fs::write(repo.join("tracked.txt"), b"theirs\n").unwrap();
    run(&["commit", "-qam", "theirs"], true);
    run(&["checkout", "-q", &branch], true);
    std::fs::write(repo.join("tracked.txt"), b"ours\n").unwrap();
    run(&["commit", "-qam", "ours"], true);
    run(&["merge", "feature"], false);
    dir
}

#[test]
fn git_panel_resolves_a_conflict_from_the_sidebar() {
    let dir = git_conflict_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let snapshot = app.git.snapshot.as_ref().unwrap();
    assert_eq!(snapshot.counts.conflicted, 1, "{:?}", snapshot.counts.describe());
    let index = snapshot.entries.iter().position(|entry| entry.conflicted()).unwrap();
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    click(&mut app, 6, git_row(index));
    assert_eq!(app.git.selected, Some(index));
    // 选中冲突条目后第三列直接显示“解决”，点进去选保留哪一侧。
    assert_eq!(app.git.view(12, 0).buttons[2], "解决");
    // 冲突条目点“暂存”位置进的是解决页，不会直接暂存冲突内容。
    click(&mut app, 2 * (r.w / 9) + 4, 1);
    assert_eq!(app.git.resolve, Some(index));
    assert_eq!(app.git.view(12, 0).buttons[1], "保留我方");
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_RESOLVE_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 提交在冲突未解决前仍被拦下：不打开输入框，只给一句原因。
    assert!(app.git.open_commit());
    assert!(!app.git.capturing());
    assert!(app.git.write_note.as_deref().is_some_and(|note| note.contains("冲突")), "{:?}", app.git.write_note);
    // “保留我方”写回工作区并标记已解决。
    click(&mut app, r.w / 4 + 4, 1);
    wait(&mut app, |a| a.git.snapshot.as_ref().is_some_and(|s| s.counts.conflicted == 0));
    assert!(app.git.resolve.is_none(), "解决完回到列表");
    assert_eq!(std::fs::read_to_string(repo.join("tracked.txt")).unwrap(), "ours\n");
    // 冲突清掉之后可以正常打开提交输入。
    assert!(app.git.open_commit());
    assert!(app.git.capturing());
    assert!(app.git.capture_key(Key::Escape, Mods::default(), app.driver.notify.clone()));
    // 关栏释放全部额度。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
}
/// 端到端：右栏切分支。入口（“分支”按钮）→ 选中 → 二次确认 → 真实 git 换了 HEAD。
#[test]
fn git_panel_switches_branches_from_the_sidebar() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let branch = |name: &str| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["symbolic-ref", "--short", "HEAD"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), name, "HEAD 停在 {name}");
    };
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git").arg("-C").arg(&repo).args(args).status().unwrap();
        assert!(status.success(), "git {args:?}");
    };
    run(&["branch", "feature"]);
    let start = String::from_utf8_lossy(
        &std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["symbolic-ref", "--short", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 列表页九列：刷新 / 差异 / 暂存 / 全部暂存 / 提交 / 拉取 / 推送 / 分支 / 历史。
    assert_eq!(app.git.button_count(), 9);
    click(&mut app, 7 * (r.w / 9) + 4, 1);
    assert!(app.git.branches_open, "{:?}", app.git.write_note);
    wait(&mut app, |a| a.git.branches.is_some() || a.git.branches_error.is_some());
    let list = app.git.branches.as_ref().unwrap();
    assert!(
        list.branches.iter().any(|branch| branch.name == "feature"),
        "{:?}",
        list.branches.iter().map(|b| &b.name).collect::<Vec<_>>()
    );
    let index = list.branches.iter().position(|branch| branch.name == "feature").unwrap();
    assert_eq!(app.git.button_count(), 5);
    // 导出一帧供人工核对分支页排版（窄侧栏里“●”与长名字是否被裁）。
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_BRANCH_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 点 feature 那一行选中它。
    click(&mut app, 6, git_panel::LIST_TOP + index);
    assert_eq!(app.git.branch_selected, Some(index));
    // 第一次点“切到”只进入确认态，HEAD 不动（分支页五列：刷新/切到/新建/删除/返回）。
    click(&mut app, r.w / 5 + 4, 1);
    assert!(app.git.branch_pending.is_some());
    assert!(app.git.write_note.as_deref().is_some_and(|note| note.contains("再点一次")));
    branch(&start);
    // 再点一次才执行：HEAD 换成 feature，列表与状态一起刷新。
    click(&mut app, r.w / 5 + 4, 1);
    wait(&mut app, |a| {
        a.git.branches.as_ref().is_some_and(|list| list.branches.iter().any(|b| b.name == "feature" && b.current))
    });
    branch("feature");
    assert!(
        app.git.write_note.as_deref().is_some_and(|note| note.contains("已切到 feature")),
        "{:?}",
        app.git.write_note
    );
    // 返回列表页后状态行显示新分支。
    click(&mut app, 4 * (r.w / 5) + 4, 1);
    assert!(!app.git.branches_open);
    wait(&mut app, |a| a.git.snapshot.as_ref().is_some_and(|s| s.head.describe().contains("feature")));
    // 关栏释放额度：分支列表、快照与目录票据都要还回去。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
    assert!(app.git.branches.is_none());
}

#[test]
fn git_panel_stages_everything_and_creates_then_deletes_a_branch() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let head = || {
        String::from_utf8_lossy(
            &std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["symbolic-ref", "--short", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string()
    };
    let start = head();
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 第四槽“全部暂存”：不选条目也能把改动与未跟踪文件一次放进索引。
    assert_eq!(app.git.button_count(), 9);
    click(&mut app, 3 * (r.w / 9) + 4, 1);
    wait(&mut app, |a| a.git.snapshot.as_ref().is_some_and(|s| s.counts.unstaged == 0 && s.counts.untracked == 0));
    assert!(app.git.write_note.as_deref().is_some_and(|note| note.contains("已全部暂存")), "{:?}", app.git.write_note);
    // 进分支页，新建一个分支：输入名字后 Enter 直接新建并切过去。
    click(&mut app, 7 * (r.w / 9) + 4, 1);
    assert!(app.git.branches_open, "{:?}", app.git.write_note);
    wait(&mut app, |a| a.git.branches.is_some() || a.git.branches_error.is_some());
    assert_eq!(app.git.button_count(), 5);
    click(&mut app, 2 * (r.w / 5) + 4, 1);
    assert!(app.git.capturing(), "{:?}", app.git.write_note);
    for c in "topic".chars() {
        app.event(Event::Key { key: Key::Char(c), mods: Mods::default() });
    }
    app.event(Event::Key { key: Key::Enter, mods: Mods::default() });
    wait(&mut app, |a| {
        a.git.branches.as_ref().is_some_and(|list| list.branches.iter().any(|b| b.name == "topic" && b.current))
    });
    assert_eq!(head(), "topic");
    // 写操作结束前按钮只会提示“请等它结束”，先等它落地再点下一步。
    wait(&mut app, |a| !a.git.write_loading);
    // 回到原分支后删掉 topic：两次点击，第二次才执行。
    let index = app.git.branches.as_ref().unwrap().branches.iter().position(|b| b.name == start).unwrap();
    click(&mut app, 6, git_panel::LIST_TOP + index);
    assert_eq!(app.git.branch_selected, Some(index));
    click(&mut app, r.w / 5 + 4, 1);
    assert!(app.git.branch_pending.is_some(), "{:?}", app.git.write_note);
    click(&mut app, r.w / 5 + 4, 1);
    // 以真实 HEAD 为准：快照可能还是上一轮的结果。
    wait(&mut app, |_| head() == start);
    // 分支列表也要跟上：否则“当前分支”还停在 topic 上，删除会被拒。
    wait(&mut app, |a| {
        a.git.branches.as_ref().is_some_and(|list| list.branches.iter().any(|b| b.name == start && b.current))
    });
    wait(&mut app, |a| !a.git.write_loading);
    let index = app.git.branches.as_ref().unwrap().branches.iter().position(|b| b.name == "topic").unwrap();
    click(&mut app, 6, git_panel::LIST_TOP + index);
    click(&mut app, 3 * (r.w / 5) + 4, 1);
    assert!(app.git.delete_pending.is_some(), "{:?}", app.git.write_note);
    click(&mut app, 3 * (r.w / 5) + 4, 1);
    wait(&mut app, |a| a.git.branches.as_ref().is_some_and(|list| !list.branches.iter().any(|b| b.name == "topic")));
    assert!(
        app.git.write_note.as_deref().is_some_and(|note| note.contains("已删除分支 topic")),
        "{:?}",
        app.git.write_note
    );
    // 关栏释放额度。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
}

#[test]
fn metadata_changes_refresh_the_git_panel_without_waiting_for_the_cycle() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    // 周期复查拉到 60 秒：下面那次刷新只可能来自仓库元数据指纹。
    app.driver.config.git.refresh_seconds = 60.0;
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some());
    assert_eq!(app.git.snapshot.as_ref().unwrap().counts.staged, 0);
    // 在“终端里”暂存：只动 .git/index，工作树里的文件没变。
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["add", "tracked.txt"])
        .status()
        .expect("Git 面板测试需要本机 git");
    assert!(status.success());
    wait(&mut app, |a| a.git.snapshot.as_ref().is_some_and(|s| s.counts.staged == 1));
    assert_eq!(app.git.snapshot.as_ref().unwrap().counts.unstaged, 0);
    // 工作树改动不碰元数据：仍要等周期复查，指纹不该把它误报成“立刻变了”。
    std::fs::write(repo.join("tracked.txt"), b"two\n").unwrap();
    app.tick();
    assert_eq!(app.git.snapshot.as_ref().unwrap().counts.unstaged, 0, "工作树改动只靠周期复查");
}

#[test]
fn git_panel_reads_the_active_directory_opens_diffs_and_releases_when_closed() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    assert!(app.right && app.right_page == RightPage::Git);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let snapshot = app.git.snapshot.as_ref().unwrap();
    // macOS 的临时目录是 /var → /private/var 的符号链接，git 报告的是解析后的路径。
    assert_eq!(snapshot.root, repo.canonicalize().unwrap());
    assert_eq!(snapshot.counts.unstaged, 1);
    assert_eq!(snapshot.counts.untracked, 1);
    assert_eq!(snapshot.counts.staged, 0);
    assert!(app.git.bytes() > 0);
    let view = app.git.view(12, 0);
    assert!(view.headline[0].contains("repo"), "{:?}", view.headline);
    assert!(view.content.iter().any(|(text, _)| text.starts_with(" M tracked.txt")));
    assert!(view.content.iter().any(|(text, _)| text == "?? new file.txt"));
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    let index = app
        .git
        .snapshot
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|entry| entry.path.as_os_str() == "tracked.txt")
        .unwrap();
    click(&mut app, 6, git_row(index));
    assert_eq!(app.git.selected, Some(index));
    assert!(!app.git.diff_open);
    // 选中只是高亮；“差异”按钮（第二列）才真正打开这一条的 diff。
    click(&mut app, r.w / 6 + 4, 1);
    wait(&mut app, |a| a.git.diff.is_some() || a.git.diff_error.is_some());
    let diff = app.git.diff.as_ref().unwrap();
    assert!(diff.text.contains("+changed"), "{}", diff.text);
    assert!(app.git.diff_open);
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_DIFF_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // “返回”回到列表，diff 释放但快照保留。
    click(&mut app, 2 * (r.w / 3) + 4, 1);
    assert!(!app.git.diff_open);
    assert!(app.git.diff.is_none());
    assert!(app.git.snapshot.is_some());
    // 切到状态页：保留结果但停止查询。
    click(&mut app, r.w / 6, 0);
    assert_eq!(app.right_page, RightPage::Status);
    app.tick();
    assert!(app.git.deadline().is_none());
    assert!(app.git.snapshot.is_some());
    // 回到 Git 页后立即重排刷新。
    click(&mut app, r.w / 2, 0);
    assert_eq!(app.right_page, RightPage::Git);
    assert!(app.git.deadline().is_some());
    // 关掉右栏：取消任务并释放快照、diff 与目录票据。
    app.action(Action::ToggleRightSidebar);
    assert!(!app.right);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
    assert!(app.git.snapshot.is_none());
}
#[test]
fn git_panel_reads_commit_history_and_one_commit_stat() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 列表页九列：最后一列是“历史”。
    click(&mut app, 8 * (r.w / 9) + 4, 1);
    assert!(app.git.log_open, "{:?}", app.git.write_note);
    wait(&mut app, |a| a.git.log.is_some() || a.git.log_error.is_some());
    let log = app.git.log.as_ref().unwrap();
    assert!(log.commits.iter().any(|commit| commit.subject == "init"), "{:?}", log.commits.len());
    assert_eq!(app.git.button_count(), 2);
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_LOG_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 点第一行看它的 --stat。
    click(&mut app, 6, git_panel::LIST_TOP);
    wait(&mut app, |a| a.git.log_stat.is_some() || a.git.log_stat_error.is_some());
    let stat = app.git.log_stat.as_ref().and_then(|log| log.stat.clone()).unwrap_or_default();
    assert!(stat.contains("init"), "{stat}");
    assert!(app.git.log_stat_open);
    // 返回历史列表，再返回变更列表。
    click(&mut app, r.w / 2 + 4, 1);
    assert!(!app.git.log_stat_open && app.git.log_open);
    click(&mut app, r.w / 2 + 4, 1);
    assert!(!app.git.log_open);
    assert!(app.git.log.is_none(), "退出历史页要释放列表");
}

#[test]
fn git_panel_discards_a_worktree_change_after_a_second_click() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 状态页八个槽位，差异页四个槽位：按当前页取列宽。
    let status_slot = |index: usize| index * (r.w / 9) + 4;
    let slot = |index: usize| index * (r.w / 4) + 4;
    let index = app
        .git
        .snapshot
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|entry| entry.path.as_os_str() == "tracked.txt")
        .unwrap();
    click(&mut app, 6, git_row(index));
    click(&mut app, status_slot(1), 1);
    wait(&mut app, |a| a.git.diff_open);
    assert_eq!(app.git.view(6, 0).buttons[3], "撤销");
    // 第一次点击只进入确认态：文件内容不变。
    click(&mut app, slot(3), 1);
    assert!(app.git.discard_pending.is_some());
    assert_eq!(std::fs::read(repo.join("tracked.txt")).unwrap(), b"one\nchanged\n");
    // 第二次点击才真正撤销：工作区回到索引里的内容。
    click(&mut app, slot(3), 1);
    // git 恢复文件时可能先删后建：轮询期间读不到不算失败，最终内容在下面断言。
    wait(&mut app, |_| std::fs::read(repo.join("tracked.txt")).is_ok_and(|bytes| bytes == b"one\n"));
    assert_eq!(std::fs::read(repo.join("tracked.txt")).unwrap(), b"one\n");
    wait(&mut app, |a| {
        a.git
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.entries.iter().any(|entry| entry.path.as_os_str() == "tracked.txt"))
    });
    assert!(app.git.write_note.as_deref().is_some_and(|note| note.contains("已撤销")), "{:?}", app.git.write_note);
}

#[test]
fn git_panel_stages_and_commits_through_the_sidebar() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 按钮六列等分：刷新 / 差异 / 暂存 / 提交 / 拉取 / 推送。
    let slot = |index: usize| index * (r.w / 9) + 4;
    let index = app
        .git
        .snapshot
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .position(|entry| entry.path.as_os_str() == "new file.txt")
        .unwrap();
    click(&mut app, 6, git_row(index));
    assert_eq!(app.git.view(6, 0).buttons[2], "暂存");
    click(&mut app, slot(2), 1);
    wait(&mut app, |a| {
        a.git.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.entries.iter().any(|entry| entry.path.as_os_str() == "new file.txt" && entry.fully_staged())
        })
    });
    assert!(app.git.write_note.as_deref().is_some_and(|note| note.contains("已暂存")), "{:?}", app.git.write_note);
    // 已经全部进入索引的条目：同一个按钮变成“取消暂存”。
    assert_eq!(app.git.view(6, 0).buttons[2], "取消暂存");
    // 打开提交输入，输入法结果与按键都由面板吃掉，不进入终端。
    click(&mut app, slot(4), 1);
    assert!(app.git.capturing());
    // 输入打开时按钮只有两列：右半是“取消”，点它就放弃这次提交。
    click(&mut app, r.w / 2 + 4, 1);
    assert!(!app.git.capturing());
    assert!(app.git.write_note.is_none());
    click(&mut app, slot(4), 1);
    assert!(app.git.capturing());
    assert!(app.event(Event::Text("提交自右栏".into())));
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_COMMIT_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    assert!(app.event(Event::Key { key: Key::Enter, mods: Mods::default() }));
    assert!(!app.git.capturing());
    // 提交后这个文件不再出现在状态里；夹具里另一个改动仍在，所以只看这一条。
    wait(&mut app, |a| {
        a.git
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.entries.iter().all(|entry| entry.path.as_os_str() != "new file.txt"))
    });
    let log =
        std::process::Command::new("git").arg("-C").arg(&repo).args(["log", "-1", "--pretty=%s"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "提交自右栏");
    // 写操作的结局进通知中心：暂存与提交各一条，固定文案不含路径或提交正文。
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "Git · 暂存完成"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "Git · 提交完成"), "{texts:?}");
    assert!(texts.iter().all(|text| !text.contains("new file.txt") && !text.contains("提交自右栏")));
    // 关闭右栏：写任务已结束，快照与票据全部归还。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
    assert!(app.git.write_note.is_none());
}

/// 带本地裸仓库上游的夹具：拉取/推送全走文件路径，不需要网络或凭据。
fn git_remote_fixture() -> (layout::TestDir, PathBuf, PathBuf) {
    let dir = layout::TestDir::new();
    let repo = dir.0.join("repo");
    let bare = dir.0.join("remote.git");
    std::fs::create_dir(&repo).unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(cwd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_SYSTEM", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .expect("Git 面板测试需要本机 git");
        assert!(status.success(), "git {args:?}");
    };
    git(&dir.0, &["init", "-q", "--bare", "remote.git"]);
    git(&repo, &["init", "-q", "."]);
    git(&repo, &["config", "user.name", "t"]);
    git(&repo, &["config", "user.email", "t@t"]);
    std::fs::write(repo.join("tracked.txt"), b"one\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-qm", "init"]);
    git(&repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git(&repo, &["push", "-q", "-u", "origin", "HEAD"]);
    (dir, repo, bare)
}

#[test]
fn git_panel_pushes_only_after_a_second_click_and_reports_the_outcome() {
    let (_dir, repo, bare) = git_remote_fixture();
    std::fs::write(repo.join("tracked.txt"), b"one\npushed\n").unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_SYSTEM", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .expect("Git 面板测试需要本机 git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["commit", "-qam", "本地提交"]);
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    // 六列等分：刷新 / 差异 / 暂存 / 提交 / 拉取 / 推送。
    let slot = |index: usize| index * (r.w / 9) + 4;
    // 第一次点击只进入确认态，不执行任何 git 命令。
    click(&mut app, slot(6), 1);
    assert!(app.git.pending.is_some());
    let note = app.git.write_note.clone().unwrap_or_default();
    assert!(note.contains("再点一次") && note.contains("推送"), "{note}");
    assert!(!app.git.write_loading);
    force_draw(&mut app);
    if let Some(path) = std::env::var_os("CONGMINAL_GIT_CONFIRM_PREVIEW_PATH") {
        let mut ppm = format!("P6\n{} {}\n255\n", app.frame.width, app.frame.height).into_bytes();
        for &pixel in &app.frame.pixels {
            ppm.extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        std::fs::write(path, ppm).unwrap();
    }
    // 第二次点击才真正推送；上游分支指向本地 HEAD。
    click(&mut app, slot(6), 1);
    wait(&mut app, |a| !a.git.write_loading && a.git.write_note.is_some());
    assert!(app.git.write_note.as_deref().unwrap_or("").contains("已推送"), "{:?}", app.git.write_note);
    let head = std::process::Command::new("git").arg("-C").arg(&repo).args(["rev-parse", "HEAD"]).output().unwrap();
    let remote = std::process::Command::new("git")
        .arg("-C")
        .arg(&bare)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&remote.stdout).trim(),
        String::from_utf8_lossy(&head.stdout).trim(),
        "推送后上游应指向本地 HEAD"
    );
    // 结局进通知中心：固定文案，不含路径或提交正文。
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "Git · 推送完成"), "{texts:?}");
    // 关闭右栏：写任务已结束，快照与票据全部归还。
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
}

#[test]
fn git_panel_pulls_after_a_second_click_and_fast_forwards() {
    let (_dir, repo, bare) = git_remote_fixture();
    // 另一个克隆往上游推一个提交，工作仓库应当快进拿到它。
    let other = _dir.0.join("other");
    std::fs::create_dir(&other).unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(cwd)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_CONFIG_SYSTEM", if cfg!(windows) { "NUL" } else { "/dev/null" })
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .status()
            .expect("Git 面板测试需要本机 git");
        assert!(status.success(), "git {args:?}");
    };
    git(&other, &["clone", "-q", bare.to_str().unwrap(), "."]);
    git(&other, &["config", "user.name", "t"]);
    git(&other, &["config", "user.email", "t@t"]);
    std::fs::write(other.join("from-other.txt"), b"o\n").unwrap();
    git(&other, &["add", "from-other.txt"]);
    git(&other, &["commit", "-qm", "other"]);
    git(&other, &["push", "-q", "origin", "HEAD"]);
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some() || a.git.error.is_some());
    let r = app.right_rect;
    let h = app.driver.renderer.panel_cell().1;
    let click = |app: &mut Workspace, x: usize, row: usize| {
        let (x, y) = git_pointer(app, r, x, row, h);
        assert!(app.event(Event::MouseDown { button: MouseButton::Left, x, y, mods: Mods::default() }));
        assert!(app.event(Event::MouseUp { button: MouseButton::Left, x, y, mods: Mods::default() }));
    };
    let slot = |index: usize| index * (r.w / 9) + 4;
    click(&mut app, slot(5), 1);
    let note = app.git.write_note.clone().unwrap_or_default();
    assert!(note.contains("再点一次") && note.contains("拉取"), "{note}");
    click(&mut app, slot(5), 1);
    wait(&mut app, |a| !a.git.write_loading && a.git.write_note.is_some());
    assert!(app.git.write_note.as_deref().unwrap_or("").contains("已拉取"), "{:?}", app.git.write_note);
    assert!(repo.join("from-other.txt").exists(), "快进后应拿到上游文件");
    let texts: Vec<String> = app.driver.notifications.recent_notices().map(|notice| notice.text()).collect();
    assert!(texts.iter().any(|text| text == "Git · 拉取完成"), "{texts:?}");
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
}

#[test]
fn git_panel_reports_missing_tool_and_disabled_config_without_starting_work() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo);
    app.driver.config.git.program = Some(PathBuf::from("/congminal-nonexistent-git"));
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.view(6, 0).headline.iter().any(|line| line.contains("git 可执行程序")));
    assert!(app.git.snapshot.is_none() && app.git.diff.is_none());
    // 目录票据仍保留（用于重试），关闭右栏后必须全部归还。
    assert!(app.git.bytes() > 0);
    app.action(Action::ToggleRightSidebar);
    app.tick();
    assert_eq!(app.git.bytes(), 0);
    app.driver.config.git.enabled = false;
    app.action(Action::ShowGitPanel);
    app.tick();
    let view = app.git.view(6, 0);
    assert!(view.headline[0].contains("已停用"), "{:?}", view.headline);
    assert_eq!(app.git.bytes(), 0);
    assert!(app.git.deadline().is_none());
}

#[test]
fn git_find_navigates_only_current_snapshot_without_writing() {
    let dir = git_fixture();
    let repo = dir.0.join("repo");
    let mut app = workspace();
    app.driver.config.shell.working_directory = Some(repo.clone());
    app.width = 1200;
    app.height = 700;
    app.action(Action::ShowGitPanel);
    wait(&mut app, |a| a.git.snapshot.is_some());
    let index = app.git.snapshot.as_ref().unwrap().entries.iter().position(|e| e.label.contains("new file")).unwrap();
    app.action(Action::GitFind);
    app.event(Event::Text("new file".into()));
    key(&mut app, Key::Enter);
    assert_eq!(app.git.selected, Some(index));
    app.git_jump(app.git.owner, app.git.revision().wrapping_add(1), 0);
    assert_eq!(app.git.selected, Some(index));
    assert!(app.git.open_log(app.driver.notify.clone()));
    wait(&mut app, |a| a.git.log.is_some());
    app.action(Action::GitFind);
    app.event(Event::Text("init".into()));
    key(&mut app, Key::Enter);
    wait(&mut app, |a| a.git.log_stat.is_some());
    assert_eq!(std::fs::read(repo.join("tracked.txt")).unwrap(), b"one\nchanged\n");
    assert_eq!(app.git.snapshot.as_ref().unwrap().counts.staged, 0);
}
