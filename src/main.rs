//! congminal：一个从零手写的跨平台终端模拟器。
//!
//! 数据流：
//!
//! ```text
//!  键盘 ──> platform ──Event::Key──> input::encode ──字节──> pty ──> shell
//!                                                                     │
//!  屏幕 <── platform <──像素── render <──网格── term <──动作── vt <──字节┘
//! ```
//!
//! PTY 读线程收到数据后放进共享缓冲区，再用 `Waker` 叫醒主线程的事件循环。
//! 配置文件由另一个线程盯着，改动后同样通过 `Waker` 通知主线程重新加载。

// 发布版不要弹出额外的控制台窗口
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod action;
mod config;
mod font;
mod git;
mod graphics;
mod hash;
mod image;
mod input;
mod launcher;
mod links;
mod local_directory;
mod monitor;
mod mouse;
mod notifications;
mod open;
mod path_text;
#[cfg(test)]
mod perf_bench;
mod platform;
mod process_launch;
mod pty;
mod render;
mod resolve;
mod resources;
mod search;
mod selection;
mod session;
// 协议接口还供 helper/互操作验收使用，预览主程序只使用其中一部分。
mod runtime;
#[cfg_attr(not(test), allow(dead_code))]
#[cfg(any(test, feature = "sftp"))]
mod sftp;
mod shell;
mod shell_integration;
mod ssh;
mod tasks;
mod term;
mod text;
mod tools;
mod ui;
mod vt;
mod workspace;

use action::{Action, Focus, FocusTarget};
use config::{Config, FontConfig};
use font::Fonts;
use input::{Key, Mods};
use platform::{App, ClipboardRequest, Event, MouseButton, ScrollDelta, Window};
use pty::flow::INPUT_LIMIT;
use render::{Damage, Framebuffer, Renderer};
use selection::{Kind, Point, Selection};
use session::{Notify, Session};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tasks::{Cancellation, LatestTask, TaskStats};
use term::{MouseMode, Terminal};

/// 两帧之间至少隔这么久（最多每秒 120 帧）。输出很快时，多出来的数据攒到下一帧一起画。
const FRAME_INTERVAL: Duration = Duration::from_millis(8);
/// 程序开着同步输出（2026）最多等这么久就照常显示，免得程序出错时屏幕一直不更新
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);

/// 两次点击间隔小于这个时间、并且在同一个格子上，算作双击（三击）
const MULTI_CLICK_INTERVAL: Duration = Duration::from_millis(400);
/// 光标闪烁的半个周期：亮 530 ms、灭 530 ms（和 xterm 的默认节奏一致）。
const CURSOR_BLINK_MS: u64 = 530;

mod app;
use app::Congminal;

#[cfg(all(test, unix))]
use app::settings::watch_config_with;
use app::settings::{apply_runtime_settings, palette_from, watch_config};

/// CONGMINAL_SCALE 可以覆盖系统报告的缩放比例
fn scale_override() -> Option<f64> {
    std::env::var("CONGMINAL_SCALE").ok()?.parse::<f64>().ok().filter(|n| n.is_finite() && (0.25..=8.0).contains(n))
}

/// 用户显式写了 `--config` 时，文件不存在要报错：否则会静悄悄跑在默认配置上。
/// 默认路径（`~/.config/congminal/congminal.toml`）不存在是正常的，不报。
fn check_explicit_config(explicit: bool, path: Option<&Path>) -> Result<(), String> {
    match path {
        Some(path) if explicit && !path.exists() => Err(format!("配置文件不存在：{}", path.display())),
        _ => Ok(()),
    }
}

