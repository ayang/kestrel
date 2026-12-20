# Kestrel

一个用 Rust 编写的本地优先、键盘优先的跨平台桌面启动器。Kestrel 独立实现，不依赖任何外部脚本运行时即可使用内置 JavaScript 扩展引擎。

> **macOS 说明**：macOS 的代码路径已实现，但尚未在 macOS 真机上测试过，目前不清楚是否可用；Linux 与 Windows 已实际验证。

![Kestrel 启动器](docs/screenshots/launcher-apps.png)

## 亮点

- **搜索与启动**：应用/文件搜索按相关度统一排序（文件名连续匹配优先，过滤松散子序列噪声；支持中文拼音首字母/全拼匹配、应用别名与真实图标）、AppImage 与便携软件目录扫描、后台增量文件索引、内联计算器/单位换算/日期/颜色/Base64/SHA-256、可配置别名（默认包含 Google、DuckDuckGo、Wikipedia、GitHub、YouTube、DeepSeek、ChatGPT、豆包、Documents、Downloads 等示例）、收藏、动作菜单和快速预览。
- **扩展引擎**：一个扩展可含多个命令；声明式动作或内嵌 QuickJS JavaScript；命令与参数支持搜索框内联虚影补全，`Tab` 接受/循环；脚本在权限约束下可使用受控文件读取、HTTP 请求和持久化存储。内置 WorkBuddy AI、DeepSeek Harness（dsh）等本地 Agent 预设，也支持自定义和 AI 生成；DeepSeek、ChatGPT 等 AI 网站通过更轻量的默认别名配置。
- **原生桌面体验**：无边框浮层、紧凑搜索窗、深色/浅色主题与六种强调色、系统 UI/CJK 字体、圆角矢量图标；Linux（StatusNotifierItem）与 Windows（Win32 通知区域）托盘图标；Wayland XDG `GlobalShortcuts` portal 热键。
- **隐私优先**：默认不记录剪贴板；没有遥测、账号或后台网络请求；只有用户主动触发的别名/网页打开和已授权扩展命令会访问外部资源。
- **轻量与单实例**：Rust + egui/glow，按需重绘，后台线程处理索引/脚本/剪贴板/IPC；`kestrel --show` 唤起已有实例，并提供 CLI 管理扩展、预设和诊断。
- **无需 API Key**：Kestrel 不集成大模型 API；AI 快捷入口只复制问题并打开网页或启动本地 Agent，由外部产品处理登录和模型调用。

## 界面预览

| 深色启动器 | 浅色外观 | 设置页 | 扩展页 |
| --- | --- | --- | --- |
| ![启动器](docs/screenshots/launcher-apps.png) | ![浅色主题](docs/screenshots/settings-light.png) | ![设置](docs/screenshots/settings-general.png) | ![扩展](docs/screenshots/settings-extensions.png) |

## 平台支持

- **Linux**：已在本机 X11/Xvfb 环境实际验证启动、搜索、扩展、IPC、设置页、主题与剪贴板等交互；Wayland 热键 portal 和托盘通过本地模拟服务验证，真实桌面行为取决于合成器/桌面环境（详见 [平台说明](docs/PLATFORM.md)）。
- **Windows**：已在本机桌面会话构建并验证 release exe、通知区域图标、全局热键、应用搜索、扩展预设和 CLI。
- **macOS**：代码路径已经实现，但**尚未在 macOS 真机上测试，目前不清楚是否可用**；请谨慎尝试，详见 [平台说明](docs/PLATFORM.md)。

## 快速开始

### 环境

- Rust 1.85 或更新版本。
- Linux 需要 X11 或 Wayland 会话、OpenGL（Mesa 等），构建时通常需要 X11/Wayland/xkbcommon 开发包。
- 扩展脚本由内嵌 QuickJS 运行，无需系统安装 Node.js 或 Python。

### 构建与运行

```bash
cargo build --release
./target/release/kestrel
```

### 打包与发布

各平台安装包脚本位于 `scripts/`：`package-linux.sh`（`.tar.gz` 与 `.deb`）、`package-windows.ps1`（含 `install.ps1` 的 `.zip`）、`package-macos.sh`（`Kestrel.app` 的 `.tar.gz` 与 `.dmg`）。推送 `v*` 标签会触发 `.github/workflows/release.yml` 构建所有平台产物并发布到 GitHub Release；也可用 `scripts/publish-release.sh` 本地发布。详细步骤见 [打包与发布](docs/RELEASE.md)。

首次运行默认全局热键为 `Alt+Space`（macOS 为 `Option+Space`，避免占用 Spotlight 的 `Cmd+Space`；切换显示/置前/隐藏）。Windows、macOS 和 X11 使用系统热键注册；Linux Wayland 通过 XDG Desktop Portal 的 `GlobalShortcuts` 接口注册，桌面可能弹出确认对话框；不支持该 portal 时可把系统快捷键绑定到 `kestrel --show`。Linux 托盘图标需要 StatusNotifierItem 支持（GNOME 需安装并启用 AppIndicator/KStatusNotifierItem 扩展）。完整平台差异见 [平台支持矩阵](docs/PLATFORM.md)。

