# 平台支持与功能矩阵

## 验证状态

| 平台 | 状态 |
| --- | --- |
| Linux x86_64 | 在本环境构建；X11/Xvfb + 软件 Mesa 下实际启动 GUI，用真实键盘/鼠标事件验证了搜索、扩展、Enter 动作、剪贴板历史、IPC 唤起、设置页和明暗主题切换。另验证了窗口图标属性、最小化后的焦点恢复、Wayland `GlobalShortcuts` portal 客户端的绑定/激活/重新绑定（使用本地 mock portal），以及托盘服务向 mock StatusNotifierWatcher 注册。热键切换判定和托盘图标渲染色值由单元测试覆盖。 |
| macOS | 代码路径与平台依赖已实现（`open`、`arboard`、`global-hotkey`、系统命令 cfg），未在 macOS 主机上编译/运行；CI 矩阵已配置。 |
| Windows | 在本机 Windows 桌面会话编译并运行了 release exe（GUI 子系统，无控制台窗口）。用真实键盘/鼠标事件验证了通知区域托盘图标可见且已向 Explorer 注册、左键点击切换显示/隐藏、右键菜单退出、窗口/任务栏图标、`Alt+Space` 全局热键的最小化/恢复/置前，以及 `kestrel --show` 唤起已最小化实例；CLI 子命令在终端和重定向下输出正常。另在真实 GUI 中验证了应用/文件按相关度排序、应用显示从 Shell 提取的独立图标、桌面 `.lnk` 不再作为文件重复列出、系统命令模糊匹配优先展示、从搜索结果启动 Notepad，以及空查询紧凑窗口、输入展开/清空回缩、右侧设置按钮、托盘设置菜单和失去焦点隐藏开关。其余 Windows 代码路径（Explorer 定位、PowerShell 回收站、Win32 锁屏/睡眠）已编译，未逐项做真机交互验证。 |

Linux 的 Wayland 路径没有在真实 GNOME/KDE 会话中完成人工确认：headless GNOME 50 能发现 portal 与其 GlobalShortcuts 后端，但绑定会等待系统对话框输入；因此用 `tests/portal_probe.rs` 配合本地 D-Bus mock portal 验证了 host app 注册、CreateSession、BindShortcuts、Activated（含 activation token 解析）与重新绑定流程。另外在真实 xdg-desktop-portal 1.21 上验证了 host Registry 行为：缺少 `dev.kestrel.Kestrel.desktop` 时 `Registry.Register` 返回 `App info not found`，在用户 XDG 数据目录写入隐藏条目后注册成功；生成的条目可被 `GDesktopAppInfo` 解析，GTK 4 图标主题能按 `dev.kestrel.Kestrel` 找到写入的图标。本环境中的 headless GNOME 窗口在 Wayland 初始化阶段挂起，Kestrel 的 GUI 没能在真实 Wayland 合成器上启动，因此 `activation_token` 对现有表面的实际恢复/聚焦效果尚未做端到端观测；该路径只通过编译与客户端的 token 接收测试。本机没有启用真实 GNOME AppIndicator 扩展/StatusNotifierWatcher；托盘服务已用 `tests/tray_probe.rs` 和 `tests/fixtures/mock_status_notifier_watcher.py` 验证能向 StatusNotifierWatcher 注册，但未在真实 GNOME 顶栏完成图标/菜单观察。X11 的任务栏窗口管理器也没有安装，任务栏按钮本身未通过真实面板观察，只验证了窗口图标属性和最小化后的焦点恢复。

## 功能矩阵

图例：✅ 已实现并经过部分/完整验证；🟡 已实现但平台/环境有限制；➖ 不适用；❌ 尚未实现。

