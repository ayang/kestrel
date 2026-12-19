# Kestrel

一个用 Rust 编写的本地优先、键盘优先、跨平台桌面启动器。Kestrel 独立实现，不依赖任何外部脚本运行时即可使用内置 JavaScript 扩展引擎。

![Kestrel 启动器](docs/screenshots/launcher-apps.png)

## 亮点

- **启动即用**：应用搜索（支持中文拼音首字母匹配和本地化/可执行文件别名）、文件搜索（后台增量监听更新）、内联计算器/单位换算与日期、颜色、Base64、SHA-256 小工具、网页搜索、剪贴板历史（文本/图片/文件）、文本片段、收藏与别名、快速预览、动作菜单、系统命令。
- **扩展（Extensions）**：一个扩展可以包含多个命令；简单命令直接声明动作，复杂命令使用内嵌 QuickJS 运行 JavaScript；命令和参数支持在搜索框内以淡色虚影补全，`Tab` 接受/循环。脚本在显式权限下可使用受控的文件读取、HTTP 请求和持久化 JSON 存储。内置 DeepSeek、ChatGPT、豆包、千问、WorkBuddy AI、DeepSeek Harness（dsh）预设，也支持用户自定义和 AI 生成。
- **无干扰内联补全**：输入内联小工具语法、别名关键字、扩展命令关键字或扩展参数前缀时，补全只以淡色虚影显示在搜索框文字之后（带小 `Tab` 键帽），不占用结果列表空间；按 `Tab` 接受，连续 `Tab` 在多个候选中循环。
- **无需 API Key**：Kestrel 本身不集成大模型 API；AI 网站快捷入口只负责复制问题并打开网页，本地 Agent 入口只负责启动已安装应用，由外部产品处理登录和模型调用。
- **原生桌面体验**：无边框浮层、自绘应用图标、深色/浅色主题（浅色模式采用冷灰蓝调色板）、六种强调色、圆角矢量图标；使用系统 UI 字体并加载 CJK 字体。空查询时只显示紧凑的搜索小窗口，输入后自动展开结果列表；搜索栏右侧是可直接点击的 `SETTINGS` 按钮。默认开启 `Hide window to tray`：闲置时窗口隐藏，任务栏按钮移除，只留下状态栏/通知区域图标；可通过设置 › General › Window 关闭，恢复为最小化到任务栏。
- **Linux 托盘图标（AppIndicator / StatusNotifierItem）**：在支持 StatusNotifierItem 的桌面上提供常驻托盘图标，点击或菜单可显示/隐藏启动器，菜单还可以打开设置或退出。GNOME 需要安装并启用 AppIndicator/KStatusNotifierItem 扩展（例如 `gnome-shell-extension-appindicator`）才会显示。
- **Windows 通知区域图标**：使用原生 Win32 `Shell_NotifyIconW`，左键点击切换启动器显示/隐藏，右键菜单可切换显示、打开设置或退出；Explorer 重启后会自动重新添加图标。Release 版 exe 使用 GUI 子系统，不会出现控制台窗口。
- **搜索优先级**：结果按“计算器 → 系统命令 → 收藏 → 应用程序 → 文件”分组排序；别名/网页搜索/剪贴板等关键词命中的内置功能置顶，同时保留下方匹配的应用和文件，并对指向同一目标的结果去重；系统命令支持 `trash`、`lock s`、`empty` 等宽松关键词匹配并优先展示，应用程序不会被大量文件结果压下去。Windows 通过 Shell 提取每个 `.lnk`/`.exe`/`.url` 应用各自的图标并缓存，桌面快捷方式也作为应用处理，文件索引不再把 `.lnk`/`.url` 当普通文件重复列出。
- **Wayland 会话**：在同时提供 XWayland 的桌面上，窗口默认通过 X11/XWayland 后端运行（保留 Wayland 热键 portal 与托盘集成），以获得可靠的隐藏/恢复/聚焦/定位；`KESTREL_NATIVE_WAYLAND=1` 可强制原生 Wayland 窗口后端。
- **Wayland 全局热键**：Linux Wayland 会话通过 XDG Desktop Portal 的 `GlobalShortcuts` 接口注册（支持确认对话框与重新绑定）；Kestrel 以 `dev.kestrel.Kestrel` 完成 host app 注册，并在需要时写入隐藏的 `$XDG_DATA_HOME/applications/dev.kestrel.Kestrel.desktop` 与 hicolor 图标，让 xdg-desktop-portal 1.20+ 和 Wayland 任务栏能识别身份与图标。portal 提供的 activation token 会被应用到现有 Wayland surface，因此热键可以恢复已最小化的启动器。没有该 portal 的桌面可回退到系统快捷键调用 `kestrel --show`。
- **性能取向**：Rust + egui/glow，窗口按需重绘；文件索引在后台线程构建并缓存；搜索使用 O(query × target) 模糊匹配动态规划；扩展脚本在独立工作线程中运行。
- **隐私**：默认不记录剪贴板；没有遥测、账号或后台网络请求。只有你主动触发的网页搜索和扩展命令会访问外部资源。
- **单实例与命令行**：再次运行 `kestrel --show` 只唤起已有窗口；`list-presets`、`install-preset`、`list-extensions`、`run-extension`、`doctor` 等命令可脚本化使用。