安装示例扩展与内置预设：

```bash
# 示例 JavaScript 扩展：输入 text，再输入 text upper hello 或 text reverse abc
./target/release/kestrel install-extension examples/extensions/text-tools --enabled

# 内置预设（也可以在 设置 › Extensions 中一键添加）
./target/release/kestrel install-preset workbuddy
./target/release/kestrel install-preset dsh
```

## 功能概览

| 功能 | 使用方式 | 说明 |
| --- | --- | --- |
| 应用搜索 | 直接输入应用名，或 `a <名称>` | Linux 读取 `.desktop` 并扫描 `.AppImage`/可执行便携应用，Windows 扫描开始菜单/任务栏/桌面/WindowsApps 与 `.lnk/.url/.exe` 并通过 Shell 提取图标，macOS 扫描 `.app`；可额外添加应用目录，支持本地化名称、可执行文件别名和中文拼音首字母匹配；`a <名称>` 只搜索应用程序。 |
| 文件搜索 | 直接输入，或 `open <名称>`/`find <名称>`/`f <名称>`、`fm <名称>` | 后台索引可配置根目录/深度/数量上限；跳过隐藏目录、符号链接和常见构建目录；索引就绪后通过文件系统监听增量更新；支持中文文件名拼音首字母匹配。`f` 只搜文件，`fm` 只搜图片/音频/视频等媒体文件，`a <名称>` 只搜应用；`find` 只定位文件。文件搜索范围内的 `.AppImage`（Linux）、`.exe`（Windows）和 `.app`（macOS）会以应用形式显示并可直接启动；`find` 仍只定位文件。 |
| 计算器与内联工具 | `2+3*4`、`10 km to mi`、`days until 2027-01-01`、`#ff8800`、`base64 encode hello`、`sha256 hello` | 递归下降解析器、单位换算、日期/Unix 时间戳、颜色、Base64、SHA-256；纯本地计算。语法见 [内联工具与补全](docs/TOOLS.md)。 |
| 自动补全 | 输入小工具语法、别名关键字、扩展命令/参数前缀 | 搜索框内以淡色虚影 + 小 `Tab` 键帽显示，不占用结果列表；`Tab` 接受并在候选间循环。 |
| 别名与快捷入口 | `g <查询>`、`ds`、`docs` 等 | 在 设置 › Aliases 中管理；默认提供 Google、DuckDuckGo、Wikipedia、GitHub、YouTube、DeepSeek、ChatGPT、豆包、Documents、Downloads 示例，支持 URL（`{query}` 编码）、路径、应用、复制文本、Shell、启动程序和扩展命令；旧配置中的 `web_searches` 会自动迁移为别名。 |
| 剪贴板历史 | `clip`（别名 `cb`、`clipboard`） | 默认关闭，可保存文本/图片/文件列表，限制条数和保留天数；可选开启 `Auto-paste after copy`，选中条目复制后自动向先前应用发送粘贴快捷键。详见 [剪贴板手册](docs/CLIPBOARD.md)。 |
| 收藏、别名、动作菜单与预览 | `Ctrl+K` 动作菜单、`Ctrl+P` 预览 | 收藏与别名在 设置 › Aliases 中管理；动作菜单可打开/定位/复制/收藏/预览；预览有界读取文本、图片、目录和元数据。 |
| 系统命令与终端 | `lock`、`sleep`、`emptytrash`、`reindex`、`reload`、`quit`；`>` 打开终端、`> ping example.com` 运行命令 | 调用平台工具；`>` 命令使用外部终端（可自动检测或配置），命令结束后保留交互式 shell。 |
| 扩展 | 输入扩展命令关键字 | 多命令、声明式动作或内嵌 JavaScript、`completions` 参数建议、权限校验、预设与 AI 生成；见 [扩展文档](docs/EXTENSIONS.md)。 |
| 桌面集成 | `Esc`、`Alt+Space`、托盘图标、`kestrel --show` | 紧凑窗口、隐藏到托盘/任务栏、失去焦点隐藏、全局热键、随系统启动、主题/强调色/透明度、界面语言（English / 简体中文）；Windows 使用原生通知区域图标，Linux 使用 StatusNotifierItem。 |

### 便携应用与命令行