| 能力 | Linux | macOS | Windows | 备注 |
| --- | :---: | :---: | :---: | --- |
| 应用扫描与启动 | ✅ | 🟡 | ✅ | Linux 解析 `.desktop` 与 PNG 图标，并扫描 `~/Applications`、`~/AppImages`、`~/Apps` 及配置的 `app_dirs` 中的 `.AppImage`/可执行便携程序；macOS 扫描 `.app`；Windows 扫描开始菜单、任务栏固定项、用户/公共/OneDrive 桌面以及 WindowsApps 里的 `.lnk/.url/.exe`，也扫描默认/配置的便携应用目录，通过 `Action::Launch` 启动（`.lnk/.url` 走 ShellExecute，`.exe` 直接启动），不再按普通文件打开；已在 Windows 真机验证扫描与从搜索结果启动 Notepad。macOS 代码未在本机运行。 |
| 文件索引/搜索 | ✅ | 🟡 | 🟡 | 同一套后台索引；跨平台路径处理。索引就绪后通过 `notify` 监听配置根目录，事件防抖后增量增删/更新条目并延迟写回缓存；中文文件名支持拼音首字母匹配。文件搜索范围内的 `.AppImage`（Linux）、`.exe`（Windows）与 `.app`（macOS）会转换为应用条目并使用 `Action::Launch`/应用打开动作；`find` 仍只定位文件。macOS `.app` 目录会作为条目索引但不深入其内部。 |
| 计算器/单位换算 | ✅ | ✅ | ✅ | 纯 Rust；另含日期/Unix 时间戳、颜色 RGB/HSL/HEX、Base64、SHA-256 内联小工具。 |
| 默认别名与外部打开 | ✅ | ✅ | ✅ | Google、DuckDuckGo、DeepSeek、Documents 等默认作为普通别名在 设置 › Aliases 中编辑或增删；URL 使用系统默认浏览器打开，`{query}` 会做 URL 编码。旧配置的 `web_searches` 会自动迁移为别名。 |
| 剪贴板历史（文本/图片/文件列表） | ✅ | 🟡 | 🟡 | 由 `arboard` 实现；Linux Wayland 需要支持 data-control 的合成器。文本、图片（PNG 缓存到 `clip-images/`）和可识别的文件列表都保存在本机历史中；默认关闭；输入关键字 `clip`（别名 `cb`、`clipboard`）打开（不再占用 `Ctrl+Shift+V`）。`Auto-paste after copy` 默认关闭：Windows 使用 `SendInput`，macOS 通过 AppleScript（可能需要辅助功能权限）；Linux 仅在 X11 会话中通过 XTest 自动粘贴，Wayland 下不提供自动粘贴，也不会打开 XDG RemoteDesktop 远程控制会话；ydotool/xdotool 仅作为后备。使用与限制说明见 [CLIPBOARD.md](CLIPBOARD.md)。 |
| 复制结果到剪贴板 | ✅ | ✅ | ✅ | 图片和文件列表可写回剪贴板（Windows 文件列表经 PowerShell `Set-Clipboard`，macOS 经 AppleScript，Linux 回退为多行路径文本）；可选自动粘贴。 |
| 文本片段搜索/复制 | ✅ | ✅ | ✅ | 自动按键展开 ❌。 |
| 收藏、别名与动作菜单 | ✅ | ✅ | ✅ | 空查询显示收藏；`Ctrl+K`（macOS `Cmd+K`）动作菜单支持打开、用其他应用打开、定位、复制、复制文件名、复制所在文件夹路径、固定/取消收藏、切换预览；设置 › Aliases 独立页面可增删改别名（路径、URL、应用、复制文本、shell、启动程序、扩展命令，支持 `{query}`），并提供示例别名与配置校验。 |
| 快速预览 | ✅ | ✅ | ✅ | `Ctrl+P` 切换右侧 280px 预览面板：文本片段、图片缩略图/尺寸、文件夹前 40 项、文件大小与修改时间；读取上限 12 KB / 4000 字符。 |
| 热键录制与随系统启动 | ✅ | 🟡 | ✅ | 设置 › General 提供 `Record shortcut`（录制按键组合并自动应用；Esc 取消）和 `Launch at login`：Linux 写 `~/.config/autostart/kestrel.desktop`，macOS 写 `~/Library/LaunchAgents/dev.kestrel.Kestrel.plist`，Windows 写 `HKCU\\...\\Run`。 |
| 系统命令 | 🟡 | 🟡 | 🟡 | 锁屏/睡眠/清空回收站按平台调用外部工具，未在所有桌面环境验证。 |
| 命令行与外部终端 | ✅ | 🟡 | 🟡 | 搜索框输入 `>` 打开终端，`> command` 在外部终端中运行并在结束后保留交互式 shell。终端默认自动检测（Linux `$TERMINAL`/常见模拟器，Windows Windows Terminal/`cmd`，macOS `Terminal`），可在设置 › General 或 `config.json` 的 `terminal` 指定。Shell 优先级：设置/`config.json` 的 `shell` → Unix `$SHELL`（如 zsh）/ Windows `%COMSPEC%` → `sh`/`cmd.exe`。不内置终端模拟器；Linux 参数构建与 shell 选择由单元测试覆盖，未在各桌面环境逐一交互验证。 |
| 扩展（多命令/声明式动作/JavaScript） | ✅ | 🟡 | 🟡 | 内嵌 QuickJS 运行扩展脚本，不依赖系统 Node/Python；支持预设、搜索框内联 `completions` 参数建议（`Tab` 接受/循环，不占结果列表）、`launch_app` 启动本地 Agent、权限校验与 AI 生成 `extension.json` 桥接；脚本在声明权限后可使用受大小/超时上限约束的 `readTextFile`、`fetch` 与持久化 `storage`。 |
| 全局唤起热键 | 🟡 | 🟡 | ✅ | 切换语义：未聚焦时显示并置前，再次按下（窗口已聚焦时）最小化隐藏。Linux X11 使用 `global-hotkey`；Linux Wayland 使用 XDG `GlobalShortcuts` portal（需要合成器/桌面支持、host app id/桌面条目，并可能要求用户确认；mock 流程已验证）；Windows 使用 `global-hotkey` 的 Win32 `RegisterHotKey` 并已在真实桌面验证 `Alt+Space`。X11/Windows/macOS 通过窗口层级请求置顶；原生 Wayland 只能请求激活/置前，不能强制持续置顶。没有 portal 时可绑定系统快捷键到 `kestrel --show`。 |
| 单实例 IPC | ✅ | 🟡 | 🟡 | `127.0.0.1:47653`；端口被占用时功能退化但应用仍可使用。 |
| 主题/强调色/透明度 | ✅ | ✅ | ✅ | 透明需要合成器；不透明时不影响可读性。 |
| CJK 界面字体 | ✅ | 🟡 | 🟡 | 自动查找系统字体；找不到时回退到 egui 默认拉丁字体（中文可能缺字）。 |
| 真实应用图标 | 🟡 | 🟡 | ✅ | Linux 查找 freedesktop 图标主题里的 PNG，SVG 不解析；Windows 通过 `SHGetFileInfoW` + GDI 从 `.lnk/.exe/.url` 提取各自图标为 32×32 PNG，缓存到 `cache/app-icons/`，首次并行提取并在后续启动复用；macOS 从 `Info.plist` 的 `CFBundleIconFile`（或 Resources 下第一个 `.icns`）读取，提取 ICNS 内最大 PNG（`ic07`–`ic14`）缓存为 PNG，旧格式回退到 `sips` 转换；代码路径未在 macOS 主机实测。 |
| 任务栏图标 / 系统托盘 / 最小化唤起 | 🟡 | 🟡 | ✅ | 默认 `hide_to_tray=true`：Windows 在启动后把主窗口标记为工具窗口（`WS_EX_TOOLWINDOW`，移除 `WS_EX_APPWINDOW`）并在隐藏时通过 `ITaskbarList`/`ShowWindow` 刷新任务栏，闲置时窗口最小化隐藏且**不占任务栏**，只保留通知区域图标；热键/托盘/`kestrel --show` 恢复窗口，同一会话内保持无任务栏状态。Windows 使用原生 Win32 `Shell_NotifyIconW` 通知区域图标（左键切换、右键菜单切换/退出、Explorer 重启后自动恢复；已真机验证）。Linux X11 在启动时通过 skip-taskbar 属性避免任务栏按钮，并启动 StatusNotifierItem 托盘图标（GNOME 需要 AppIndicator/KStatusNotifierItem 扩展）。Wayland 下隐藏时把窗口缩为透明、点击穿透的小表面并保持映射，避免调用 winit 无法可靠解除的最小化；托盘、热键、设置菜单和 IPC 通过 activation token 请求聚焦/置前，窗口本身通过恢复尺寸总能重新出现；macOS 暂不提供状态栏图标，回退为最小化到 Dock。设置 › General › Window 的 `Hide window to tray` 可关闭（重启生效），恢复为最小化到任务栏。`Esc` 或再次按热键隐藏窗口，点击任务栏（关闭该选项时）、托盘或热键可恢复启动器。 |

