# 配置与快捷键参考

一页看完所有配置项、默认值与默认快捷键。带注释的完整示例在
[`assets/congminal.example.toml`](../assets/congminal.example.toml)，`congminal --print-config` 会打印同一份内容。

## 文件位置与生效时机

| 平台 | 路径 |
| --- | --- |
| Linux / macOS | `~/.config/congminal/congminal.toml`（设置了 `XDG_CONFIG_HOME` 时在它下面） |
| Windows | `%APPDATA%\congminal\congminal.toml` |

- `--config <路径>` 或环境变量 `CONGMINAL_CONFIG` 可以指定别的文件。
- 保存后自动重新读取：字体、主题、颜色、快捷键、内边距、光标、Option 键、通知开关、Git/监控/SFTP 的开关与阈值立即生效。
- 需要重启才生效：`shell`、`window.columns`/`rows`/`renderer`、`workspace.restore-layout`、`memory`。
- 解析失败或越界的项会在状态页与启动日志里给出警告，并按默认值继续运行；不认识的键不会让整份配置失效。

## 分组与配置项

### `font`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `font.family` | `["Maple Mono NF CN", "Maple Mono NF", "Maple Mono CN", "Maple Mono"]` | 依次尝试，第一个找到的作为主字体，其余在缺字时兜底；也可写字体文件路径 |
| `font.size` | `15` | 逻辑像素字号，高分屏自动放大 |
| `font.line-height` | `1.0` | 行高倍数，1.0 用字体自身行高 |
| `font.ligatures` | `true` | 编程连字（`->`、`=>` 等） |

### `window`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `window.columns` | `80` | 启动列数 |
| `window.rows` | `24` | 启动行数 |
| `window.padding` | `4` | 文字与窗口边缘的空白（逻辑像素） |
| `window.renderer` | `"cpu"` | `"cpu"`：CPU 绘制；`"gpu"`：用 GPU 绘制（Linux：EGL + OpenGL ES 3；macOS：Metal；Windows：Direct3D 11），软件光栅器也照用；`"auto"`：只在有硬件加速时用 GPU。GPU 不可用或运行中出错时自动退回 CPU，原因写进 `CONGMINAL_TRACE` 日志。Windows 上设置了 `appearance.opacity`（半透明窗口）时用 CPU |

### `workspace`

目录继承在 macOS 和 Linux 上按需向系统查询本地 Shell 进程，不依赖 Shell 集成。不使用终端输出声明的目录。Windows、SSH 会话、目录失效或查询受限时使用配置的启动目录。显式选择连接配置档时以该档为准。

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `workspace.inherit-split-directory` | `true` | 新建本地分屏继承当前本地 Shell 的工作目录 |
| `workspace.inherit-tab-directory` | `false` | 新建本地标签时也继承当前目录 |
| `workspace.restore-layout` | `false` | 异步保存/恢复标签、分屏、焦点与侧栏；只存 UI 元数据 |

### `appearance`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `appearance.theme` | `"dark"` | `dark` / `light` / `midnight`；`Primary+F6` 循环切换（不写回文件） |
| `appearance.cursor-blink` | `false` | 光标闪烁；关闭时静止界面不重绘 |
| `appearance.command-marks` | `true` | 提示行左侧的结果色条（需要 shell 集成上报 OSC 133） |
| `appearance.opacity` | `1.0` | 整窗不透明度 0.3–1.0；1.0 不碰窗口属性 |

### `colors`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `colors.foreground` | 主题值 | 前景色 |
| `colors.background` | 主题值 | 背景色 |
| `colors.cursor` | 主题值 | 光标色 |
| `colors.cursor-text` | 主题值 | 光标下的文字色 |
| `colors.selection-background` | 主题值 | 选中背景 |
| `colors.preedit-background` | 主题值 | 输入法组合文字的背景 |
| `colors.bold-is-bright` | `true` | 加粗时用亮色 |
| `colors.palette` | 主题值 | 最多 256 项，依次覆盖调色板；显式设置的颜色在切换主题时保留 |

### `keybindings`

