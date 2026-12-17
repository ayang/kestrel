# Kestrel

一个用 Rust 编写的本地优先、键盘优先、跨平台桌面启动器。Kestrel 从 Alfred 6 的功能设计与工作流模型中汲取灵感，但代码、界面和资源均为独立实现，不包含 Alfred 的程序、图标、字体或美术资源。

![Kestrel 工作流搜索](docs/screenshots/launcher-workflow.png)

## 亮点

- **启动即用**：应用搜索、文件搜索、内联计算器/单位换算、网页搜索、剪贴板历史、文本片段、系统命令。
- **真正的插件引擎**：原生 `workflow.json` 图模型 + 兼容 Alfred Script Filter JSON 结果格式和部分 `.alfredworkflow` 导入。
- **原生桌面体验**：无边框浮层、自绘应用图标与任务栏按钮、深色/浅色主题（浅色模式采用冷灰蓝调色板）、六种强调色、圆角矢量图标；使用系统 UI 字体并加载 CJK 字体。空查询时只显示紧凑的搜索小窗口，输入后自动展开结果列表；搜索栏右侧是可直接点击的 `SETTINGS` 按钮。隐藏启动器时窗口最小化到任务栏/Dock，图标保留。
- **Linux 托盘图标（AppIndicator / StatusNotifierItem）**：在支持 StatusNotifierItem 的桌面上提供常驻托盘图标，点击或菜单可显示/隐藏启动器，菜单还可以打开设置或退出。GNOME 需要安装并启用 AppIndicator/KStatusNotifierItem 扩展（例如 `gnome-shell-extension-appindicator`）才会显示。
- **Windows 通知区域图标**：使用原生 Win32 `Shell_NotifyIconW`，左键点击切换启动器显示/隐藏，右键菜单可切换显示、打开设置或退出；Explorer 重启后会自动重新添加图标。Release 版 exe 使用 GUI 子系统，不会出现控制台窗口。
- **搜索优先级**：结果按“计算器 → 系统命令 → 应用程序 → 文件”分组排序；系统命令支持 `trash`、`lock s`、`empty` 等宽松关键词匹配并优先展示，应用程序不会被大量文件结果压下去。Windows 通过 Shell 提取每个 `.lnk`/`.exe`/`.url` 应用各自的图标并缓存，桌面快捷方式也作为应用处理，文件索引不再把 `.lnk`/`.url` 当普通文件重复列出。
- **Wayland 全局热键**：Linux Wayland 会话通过 XDG Desktop Portal 的 `GlobalShortcuts` 接口注册（支持确认对话框与重新绑定）；Kestrel 以 `dev.kestrel.Kestrel` 完成 host app 注册，并在需要时写入隐藏的 `$XDG_DATA_HOME/applications/dev.kestrel.Kestrel.desktop` 与 hicolor 图标，让 xdg-desktop-portal 1.20+ 和 Wayland 任务栏能识别身份与图标。portal 提供的 activation token 会被应用到现有 Wayland surface，因此热键可以恢复已最小化的启动器。没有该 portal 的桌面可回退到系统快捷键调用 `kestrel --show`。
- **性能取向**：Rust + egui/glow，窗口按需重绘；文件索引在后台线程构建并缓存；搜索使用 O(query × target) 模糊匹配动态规划；脚本在独立工作线程中运行并带超时。
- **隐私**：默认不记录剪贴板；没有遥测、账号或后台网络请求。只有你主动触发的网页搜索和插件脚本会访问外部资源。
- **单实例与命令行**：再次运行 `kestrel --show` 只唤起已有窗口；`import`、`list-workflows`、`run-workflow`、`doctor` 等命令可脚本化使用。

## 界面预览

| 深色启动器 | 工作流结果 |
| --- | --- |
| ![启动器](docs/screenshots/launcher-apps.png) | ![工作流](docs/screenshots/launcher-workflow.png) |

| 设置页 | 浅色主题 |
| --- | --- |
| ![设置](docs/screenshots/settings-general.png) | ![浅色主题](docs/screenshots/settings-light.png) |

## 快速开始

### 环境

- Rust 1.85 或更新版本（本项目在 Rust 1.98.1 上开发和测试）。
- Linux 需要可用的 X11 或 Wayland 会话、OpenGL（Mesa 等）；构建时通常还需要 X11/Wayland/xkbcommon 的开发包。
- macOS 与 Windows 使用 `eframe` 的同一套 glow 后端，不需要额外运行时。