## 当前未实现的扩展能力

- 扩展可视化/表单编辑器和在线商店；
- 扩展脚本的异步/事件驱动宿主 API 与更细的权限范围；
- 查询历史与使用统计图；
- 片段自动按键展开、富文本剪贴板格式；
- 系统设置搜索；
- 大字体、联系人等其他启动器扩展能力。

这些缺口在 [README](../README.md) 的路线图中有对应条目；路线图不代表已交付。

## 数据与配置位置

| 内容 | Linux | macOS | Windows |
| --- | --- | --- | --- |
| 配置 | `$XDG_CONFIG_HOME/kestrel` 或 `~/.config/kestrel` | `~/Library/Application Support/Kestrel` | `%APPDATA%\Kestrel` |
| 数据/扩展 | `$XDG_DATA_HOME/kestrel` 或 `~/.local/share/kestrel` | `~/Library/Application Support/Kestrel` | `%LOCALAPPDATA%\Kestrel` |
| 缓存/文件索引 | `$XDG_CACHE_HOME/kestrel` 或 `~/.cache/kestrel` | `~/Library/Caches/Kestrel` | `%LOCALAPPDATA%\Kestrel\cache` |

相关文件：

```text
config/config.json
config/usage.json
config/extensions-state.json
data/clipboard.json
data/clip-images/*.png
data/extensions/<slug>/extension.json
data/extension-data/<slug>/
data/extension-data/<slug>/storage.json
cache/file-index.json
cache/extension-cache/<slug>/
```

