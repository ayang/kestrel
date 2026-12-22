# 架构与性能说明

## 顶层结构

```text
main.rs
  ├─ cli::run(args)           无 GUI 命令（search/list-presets/install-preset/run-extension/doctor）
  ├─ ipc::send(Show)          已有实例？通知后退出
  └─ eframe::run_native       KestrelApp

KestrelApp（主线程，egui 事件循环）
  ├─ 输入/键盘处理            Enter、Tab、方向键、快捷键
  ├─ Theme + fonts + icons     每帧生成主题令牌并绘制
  ├─ search::core_search       应用/文件/计算器/网页/剪贴板/片段
  ├─ extensions::engine        扩展命令、声明式动作和 JavaScript 脚本
  ├─ fileindex                 后台线程构建并缓存
  ├─ clipboard monitor         后台线程，仅在启用时读取
  ├─ global-hotkey 回调        设置原子标志并请求重绘
  ├─ StatusNotifierItem 托盘    独立服务线程，点击/菜单发送切换/退出标志
  └─ loopback IPC listener      Show / Quit / Reload
```

搜索、文件索引、扩展和平台适配都在库 crate 中，不依赖 egui；`app.rs` 只负责编排与绘制。因此可以单独测试引擎，也便于替换 GUI 层。

## 线程与数据流

### 文件索引

1. 启动时 `start_file_index(ctx, use_cache=true)` 启动 `kestrel-file-index` 线程。
2. 如果存在 `file-index.json` 缓存，先通过 channel 发送 `CacheLoaded`；UI 立即变得可搜索。
3. 随后重新遍历配置的根目录，期间每 1024 个条目发送 `Progress`，完成后发送 `Finished` 并原子写入缓存。
4. 手动重建时增加 `job id`；旧任务的事件按 id 丢弃。旧索引在重建期间被清空，UI 显示索引进度。
5. 索引器 BFS 遍历、不跟随符号链接，跳过隐藏项（可配置）、`node_modules`、`target`、`.git`、`Library`、`AppData` 等目录；`.app`/`.framework` 不深入。条目数达到配置上限即标记 `truncated`。
6. 全量构建完成后同一线程用 `notify` 递归监听配置根目录；事件静默 350ms 后合并为一批，`collect_updates` 生成增量补丁（存在路径 upsert、失踪路径及子树 removal；新目录递归展开）并通过 channel 发送给 UI。`FileIndex::apply_update` 原地增删条目，延迟约 1.5s 后在后台线程写回缓存。重建索引时会 stop 旧 watcher。

每行文件记录保存路径、小写名称、相对路径小写、文件名拼音首字母、类型、大小、修改时间；匹配时无需重复小写化或重新转换拼音。

### 搜索

`core_search` 首先识别显式前缀/命令，再回退到普通结果：

- `>`：命令模式，打开外部终端（空 `>` 打开交互终端，否则运行用户输入的命令并在结束后保留 shell）；终端由配置或自动检测选择，不内置终端模拟器；
- `open` / `find`：文件索引（`find` 在主操作中调用文件管理器定位）；
- `f` / `fm` / `a`：单/双字母前缀模式，必须后跟空白才生效（避免打字时抢占普通查询）：`f <名称>` 只搜文件并直接打开，`fm <名称>` 只搜图片/音频/视频等媒体文件（按扩展名过滤，跳过目录），`a <名称>` 只搜应用程序；
- 剪贴板关键字、片段关键字、`settings`/`preferences`；
- 内置系统命令、别名关键字（`{query}` 模板替换）；Google、DeepSeek 等网页搜索只是默认别名，不再有独立的内置网页搜索/回退路径；
- 空查询：收藏项 → 常用应用 → 设置入口；
- 普通查询：计算器/内联工具结果（最高分）→ 系统命令 → 收藏作为优先层；应用程序与文件按同一套相关度分数统一排序。

