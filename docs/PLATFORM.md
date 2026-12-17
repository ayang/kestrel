# 平台支持与功能矩阵

## 验证状态

| 平台 | 状态 |
| --- | --- |
| Linux x86_64 | 在本环境构建；X11/Xvfb + 软件 Mesa 下实际启动 GUI，用真实键盘/鼠标事件验证了搜索、工作流、Enter 动作、剪贴板历史、IPC 唤起、设置页和明暗主题切换。另验证了窗口图标属性、最小化后的焦点恢复、Wayland `GlobalShortcuts` portal 客户端的绑定/激活/重新绑定（使用本地 mock portal），以及托盘服务向 mock StatusNotifierWatcher 注册。热键切换判定和托盘图标渲染色值由单元测试覆盖。 |
| macOS | 代码路径与平台依赖已实现（`open`、`arboard`、`global-hotkey`、系统命令 cfg），未在 macOS 主机上编译/运行；CI 矩阵已配置。 |
| Windows | 代码路径已实现（开始菜单扫描、Explorer 定位、PowerShell 回收站、Win32 锁屏/睡眠），未在 Windows 主机上编译/运行；CI 矩阵已配置。 |

Linux 的 Wayland 路径没有在真实 GNOME/KDE 会话中完成人工确认：headless GNOME 50 能发现 portal 与其 GlobalShortcuts 后端，但绑定会等待系统对话框输入；因此用 `tests/portal_probe.rs` 配合本地 D-Bus mock portal 验证了 host app 注册、CreateSession、BindShortcuts、Activated（含 activation token 解析）与重新绑定流程。另外在真实 xdg-desktop-portal 1.21 上验证了 host Registry 行为：缺少 `dev.kestrel.Kestrel.desktop` 时 `Registry.Register` 返回 `App info not found`，在用户 XDG 数据目录写入隐藏条目后注册成功；生成的条目可被 `GDesktopAppInfo` 解析，GTK 4 图标主题能按 `dev.kestrel.Kestrel` 找到写入的图标。本环境中的 headless GNOME 窗口在 Wayland 初始化阶段挂起，Kestrel 的 GUI 没能在真实 Wayland 合成器上启动，因此 `activation_token` 对现有表面的实际恢复/聚焦效果尚未做端到端观测；该路径只通过编译与客户端的 token 接收测试。本机没有启用真实 GNOME AppIndicator 扩展/StatusNotifierWatcher；托盘服务已用 `tests/tray_probe.rs` 和 `tests/fixtures/mock_status_notifier_watcher.py` 验证能向 StatusNotifierWatcher 注册，但未在真实 GNOME 顶栏完成图标/菜单观察。X11 的任务栏窗口管理器也没有安装，任务栏按钮本身未通过真实面板观察，只验证了窗口图标属性和最小化后的焦点恢复。

## 功能矩阵

图例：✅ 已实现并经过部分/完整验证；🟡 已实现但平台/环境有限制；➖ 不适用；❌ 尚未实现。