可通过 `KESTREL_CONFIG_DIR`、`KESTREL_DATA_DIR`、`KESTREL_CACHE_DIR` 覆盖，用于便携模式或隔离测试。

## Linux 运行说明

### 运行库/构建依赖

典型 Debian/Ubuntu 构建需要：

```bash
sudo apt-get install -y build-essential pkg-config libxkbcommon-dev \
  libwayland-dev libx11-dev libgl1-mesa-dev
```

运行时需要 X11 或 Wayland、OpenGL（Mesa）以及 XDG 桌面工具。`xdg-open` 用于打开文件/链接；扩展脚本由内嵌 QuickJS 执行，不依赖系统解释器。

### Wayland 限制

- Linux 桌面同时提供 Wayland 和 XWayland 时（GNOME/KDE 默认），Kestrel 默认把窗口运行在 XWayland 上（保留 Wayland portal 热键/托盘等会话集成），因为 winit 的 Wayland 窗口无法可靠地 unmap/重新显示同一根窗口，而 XWayland 的隐藏、最小化、定位和 `_NET_ACTIVE_WINDOW` 聚焦路径稳定。设置 `KESTREL_NATIVE_WAYLAND=1` 可强制使用原生 Wayland 窗口后端。Kestrel 为自身窗口改写的 `WAYLAND_DISPLAY` / `XMODIFIERS` 以及内部会话标记（`KESTREL_WAYLAND_SESSION`、`KESTREL_XWAYLAND_WINDOW`）和 Kestrel 自身的启动上下文标记（`GIO_LAUNCHED_DESKTOP_FILE*`、`XDG_ACTIVATION_TOKEN`、`DESKTOP_STARTUP_ID`）只在本进程生效；由 Kestrel 启动的应用、打开的文件/URL、外部终端和系统命令会恢复桌面会话的原始环境变量（若 Kestrel 自身启动时 `WAYLAND_DISPLAY` 已缺失、但会话是 Wayland 且 `$XDG_RUNTIME_DIR` 中存在 `wayland-*` 套接字，会从该套接字恢复后再传给子进程），并以用户主目录作为默认工作目录（`.desktop` 条目声明 `Path=` 且为真实目录时使用该目录），避免 Wayland 原生应用（如 WebKitGTK 应用）因缺失 `WAYLAND_DISPLAY` 崩溃。