普通结果使用 O(mn) 动态规划模糊匹配分数，并加较小的使用频率/最近使用加成（使用频率按 60 天半衰期做 frecency 衰减）：连续匹配优先于词边界首字母（如 `vsc` 匹配 `visual studio code`），词内跳跃受限，跨长元数据随意分散的字符会被过滤，完全相同的名称/token 有额外加成。应用搜索按字段分层加权：显示名称最高，本地化/默认英文名与拼音次之，`Keywords`/`GenericName` 明确关键词再次，`Comment` 描述较低，桌面文件名/可执行文件名/父目录等路径派生文本最低；拼音字段只由汉字生成（同时提供首字母与完整拼音 token，如 `微信` → `wx`/`weixin`），不重复 ASCII 名称/别名；对于只带英文名称的常见系统应用（日历、计算器、文件管理器等），扫描时会补充内置中文别名，因此同样可以用中文或拼音找到。元数据与拼音按词匹配，且只保留当前 locale 的翻译描述并限制搜索串长度，避免不同翻译/描述词拼出偶然子序列或路径巧合压过真正的文件名匹配。文件名匹配权重高于路径匹配，文件名中的连续命中会排在路径中分散命中的前面。ASCII 查询除了匹配名称/元数据原文，还会匹配预计算的中文拼音首字母与完整拼音串（应用在扫描时生成，文件在索引/缓存中保存），因此 `wx`、`weixin` 都可以发现「微信」。所有字符串都在排序前计算为分数，排序后截断到 `max_results`。别名与收藏统一存放在配置的 `aliases`/`favorites` 中，设置 › Aliases 提供独立编辑页（示例模板、类型提示、重复/保留关键字与 URL 校验、预览）；旧版 `web_searches` 在 `Config::sanitize()` 中迁移为 URL 别名。设置 › General 的 `Disable input method in search`（`disable_search_ime`，默认 `false`）会在禁用时清除启动器搜索框帧末尾的 egui IME 输出，让按键直接进入搜索框而不触发系统输入法（拼音首字母/全拼匹配仍可查找中文应用和文件）；设置页中的文本框不受该选项影响。该选项在启动时读取并在整个进程生命周期内保持不变，修改后需要重启 Kestrel 才能生效，以避免在已聚焦的 X11 窗口上反复销毁/重建 XIM 上下文导致输入法失去焦点。X11/XWayland 窗口在启动前还会读取根窗口的 `XIM_SERVERS`：若 `XMODIFIERS` 指向的 XIM 服务与桌面实际注册的服务不一致（例如 `XMODIFIERS=@im=fcitx5` 但桌面只提供 `@server=ibus`），会仅对 Kestrel 进程改用已注册的服务名，避免 winit 回退到无输入法的本地 XIM（子进程仍会收到桌面会话原始的 `WAYLAND_DISPLAY`/`XMODIFIERS`）。界面语言由 `src/i18n.rs` 管理，`config.json` 的 `language` 支持 `en` 与 `zh-CN`，设置 › General › Language 可即时切换（托盘菜单等启动时创建的文本在重启后更新）；英文字符串同时作为翻译键，未翻译的动态内容回退英文。

### 内联补全

- `complete::matches(query, config, extensions)` 只做“当前查询是候选完整文本的前缀”匹配，候选来自别名关键字、已启用扩展的命令/菜单关键字、当前匹配命令的参数 `completions` 和内置小工具语法。
- 补全不进入搜索结果：UI 在搜索框文字后绘制淡色虚影与 `Tab` 键帽，通过 `app.rs` 的 `complete_inline` 处理 `Tab` 接受与候选循环；一旦继续编辑即清除循环状态。
- 结果列表始终只由 `core_search` / `extension_search` 产生，不会因为补全多出额外行。

### 扩展

1. `ExtensionManager` 从 `data/extensions/<slug>/extension.json` 加载扩展，校验命令、关键字、权限和脚本入口，并维护 `extensions-state.json` 中的启用状态。
2. 每次查询变化时，`ExtensionManager::match_query` 找出最长匹配关键字：
   - 直接命令关键字返回一个可执行项；
   - 扩展级关键字在多命令扩展中返回命令菜单项。
3. 选择命令后：
   - 声明式命令在本地按顺序校验权限并生成 `Effect`（复制、打开 URL/路径、启动应用、通知）；
   - JavaScript 命令在 `kestrel-extension` worker 线程中用内嵌 QuickJS 执行 `main.js` 的 handler，通过 `kestrel.*` 或返回的 `actions` 产生动作，再统一做权限校验；声明权限后还可同步调用受大小/超时上限约束的 `readTextFile`、`fetch` 和持久化 `storage`（`data/extension-data/<id>/storage.json`）；
   - UI 收到 `RunOutcome` 后应用效果并写入活动日志。
4. `launch_app` 按应用名称解析已扫描应用，或用 `program` + `args` 直接启动可执行文件；不经过 shell，不拼接命令字符串。
5. 命令声明 `completions` 时，`extension_search` 在关键字命中后附加重排过（前缀优先、模糊其次）的建议项；Enter 直接以该参数执行，`Tab` 用 `Extension::first_completion` 补全第一个前缀匹配。