### 构建与运行

```bash
cargo build --release
./target/release/kestrel
```

首次运行时默认全局快捷键为 `Alt+Space`。Windows、macOS 和 X11 由系统热键注册；Linux Wayland 通过 XDG `GlobalShortcuts` portal 注册，桌面可能会弹出确认对话框。热键是切换操作：窗口未聚焦时按下会显示/置前，窗口已聚焦时再次按下会最小化隐藏。如果桌面不提供该 portal，可以在桌面环境里把 `kestrel --show` 绑定到自定义快捷键；在 Wayland 下这种回退没有 activation token，合成器可能（取决于桌面策略）不会把已经最小化的窗口恢复到前台，此时可点击任务栏/Dock 图标恢复。Linux 运行时还会启动 StatusNotifierItem 托盘图标；GNOME 需要安装并启用 AppIndicator/KStatusNotifierItem 扩展（例如 `gnome-shell-extension-appindicator`），否则托盘图标不会显示。若 `$XDG_DATA_HOME` 不可写且系统没有安装 `dev.kestrel.Kestrel.desktop`，portal 注册会提示无法准备桌面条目，需要先提供一个有效的 `.desktop` 文件。

安装仓库自带的示例：

```bash
# 原生工作流：输入 hello
./target/release/kestrel import-native examples/workflows/hello

# Alfred 兼容示例：输入 fruit，再接续输入 ap
./target/release/kestrel import examples/AlfredCompatSample.alfredworkflow
```

## 功能

| 功能 | 使用方式 | 说明 |
| --- | --- | --- |
| 应用搜索 | 直接输入应用名 | Linux 读取 `.desktop`；macOS 扫描 `.app`；Windows 扫描开始菜单、任务栏固定项、桌面快捷方式、WindowsApps 以及 `.lnk/.url/.exe`，并通过 Shell 提取每个应用自己的图标缓存为 PNG。Linux 支持解析 PNG 图标并显示，macOS 目前使用统一的类型图标块。 |
| 文件搜索 | 直接输入，或 `open <名称>`、`find <名称>` | 后台索引主目录（可配置根目录、深度、数量上限）；跳过隐藏目录、符号链接和常见构建目录；结果可打开或定位。 |
| 科学计算与换算 | `2+3*4`、`sqrt(144)`、`15% of 200`、`10 km to mi` | 完整递归下降解析器；支持括号、幂、一元负号、函数、常数和常用单位换算；无网络依赖。 |
| 网页搜索 | `g`、`ddg`、`w`、`gh`、`yt` 后接查询 | 可在 `config.json` 中增加自定义搜索；无本地结果时可显示回退搜索。 |
| 剪贴板历史 | 输入 `clipboard` 过滤 | 默认关闭，可在设置里开启；只保存文本，限制条数和保留天数；数据保存在本机 `clipboard.json`。 |
| 文本片段 | 输入 `snip` 过滤 | 在设置页增删改；回车复制。**尚未实现**全局按键自动展开。 |
| 系统命令 | `lock`、`sleep`、`emptytrash`、`reindex`、`reload`、`quit` | 按平台调用系统工具；`>` 前缀可在默认 shell 中执行命令。 |
| 工作流 | 任意工作流关键字 | 原生 JSON 输入/动作图；见下节与 [插件文档](docs/PLUGINS.md)。 |
| 任务栏 / 全局唤起 | `Esc` 最小化；`Alt+Space` 切换显示/置前/隐藏；点击任务栏、Linux/Windows 托盘图标切换 | 运行期间窗口保留任务栏/Dock 按钮；自绘图标用作窗口图标。Wayland 热键走 portal；Linux 托盘图标走 StatusNotifierItem；Windows 使用原生 Win32 通知区域图标（右键菜单包含显示/隐藏、设置、退出）。 |
| 紧凑启动器 | 打开或清空搜索框 | 没有搜索内容时只显示一个小搜索窗口，开始输入后展开完整结果列表；右侧 `SETTINGS` 按钮或 `Ctrl+,` 可打开设置。 |
| 失去焦点隐藏 | 设置 › General › Window | 开关 “Hide when switching apps”：开启后切换到其他程序时自动隐藏启动器（保存为 `hide_on_blur`）。 |
| 查询历史 / 大字体 / 快速预览 / 联系人等 | — | 尚未实现，详见[支持矩阵](docs/PLATFORM.md)。 |