| 能力 | Linux | macOS | Windows | 备注 |
| --- | :---: | :---: | :---: | --- |
| 应用扫描与启动 | ✅ | 🟡 | 🟡 | Linux 解析 `.desktop` 与 PNG 图标；macOS 扫描 `.app`；Windows 扫描开始菜单 `.lnk/.url/.exe` 与任务栏固定项。macOS/Windows 代码未在本机运行。 |
| 文件索引/搜索 | ✅ | 🟡 | 🟡 | 同一套后台索引；跨平台路径处理。 |
| 计算器/单位换算 | ✅ | ✅ | ✅ | 纯 Rust。 |
| 网页搜索关键字与回退 | ✅ | ✅ | ✅ | 使用系统默认浏览器。 |
| 剪贴板文本历史 | ✅ | 🟡 | 🟡 | 由 `arboard` 实现；Linux Wayland 需要支持 data-control 的合成器；只保存文本。默认关闭。 |
| 复制结果到剪贴板 | ✅ | ✅ | ✅ | 自动粘贴到前台应用 ❌。 |
| 文本片段搜索/复制 | ✅ | ✅ | ✅ | 自动按键展开 ❌。 |
| 系统命令 | 🟡 | 🟡 | 🟡 | 锁屏/睡眠/清空回收站按平台调用外部工具，未在所有桌面环境验证。 |
| 工作流 Script Filter/动作链 | ✅ | 🟡 | 🟡 | 脚本需要对应解释器存在。macOS 的 AppleScript 未支持。 |
| Alfred `.alfredworkflow` 导入 | ✅ | 🟡 | 🟡 | 支持 bash/zsh 以及外部脚本；Windows 需 Git Bash/msys 等提供 `bash`/`sh` 才能运行内联 shell 工作流。 |
| 全局唤起热键 | 🟡 | 🟡 | 🟡 | 切换语义：未聚焦时显示并置前，再次按下（窗口已聚焦时）最小化隐藏。Linux X11 使用 `global-hotkey`；Linux Wayland 使用 XDG `GlobalShortcuts` portal（需要合成器/桌面支持、host app id/桌面条目，并可能要求用户确认；mock 流程已验证）。X11/Windows/macOS 通过窗口层级请求置顶；原生 Wayland 只能请求激活/置前，不能强制持续置顶。没有 portal 时可绑定系统快捷键到 `kestrel --show`。 |
| 单实例 IPC | ✅ | 🟡 | 🟡 | `127.0.0.1:47653`；端口被占用时功能退化但应用仍可使用。 |
| 主题/强调色/透明度 | ✅ | ✅ | ✅ | 透明需要合成器；不透明时不影响可读性。 |
| CJK 界面字体 | ✅ | 🟡 | 🟡 | 自动查找系统字体；找不到时回退到 egui 默认拉丁字体（中文可能缺字）。 |
| 真实应用图标 | 🟡 | ❌ | ❌ | Linux 查找 freedesktop 图标主题里的 PNG；SVG 不解析；macOS/Windows 使用统一的类型图标块。 |
| 任务栏图标 / 系统托盘 / 最小化唤起 | 🟡 | 🟡 | 🟡 | 窗口允许任务栏按钮；X11/Windows/macOS 使用窗口自绘图标，Wayland 通过匹配的隐藏桌面条目和用户 hicolor 图标提供图标。Linux 额外启动 StatusNotifierItem 托盘图标（点击/菜单切换显示，菜单可退出）；GNOME 需要安装并启用 AppIndicator/KStatusNotifierItem 扩展。`Esc` 或再次按热键最小化窗口，保留任务栏/Dock 按钮，点击任务栏、托盘或热键可恢复启动器。Linux X11 验证了任务栏图标属性和焦点恢复逻辑；未在真实 Windows/macOS 任务栏或真实 GNOME AppIndicator 顶栏上测试。 |

## 未实现的 Alfred 能力

这些能力在逆向报告中确认存在于 Alfred 6，但 Kestrel 目前有意不做或尚未来得及做：

- 联系人、日历、提醒事项、音乐库、邮件、信息、1Password 集成；
- 浏览器书签（Safari/Chrome）；
- 拼写检查、词典释义；
- Quick Look/快速预览、Large Type、Universal Actions；
- 查询历史与使用统计图；
- 富剪贴板（图片、文件列表）、自动粘贴、片段自动按键展开；
- 系统设置搜索（依赖 macOS 的 `systemsettings*.json` 数据）；
- Alfred Remote（iOS）及远程控制；
- 工作流可视化编辑器、画布、通用条件/过滤/Join/Split/表达式/对话框节点；
- AppleScript、JavaScript for Automation、Alfred UI（`.alfredui`）运行时；
- 主题 `.alfredappearance` 导入与导出的精确兼容；
- macOS 系统命令全集（eject、volume、screensaver、force quit 等）。