关键状态机位于 `app.rs` 的 `start_extension_command` / `poll_extension_events` / `apply_extension_outcome`。UI 不等待后台脚本完成；扩展脚本只能通过受限的 `kestrel` API 产生动作，最终权限检查由 Rust 侧执行，文件/网络/存储在 Rust 侧同样校验权限与上限。

### 剪贴板

- `clipboard_enabled` 是 `Arc<AtomicBool>`，UI 切换时即时生效。
- 监控线程仅在此标志为真时访问剪贴板，间隔 300ms；文本按最近值去重，图片按采样哈希去重并在工作线程 PNG 编码后发送文件名与字节。
- 文本若可识别为文件列表（`file://` URI 或每行一个已存在的绝对路径）会存为 Files 条目；图片保存到 `data/clip-images/` 并随历史清理删除孤儿文件。
- 主线程 lazy 创建另一个 `arboard::Clipboard` 来写入；这样在 X11/Wayland 下进程存活期间保持剪贴板所有者。图片通过 `set_image` 写回，文件列表按平台写入剪贴板。
- 可选 `auto_paste` 在复制动作隐藏窗口后延迟约 240ms 调用平台粘贴快捷键（Windows `SendInput`，macOS AppleScript，Linux X11 通过 `x11rb` XTest；Wayland 不提供自动粘贴，也不会为了粘贴打开 XDG RemoteDesktop portal；ydotool/xdotool 仅作为后备）。
- 历史用 JSON 持久化；写入、去重、保留期和数量上限由 `ClipboardHistory` 保证。文本上限 200 KB。

### 快速预览与动作菜单

- `preview.rs` 只读取有界数据：文本最多 12 KB / 4000 字符，文件夹最多列出 40 项，图片只读头部尺寸；`app.rs` 在 `Ctrl+P` 打开预览时按选中项路径惰性加载并缓存，图片额外生成最大 256px 宽的纹理。
- `Ctrl+K` 动作菜单的状态保存在 `action_palette`，可选动作由选中结果推导（打开、定位、复制、收藏、预览）；菜单打开时键盘事件由启动器单独消费。

### 全局快捷键与 IPC

- X11、Windows 和 macOS 使用 `global-hotkey`（在 Linux 使用 X11 线程，Windows 使用注册热键线程，macOS 使用系统事件处理器）。事件回调只设置 `Wake` 原子标志并调用 `ctx.request_repaint()`，所有状态修改仍在 UI 线程。
- Wayland 会话优先使用 XDG Desktop Portal 的 `org.freedesktop.portal.GlobalShortcuts`：`HotkeyService::with_wakers` 在检测到 `WAYLAND_DISPLAY` 或 `XDG_SESSION_TYPE=wayland` 后启动独立线程和 tokio 运行时，由 `ashpd` 完成 CreateSession、BindShortcuts，并监听 Activated。快捷键的 `preferred_trigger` 从 Kestrel 语法转换为 XDG shortcuts 语法（例如 `Alt+Space` → `ALT+space`），只使用 portal 允许的 `CTRL`、`ALT`、`SHIFT`、`LOGO` 与 xkbcommon keysym 名称。
- xdg-desktop-portal 1.20+ 的 host app 注册要求：在创建 shortcut session 前，`platform/portal_identity.rs` 以应用 ID `dev.kestrel.Kestrel` 确认 `$XDG_DATA_HOME/applications/dev.kestrel.Kestrel.desktop` 存在（没有系统副本时写入带 `NoDisplay=true` 和标记的隐藏条目），并把自绘 256×256 图标写到用户的 hicolor 图标目录，然后通过 GlobalShortcuts 代理所在的同一 zbus 连接调用 `org.freedesktop.host.portal.Registry.Register`。沙箱应用跳过这一步；旧版 portal 没有该接口时继续兼容。
- 每次修改热键都会创建新的 portal session；新绑定成功后才关闭旧 session，失败时旧 session 仍有效。后台线程通过两路回调与 UI 交互：Activated 回调唤醒启动器（与系统热键共用一条 `Wake` 路径），状态/重绘回调请求 UI 重绘而不误触发展示。设置页通过 `take_status` 接收 Bound/Failed 并更新配置；在设置页改键时，新值要等 portal 确认后才写入 `config.hotkey`。
- Activated 事件携带的 `activation_token` 会与热键标志一起交给 UI 线程；`platform/wayland_activation.rs` 通过 `eframe::Frame` 的原始 Wayland handle，在同一个 `wl_display` 上使用独立事件队列调用 `xdg_activation_v1.activate(token, surface)`，使合成器可以恢复被最小化的现有窗口。没有 token 的唤起（例如 `--show` IPC）只发送 `RequestUserAttention` 作为尽力而为的回退。
- 热键、托盘左键和托盘菜单的“Show / Hide Kestrel”共用同一个 `toggle` 标志。更新循环收到切换请求时，如果窗口尚未聚焦或已经最小化，就恢复/置前；如果窗口已经可见且聚焦，就最小化隐藏。`show_window`/`raise_window` 同时发送 `WindowLevel(AlwaysOnTop)` 和 `Focus`；Wayland 下窗口层级请求不可用，热键/托盘 token 通过 `xdg_activation_v1` 生效。
- Linux 托盘图标由 `platform/tray.rs` 使用 `ksni` 实现为 StatusNotifierItem/AppIndicator，提供多种尺寸的 ARGB 图标以及“Show / Hide Kestrel”“Quit Kestrel”菜单项。`ksni` 在当前 tray 事件里通过 `current_xdg_activation_token()` 取得合成器的 activation token，再交给同一 `Wake` 路径，因此最小化后的窗口也能被托盘点击恢复。GNOME 需要启用 AppIndicator/KStatusNotifierItem 扩展。
- portal 不可用、用户取消或桌面拒绝绑定时，状态变为 Failed：设置页显示持久提示，并建议把系统快捷键绑定到 `kestrel --show`；Wayland 下的 focus 策略限制见 [PLATFORM.md](PLATFORM.md)。
- IPC 只监听 `127.0.0.1:47653` 的三条固定文本消息（`show`/`quit`/`reload`），不做文件传输或命令执行。无法绑定时只影响单实例唤起，并在设置页显示警告。
- `--show` 或重复启动会尝试发送 `show`；成功后立即退出，由原实例负责唤起窗口。