## 工作流（插件）

原生工作流是放在数据目录 `workflows/<id>/` 下的一小张有向图：

```json
{
  "id": "dev.example.greet",
  "name": "Greet",
  "triggers": [
    { "keyword": "greet", "title": "Greet", "target": "filter", "with_space": true }
  ],
  "objects": {
    "filter": {
      "type": "script_filter",
      "command": { "program": "python3", "args": ["filter.py"] },
      "input": "argv",
      "argument": "optional",
      "filter_results": true
    },
    "copy": { "type": "copy", "text": "{query}" }
  },
  "connections": { "filter": ["copy"] }
}
```

- 对象类型：`script_filter`、`run_script`、`open_url`、`copy`、`notify`、`open_path`。
- 脚本接收 `alfred_workflow_*`、`alfred_version*`、`kestrel_*` 等环境变量；`Script Filter` 输出兼容 Alfred 的 `{ "items": [...] }` JSON。
- `.alfredworkflow` 导入支持关键字触发器、Script Filter（bash/zsh 内联脚本、外部脚本、argv/`{query}` 两种传参方式、转义位掩码）、Run Script、Open URL、Open File、Clipboard、Notification；AppleScript、GUI 对象、热键触发器、File Filter 等会被明确报告为不支持，而不是假装成功。
- 详见 [docs/PLUGINS.md](docs/PLUGINS.md)，以及 `examples/` 下的两个可运行示例。

## 键盘

| 按键 | 动作 |
| --- | --- |
| `↑` / `↓` / `PageUp` / `PageDown` | 选择结果 |
| `Enter` | 打开 / 执行选中结果 |
| `Alt+Enter`（macOS 为 `Option+Enter`） | 在文件管理器中定位 |
| `Ctrl+Enter` / `Ctrl+C`（macOS 为 `Cmd`） | 复制选中结果（保持窗口打开） |
| `Tab` | 补全工作流或占位结果 |
| `Ctrl+,`（macOS 为 `Cmd+,`） | 打开设置 |
| `Esc` | 最小化启动器并保留任务栏/Dock 图标（设置页内为返回） |
| `Ctrl+Q`（macOS 为 `Cmd+Q`） | 退出 |

鼠标悬停和单击在启动器中也可用。设置页全部通过点击导航。

## 命令行

```text
kestrel [--show]
kestrel search <query>
kestrel import <file.alfredworkflow>
kestrel import-native <workflow directory>
kestrel list-workflows
kestrel remove-workflow <id>
kestrel run-workflow <id> [query]
kestrel doctor
```

- `run-workflow` 对 Script Filter 执行原始脚本并打印 JSON；对动作链是**空跑**（打印将产生的效果而不真正执行），适合调试。
- `doctor` 输出配置路径、数据路径、可用 shell、应用/工作流数量、索引缓存状态和剪贴板状态。
- 直接运行 `kestrel --show` 时如果已经有实例，会通过本机回环端口上的极小控制通道通知它显示窗口。

## 设计选择：为什么是 egui 而不是 gpui

这个启动器的大部分帧只包含一屏 20～60 行文本和少量矢量图标，重绘频率由按键驱动。egui/eframe 的即时模式在这里足够快，同时：

- 一套 API 覆盖 Windows、macOS、Linux（X11/Wayland），原生窗口生命周期简单；
- 使用 glow/OpenGL 后端，不需要为简单浮层引入 Vulkan/Blade 等 GPU 计算栈；
- 编译依赖和发布复杂度更小，跨平台行为更可预测；
- 自定义绘制足够灵活，可以直接绘制圆角卡片、图标和渐变式高亮。

gpui 在复杂 GPU 编辑器类应用上很有吸引力，但其 API 与 Linux 后端在快速演进；如果未来要增加实时预览、复杂动效或图编辑器，可以把渲染层替换成 gpui 或 egui-wgpu，而搜索、索引和工作流引擎都保持为独立库模块。

性能相关的实现细节见[架构说明](docs/ARCHITECTURE.md)。

## 逆向与兼容性研究