## 界面预览

| 深色启动器 | 设置页 | 浅色主题 |
| --- | --- | --- |
| ![启动器](docs/screenshots/launcher-apps.png) | ![设置](docs/screenshots/settings-general.png) | ![浅色主题](docs/screenshots/settings-light.png) |

## 快速开始

### 环境

- Rust 1.85 或更新版本。
- Linux 需要可用的 X11 或 Wayland 会话、OpenGL（Mesa 等）；构建时通常还需要 X11/Wayland/xkbcommon 的开发包。
- macOS 与 Windows 使用 `eframe` 的同一套 glow 后端，不需要额外运行时。
- 扩展脚本由内嵌 QuickJS 运行，不要求系统安装 Node.js 或 Python。

### 构建与运行

```bash
cargo build --release
./target/release/kestrel
```

首次运行时默认全局快捷键为 `Alt+Space`。Windows、macOS 和 X11 由系统热键注册；Linux Wayland 通过 XDG `GlobalShortcuts` portal 注册，桌面可能会弹出确认对话框。热键是切换操作：窗口未聚焦时按下会显示/置前，窗口已聚焦时再次按下会隐藏（Windows / Linux X11 默认隐藏到托盘，见设置 › General › Window 的 `Hide window to tray`）。如果桌面不提供该 portal，可以在桌面环境里把 `kestrel --show` 绑定到自定义快捷键；在 Wayland 下这种回退没有 host 提供的 token，窗口会出现但某些合成器可能拒绝把它置前；可点击任务栏/Dock 图标或 Alt+Tab 恢复聚焦。Linux 运行时还会启动 StatusNotifierItem 托盘图标；GNOME 需要安装并启用 AppIndicator/KStatusNotifierItem 扩展（例如 `gnome-shell-extension-appindicator`），否则托盘图标不会显示。若 `$XDG_DATA_HOME` 不可写且系统没有安装 `dev.kestrel.Kestrel.desktop`，portal 注册会提示无法准备桌面条目，需要先提供一个有效的 `.desktop` 文件。

安装示例扩展：

```bash
# 示例 JavaScript 扩展：输入 text，再输入 text upper hello 或 text reverse abc
./target/release/kestrel install-extension examples/extensions/text-tools --enabled

# 安装内置预设（也可以在 设置 › Extensions 中一键添加）
./target/release/kestrel install-preset deepseek
./target/release/kestrel install-preset workbuddy
./target/release/kestrel install-preset dsh
```

## 功能