这些缺口在 [README](../README.md) 的路线图中有对应条目；路线图不代表已交付。

## 数据与配置位置

| 内容 | Linux | macOS | Windows |
| --- | --- | --- | --- |
| 配置 | `$XDG_CONFIG_HOME/kestrel` 或 `~/.config/kestrel` | `~/Library/Application Support/Kestrel` | `%APPDATA%\Kestrel` |
| 数据/工作流 | `$XDG_DATA_HOME/kestrel` 或 `~/.local/share/kestrel` | `~/Library/Application Support/Kestrel` | `%LOCALAPPDATA%\Kestrel` |
| 缓存/文件索引 | `$XDG_CACHE_HOME/kestrel` 或 `~/.cache/kestrel` | `~/Library/Caches/Kestrel` | `%LOCALAPPDATA%\Kestrel\cache` |

相关文件：

```text
config/config.json
config/usage.json
config/workflows-state.json
data/clipboard.json
data/workflows/<slug>/workflow.json
data/workflow-data/<slug>/
cache/file-index.json
cache/workflow-cache/<slug>/
```

可通过 `KESTREL_CONFIG_DIR`、`KESTREL_DATA_DIR`、`KESTREL_CACHE_DIR` 覆盖，用于便携模式或隔离测试。

## Linux 运行说明

### 运行库/构建依赖

典型 Debian/Ubuntu 构建需要：

```bash
sudo apt-get install -y build-essential pkg-config libxkbcommon-dev \
  libwayland-dev libx11-dev libgl1-mesa-dev
```

运行时需要 X11 或 Wayland、OpenGL（Mesa）以及 XDG 桌面工具。`xdg-open` 用于打开文件/链接；`bash`/`sh`/`zsh`、`python3` 取决于你安装的插件与示例。

### Wayland 限制

- Wayland 会话（检测 `WAYLAND_DISPLAY` 或 `XDG_SESSION_TYPE=wayland`）通过 XDG Desktop Portal 的 `org.freedesktop.portal.GlobalShortcuts` 注册快捷键。桌面会显示确认或改键界面，最终组合键可能由桌面决定；没有实现该 portal 的合成器/桌面会收到错误提示，此时请把系统快捷键绑定到 `kestrel --show`。
- xdg-desktop-portal 1.20+ 要求 host app 通过 `org.freedesktop.host.portal.Registry.Register` 声明 reverse-DNS app id，并要求 `GDesktopAppInfo` 能找到 `<app-id>.desktop`。Kestrel 使用 `dev.kestrel.Kestrel`；若系统目录中没有该条目，会在 `$XDG_DATA_HOME/applications/dev.kestrel.Kestrel.desktop`（默认 `~/.local/share/applications/`）写入一个 `NoDisplay=true` 的隐藏条目，并把自绘图标写到 `$XDG_DATA_HOME/icons/hicolor/256x256/apps/dev.kestrel.Kestrel.png`。条目带 `X-Kestrel-Portal-Alias=true` 标记，Kestrel 只会更新/删除自己写入的条目；如果 `$XDG_DATA_HOME` 不可写，会提示无法准备桌面条目。删除这个隐藏条目会导致 portal 注册再次失败，错误为 `An app id is required` 或 `App info not found`。
- portal 的 `Activated` 信号到达时，Kestrel 会把其 `activation_token` 应用到现有 `wl_surface`（`platform/wayland_activation.rs`，通过 `xdg_activation_v1`）；合成器可用它把被最小化的窗口恢复到前台并授予键盘焦点。没有 activation token 的唤起（例如通过 IPC 的 `kestrel --show`）只能发送用户注意请求，部分合成器仍可能拒绝从最小化状态恢复。
- 启动器和设置窗口的“任务栏”按钮由桌面面板/停靠栏决定。Kestrel 通过 StatusNotifierItem 提供 Linux 托盘图标（点击/菜单切换，菜单可退出）；GNOME Shell 默认不显示 StatusNotifierItem，需要安装并启用 AppIndicator/KStatusNotifierItem 扩展，否则托盘图标不可见，应用仍可通过热键、任务栏或 `kestrel --show` 使用。
- 原生 Wayland 没有通用的“始终置顶”协议：热键/托盘唤起会通过 activation token 请求激活和聚焦，并在支持的平台上发送 `WindowLevel(AlwaysOnTop)`；但 GNOME Wayland 无法保证窗口在被其他窗口点击后仍保持在最上层。需要持久置顶时应使用 X11/XWayland/Windows/macOS。
- 透明窗口依赖合成器；没有合成器时建议把设置里的透明度设为 1.00。
- 剪贴板读取通过 `arboard` 的 Wayland data-control 支持；如果合成器未暴露该协议，剪贴板历史可能无法读取或写入。