- Wayland 会话（检测 `WAYLAND_DISPLAY` 或 `XDG_SESSION_TYPE=wayland`）通过 XDG Desktop Portal 的 `org.freedesktop.portal.GlobalShortcuts` 注册快捷键。桌面会显示确认或改键界面，最终组合键可能由桌面决定；没有实现该 portal 的合成器/桌面会收到错误提示，此时请把系统快捷键绑定到 `kestrel --show`。
- xdg-desktop-portal 1.20+ 要求 host app 通过 `org.freedesktop.host.portal.Registry.Register` 声明 reverse-DNS app id，并要求 `GDesktopAppInfo` 能找到 `<app-id>.desktop`。Kestrel 使用 `dev.kestrel.Kestrel`；若系统目录中没有该条目，会在 `$XDG_DATA_HOME/applications/dev.kestrel.Kestrel.desktop`（默认 `~/.local/share/applications/`）写入一个 `NoDisplay=true` 的隐藏条目，并把自绘图标写到 `$XDG_DATA_HOME/icons/hicolor/256x256/apps/dev.kestrel.Kestrel.png`。条目带 `X-Kestrel-Portal-Alias=true` 标记，Kestrel 只会更新/删除自己写入的条目；如果 `$XDG_DATA_HOME` 不可写，会提示无法准备桌面条目。删除这个隐藏条目会导致 portal 注册再次失败，错误为 `An app id is required` 或 `App info not found`。
- portal 的 `Activated` 信号、托盘/菜单事件会携带 `activation_token`，Kestrel 在启动器完成尺寸恢复后的下一帧把它应用到现有 `wl_surface`（`platform/wayland_activation.rs`，通过 `xdg_activation_v1`），避免与 resize 请求竞争；合成器可用它把窗口带到前台并授予键盘焦点。没有 token 的唤起（例如 IPC 的 `kestrel --show`）会发送用户注意请求作为兜底。原生 Wayland 下隐藏窗口始终保持映射，因为 winit 无法对同一根窗口重新解除最小化；若合成器拒绝 activation token，窗口可能只出现但不置前，需要点任务栏/Dock 或 Alt+Tab。
- 启动器和设置窗口的“任务栏”按钮由桌面面板/停靠栏决定。Kestrel 通过 StatusNotifierItem 提供 Linux 托盘图标（点击/菜单切换，菜单可退出）；GNOME Shell 默认不显示 StatusNotifierItem，需要安装并启用 AppIndicator/KStatusNotifierItem 扩展，否则托盘图标不可见，应用仍可通过热键、任务栏或 `kestrel --show` 使用。
- 原生 Wayland 没有通用的“始终置顶”协议：热键/托盘唤起会通过 activation token 请求激活和聚焦，并在支持的平台上发送 `WindowLevel(AlwaysOnTop)`；但 GNOME Wayland 无法保证窗口在被其他窗口点击后仍保持在最上层。需要持久置顶时应使用 X11/XWayland/Windows/macOS。
- 透明窗口依赖合成器；没有合成器时建议把设置里的透明度设为 1.00。
- 剪贴板读取通过 `arboard` 的 Wayland data-control 支持；如果合成器未暴露该协议，剪贴板历史可能无法读取或写入。

### 系统命令依赖

- 锁屏：`loginctl lock-session`，回退到 `xdg-screensaver lock`、`gnome-screensaver-command -l`、`swaylock`。
- 睡眠：`systemctl suspend`。
- 清空回收站：`gio trash --empty`，回退到删除 `~/.local/share/Trash/{files,info}` 的内容。

找不到对应工具时会显示错误 toast，不会崩溃。

### 便携应用与外部终端

- 应用扫描额外目录：默认扫描 `~/Applications`、`~/AppImages`、`~/Apps`；可在设置 › Files › `Portable apps & AppImage` 或 `config.json` 的 `app_dirs` 中添加更多目录（每行一个，支持 `~`）。`KESTREL_EXTRA_APP_DIRS` 环境变量也可追加目录（Linux/macOS 用 `:` 分隔，Windows 用 `;`）。
- 文件搜索范围内的 `.AppImage` 也会被识别为应用（即使所在目录未加入 `app_dirs`）；不可执行或无执行权限的 AppImage 仍作为普通文件处理。
- Linux 目录扫描识别 `.AppImage` 与带可执行权限的普通程序，跳过符号链接、隐藏项、动态库及无关文件；单次扫描最多 3 层、2000 个额外条目。支持相邻 `<name>.png/.svg` 图标。
- `>` 命令使用外部终端：自动检测顺序为配置的 `terminal` → `$TERMINAL` → `x-terminal-emulator`/`gnome-terminal`/`konsole`/`kitty`/`alacritty`/`xfce4-terminal`/`mate-terminal`/`foot`/`wezterm`/`lxterminal`/`tilix`/`xterm`。可在 设置 › General › `Command line` 指定终端程序名或路径；找不到终端时会显示错误提示。
- Shell 选择顺序：设置/`config.json` 的 `shell` → `$SHELL`（通常为用户默认登录 shell，例如 `/bin/zsh`）→ `/bin/sh`。配置了不存在/不可用的 shell 会显示错误提示；命令与命令结束后的交互 shell 都使用同一个选中的 shell。

