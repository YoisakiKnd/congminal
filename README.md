# congminal

用 Rust 编写的跨平台终端模拟器，提供多标签、分屏、SSH/SFTP、Git、状态监控和通知。窗口与界面直接使用 Cocoa/AppKit、Win32、X11，终端和侧栏由自有软件渲染器绘制。

当前稳定版 **[v0.3.0](https://github.com/YoisakiKnd/congminal/releases/tag/v0.3.0)**，提供带完整 GPL 许可的 macOS、Windows、Linux 安装包和 SHA256。首个正式版 v0.1.0 的功能与性能验收见 [正式版记录](https://github.com/YoisakiKnd/congminal/blob/v0.2.2/docs/evaluations/v0.1.0/README.md)。

## 安装和运行

从 Releases 下载对应平台的包，解压后保留主程序旁的 `congminal-ssh-helper`（Windows 为 `.exe`）。helper 用于 SFTP 认证；Windows 还用它调用系统文件打开接口。Windows 请完整保留 `conpty.dll`、`x64/OpenConsole.exe` 和对应许可，图片传输需要包内的新版 ConPTY。

| 平台 | 要求与启动方式 |
| --- | --- |
| macOS | macOS 11 或更新；通用包支持 Apple 芯片与 Intel。将 `.app` 放到应用程序目录后打开。发布包仅临时签名，尚无 Apple 开发者签名和公证，首次打开需按系统提示允许。 |
| Windows | Windows 10 1809 或更新；完整解压后运行 `congminal.exe`，附带固定版本的微软 ConPTY。 |
| Linux | X11，Wayland 桌面通过 XWayland；运行 `./congminal`，或用 `./install-linux.sh` 安装当前用户的桌面入口和图标。CI 包在 Ubuntu 上构建，旧发行版可能不满足其 glibc 要求。 |

通过个人 Homebrew tap 安装（macOS）：

```sh
brew tap YoisakiKnd/tap
brew install --cask YoisakiKnd/tap/congminal
```

通过个人 Scoop bucket 安装（Windows x86_64）：

```powershell
scoop bucket add yoisaki https://github.com/YoisakiKnd/scoop-bucket
scoop install yoisaki/congminal
```

两种方式都保留 SFTP helper；Homebrew 将许可放在应用包内，Scoop 随安装目录保留。SSH/OpenSSH 要求仍按下文配置，macOS 首次运行仍需系统允许。

源码构建需要 Rust **1.88+**。Linux 编译需 X11 开发库（Debian/Ubuntu 为 `libx11-dev`）；其他平台使用系统 SDK。

```sh
cargo run --release
cargo install --path . --bins
```

Windows 源码构建需先执行 `python ci/fetch-conpty.py --destination target/debug --destination target/release`，再构建运行；发布 CI 额外核验 NuGet 签名。程序不会自行下载运行时。Windows 上用 `cargo install` 时需把上述 DLL 和 `x64` 子目录一并复制到安装目录；缺少时使用系统 ConPTY，旧版可能丢弃图片数据。

默认构建包含 SFTP 和 helper；仅需本地终端时可用 `cargo build --release --no-default-features --bin congminal`。旧 `sftp-preview` 特性保留为 `sftp` 的兼容别名。

本机 macOS 应用包可用 `bash ci/package-macos.sh` 构建，输出到 `target/distributions/`。CI 生成三平台安装包和 SHA256 校验文件。

## 功能

- 终端：UTF-8、宽字符、ANSI/VT 转义序列、真彩色、备用屏、回滚、选区、历史搜索、链接及鼠标上报。
- 图片：三平台支持 Kitty 静态图片的 RGB/RGBA/PNG、分块、zlib、普通放置与 Unicode 占位符，已核对 NakuruMusic 使用的 ratatui-image 11.0.6 输出。
- 工作区：多标签、横纵分屏、左右侧栏、连接配置档；可选保存和恢复布局，恢复时重新启动 shell。
- SSH：复用系统 OpenSSH 配置、密钥与 agent，支持别名、跳板和端口转发。终端认证在终端中进行。
- SFTP：独立文件连接、文件与目录上传/下载、上传断点续传、重命名、创建和删除；目录操作先预览范围。支持临时下载后用系统程序打开，并显式上传编辑结果。
- Git：状态、diff、历史和分支；本地支持暂存、提交、分支操作、冲突处理、快进拉取和推送，写操作由明确点击触发。远程会话的 Git 面板只读。
- 监控：原生 CPU、内存、磁盘和进程采样，面板隐藏或窗口失焦时停止；可配置阈值通知。
- 通知与外观：命令结果、SSH/SFTP、Git 和监控通知；主题、字体回退、编程连字、彩色 emoji、透明度与光标配置。

## 第一次使用

启动后即可输入命令。Windows 默认优先本地 PowerShell 7，再 Windows PowerShell，最后 COMSPEC；已有 `[shell].program` 配置仍优先。macOS 的工作区主修饰键是 **Cmd**，Windows/Linux 是 **Ctrl+Shift**。

三平台默认从用户主目录启动，可用 `[shell] working-directory = "~"` 或其他明确路径配置；若需继承命令行启动目录，设为 `"."`。原生窗口标题固定为 `congminal`，程序上报的标题继续显示在标签页中。

| 操作 | 快捷键 |
| --- | --- |
| 新标签 / 关闭窗格 | 主修饰键 + T / W |
| 左右分屏 / 上下分屏 | 主修饰键 + D / Enter |
| 重命名 / 固定 / 复制启动环境 | 主修饰键 + Alt + R / P / T |
| 按序号切换 / 最近标签 | 主修饰键 + 1 至 8 / 主修饰键 + Alt + M |
| 搜索会话 / 折叠当前标签的会话 | 主修饰键 + Alt + F / B |
| 搜索当前查询在其他窗格中的匹配 | 主修饰键 + Alt + G |
| 快速切换 | 主修饰键 + K，输入标题、目录或连接名称，按 Enter 选择 |
| 清屏 / 编辑器打开指针下的文件 | 主修饰键 + L / 主修饰键 + Alt + O |
| 命令面板 | 主修饰键 + P |
| 切换标签 | Ctrl+Tab / Ctrl+Shift+Tab |
| 聚焦相邻窗格 | 主修饰键 + Alt + 方向键（边缘不循环） |
| 最大化或还原 / 均分 | 主修饰键 + Alt + Z / = |
| 移动分隔线（左、下、上、右） | 主修饰键 + Alt + H / J / K / L |
| 与下一窗格交换 / 移至前后标签 | 主修饰键 + Alt + S / PageUp / PageDown |
| 切换窗格 | Ctrl+PageDown / Ctrl+PageUp |
| 左侧栏 / 右侧栏 | 主修饰键 + B / I |
| 复制 / 粘贴 | 主修饰键 + C / V |
| 历史搜索 | 主修饰键 + F；Enter / Shift+Enter 切换结果，Esc 返回 |
| 字号放大 / 缩小 / 复位 | 主修饰键 + Equal / Minus / 0 |
| 主题预览 / 切换 | 主修饰键 + F5 / F6 |
| 资源快照 | 主修饰键 + F12 |

命令面板中可保存命名工作区或布局模板，从“最近项目与模板”在独立窗口重建。默认只保存布局和焦点。可在 [配置参考](docs/configuration.md#命名工作区) 查看目录、标签名与可信启动配置。

命令面板也可搜索“设置与诊断”“SSH 连接管理”“搜索 Git 面板”和“跨窗格任务通知”。[v0.3.0 发布记录](docs/releases/v0.3.0.md)汇总了改动和待验收平台。

后台窗格有新输出时，标签显示 •。启用 Shell 集成后，✓、!、? 分别表示成功、非零退出和状态未知。聚焦对应窗格后清除提示。

标签栏右端的 + 新建标签，× 或中键关闭整个标签。双击标题重命名，留空恢复自动标题。右键可固定到左侧或复制活动窗格的启动配置。固定后需先取消固定才能关闭标签。标签放不下时可用滚轮浏览。复制会启动新进程，优先使用可读取的本地目录，不重放终端输入。

把文件拖入本地终端可插入转义后的路径。多行粘贴需 Enter 确认，Esc 或失焦取消。右键菜单提供复制、粘贴、查找、分屏和独立的清屏、清除历史操作。

拖动选择、双击选词、三击选行。应用开启鼠标上报时按住 Shift 可以选择文字。滚轮浏览历史，Shift+PageUp/PageDown 翻页。macOS 按 Cmd+单击打开链接，其他平台按 Ctrl+单击。

macOS 和 Linux 本地分屏默认继承当前 Shell 目录，新标签默认使用配置目录。可在 `[workspace]` 中分别设置 `inherit-split-directory` 和 `inherit-tab-directory`。Windows、远端会话及无法读取目录时沿用启动配置。

关闭窗格、整个标签（自定义动作 `close-tab`）或窗口时，检测到受影响的前台任务、命令或传输会提示确认。按 Enter 继续，按 Esc 取消。后台作业可能无法识别。

命令完成标记、通知和精确工作目录依赖 shell 集成。将仓库或安装包中的对应脚本加入 shell 配置：

```sh
# ~/.zshrc；替换为脚本的实际路径
source /absolute/path/congminal.zsh
# ~/.bashrc
source /absolute/path/congminal.bash
```

## 配置

配置位置：macOS/Linux 为 `~/.config/congminal/congminal.toml`（遵循 `XDG_CONFIG_HOME`），Windows 为 `%APPDATA%\congminal\congminal.toml`。可用 `--config <路径>` 或 `CONGMINAL_CONFIG` 指定另一份配置。

```sh
# macOS / Linux
mkdir -p ~/.config/congminal
congminal --print-config > ~/.config/congminal/congminal.toml
```

完整选项见 [带注释的配置示例](assets/congminal.example.toml)。字体、主题、颜色和快捷键等保存后生效；shell、启动尺寸、布局恢复和内存额度在下次启动时生效。文件解析支持项目使用的 TOML 子集。

```toml
[connections.server]
kind = "ssh"
name = "开发服务器"
host = "dev-server" # 可使用 ~/.ssh/config 中的明确 Host 别名

[sftp]
enabled = true
# helper = "/absolute/path/congminal-ssh-helper"
# ssh-config = "/absolute/path/ssh_config"
open-max-mib = 4
```

在左栏“连接”页打开 SSH 配置档，进入该会话的“文件”页，点击“连接 SFTP”。默认启用只开放入口，点击前不创建 SFTP 池、工作器或网络连接。终端与 SFTP 是独立连接。

## SSH 与 SFTP 的依赖和行为

SSH 使用系统 `ssh`。SFTP 的界面、v3 协议、文件操作、队列和资源管理在程序内实现，通过 `ssh -T -s … sftp` 复用 OpenSSH 的加密、主机验证和认证，**无需调用外部交互式 `sftp` 程序**。服务端需启用 SFTP 子系统。

SFTP 要求支持 `ForkAfterAuthentication` 和强制 askpass 的 OpenSSH 客户端，发布支持基线为 **OpenSSH 8.7+**；Windows 请用支持 askpass 的 Windows OpenSSH 版本。可用 `ssh -V` 检查，配置档 `program` 可指定程序绝对路径。旧系统自带客户端可能需要更新。首次主机确认、密码及密钥口令在受保护的独立认证面板处理；主机密钥变更由 OpenSSH 拒绝。私钥和密码正文不要写入本程序配置。

每次操作使用独立子系统连接，密码认证可能重复提示；多文件工作建议使用密钥与 agent。认证 helper 按需启动，不增加常驻认证线程；SSH 的进程和加密成本仍由系统客户端承担。

下载使用私有暂存和原子发布，默认不覆盖；覆盖需要明确确认。取消、连接中断或清理失败时会报告结果并保留可恢复暂存。目录扫描受文件数、目录数、深度和总大小上限约束；符号链接和特殊文件不递归跟随，截断结果会提示。递归删除不可恢复，不对截断或含跳过项的目录预览执行整树删除。

临时副本默认限 4 MiB，可调到 32 MiB；副本和失败暂存保留在提示的路径，不自动递归删除。编辑不会自动同步，需显式上传。Windows 本地传输拒绝 UNC、设备路径、ADS、保留名和不可无损表示的文件名；树内 junction/reparse point 不跟随。普通文件名按原始字节保留，界面转义显示。

## 内存、性能与实现

默认 Unix 运行时 Rust 依赖仅为 `libc` 的系统 FFI 定义；Windows 使用直接系统接口，并附带微软 MIT 许可的 ConPTY 1.25.260930003。`libssh2-sys` 是可选测试后端，不进入正式默认包。监控不使用 `sysinfo`。引入其他包前评估资源和性能影响，见 [依赖策略](docs/dependency-policy.md)。

PTY 队列、历史、字体缓存、图片解压、帧缓冲、任务和目录模型有明确预算与上限；大量输出使用背压，不能准入的输入整笔拒绝并提示。历史行数还受实际行存储额度限制。SFTP 沿用 2 个工作槽、64 等待槽，子池额度为 16 MiB；单目录列表最多 512 条，目录扫描最多 2000 个文件、512 个目录、16 层及 8 GiB 文件总量，每帧最多提交 4 个文件。

Kitty 缓存最多 16 张 / 16 MiB RGBA 容量，单图最多 4 Mi 像素，最多 32 项放置；输入分块累计最多 16 MiB。字符格子保持 20 B。Windows 新后端增加约 1.15 MiB 安装文件，测试机进程树工作集峰值中位数约增加 3.1 MiB；测量范围见 [v0.2.0 图片与性能验收](https://github.com/YoisakiKnd/congminal/blob/v0.2.2/docs/evaluations/v0.2.0/README.md)。

这些额度是受管资源账本，不是整个进程 RSS 的硬上限；系统库、内核资源、线程栈和外部 SSH/编辑器需分别测量。原有功能的完整基线见 [v0.1.0 验收记录](https://github.com/YoisakiKnd/congminal/blob/v0.2.2/docs/evaluations/v0.1.0/README.md)，历史性能数据保留其原始源码版本，不能直接代表当前发布。

## 开发与已知限制

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test -- --test-threads=1
```

真实 SSH、SFTP 和窗口检查使用隔离夹具，复现工具位于 `tools/`；部分测试带 `ignored` 标记，需要显式准备环境。CI 包含三个平台原生单元回归、应用启动/退出和最低 Rust 版本检查。编译或单元测试通过不等于所有桌面环境和输入法已验收。

- Kitty 当前支持静态图片的直接传输；不支持文件/共享内存传输、动画、相对放置和全部删除模式。每次终端重置前最多登记 256 种不同的图片放置色，超限占位符隐藏。
- Linux 使用 X11/XIM，尚无原生 Wayland 后端；Windows 输入法与不同 Linux 桌面的覆盖范围仍有限。
- 字体支持 TrueType 轮廓，不支持 OTF/CFF；复杂文字定位和所有终端扩展并未完整实现。
- 大型历史重排和字体/emoji 工作均受预算约束；兼容性细节见 [底层说明](docs/foundations.md) 和 [终端查询设计](https://github.com/YoisakiKnd/congminal/blob/v0.2.2/docs/design-term-queries.md)。
- macOS 包未公证；Linux 包的 glibc 下限取决于实际构建系统。

完整入口见 [文档导航](docs/README.md)。旧计划、交接和测量数据见 [历史归档](docs/archive/README.md)。

## 许可证

congminal 原创源码采用 **[GNU GPL v3，仅第 3 版（GPL-3.0-only）](LICENSE)**，Copyright © 2026 YoisakiKnd。版权及第三方说明见 [NOTICE](NOTICE)。此声明也覆盖原创 `v0.1.0` 代码。发布源码与构建脚本可从对应 GitHub Release 的源码归档和同名标签取得。

从 `v0.1.1` 起，三平台安装包包含 `LICENSE`、`NOTICE` 及第三方许可。`assets/fonts/` 中的 Terminus Font 继续使用 SIL Open Font License 1.1，见 [字体许可证](assets/fonts/LICENSE-Terminus.txt)；第三方组件保留各自许可，Maple Mono 不随程序分发。

Windows 包中的微软 ConPTY 保留其 MIT 许可和第三方声明，见 [ConPTY 许可](assets/licenses/LICENSE-ConPTY.txt) 与 [声明](assets/licenses/NOTICE-ConPTY.md)。