自由表：键是快捷键，值是动作名或 `{ action = "send-text", text = "…" }`。见下面的[默认快捷键](#默认快捷键)与[动作名](#动作名)。

### `cursor` / `scrollback`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `cursor.shape` | `"block"` | `block` / `underline` / `bar`，程序可临时改变 |
| `scrollback.lines` | `10000` | 回滚历史行数，0 表示不保留 |

### `shell` / `env`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `shell.program` | Unix `$SHELL`，没有时用用户数据库里登记的 shell；Windows 优先 PowerShell 7，再 Windows PowerShell，最后 `%COMSPEC%` | 本地会话启动的程序 |
| `shell.args` | 空 | 传给程序的参数。macOS 上不写参数时按登录 shell 启动（与 Terminal.app 相同，会读 `~/.zprofile`，Homebrew 的 PATH 在这里设置）；写了参数就原样执行 |
| `shell.working-directory` | 三平台均为用户主目录 | `~` 表示用户主目录；显式 `.` 继承启动目录。显式配置优先 |
| `env` | 空 | 额外环境变量，`TERM` 默认 `xterm-256color` |

### `macos`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `macos.option-as-alt` | `true` | `true` / `false` / `"left"` / `"right"`：Option 是否当 Alt 用 |

### `ssh`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `ssh.program` | `"ssh"` | 连接别名时用的 ssh；配置档里写了 `program` 的以配置档为准 |
| `ssh.config-file` | `"~/.ssh/config"` | 读别名的文件；不存在时不报错，列表为空 |

### `connections`

自由表，每个 `[connections.<id>]` 是一个配置档：`kind`（`local` / `ssh`）、`name`、`group`、`theme`，以及 `host`、`user`、`port`、`identity-file`、`jump`、`forward`、`forward-remote`、`forward-dynamic`、`program` 等 SSH 字段。详见 [配置档说明](https://github.com/YoisakiKnd/congminal/blob/v0.2.2/docs/execution-m4.md#连接配置档)。

### `sftp`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `sftp.enabled` | `true` | 三平台默认构建包含文件页；点击连接前不建立 SFTP 池、线程或网络连接 |
| `sftp.helper` | 主程序旁的 `congminal-ssh-helper` | 独立 SFTP 的辅助程序 |
| `sftp.ssh-config` | 系统默认 | 独立 SFTP 用的 ssh 配置，不影响终端 |
| `sftp.opener` | 平台默认 | 打开远端文件用的程序（`xdg-open` / `open` / Windows 原生 ShellExecuteExW） |
| `sftp.open-max-mib` | `4` | 允许打开（临时下载）的最大 MiB，1–32 |

### `git`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `git.enabled` | `true` | 关闭后不运行 git，Git 页显示停用提示 |
| `git.program` | `PATH` 中的 `git` | 可写绝对路径 |
| `git.refresh-seconds` | `2` | 面板可见且窗口聚焦时的最小查询间隔 |
| `git.timeout-seconds` | `20` | 单次查询超时，超时杀子进程并保留上次结果 |
| `git.max-files` | `2000` | 一次快照最多列出的变更文件数 |
| `git.diff-mib` | `8` | 单次 diff 读取上限 |

### `monitor`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `monitor.enabled` | `true` | 关闭后不启动采样，监控页显示停用提示 |
| `monitor.interval-seconds` | `1` | CPU/内存采样间隔，1–5 |
| `monitor.history-seconds` | `300` | 历史保留时长，60–900 |
| `monitor.disk-seconds` | `10` | 磁盘刷新间隔，5–120 |
| `monitor.alert-cpu` | `0` | CPU 告警阈值（百分比），0 关闭 |
| `monitor.alert-memory` | `0` | 内存告警阈值 |
| `monitor.alert-disk` | `0` | 磁盘告警阈值 |
| `monitor.alert-seconds` | `300` | 同一告警的最短间隔，30–3600 |
| `monitor.processes` | `true` | 是否列出 CPU 占用最高的 5 个进程 |

### `notifications`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `notifications.muted` | `false` | 全部静音 |
| `notifications.system` | `false` | 调用系统通知（有超时与频率限制） |
| `notifications.failures` | `true` | 命令失败 |
| `notifications.long-commands` | `true` | 长命令完成 |
| `notifications.background` | `true` | 后台窗格的命令完成 |
| `notifications.transfers` | `true` | SFTP 传输结局 |
| `notifications.git` | `true` | Git 写操作 |
| `notifications.monitor` | `true` | 监控采样失败与阈值告警 |
| `notifications.ssh` | `true` | SSH 断开、连接失败、重连失败 |
| `notifications.long-seconds` | `10` | 超过多少秒算“长命令” |
| `notifications.dedupe-seconds` | `5` | 同类事件合并窗口，0 表示不合并 |
| `notifications.burst` | `12` | 10 秒窗口内最多产生多少条本地通知 |
| `notifications.hide-context` | `false` | 隐藏状态栏与状态页里的主机名、目录等上下文 |
| `notifications.mute-hosts` | 空 | 按主机名静音，最多 32 个，大小写不敏感 |

### `memory`

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `memory.managed-mib` | `512` | 共享准入额度，128–4096 MiB；不是完整堆/RSS 上限，下次启动生效 |
| `memory.mapped-font-mib` | `1024` | 字体只读映射的地址空间上限，64–4096 MiB |

## 默认快捷键

`Primary` 在 macOS 是 `Cmd`，其他平台是 `Ctrl+Shift`。键名不区分大小写，可以在 `[keybindings]` 里覆盖或新增。

| 快捷键 | 动作名 | 说明 |
| --- | --- | --- |
| `Shift+PageUp` | `page-up` | 向上翻页（历史） |
| `Shift+PageDown` | `page-down` | 向下翻页 |
| `Shift+Home` | `history-top` | 跳到历史开头 |
| `Shift+End` | `history-bottom` | 跳到历史末尾 |
| `Ctrl+Shift+C` | `copy` | 复制 |
| `Ctrl+Shift+V` | `paste` | 粘贴 |
| `Shift+Insert` | `paste` | 粘贴 |
| `Primary+C` | `copy` | 复制 |
| `Primary+V` | `paste` | 粘贴 |
| `Primary+Equal` | `font-increase` | 放大字号 |
| `Primary+Plus` | `font-increase` | 放大字号 |
| `Primary+Minus` | `font-decrease` | 缩小字号 |
| `Primary+0` | `font-reset` | 复位字号 |
| `Primary+F5` | `preview-themes` | 整窗实时预览主题（←/→ 切换、Enter 应用、Esc 取消） |
| `Primary+F6` | `next-theme` | 下一个主题 |
| `Primary+F7` | `select-command-output` | 选中上一条命令的输出 |
| `Primary+F8` | `copy-command-output` | 复制上一条命令的输出 |
| `Primary+F9` | `show-shell-status` | 显示 shell 集成状态 |
| `Primary+F10` | `show-notifications` | 打开通知中心 |
| `Primary+F11` | `toggle-notifications` | 显示/隐藏通知浮层 |
| `Primary+F12` | `show-resources` | 资源统计 |
| `Primary+T` | `new-tab` | 新建标签 |
| `Primary+W` | `close-pane` | 关闭窗格 |
| 自定义 | `close-tab` | 关闭当前标签的所有窗格。检测到活动任务时 Enter 确认、Esc 取消 |
| `Ctrl+Tab` | `next-tab` | 下一个标签 |
| `Ctrl+Shift+Tab` | `previous-tab` | 上一个标签 |
| `Ctrl+Shift+PageUp` | `move-tab-left` | 标签左移 |
| `Ctrl+Shift+PageDown` | `move-tab-right` | 标签右移 |
| `Primary+B` | `toggle-left-sidebar` | 左栏开关 |
| `Primary+I` | `toggle-right-sidebar` | 右栏开关 |
| `Primary+G` | `show-git-panel` | 右栏 Git 页 |
| `Primary+M` | `show-monitor-panel` | 右栏监控页 |
| `Primary+D` | `split-right` | 向右分屏 |
| `Primary+Enter` | `split-down` | 向下分屏 |
| `Ctrl+PageDown` | `next-pane` | 下一个窗格 |
| `Ctrl+PageUp` | `previous-pane` | 上一个窗格 |
| 自定义 | `task-notices` | 跨窗格任务通知 |
| 自定义 | `git-find` | 搜索 Git 面板 |
| 自定义 | `connections` | SSH 连接管理 |
| 自定义 | `settings` | 设置与诊断 |
| 自定义 | `save-project` | 保存命名工作区 |
| 自定义 | `projects` | 最近项目与模板 |
| 自定义 | `save-template` | 保存布局模板 |
| `Primary+L` | `clear-screen` | 仅擦除当前屏幕，保留历史 |
| 自定义 | `clear-history` | 清除回滚历史，保留屏幕 |
| `Primary+Alt+O` | `open-location` | 用编辑器打开鼠标下的本地文件位置 |
| `Primary+Alt+G` | `search-across` | 用当前查询跨窗格检索，空查询时先打开查找框 |
| `Primary+K` | `quick-switch` | 搜索标签、会话、目录和连接，默认高亮最近的其他标签 |
| `Primary+P` | `command-palette` | 打开命令面板，按名称或快捷键搜索 |
| `Primary+Alt+F` | `search-sessions` | 按标签和窗格标题搜索会话 |
| `Primary+Alt+B` | `fold-sessions` | 展开或折叠当前标签的会话列表 |
| `Primary+1` | `go-to-tab-1` | 切换到第 1 个标签 |
| `Primary+2` | `go-to-tab-2` | 切换到第 2 个标签 |
| `Primary+3` | `go-to-tab-3` | 切换到第 3 个标签 |
| `Primary+4` | `go-to-tab-4` | 切换到第 4 个标签 |
| `Primary+5` | `go-to-tab-5` | 切换到第 5 个标签 |
| `Primary+6` | `go-to-tab-6` | 切换到第 6 个标签 |
| `Primary+7` | `go-to-tab-7` | 切换到第 7 个标签 |
| `Primary+8` | `go-to-tab-8` | 切换到第 8 个标签 |
| `Primary+Alt+M` | `recent-tab` | 切换到最近使用的另一个标签，再按切回 |
| `Primary+Alt+R` | `rename-tab` | 重命名标签，留空恢复自动标题 |
| `Primary+Alt+P` | `pin-tab` | 固定或取消固定当前标签 |
| `Primary+Alt+T` | `duplicate-tab` | 按活动窗格的启动配置新建标签，不复制历史输入 |
| `Primary+Alt+Z` | `toggle-pane-zoom` | 临时最大化当前窗格或还原 |
| `Primary+Alt+Equal` | `balance-panes` | 均分同方向的分屏 |
| `Primary+Alt+S` | `swap-pane` | 与布局顺序中的下一窗格交换位置 |
| `Primary+Alt+PageUp` | `move-pane-previous-tab` | 将当前窗格移到上一标签 |
| `Primary+Alt+PageDown` | `move-pane-next-tab` | 将当前窗格移到下一标签 |
| `Primary+Alt+H` | `resize-pane-left` | 最近的竖分隔线向左移动 5% |
| `Primary+Alt+L` | `resize-pane-right` | 最近的竖分隔线向右移动 5% |
| `Primary+Alt+K` | `resize-pane-up` | 最近的横分隔线向上移动 5% |
| `Primary+Alt+J` | `resize-pane-down` | 最近的横分隔线向下移动 5% |
| `Primary+Alt+Left` | `focus-pane-left` | 聚焦左侧相邻窗格 |
| `Primary+Alt+Right` | `focus-pane-right` | 聚焦右侧相邻窗格 |
| `Primary+Alt+Up` | `focus-pane-up` | 聚焦上侧相邻窗格 |
| `Primary+Alt+Down` | `focus-pane-down` | 聚焦下侧相邻窗格 |
| `Primary+F` | `search` | 在搜索栏内 F2 切换忽略大小写，F4 切换全词，↑↓ 回顾当前窗格最近 16 条查询。显式键位优先。 |
| `F3` | `search-next` | 下一个匹配 |
| `Shift+F3` | `search-previous` | 上一个匹配 |
| `Primary+Up` | `command-previous` | 上一条命令 |
| `Primary+Down` | `command-next` | 下一条命令 |

## 动作名

`[keybindings]` 的值可以是下面任一动作名，也可以是 `{ action = "send-text", text = "…" }`（最多 8 KiB）。

`copy`、`paste`、`page-up`、`page-down`、`history-top`、`history-bottom`、`font-increase`、`font-decrease`、`font-reset`、`next-theme`、`preview-themes`、`reset-theme`、`show-resources`、`search`、`search-next`、`search-previous`、`open-link`、`copy-link`、`command-previous`、`command-next`、`select-command-output`、`copy-command-output`、`show-shell-status`、`show-notifications`、`toggle-notifications`、`clear-notifications`、`new-tab`、`close-pane`、`close-tab`、`next-tab`、`previous-tab`、`move-tab-left`、`move-tab-right`、`split-right`、`split-down`、`next-pane`、`previous-pane`、`task-notices`、`git-find`、`connections`、`settings`、`save-project`、`projects`、`save-template`、`clear-screen`、`clear-history`、`open-location`、`search-across`、`quick-switch`、`command-palette`、`search-sessions`、`fold-sessions`、`go-to-tab-1`、`go-to-tab-2`、`go-to-tab-3`、`go-to-tab-4`、`go-to-tab-5`、`go-to-tab-6`、`go-to-tab-7`、`go-to-tab-8`、`recent-tab`、`rename-tab`、`pin-tab`、`duplicate-tab`、`toggle-pane-zoom`、`balance-panes`、`swap-pane`、`move-pane-previous-tab`、`move-pane-next-tab`、`resize-pane-left`、`resize-pane-right`、`resize-pane-up`、`resize-pane-down`、`focus-pane-left`、`focus-pane-right`、`focus-pane-up`、`focus-pane-down`、`toggle-left-sidebar`、`toggle-right-sidebar`、`show-git-panel`、`show-monitor-panel`、`none`、`pass-through`。

- `none`：吃掉这个按键，不传给终端。
- `pass-through`：不拦截，直接交给终端程序。
- 同一个快捷键写两次会报“与…是同一快捷键”，后写的不会生效。

## 旧配置兼容

- 只写想改的项即可，缺的键一律用默认值；示例文件里写的都是默认值。
- 不认识的**分组或键**会给出警告并跳过，其余配置照常生效——旧版本留下的键不会让新版本启动失败。
- 越界数值（例如 `monitor.interval-seconds = 0`）按默认值处理并警告，不会静默截断。
- `[keybindings]` 里写错的动作名或按键名同样只警告、跳过该条。
- 配置里没有 `[ssh]` 分组时不会去读 `~/.ssh/config`，连接页也就不会列出别名。

## 侧栏与工具页

左栏包含会话、连接和文件，右栏包含状态、Git 和监控。页签使用主题强调色和下划线，操作使用有边框的按钮。两栏同时打开时会压缩侧栏宽度，尽量保留至少 40 列终端空间；更窄的窗口会隐藏放不下的侧栏。拖动分隔线调整的宽度仍保存在布局中。

- 没有连接时，连接页提供 SSH 配置示例和复制按钮。加入当前 `congminal.toml` 后，点击“重新读取配置”；也可使用 SSH 配置文件中的别名。复制不会把示例发送到终端执行。
- Git 操作按最多三列排列。非仓库目录、缺少 Git 和远程目录未知分别提供下一步说明；这些状态不显示写操作。进入仓库后显示文件操作，远端写入和破坏性操作保留原有确认机制。
- 状态页分开显示会话、工具环境和通知。缺少 Shell 上报时提示集成能力，不把内部工作线程计为用户任务。内置集成脚本目前支持 bash、zsh。
- 监控页使用直接绘制的趋势条，分别显示 CPU、内存、磁盘、网络和进程。缺失数据保留空缺，暂停和过期数据继续标明。

这些界面由 Windows、macOS、Linux 共用的绘制代码实现；沿用当前字体、主题和采样周期，不添加 UI 框架、动画计时器或图表缓存。

### 终端交互

右键菜单尊重应用鼠标上报，按住 Shift 可临时绕过上报。清屏保留回滚历史，清除历史保留当前屏幕。多行粘贴需确认，失焦或切换目标会取消。拖放仅向本地会话插入绝对路径，最多 32 个，按启动 Shell 转义，不发送回车。嵌套 Shell 和手动 ssh 时请先检查引号。

把指针移至本地的连续路径（如 `src/main.rs:30:5`）上，按 Primary+Alt+O。相对路径基于本地进程工作目录。默认执行 `code --goto`，可设置环境变量 `CONGMINAL_EDITOR` 为兼容这一参数的程序路径，不接受命令字符串。

### 命名工作区

通过命令面板的“保存命名工作区”“保存布局模板”和“最近项目与模板”管理快照，删除需二次确认。名称最多 96 字节，最多保存 64 个项目与模板，同名保存会被拒绝。快照目录为配置文件名加 `.workspace.projects`。命令行 `--project p-项目名` 或 `--project t-模板名` 启动独立窗口。文件损坏时启动普通终端，目录失效时回退到配置目录。旧版 UI 布局可直接作为项目文件读取，另存新快照时升级。

`workspace.project-directories` 与 `workspace.project-names` 默认关闭，分别控制项目的本地进程目录、标签自定义名称的读写。模板和原有自动布局只保存界面结构与焦点。项目窗口不写入全局自动布局。

若确实需要项目启动命令，可显式设定 `workspace.trusted-project`（不含 p- 的名称）与 `workspace.startup-profile`（本地连接配置档 ID），同时开启目录保存。只有项目名及第一窗格的已保存绝对目录与该档匹配、目录存在且程序是绝对路径时，第一窗格才会使用该配置档的程序及参数。请只信任由自己管理的配置和目录。命令不会写入快照，模板、自动恢复和其他窗格始终新建普通 Shell。关闭目录或标签名选项会阻止读取已有字段，旧快照需从列表中删除才会移除磁盘上的内容。

### 设置与诊断

命令面板的 `settings` 显示字体、主题、工作区选项、Shell 事件状态及快捷键冲突。上下键选择，Enter 更改标有箭头的选项，首选字体可输入新名称。每次只写对应的 TOML 值，保留其他键和注释。语法错误、多行目标、路径是符号链接、写入失败或检测到外部改动时会拒绝保存。可在同一窗口撤销上次保存。替换前再次比对原文，其他编辑器恰在比对后写入的情况仍可能冲突。自动布局与启动参数下次启动生效。

### SSH 连接管理

`connections` 按分组显示可搜索的 SSH 配置档、OpenSSH 别名及已打开窗格的状态。配置档可以编辑名称、分组、主机、用户、端口和跳板，保存使用设置页的校验和撤销机制。新连接使用更新后的配置，断线重连沿用原快照。转发页沿用当前配置档的临时规则，配置重载时清除临时覆盖。认证和主机验证仍交给原来的 OpenSSH 或独立认证层。

### 传输核对

在上传文件选择器内，宽度达到 72 个面板字符且当前连接已有目录结果时，右侧并排显示只读的远端目录快照。同名项会高亮，上传审阅还会按原始路径字节匹配目标并提示已知大小。快照可能过期，不能替代提交检查。传输列表显示活动数、百分比与速率，失败后可按原有条件重试或续传，覆盖仍需完整审阅并确认。

### Git 定位

打开 Git 面板后使用命令面板中的 `git-find`。按当前页搜索前 256 项变更文件、冲突、分支、提交（含作者和时间）或差异块。结果刷新后需重新选择。选择分支只定位，切换与删除仍需明示确认。差异页对新增、删除和块标题分别着色，解决冲突前请核对 Git 索引阶段及变基方向。

### 任务通知与监控

`task-notices` 汇总每个打开窗格的最近 8 条通知。输入窗格编号或状态过滤，Enter 返回命令输出或来源面板。命令输出位置依赖 Shell 集成和仍有效的历史范围。监控条形图会标出达到配置阈值的区间。窗口被遮挡、失焦、监控面板被传输列表覆盖时暂停采样。