- **AppImage / 绿色软件**：在设置 › Files › `Portable apps & AppImage` 中添加扫描目录（或 `config.json` 的 `app_dirs`）；默认还会扫描 `~/Applications`、`~/AppImages`、`~/Apps`。Linux 识别 `.AppImage` 与可执行文件（忽略动态库，深度与数量有上限），Windows 识别 `.exe`/`.lnk`/`.url`，macOS 识别 `.app`；`KESTREL_EXTRA_APP_DIRS` 环境变量也支持额外目录（平台路径分隔符）。此外，文件搜索范围内发现的 `.AppImage` / `.exe` / `.app` 也会自动作为应用结果启动。
- **命令行程序**：在搜索框输入 `>` 打开终端，或输入 `> ping example.com` 在终端中运行命令；命令结束后会保留交互式 shell。默认自动检测系统终端（Linux 优先 `$TERMINAL` 与常见模拟器，Windows 优先 Windows Terminal / `cmd`，macOS 使用 `Terminal`），可在 设置 › General › `Command line` 或 `config.json` 的 `terminal` 指定外部终端程序；shell 优先级为 设置/`config.json` 的 `shell` → `$SHELL`（当前用户登录 shell，例如 zsh）→ `/bin/sh`（Windows 为 `shell` → `%COMSPEC%` → `cmd.exe`）。Kestrel 不内置终端模拟器。

## 扩展（Extensions）

扩展位于数据目录 `extensions/<id>/`，包含 `extension.json`（必需）和可选的 `main.js`：

```text
extensions/deepseek/
  extension.json      # 清单、命令、动作、权限
  main.js             # 可选：JavaScript 处理函数
```

声明式扩展示例：

```json
{
  "schema": 1,
  "id": "ai.deepseek",
  "name": "DeepSeek",
  "version": "1.0.0",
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

- 声明式动作：`copy`、`open_url`、`open_path`、`launch_app`、`notify`，分别需要 `clipboard.write`、`open_url`、`open_path`、`launch_app`、`notify` 权限；`launch_app` 可按应用名启动，也可用 `program` + `args` 直接运行可执行文件。
- 多命令扩展可用扩展级 `keywords` 打开命令菜单；命令可声明 `completions` 参数建议，搜索框内虚影补全，`Tab` 接受/循环；模板支持 `{query}`、`{arg}`、`{keyword}`。
- JavaScript 命令在 `main.js` 中定义 `handler`，通过 `kestrel.copy()`、`notify()`、`openUrl()`、`openPath()`、`launchApp()`、`log()` 产生动作；声明权限后可使用 `kestrel.readTextFile()`（`filesystem.read`）、`kestrel.fetch()`（`network`）和 `kestrel.storage`（`storage`）。**所有动作的权限最终仍由 Rust 侧检查**，文件/网络/存储均受大小、超时和路径上限约束。

```js
function upper(ctx) {
  const text = String(ctx.query || "").toUpperCase();
  kestrel.copy(text);
  kestrel.notify("Text Tools", "Copied uppercase text");
  return { message: "Uppercased and copied" };
}
```

- 设置 › Extensions 支持预设一键安装、AI 生成提示词复制与 `extension.json` 粘贴安装、启停/删除、权限与命令摘要和活动日志。
- 详细格式、权限和示例见 [docs/EXTENSIONS.md](docs/EXTENSIONS.md)。

## 键盘

| 按键 | 动作 |
| --- | --- |
| `↑` / `↓` / `PageUp` / `PageDown` | 选择结果 |
| `Enter` | 打开 / 执行选中结果 |
| `Alt+Enter`（macOS 为 `Option+Enter`） | 在文件管理器中定位 |
| `Ctrl+Enter` / `Ctrl+C`（macOS 为 `Cmd`） | 复制选中结果（保持窗口打开） |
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

渲染与性能相关的实现细节见[架构说明](docs/ARCHITECTURE.md)。

## 测试

```bash
cargo test --locked
cargo build --release --locked
```

测试覆盖模糊匹配、计算器/内联工具、文件索引、配置清理、别名/收藏、剪贴板历史、快速预览、扩展清单校验与权限、内嵌 JavaScript、示例扩展端到端、托盘图标和热键逻辑。手动探针见 [tests/portal_probe.rs](tests/portal_probe.rs)、[tests/tray_probe.rs](tests/tray_probe.rs)（配合 `tests/fixtures/` 中的模拟服务）。桌面界面已在 Linux Xvfb 与 Windows 真机验证；macOS 未在真机运行，详见[平台说明](docs/PLATFORM.md)。

## 给 AI 助手的项目规范

仓库根目录的 [AGENTS.md](AGENTS.md) 和 [.github/copilot-instructions.md](.github/copilot-instructions.md) 规定了 AI 修改代码时必须遵守的项目约定和安全红线（扩展权限与沙箱、隐私、路径校验、IPC、依赖审查、测试要求等）。使用 AI 工具参与开发前请先阅读。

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
examples/          可运行的扩展示例与打包图标导出
scripts/           各平台安装包与 GitHub Release 发布脚本
docs/              架构、平台/功能矩阵、扩展文档、剪贴板手册、发布流程、截图
tests/             扩展与示例端到端测试
AGENTS.md          AI 助手开发规范与安全红线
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