| 功能 | 使用方式 | 说明 |
| --- | --- | --- |
| 应用搜索 | 直接输入应用名 | Linux 读取 `.desktop`（包含本地化 `Name[...]`、`GenericName`、`Comment` 和执行程序名）；macOS 扫描 `.app` 并从 `Info.plist`/`.icns` 读取本地化名称与图标；Windows 扫描开始菜单、任务栏固定项、桌面快捷方式、WindowsApps 以及 `.lnk/.url/.exe`，并从 `.lnk` 中提取目标可执行文件名（例如 `微信.lnk` 也可用 `wechat` 命中），通过 Shell 提取每个应用自己的图标缓存为 PNG。所有应用和文件名都支持中文拼音首字母匹配（输入 `wx` 命中「微信」）。 |
| 文件搜索 | 直接输入，或 `open <名称>`、`find <名称>` | 后台索引主目录（可配置根目录、深度、数量上限）；跳过隐藏目录、符号链接和常见构建目录；索引就绪后通过文件系统监听增量更新（新增/删除/重命名防抖合并，无需全量重建）；支持中文文件名拼音首字母匹配；结果可打开或定位。 |
| 科学计算与换算 | `2+3*4`、`sqrt(144)`、`15% of 200`、`10 km to mi` | 完整递归下降解析器；支持括号、幂、一元负号、函数、常数和常用单位换算；无网络依赖。 |
| 内联小工具 | `days until 2027-01-01`、`2026-12-19 + 30 days`、`days between ... and ...`、`unix 1700000000`、`#ff8800`、`rgb(255,136,0)`、`base64 encode hello`、`sha256 hello` | 日期/Unix 时间戳换算（UTC）、颜色 RGB/HSL/HEX 转换、Base64 编解码和 SHA-256；纯本地计算。语法与别名见[内联工具与补全文档](docs/TOOLS.md)。 |
| 自动补全 | 输入小工具语法、别名关键字、扩展命令关键字或扩展参数前缀 | 搜索框内显示淡色虚影与小 `Tab` 键帽；`Tab` 接受，连续 `Tab` 在多个候选中循环（如 `base64 ` 可在 `encode` / `decode` 间切换）；不弹出下拉面板、不占用结果列表。 |
| 网页搜索 | `g`、`ddg`、`w`、`gh`、`yt` 后接查询 | 可在 `config.json` 中增加自定义搜索；无本地结果时可显示回退搜索。 |
| 剪贴板历史 | 输入 `clip`（别名 `cb`、`clipboard`）或按 `Ctrl+Shift+V` 打开 | 默认关闭，可在设置里开启；保存文本、图片（PNG 缓存）和文件列表，限制条数和保留天数；可选 `Auto-paste after copy` 自动粘贴到先前聚焦的应用。完整说明见[剪贴板历史用户手册](docs/CLIPBOARD.md)。 |
| 文本片段 | 输入 `snip` 过滤 | 在设置页增删改；回车复制。**尚未实现**全局按键自动展开。 |
| 收藏与别名 | 空查询时展开窗口显示收藏与常用应用；输入别名关键字（如 `docs`、`wk rust`、`gh q {query}`）时别名置顶并保留应用/文件结果 | `Ctrl+K` 动作菜单可把结果固定为收藏；设置 › General 的 “Aliases & favorites” 可增删改别名和目标（路径、URL、应用、复制文本、shell、启动程序、扩展命令），`{query}` 替换为关键字后的文本；配置示例见[内联工具与补全文档](docs/TOOLS.md)。 |
| 动作菜单 | 选中结果后按 `Ctrl+K`（macOS `Cmd+K`） | 可打开、用其他应用打开（Windows 打开方式对话框，Linux/macOS 尽力而为）、在文件管理器中定位、复制、复制文件名、复制所在文件夹路径、固定/取消收藏、切换预览；支持 ↑↓/Enter/Esc 与鼠标。 |
| 快速预览 | 选中结果后按 `Ctrl+P`（macOS `Cmd+P`） | 右侧预览面板显示文本文件片段、图片缩略图与尺寸、文件夹条目和文件元数据；读取有上限，不会阻塞大文件。 |
| 系统命令 | `lock`、`sleep`、`emptytrash`、`reindex`、`reload`、`quit` | 按平台调用系统工具；`>` 前缀可在默认 shell 中执行命令。 |
| 扩展 | 输入扩展命令关键字 | 一个扩展包含多个命令；声明式动作或内嵌 JavaScript；命令可声明 `completions` 参数建议，输入时以搜索框内联虚影补全，`Tab` 接受/循环；脚本在权限约束下可使用 `readTextFile`、`fetch` 和 `storage`。支持预设、用户自定义和 AI 生成。见[扩展文档](docs/EXTENSIONS.md)。 |
| 任务栏 / 全局唤起 | `Esc` 隐藏；`Alt+Space` 切换显示/置前/隐藏；点击 Linux/Windows 托盘图标切换；`kestrel --show` 唤起 | 默认（Windows / Linux X11）闲置时窗口消失且不占任务栏，只保留托盘图标；托盘图标、全局热键和 IPC 都能恢复窗口。Windows 使用原生 Win32 通知区域图标（右键菜单包含显示/隐藏、设置、退出），空闲时窗口标记为工具窗口并移除任务栏按钮；Linux 使用 StatusNotifierItem（以 ARGB pixmap 显示图标）；Wayland 隐藏时缩为透明、点击穿透的小表面并保持映射，窗口本身总能通过尺寸恢复出现；热键/托盘/设置菜单会携带 activation token 用于请求置前和聚焦，IPC 的 `kestrel --show` 使用用户注意请求兜底。设置 › General › Window 的 `Hide window to tray` 可关闭（重启生效），恢复为最小化到任务栏。设置 › General 还支持 `Record shortcut` 录制热键和 `Launch at login` 随系统启动。 |
| 紧凑启动器 | 打开或清空搜索框 | 没有搜索内容时只显示一个小搜索窗口，开始输入后展开完整结果列表；右侧 `SETTINGS` 按钮或 `Ctrl+,` 可打开设置。 |
| 失去焦点隐藏 | 设置 › General › Window | 开关 “Hide when switching apps”：开启后切换到其他程序时自动隐藏启动器（保存为 `hide_on_blur`）。 |
| 隐藏到托盘 | 设置 › General › Window | 开关 “Hide window to tray”（默认开启，保存为 `hide_to_tray`）：启用时窗口没有任务栏按钮，隐藏后只留下托盘图标；需重启 Kestrel 生效。系统托盘不可用（例如 macOS 或 Wayland）时自动回退为最小化到任务栏。 |
| 查询历史 / 大字体 / 联系人等 | — | 尚未实现，详见[支持矩阵](docs/PLATFORM.md)。 |