fn run(config_path: Option<PathBuf>, project_key: Option<String>) -> Result<(), String> {
    let (mut config, mut config_warnings) = Config::load(config_path.as_deref());
    resources::initialize(
        config.memory.managed_mib.saturating_mul(1024 * 1024),
        config.memory.mapped_font_mib.saturating_mul(1024 * 1024),
    )
    .map_err(|error| error.to_string())?;
    let _runtime_owner = runtime::initialize().map_err(|error| format!("无法创建后台线程回收器：{error}"))?;
    config.admit_connections(&mut config_warnings);
    let (cols, rows) = (config.window.columns, config.window.rows);
    let renderer_choice = config.window.renderer;

    // 加载字体要扫描系统字体目录，只做一次；除非窗口实际所在屏幕的缩放比例和预估的不一样
    let mut initial: Option<(f64, Renderer)> = None;
    let mut window = Window::new("congminal", |scale| {
        let scale = scale_override().unwrap_or(scale);
        let renderer = Renderer::new(&config, scale);
        let size = renderer.pixel_size(cols, rows);
        initial = Some((scale, renderer));
        size
    })?;
    let scale = scale_override().unwrap_or(window.scale_factor());
    let renderer = match initial {
        Some((initial_scale, renderer)) if initial_scale == scale => renderer,
        _ => Renderer::new(&config, scale),
    };

    let wake_pending = Arc::new(AtomicBool::new(false));
    // 其他线程往 inbox 里放东西之后调用它叫醒主线程
    let notify: Notify = {
        let wake_pending = wake_pending.clone();
        let waker = window.waker();
        Arc::new(move || {
            if !wake_pending.swap(true, Ordering::SeqCst) {
                waker.wake();
            }
        })
    };
    let project = project_key.and_then(|key| {
        config.restore_layout = false;
        match workspace::projects::Project::load(config_path.as_deref(), &key, &config) {
            Ok(p) => Some(p),
            Err(e) => {
                config_warnings.push(e);
                None
            }
        }
    });
    let session = if let Some(p) = &project {
        Session::spawn_with(&config, &p.first_shell(&config), cols, rows, notify.clone())
            .or_else(|_| Session::spawn(&config, notify.clone()))?
    } else {
        Session::spawn(&config, notify.clone())?
    };
    let mut app = Congminal::new(config, config_path, renderer, scale, session, wake_pending, notify);
    if let Some(path) = app.config_path.clone() {
        let changed = app.config_changed.clone();
        let notify = app.notify.clone();
        if let Err(error) = watch_config(path, app.watcher_cancel.clone(), move || {
            changed.store(true, Ordering::Release);
            notify();
        }) {
            config_warnings.push(format!("无法监视配置文件：{error}"));
        }
    }
    platform::set_option_as_alt(app.config.option_as_alt);
    {
        let warnings = app.renderer.take_font_warnings();
        let config_warnings: Vec<String> = config_warnings.into_iter().map(|w| format!("配置文件：{w}")).collect();
        app.show_warnings(&config_warnings);
        app.show_warning_refs(warnings.iter());
    }

    let mut workspace = workspace::Workspace::new(app)?;
    if let Some(p) = project {
        p.stage(&mut workspace);
    }
    window.set_renderer(renderer_choice);
    window.run(&mut workspace);
    workspace.finish_persistence();
    drop(workspace);
    Ok(())
}

const HELP: &str = "congminal：从零手写的终端模拟器

用法：congminal [选项]

选项：
  --project <p-项目名|t-模板名>   在新窗口打开工作区快照
  --config <路径>    使用指定的配置文件
  --print-config     打印带注释的默认配置（可以保存成配置文件再修改）
  --print-shell-integration <bash|zsh>
                     打印可选的 shell 集成脚本（OSC 133 标记、目录上报与提示符美化）
  -h, --help         显示这份帮助
  -V, --version      显示版本号

配置文件默认位置：";

/// 打印 shell 集成脚本并退出；缺参数或不认识的 shell 都以退出码 2 结束。
fn print_shell_integration(shell: Option<&str>) -> ! {
    let Some(shell) = shell else {
        eprintln!("congminal: --print-shell-integration 后面要跟 {}", shell_integration::SHELLS.join(" 或 "));
        std::process::exit(2);
    };
    match shell_integration::script(shell) {
        Some(text) => {
            print!("{text}");
            std::process::exit(0);
        }
        None => {
            eprintln!("congminal: 不支持的 shell“{shell}”，可选：{}", shell_integration::SHELLS.join("、"));
            std::process::exit(2);
        }
    }
}

fn main() {
    // 内部目录协议使用原字节 stdin；在配置、窗口或线程初始化之前分流。
    #[cfg(all(feature = "directory-helper", unix))]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new(local_directory::isolated::FLAG)) {
        std::process::exit(local_directory::isolated::child_mode(std::env::args_os().skip(2)));
    }
    let mut config_path = Config::default_path();
    // 用户显式写了 --config 时，文件不存在要报错：否则会静悄悄跑在默认配置上。
    let mut project_key = None;
    let mut explicit_config = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            resolve::FLAG => std::process::exit(resolve::child_mode(args)),
            "--print-config" => {
                print!("{}", config::EXAMPLE);
                return;
            }
            "--print-shell-integration" => print_shell_integration(args.next().as_deref()),
            _ if arg.starts_with("--print-shell-integration=") => {
                print_shell_integration(Some(&arg["--print-shell-integration=".len()..]))
            }
            "-h" | "--help" => {
                let default = Config::default_path().map(|p| p.display().to_string()).unwrap_or_default();
                println!("{HELP}{default}");
                return;
            }
            "-V" | "--version" => {
                println!("congminal {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--project" => {
                project_key = Some(args.next().unwrap_or_else(|| {
                    eprintln!("congminal: 请指定项目名");
                    std::process::exit(2)
                }));
            }
            "--config" => match args.next() {
                Some(path) => {
                    config_path = Some(PathBuf::from(path));
                    explicit_config = true;
                }
                None => {
                    eprintln!("congminal: --config 后面要跟配置文件的路径");
                    std::process::exit(2);
                }
            },
            _ if arg.starts_with("--config=") => {
                config_path = Some(PathBuf::from(&arg["--config=".len()..]));
                explicit_config = true;
            }
            // 从 Finder 启动时 macOS 可能会加上这个参数
            _ if arg.starts_with("-psn_") => {}
            _ => {
                eprintln!("congminal: 不认识的参数“{arg}”，用 --help 查看用法");
                std::process::exit(2);
            }
        }
    }

    if let Err(message) = check_explicit_config(explicit_config, config_path.as_deref()) {
        eprintln!("congminal: {message}");
        std::process::exit(2);
    }

    if let Err(e) = run(config_path, project_key) {
        eprintln!("congminal: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod cli_tests;

#[cfg(all(test, unix))]
mod integration_tests;
