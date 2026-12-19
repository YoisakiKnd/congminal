# Congminal 代码架构

从 [main.rs](../src/main.rs) 的 `run` 开始。它加载配置，创建原生窗口、字体和首个 Session，把单窗格驱动 Congminal 交给 Workspace，然后进入平台事件循环。平台持有的 App 实现是 Workspace。只有一个会话且未启用工作区时，许多事件直接走单窗格路径。

```text
main.rs
  └─ platform::Window
       └─ workspace.rs   窗口事件、后台结果、退出协调
            ├─ events → actions / focus / tabs / panes
            ├─ geometry → placement → frame ← chrome
            ├─ persistence ↔ layout
            └─ app.rs    当前载入的单窗格驱动
                 ├─ commands / clipboard / pointer
                 ├─ settings / paint
                 └─ session ↔ pty ↔ shell
```

## 修改入口

| 要改的行为 | 主要代码 | 先查的约束 |
| --- | --- | --- |
| 键盘动作 | [绑定](../src/action.rs)、[工作区分派](../src/workspace/actions.rs)、[单窗格动作](../src/app/commands.rs) | 组合输入、面板捕获、应用快捷键与透传 |
| 窗格切换和关闭 | [焦点](../src/workspace/focus.rs)、[标签](../src/workspace/tabs.rs)、[会话所有权](../src/workspace/panes.rs) | 稳定 ID、焦点记忆、拖动和异步结果归属 |
| 分屏和调整尺寸 | [分屏树](../src/workspace/geometry.rs)、[资源预检](../src/workspace/placement.rs) | 可见区域、最小尺寸、隐藏窗格、画布及网格额度 |
| 标签和侧栏 | [界面编排](../src/workspace/chrome.rs)、[侧栏](../src/workspace/sidebar.rs)、[命中与事件](../src/workspace/events.rs) | 绘制与点击使用相同坐标，包含缩放和截断 |
| 绘制性能 | [工作区帧](../src/workspace/frame.rs)、[窗格绘制](../src/app/paint.rs)、[渲染器](../src/render.rs) | 脏区、缓存代次、帧间隔与 GPU 失败回退 |
| 配置与恢复 | [配置热加载](../src/app/settings.rs)、[恢复调度](../src/workspace/persistence.rs)、[布局存储](../src/workspace/layout.rs) | 用户输入优先、兼容旧文件、失败时保留原会话 |

## 按键如何到达 Shell

1. 平台产生按键、提交文本或组合文本。受保护的认证输入和传输输入先由对应控制器处理。工作区随后处理面板捕获和应用快捷键。
2. `dispatch_workspace_key` 在窗口有焦点、没有组合输入时检查绑定。已消费的动作立即返回。未消费的按键交给 `Congminal::event`，依次考虑当前视图、单窗格动作与终端按键编码。
3. `input::encode` 按终端模式生成字节。`Session::write` 通过有界 PTY 队列提交输入。粘贴和复制还要校验请求归属与代次，不能把迟到的内容送进新窗格。

## 输出如何到达窗口

PTY 读线程把字节放入有界队列并唤醒主线程。主线程在 tick 中按预算取出输出，[VT 解析器](../src/vt.rs) 识别控制序列，[终端状态机](../src/term/mod.rs) 更新网格、历史及模式。输出过载时通过队列背压限制占用。

单窗格驱动准备选区、光标和 [界面状态](../src/ui_state.rs)。工作区合成可见窗格及边栏，渲染器按 [语义样式](../src/ui.rs) 和主题执行[界面绘制](../src/render_chrome.rs)。平台提交软件画布或回放绘制列表。保持 `needs_redraw`、`deadline` 和实际绘制条件一致，避免隐藏窗口持续刷新。

## 切换与关闭时必须保持的条件

- `selected` 是接收输入的窗格 ID。`loaded` 是当前借给驱动的窗格数组下标。`tab_focus` 为每个标签保存最后聚焦的 ID。重排标签时两组数据一起移动。
- 当前载入的 Pane 不持有 Frozen。切换时 `load` 取出目标状态，用 `Frozen::exchange` 与驱动交换，再把原状态还给之前的 Pane。每窗格独立 Session 和视图缓存，共享 Renderer 与字体。遍历结束调用 `restore`。后台线程不直接访问这个交换过程。
- 关闭窗格时处理未完成的输入、认证与传输，选择仍存在的目标，再移除旧会话并修正下标。Session 销毁前先解除输出背压。整个窗口退出时还要处理捕获任务、布局保存和配置监视器取消。
- 调整尺寸先为全部可见窗格准备网格，再申请工作区画布。预检失败不能只提交一部分尺寸。恢复布局时每轮分批启动，所有会话就绪后统一提交。详见[资源边界](foundations.md)。