## 扩展（Extensions）

扩展是 Kestrel 唯一的能力扩展单位，位于数据目录 `extensions/<id>/`：

```text
extensions/deepseek/
  extension.json      # 必需：清单、命令、动作、权限
  main.js             # 可选：JavaScript 处理函数
```

一个扩展可包含多个命令，例如：

```json
{
  "schema": 1,
  "id": "ai.deepseek",
  "name": "DeepSeek",
  "version": "1.0.0",
  "description": "Open DeepSeek and copy the query to the clipboard",
  "keywords": ["ds", "deepseek"],
  "permissions": ["clipboard.write", "open_url"],
  "commands": [
    {
      "id": "open",
      "name": "DeepSeek",
      "keywords": ["ds", "deepseek"],
      "input": "optional",
      "actions": [
        { "type": "copy", "text": "{query}" },
        { "type": "open_url", "url": "https://chat.deepseek.com/", "encode": true }
      ]
    }
  ]
}
```

- 声明式动作：`copy`、`open_url`、`open_path`、`launch_app`、`notify`；每个动作需要声明对应权限：`clipboard.write`、`open_url`、`open_path`、`launch_app`、`notify`。
- `launch_app` 可以按已扫描应用名称启动应用（例如 `WorkBuddy AI`、`DeepSeek Harness`），也可以用 `program` + `args` 直接运行可执行文件。
- 一个扩展有多个命令时，扩展级 `keywords` 会打开命令菜单；每个命令也可以有自己的直接关键字（如 `pdf read`、`pdf write`）。`{query}`、`{arg}`、`{keyword}` 可用于动作模板。
- 命令可声明 `completions` 参数建议（如 `"completions": ["hello","world"]`）；输入命令关键字或参数前缀时，搜索框内以淡色虚影显示补全（带 `Tab` 键帽），`Tab` 接受、连续 `Tab` 循环候选；不占用结果列表。
- 需要复杂逻辑时，把 `main` 指向 `main.js`，并在命令上设置 `handler`。脚本通过 `kestrel.copy()`、`kestrel.notify()`、`kestrel.openUrl()`、`kestrel.openPath()`、`kestrel.launchApp()`、`kestrel.log()` 产生动作，最终动作仍会经过权限检查；此外 `kestrel.readTextFile()`（`filesystem.read`）、`kestrel.fetch()`（`network`）和 `kestrel.storage`（`storage`）在声明权限后提供受大小/超时上限约束的同步文件、HTTP 与持久化存储能力：