## macOS 运行说明

- 应用扫描根目录：`/Applications`、`/System/Applications`、`/System/Applications/Utilities`、`~/Applications`，以及配置的 `app_dirs`/环境变量 `KESTREL_EXTRA_APP_DIRS`（冒号分隔）。文件搜索范围内的 `.app` 包也会被索引为条目并显示为应用（不进入包内目录）。
- 文件打开/定位使用 `open` / `open -R`；系统命令使用 `pmset`、`osascript` 与控制台辅助程序。通过 `launch` 直接启动的可执行文件在未指定工作目录时默认以用户主目录为工作目录，且不会继承 Kestrel 的内部环境标记。
- `>` 命令通过 `osascript` 让配置的终端 App（默认 `Terminal`，也可由 `terminal` 指定 App 名称）执行 shell 命令；shell 同样按 `shell` → `$SHELL` → `/bin/sh` 选择。该路径未在 macOS 真机实测。
- 实时全局热键依赖辅助功能/输入监控权限（由 macOS 的 `global-hotkey` 后端要求决定）；未授权时请用系统快捷键调用 `kestrel --show`。
- 扩展脚本由内嵌 QuickJS 运行；扩展通过 `launch_app` 的 `program` 字段调用外部可执行文件时，需要自行保证该程序存在且架构兼容。
- 应用图标从 `Info.plist`/Resources 的 `.icns` 提取 PNG 并缓存到 `cache/app-icons/macos-*.png`；旧式非 PNG ICNS 回退到 `sips` 转换。该路径未在 macOS 主机实测。

## Windows 运行说明