## 验证入口

Unix 下 `cargo test --bin congminal workspace::tests:: -- --test-threads=1` 覆盖[共享夹具](../src/workspace/tests.rs)和各测试子模块。`integration_tests::` 覆盖单窗格和真实 PTY。涉及工具面板时还需运行对应模块自己的测试，最终执行完整测试。

调整测试路径时检查 `tools/check_grid_pressure.py` 的临时源码注入及基准完整名称。测试发现清单的对照方法见[迁移验收](evaluations/workspace-refactor/README.md)。

## 工作区外观与输入

工作区首次布局时才加载界面字体。终端使用配置字体与缩放后的网格，标签、侧栏和选择列表统一用 `Renderer::panel_cell` 计算尺寸和命中。身份验证和传输审阅等独立窗口层仍使用各自的专用文字布局。普通终端不会为工作区预留第二份字形缓存。

当前保留 dark、light 和 midnight 三个主题。默认深浅色同步调整文本、选择区和 ANSI 调色板，自定义颜色继续覆盖。主题预览期间屏蔽工作区快捷键、组合文本和粘贴，避免发送给 Shell。增加主题会扩大颜色和可读性测试矩阵，现阶段先覆盖常用深浅外观和午夜配色。macOS 保留系统标题栏，合并操作需要另行验证原生窗口按钮、全屏、拖动与输入法坐标。

`workspace/tab_bar.rs`、`session_list.rs` 和 `picker.rs` 分别负责标签操作、会话树和临时选择列表。命中与绘制共享几何数据，分隔线用 4 像素区域接收拖动。活动边框在增量更新后补画。状态栏仅使用已有工作区、Shell 和 Git 数据。

## 历史搜索的边界

默认精确匹配。F2 使用逐字符简单小写映射，不扩展为多个字符。F4 以 Unicode 字母、数字、下划线和零宽附加符号作为词内字符，软换行不分词。结果使用终端内部行号与列号，显示从 1 开始。每个窗格只在内存保留最近 16 个确认或关闭的查询，每条最多 1024 字节，使用 Search 额度。

跨窗格查找按稳定会话 ID 顺序，每个 tick 只给一个临时搜索器一个时间片，最多 32768 步或约 2 ms，达到 1024 个匹配显示加号。15 秒后保留已完成的窗格，Esc 立即释放扫描状态。选择结果后重新搜索目标终端，避免把历史淘汰前的坐标用于新输出。

本轮不引入正则依赖。当前 KMP 的前缀表和坐标环可直接按查询长度预算。支持正则需另外限制表达式编译、自动机状态、重复次数和并发内存，并能跨分片取消。只有在这些开销可预先核算、能在超时和额度不足时回退时再接入。

### 输入验证

`split_ime_anchor_focus_and_pixel_selection` 在真实本地 PTY 注入中文预编辑和提交、失焦、鼠标拖选及两次半格像素滚动，检查候选框锚点与窗格偏移。预编辑中禁止切换窗格，失焦清掉残留合成与滚动余量。外部程序验收可分别将 `CONGMINAL_TEST_TUI` 指向 nvim 或 tmux 的绝对路径并运行 `cargo test --bin congminal native_tui_chinese_commit -- --ignored --test-threads=1`。测试使用独立 tmux 套接字或无配置的 Neovim。真实系统候选窗、触控板惯性和原生拖放仍需桌面人工验收。

## 项目、设置和工具路由

- `workspace/projects.rs` 管理显式命名快照，模板和项目使用不同文件名前缀。独立进程读取项目后停用该窗口的自动布局存储，复用 `persistence.rs` 的分阶段提交与输入取消。项目不保存进程正文或启动参数。
- `workspace/settings.rs` 持有原配置快照与一次撤销记录。手写 TOML 解析器提供表头与值的位置，替换前再次读取比对原文。只在显式打开、保存或撤销时读写。配置和项目的显式文件操作为同步调用，慢盘或网络目录可能使界面短暂停顿。
- `workspace/connections.rs` 与 `picker.rs` 按配置档快照和会话 ID 选择目标。认证输入、传输审阅、临时转发、Git 写入确认仍由原模块管理。监控被遮挡或失焦时暂停；任务选择列表只读取现有通知。

### 首次进入工作区的字体成本

`Fonts::window_fonts` 从终端字体加载时已建立的目录中筛选系统等宽、中文回退和 Emoji 字体元数据。最多保留 64 个记录引用，记录费用不超过 256 KiB，复用原有的 FontDiscovery 额度。首次创建独立界面字体后释放这份列表。扫描不完整、超过上限或没有目录时仍由按需加载路径处理。终端单窗格启动时不建立界面字形缓存。