### 任务栏窗口与图标

- 主窗口通过 `ViewportBuilder::with_icon` 与首帧 `ViewportCommand::Icon` 安装 `icons::app_icon()`。图标是 256×256 的 RGBA 位图：圆角琥珀色方块 + 深色几何 K，带 4×4 超采样边缘；不依赖字体或外部资源。
- `hide_to_tray`（默认开启）决定主窗口是否带任务栏按钮：Windows 在启动后把主窗口设为 `WS_EX_TOOLWINDOW` 并移除 `WS_EX_APPWINDOW`，隐藏时通过 `minimize_to_tray`（`ShowWindow(SW_HIDE)` + `SW_SHOWMINNOACTIVE`）立即刷新任务栏并保持最小化；X11 使用 winit 的 skip-taskbar 启动属性；Wayland 与 macOS 回退为最小化到任务栏。关闭该选项后窗口恢复为普通任务栏窗口（需重启）。
- 启动器隐藏时仍发送 `Minimized(true)` 并清空查询/结果（不使用 `Visible(false)`，否则 Windows 上 `request_redraw` 的 `RDW_INTERNALPAINT` 不会派发，winit 事件循环不再运行 `update`，托盘/热键唤醒会失效）。窗口保持最小化存活；`show_window` 发送 `Minimized(false)`、重新居中、`Focus`。Wayland 上 `Minimized(false)` 是 winit 的 no-op，portal 唤起会依靠 activation token 完成恢复/提升。
- 从任务栏恢复时，窗口获得焦点而不会经过 Kestrel 的 `--show` 路径。`update` 在隐藏状态下观察焦点从失去到恢复（或指针/键盘事件出现在仍可见的窗口上），然后调用同一套 `show_window` 重置逻辑。处于最小化状态时直接返回，不重绘，避免后台占用。
- Linux 启动 `platform/tray.rs` 常驻托盘服务，窗口最小化后托盘图标仍在；通过 `ksni` 提供 StatusNotifierItem 图标和显示/隐藏/退出菜单。macOS 菜单栏和 Windows 托盘的独立常驻图标尚未实现；当前任务栏图标属于应用窗口本身。
- `tests/tray_probe.rs` 是需 `--ignored` 运行的手动探针，配合 `tests/fixtures/mock_status_notifier_watcher.py` 验证 `org.kde.StatusNotifierItem` 服务注册到 watcher。

## 性能要点