```js
function upper(ctx) {
  const text = String(ctx.query || "").toUpperCase();
  kestrel.copy(text);
  kestrel.notify("Text Tools", "Copied uppercase text");
  return { message: "Uppercased and copied" };
}
```

- 设置 › Extensions 提供预设一键安装、AI 生成提示词复制与 `extension.json` 粘贴安装、扩展启停/删除、权限与命令摘要、活动日志。
- 详细格式、权限和示例见 [docs/EXTENSIONS.md](docs/EXTENSIONS.md)。

## 键盘

| 按键 | 动作 |
| --- | --- |
| `↑` / `↓` / `PageUp` / `PageDown` | 选择结果 |
| `Enter` | 打开 / 执行选中结果 |
| `Alt+Enter`（macOS 为 `Option+Enter`） | 在文件管理器中定位 |
| `Ctrl+Enter` / `Ctrl+C`（macOS 为 `Cmd`） | 复制选中结果（保持窗口打开） |
| `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`） | 打开剪贴板历史（搜索框填入起始关键字并列出历史） |
| `Tab` | 接受搜索框内联补全；连续按在多个候选中循环，无补全时补全选中的扩展/命令结果为可执行文本 |
| `Ctrl+,`（macOS 为 `Cmd+,`） | 打开设置 |
| `Ctrl+K`（macOS 为 `Cmd+K`） | 打开选中结果的动作菜单（打开 / 定位 / 复制 / 收藏 / 预览） |
| `Ctrl+P`（macOS 为 `Cmd+P`） | 切换选中结果的快速预览面板 |
| `Esc` | 隐藏启动器并保留托盘图标（关闭 `Hide window to tray` 时最小化到任务栏；设置页内为返回；动作菜单内为关闭菜单） |
| `Ctrl+Q`（macOS 为 `Cmd+Q`） | 退出 |

鼠标悬停和单击在启动器中也可用。设置页全部通过点击导航。

## 命令行

```text
kestrel [--show]
kestrel search <query>
kestrel list-presets
kestrel install-preset <preset-id|name|keyword>
kestrel install-extension <directory> [--enabled]
kestrel list-extensions
kestrel remove-extension <id>
kestrel run-extension <id> [command-id] [query] [--dry-run]
kestrel doctor
```

- `run-extension --dry-run` 打印将产生的效果而不实际执行；不带 `--dry-run` 时会执行复制、打开 URL、启动应用等动作。
- `doctor` 输出配置路径、数据路径、可用 shell、应用/扩展数量、索引缓存状态和剪贴板状态。
- 直接运行 `kestrel --show` 时如果已经有实例，会通过本机回环端口上的极小控制通道通知它显示窗口。