- 应用扫描来源：`%ProgramData%\Microsoft\Windows\Start Menu\Programs`、`%APPDATA%\Microsoft\Windows\Start Menu\Programs`、用户固定任务栏、`%LOCALAPPDATA%\Microsoft\WindowsApps`，以及用户/公共/OneDrive 桌面（深度 2）。每个 `.lnk`/`.url`/`.exe` 条目都识别为应用，失败或重复项按名称去重。
- 便携/绿色软件：额外扫描 `~/Apps`、`~/Applications` 以及配置的 `app_dirs` / `KESTREL_EXTRA_APP_DIRS`（分号分隔）中的 `.exe`/`.lnk`/`.url`（深度 3，额外条目上限 2000，跳过符号链接）。文件搜索范围内的 `.exe` 也会按应用结果处理。
- `>` 命令默认优先使用 Windows Terminal（`wt`），否则直接打开 shell 的新控制台；可在设置 › General 或 `config.json` 的 `terminal` 指定终端程序，`shell` 指定 shell（优先级：`shell` → `%COMSPEC%` → `cmd.exe`）。
- 应用匹配会同时索引 `.lnk` 载荷中的目标可执行文件名（例如 `微信.lnk` → `WeChat.exe` 会加入 `wechat` 别名，类似 Windows 开始菜单按应用元数据而非仅显示名搜索的行为）、`.url` 的 URL、以及中文名称的拼音首字母，因此 `微信`、`wechat`、`wx` 都能命中同一个应用。
- 应用通过 `Action::Launch` 启动：`.lnk`/`.url` 使用 ShellExecute（`open` crate），`.exe` 直接启动并以其所在目录为工作目录；不再走普通文件的 `OpenPath` 分支。未指定工作目录的启动项统一以用户主目录（`%USERPROFILE%`）作为工作目录，而不是继承 Kestrel 自己的当前目录。
- 应用图标通过 `SHGetFileInfoW` + `GetIconInfo` + `GetDIBits` 提取为 32×32 RGBA PNG，保存在 `cache/app-icons/<hash>.png`；首次扫描并行提取（COM 按调用线程初始化），之后启动直接复用缓存。没有可用图标的条目回退到统一的类型图标块。
- 搜索结果排序：计算器、系统命令和命中的收藏作为优先层；应用与文件按相关度分数统一排序（同等相关度下应用略优先），应用显示名称/本地化名称/拼音权重高于关键词、描述与桌面文件名、可执行文件名等路径派生文本，连续文件名匹配优先于路径中的分散匹配，跨词/跨翻译的弱子序列会被过滤，使用频率与最近使用只提供较小加成。系统命令（锁屏、睡眠、清空回收站、重新加载、重建索引、退出）支持宽松关键词匹配（如 `trash`、`empty`、`lock s`），命中后排在应用和文件前面；精确关键词（`lock`、`sleep`、`emptytrash`、`quit` 等）优先展示，同时保留下方仍匹配的应用/文件；收藏命中的普通查询排在应用之前。
- 文件索引在 Windows 上跳过 `.lnk`/`.url` 快捷方式，避免桌面和开始菜单快捷方式作为普通文件与应用程序重复出现。
- 通过 Shell 打开 `.lnk`/`.url`/`.exe`（`open` crate）及普通文件关联。
- 文件管理器定位使用 `explorer.exe /select,<path>`。
- 清空回收站使用 PowerShell `Clear-RecycleBin`；锁屏/睡眠使用 `rundll32`。
- 扩展脚本由内嵌 QuickJS 运行，不依赖 Git Bash、WSL 或系统 Node.js。`launch_app` 的 `app` 字段会解析 Kestrel 已扫描的开始菜单/桌面快捷方式（例如 `WorkBuddy AI`、`DeepSeek Harness`）；`program` 字段直接启动可执行文件且不经过 shell。
- 全局热键通过 `global-hotkey` 的 Win32 `RegisterHotKey` 注册，默认 `Alt+Space`；窗口聚焦时按下最小化隐藏，未聚焦或已最小化时按下恢复并置前。
- 通知区域图标由独立托盘线程上的隐藏消息窗口提供（`Shell_NotifyIconW` + `TaskbarCreated` 重新注册）：左键点击切换显示/隐藏，右键菜单包含 “Show / Hide Kestrel”“Settings…” 和 “Quit Kestrel”；退出时会删除图标。点击通知区域会让任务栏短暂抢走焦点，因此托盘切换按窗口是否可见判定，而不是按焦点判定。
- 空查询时启动器只显示紧凑搜索小窗口（约 620×108），输入内容后自动展开为完整结果窗口，清空后缩回；搜索框右侧的 `SETTINGS` 按钮可打开设置。设置窗口采用更宽的导航栏、受限内容宽度、卡片和开关行布局，输入框与按钮统一高度、按钮组留有间距，数值调节改用自绘圆角滑块，并更新了浅色模式的冷灰蓝调色板。
- 设置 › General › Window 提供 “Hide when switching apps” 开关（`hide_on_blur`）：开启后启动器失去焦点（切换到其他程序）时自动隐藏，设置窗口本身不受影响。
- Release 构建使用 `windows_subsystem = "windows"`，双击或普通启动时不会出现控制台窗口；从终端执行 CLI 子命令时会附加到父控制台（`AttachConsole` + `CONOUT$`/`CONIN$`），`kestrel search ...`、`--version` 等在终端和重定向下都能正常输出。Debug 构建仍是控制台子系统。
- 未做 UWP/MSIX 包的深度枚举。

## macOS 打包限制

- 目前只提供裸可执行文件，不包含 `.app` 包、`Info.plist`、签名或公证；因此 Dock/菜单栏行为和热键权限提示取决于启动方式。要作为普通 Mac 应用分发，需要额外制作 app bundle。

## CI

`.github/workflows/ci.yml` 配置了 Ubuntu、macOS、Windows 的 `cargo test --locked` 与 release 构建。该矩阵是工程配置，不能替代在对应平台上的实际运行验证；当前交付环境执行了 Linux 构建与 Xvfb 交互冒烟测试，以及 Windows 桌面会话下的 release 构建、托盘图标与全局热键交互验证。