### 系统命令依赖

- 锁屏：`loginctl lock-session`，回退到 `xdg-screensaver lock`、`gnome-screensaver-command -l`、`swaylock`。
- 睡眠：`systemctl suspend`。
- 清空回收站：`gio trash --empty`，回退到删除 `~/.local/share/Trash/{files,info}` 的内容。

找不到对应工具时会显示错误 toast，不会崩溃。

## macOS 运行说明

- 应用扫描根目录：`/Applications`、`/System/Applications`、`/System/Applications/Utilities`、`~/Applications`，以及环境变量 `KESTREL_EXTRA_APP_DIRS`（冒号分隔）。
- 文件打开/定位使用 `open` / `open -R`；系统命令使用 `pmset`、`osascript` 与控制台辅助程序。
- 实时全局热键依赖辅助功能/输入监控权限（由 macOS 的 `global-hotkey` 后端要求决定）；未授权时请用系统快捷键调用 `kestrel --show`。
- 没有 AppleScript 工作流动作支持；导入时会被报告为不支持。示例工作流需要 `python3`。
- 未提取 `.icns`/应用真实图标。

## Windows 运行说明

- 开始菜单与固定快捷方式扫描来源：`%ProgramData%`、`%APPDATA%`Start Menu、用户固定任务栏、`%LOCALAPPDATA%\Microsoft\WindowsApps`。
- 通过 Shell 打开 `.lnk`/`.url`/`.exe`（`open` crate）。
- 文件管理器定位使用 `explorer.exe /select,<path>`。
- 清空回收站使用 PowerShell `Clear-RecycleBin`；锁屏/睡眠使用 `rundll32`。
- 内联 bash/zsh 工作流需要 `bash` 或 `sh` 位于 `PATH`（例如 Git for Windows 的 `usr/bin`）；否则导入器会给出警告，脚本执行会报告找不到程序。原生工作流建议直接调用跨平台可执行文件（如 Python/Node）。
- 未做 UWP/MSIX 包的深度枚举，也未提取真实应用图标。
- Windows 上目前只提供一个控制台子系统二进制，直接双击会出现控制台窗口；CLI 命令则依赖这个控制台输出。可把 `kestrel --show` 放进快捷方式或启动脚本。GUI 子系统与 CLI 分离的打包方式尚未实现。

## macOS 打包限制

- 目前只提供裸可执行文件，不包含 `.app` 包、`Info.plist`、签名或公证；因此 Dock/菜单栏行为和热键权限提示取决于启动方式。要作为普通 Mac 应用分发，需要额外制作 app bundle。

## CI

`.github/workflows/ci.yml` 配置了 Ubuntu、macOS、Windows 的 `cargo test --locked` 与 release 构建。该矩阵是工程配置，不能替代在对应平台上的实际运行验证；当前交付环境只执行了 Linux 本机构建与 Xvfb 交互冒烟测试。