## 设计选择：为什么是 egui 而不是 gpui

这个启动器的大部分帧只包含一屏 20～60 行文本和少量矢量图标，重绘频率由按键驱动。egui/eframe 的即时模式在这里足够快，同时：

- 一套 API 覆盖 Windows、macOS、Linux（X11/Wayland），原生窗口生命周期简单；
- 使用 glow/OpenGL 后端，不需要为简单浮层引入 Vulkan/Blade 等 GPU 计算栈；
- 编译依赖和发布复杂度更小，跨平台行为更可预测；
- 自定义绘制足够灵活，可以直接绘制圆角卡片、图标和渐变式高亮。

gpui 在复杂 GPU 编辑器类应用上很有吸引力，但其 API 与 Linux 后端在快速演进；如果未来要增加实时预览、复杂动效或图编辑器，可以把渲染层替换成 gpui 或 egui-wgpu，而搜索、索引和扩展引擎都保持为独立库模块。

性能相关的实现细节见[架构说明](docs/ARCHITECTURE.md)。

## 测试

```bash
cargo test
cargo build --release
```

测试覆盖模糊匹配、计算器、文件索引、配置（含别名/收藏校验与序列化）、桌面条目解析、ICNS 图标提取、剪贴板历史（文本/图片/文件与文件列表识别）、快速预览、别名展开与收藏排序、热键录制转换、扩展清单校验、多命令匹配、预设动作执行、内嵌 JavaScript 处理器与权限校验、扩展示例端到端运行、托盘图标元数据/ARGB 像素转换、热键切换判定，以及 CLI 的纯逻辑。另有手动探针 [tests/portal_probe.rs](tests/portal_probe.rs)，用于在真实 Wayland 会话或模拟的 GlobalShortcuts portal 上验证热键绑定、激活与重新绑定；[tests/tray_probe.rs](tests/tray_probe.rs) 配合 [tests/fixtures/mock_status_notifier_watcher.py](tests/fixtures/mock_status_notifier_watcher.py) 验证托盘服务向 StatusNotifierWatcher 注册。

桌面界面在本机 Linux + Xvfb（软件 Mesa/llvmpipe）下做过实际启动、键入、IPC 唤起、复制动作、设置页、主题切换等交互验证，并验证了窗口图标写入 `_NET_WM_ICON`、隐藏后通过焦点恢复重新唤起，以及在模拟 GlobalShortcuts portal 下绑定、激活、改键和 host app id 注册。Windows 上在本机桌面会话构建并运行了 release exe，验证了通知区域图标、全局热键、CLI 输出、应用搜索、桌面快捷方式处理和扩展预设/脚本命令。macOS 的代码路径通过平台 `cfg`、跨平台 crate 与 CI 矩阵准备，未在 macOS 主机上实际链接运行。


## 目录

```text
src/               核心库与桌面应用
  app.rs           egui 界面、事件循环、设置、后台线程协调
  search.rs        内置搜索结果组合与扩展条目
  fileindex.rs     文件索引构建、缓存、搜索
  extensions/      扩展模型、预设、动作引擎、内嵌 JavaScript 运行时
  platform/        应用扫描、打开/定位、剪贴板、热键、托盘、系统命令
  theme.rs         UI 设计令牌
  icons.rs         矢量图标绘制
examples/          可运行的扩展示例
docs/              架构、平台/功能矩阵、扩展文档、剪贴板手册、截图
tests/             扩展与示例端到端测试
```

## 路线图

- 扩展可视化/表单编辑器与在线共享。
- 扩展脚本的异步/事件驱动宿主 API 与更细的权限范围。
- 查询历史、使用统计与大字体模式。
- 全局文本自动展开与联系人搜索。

## 声明

Kestrel 是一个独立的本地优先启动器项目，与其他启动器产品无关，也未获其背书。扩展包中的脚本、图标归各自作者所有；Kestrel 只负责在本机运行。

## 许可证

[MIT](LICENSE)