对随请求提供的 `Alfred_6.0.6_3247.dmg` 的静态分析、应用结构、偏好键、工作流对象模型和对 Kestrel 设计的影响记录在 [docs/reverse-engineering.md](docs/reverse-engineering.md)。分析只提取了结构性与行为性事实（plist、类名、资源清单、包结构、公开文档中的格式），没有复制 Alfred 的代码、图标或其他专有资源。

## 测试

```bash
cargo test
cargo build --release
```

测试覆盖模糊匹配、计算器、文件索引、配置、桌面条目解析、剪贴板历史、工作流图校验、脚本执行/超时/转义、Alfred 导入安全边界、示例插件端到端运行、托盘图标元数据/ARGB 像素转换、热键切换判定，以及 CLI 的纯逻辑。另有手动探针 [tests/portal_probe.rs](tests/portal_probe.rs)，用于在真实 Wayland 会话或模拟的 GlobalShortcuts portal 上验证热键绑定、激活与重新绑定；[tests/tray_probe.rs](tests/tray_probe.rs) 配合 [tests/fixtures/mock_status_notifier_watcher.py](tests/fixtures/mock_status_notifier_watcher.py) 验证托盘服务向 StatusNotifierWatcher 注册。

桌面界面在本机 Linux + Xvfb（软件 Mesa/llvmpipe）下做过实际启动、键入、IPC 唤起、复制动作、设置页、主题切换等交互验证，并验证了窗口图标写入 `_NET_WM_ICON`、隐藏后通过焦点恢复重新唤起，以及在模拟 GlobalShortcuts portal 下绑定、激活、改键和 host app id 注册。另外在真实 xdg-desktop-portal 1.21 上验证了：缺少 `dev.kestrel.Kestrel.desktop` 时 `Registry.Register` 返回 `App info not found`，写入隐藏桌面条目后注册成功。本机没有可用的真实 GNOME AppIndicator 顶栏，托盘服务已通过模拟 StatusNotifierWatcher 验证注册，但未在真实 GNOME 顶栏完成图标/菜单的截图观测。Windows 上在本机桌面会话构建并运行了 release exe：验证了通知区域图标可见且可点击切换、右键菜单退出、任务栏窗口图标、无控制台窗口、`Alt+Space` 全局热键的最小化/恢复/置前，以及 `kestrel --show` 唤起已最小化实例；CLI 子命令在终端与重定向下均能正常输出。另在真实 GUI 中验证了应用搜索优先于文件、每个应用显示从 Shell 提取的独立图标、桌面 `.lnk` 不再作为文件重复列出、`trash`/`lock s` 等系统命令模糊匹配优先展示，以及从搜索结果回车可正常启动 Notepad。还验证了空查询紧凑窗口、输入展开/清空回缩、右侧 `SETTINGS` 按钮、托盘菜单打开设置，以及开启 “Hide when switching apps” 后切换窗口自动隐藏。macOS 的代码路径通过平台 `cfg`、跨平台 crate 与 CI 矩阵准备，未在 macOS 主机上实际链接运行。

## 目录

```text
src/               核心库与桌面应用
  app.rs           egui 界面、事件循环、设置、后台线程协调
  search.rs        内置搜索结果组合与工作流结果转换
  fileindex.rs     文件索引构建、缓存、搜索
  workflows/       工作流模型、执行引擎、Alfred 导入器
  platform/        应用扫描、打开/定位、剪贴板、热键、托盘、系统命令
  theme.rs         UI 设计令牌
  icons.rs         矢量图标绘制
examples/          可运行的原生工作流与 .alfredworkflow 示例
docs/              逆向报告、架构、平台/功能矩阵、插件文档、截图
tests/             示例插件端到端测试
```

## 路线图

- 工作流可视化编辑器与调试器（当前编辑 `workflow.json`，或在设置里导入/开关/删除）。
- 剪贴板图片/文件历史，以及可选的自动粘贴。
- 更完整的 Alfred 兼容层（条件分支、List Filter、File Filter、变量与用户配置表单）。
- 全局快捷键录制 UI、随系统启动。
- macOS/Windows 原生图标提取。
- 全局文本自动展开与快速预览。

## 声明

Kestrel 是一个独立的互操作/功能实现项目，与 Running with Crayons Ltd. 无关，也未获其背书。Alfred 是 Running with Crayons Ltd. 的注册商标。导入的 `.alfredworkflow` 包和其中的脚本、图标归各自的作者所有；Kestrel 只负责在本机解包并运行。

## 许可证

[MIT](LICENSE)