1. **按需重绘**：没有动画时只响应输入、后台完成事件、toast 到期或自发请求；剪贴板轮询不强制 UI 刷新。
2. **不阻塞 UI**：索引、脚本、剪贴板、IPC 都在独立线程；channel 只传拥有型数据。
3. **缓存就绪**：文件索引缓存让首次搜索不需要等全量扫描；扫描在后台刷新。
4. **O(mn) 模糊匹配**：每个查询-候选对使用一次滑窗动态规划；ASCII 路径避免分配和字符解码。应用元数据的搜索串按当前 locale 精简并设长度上限，匹配时按词评分；文件候选预先保存小写版本，路径只按相对路径匹配，避免主目录公共前缀造成噪声。
5. **最多两个字段**：文件搜索对名称与相对路径最多两次匹配，任何一次命中即可；应用搜索只对名称和“名称+关键字”做匹配。
6. **有界资源**：索引条目、扩展日志、结果数、超时、历史条数都有上限；不会无限增长。
7. **脚本只在选择命令后运行**：扩展脚本由内嵌 QuickJS 在 worker 线程中执行，不随每次按键启动子进程。
8. **轻量渲染**：图标是用 egui Shape 绘制的几个几何形状；没有大位图/模糊/阴影纹理开销。真实应用图标按需解码为 64×64 纹理并缓存。

当前在虚拟 X11 会话中的调试二进制实测：2 万条文件索引下普通查询（含“chrome”匹配、应用扫描）约 25ms；这些数字包含调试构建开销，release 模式会显著更低。性能瓶颈通常是磁盘上的首次索引构建和扩展脚本本身，而不是 UI。

## 视觉设计

- 主题令牌集中在 `theme.rs`：深/浅色背景、表面层级、边框、文字层级、accent 及派生色。强调色有 amber、teal、blue、rose、violet、lime 六种。
- 窗口透明 + 圆角面板；阴影由 egui 绘制。透明效果需要合成窗口管理器；不透明时界面仍然清晰。
- 字体：`fonts.rs` 在 Linux/macOS/Windows 的常见路径中查找 UI 字体、粗体和 CJK 字体（Noto Sans CJK、PingFang、微软雅黑等），未找到时保留 egui 默认字体。中文、日文、韩文结果在示例截图和测试中正常显示。
- 图标：`icons.rs` 用路径/圆形/圆角矩形绘制 12 种类型图标和品牌标记，不依赖图标字体或外部资源。

## 平台抽象

- 应用发现：`platform/apps.rs`（Linux `.desktop` 解析与图标查找；macOS 应用目录递归；Windows 开始菜单/任务栏快捷方式）。
- 打开与定位：`platform/open.rs`；Linux 用 `xdg-open` 与常见文件管理器，macOS 用 `open -R`，Windows 用 Explorer `/select`。
- 系统命令：`platform/system.rs`。
- 路径：`platform/paths.rs` 使用各平台惯例目录并支持环境变量覆盖，便于测试与便携部署。
- 热键：`platform/hotkey.rs` 负责解析、X11/Windows/macOS 注册、Wayland portal 会话与错误恢复。默认 `Alt+Space`（macOS 为 `Option+Space`，避免与 Spotlight 的 `Cmd+Space` 冲突）并避开中文输入法常用的 `Ctrl+Space`；可在设置中更改。关于页会按当前配置动态显示主热键，macOS 使用 ⌘/⌥/⌃/⇧ 符号。
- Wayland 激活：`platform/wayland_activation.rs` 把 portal activation token 应用到当前窗口；使用原始 `wl_display` 指针和独立事件队列，避免接管 winit 的事件队列。

## 错误处理

- 应用层操作失败（打开、剪贴板、热键注册、扩展安装、保存）都转换为 toast 或设置页消息，不 panic。
- 扩展命令错误会显示 toast 并写入设置 › Extensions 的活动日志；后台 worker 启动失败也会回落为 UI 错误。
- 索引线程/剪贴板线程失败会重试或显示错误；IPC 端口冲突不影响主功能。
- 配置损坏时回退默认值并打印到 stderr；配置保存使用临时文件 + rename。

## 测试策略

- 纯逻辑在 `#[cfg(test)]` 中单测，覆盖扩展清单校验、多命令匹配、预设动作和内嵌 JavaScript 处理器。
- `tests/examples.rs` 端到端运行扩展示例和内置预设，验证声明式动作、QuickJS 脚本与权限校验。
- `tests/portal_probe.rs` 是需显式 `--ignored` 运行的 Wayland portal 探针；在没有真实桌面确认流程的环境里，可用 `tests/fixtures/mock_global_shortcuts.py` 这个本地 D-Bus mock portal 验证 host app 注册、CreateSession/BindShortcuts/Activated、activation token 以及第二次绑定。该测试在非 Linux 平台编译为空。
- GUI 在 Linux Xvfb 下用 XTest 进行人工驱动的冒烟验证（键入、Enter、Esc、IPC、设置导航、明暗主题切换、复制到剪贴板后检查历史）。该验证脚本不属于产品代码。
