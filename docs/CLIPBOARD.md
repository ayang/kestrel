# 剪贴板历史用户手册

本手册介绍 Kestrel 剪贴板历史（Clipboard History）功能的启用、搜索、复制、配置、数据存放位置、平台差异、限制与故障排查。

> 一句话总结：剪贴板历史已经实现，默认关闭；开启后 Kestrel 在运行期间记录复制过的文本、图片（缓存为 PNG）和文件列表，在启动器里按 `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`）或输入 `clip`（别名 `cb`、`clipboard`）即可搜索并把某条内容放回系统剪贴板。可选开启 `Auto-paste after copy`，在复制后自动向先前聚焦的应用发送粘贴快捷键。

## 1. 实现状态

剪贴板文本历史已在当前版本中实现，并由 [PLATFORM.md](./PLATFORM.md) 的功能矩阵记录为“剪贴板文本历史”：

| 平台 | 状态 | 说明 |
| --- | :---: | --- |
| Linux | ✅ | 已实现并在 GUI（X11/Xvfb）中交互验证。X11 正常可用；Wayland 需要合成器支持 `wlr-data-control`（`data-control`）协议，否则可能无法读取或写入剪贴板。 |
| macOS | 🟡 | 已通过 `arboard` 实现；当前仓库环境未在 macOS 主机上实际链接运行验证，CI 矩阵已配置。 |
| Windows | 🟡 | 已通过 `arboard` 实现并纳入构建；功能矩阵标记为部分验证，未在 Windows 真机上单独完成剪贴板历史的完整交互验证。 |

实现范围包括**文本、图片和文件列表剪贴板历史**。启动器内已有 `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`）快捷键。以下相关能力目前**未实现**：富文本格式保留、独立全局剪贴板历史热键、单条删除/置顶/加密、按应用排除或敏感内容过滤。

## 2. 快速上手

1. 启动 Kestrel，用全局热键（默认 `Alt+Space`）或任务栏/托盘图标显示启动器。
2. 打开设置：
   - 点击搜索框右侧的 `SETTINGS` 按钮；或
   - 按 `Ctrl+,`（macOS 为 `Cmd+,`）；或
   - 输入 `settings` 或 `preferences`，选择 `Settings · Clipboard`。
3. 在设置窗口左侧导航中点击 `Clipboard`（图标字母 `C`）。
4. 在 “Clipboard history” 卡片中打开 **Record copied text**（记录复制文本）开关。
5. 根据需要在同一卡片中调整 **Maximum clips**（最大条数）和 **Keep clips for days**（保留天数）。
6. 在任意应用中复制一段文本，等待约 1 秒。
7. 显示 Kestrel：
   - 直接按 `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`）打开剪贴板历史；
   - 或在搜索框输入 `clip`（别名 `cb`、`clipboard`）：
     - 只输入关键字会列出全部历史（最新的在最前）；
     - 输入 `clip 关键字` 会在历史文本中模糊过滤。
8. 用 `↑`/`↓` 选择条目：
   - 按 `Enter` 把该条完整文本复制回系统剪贴板，并隐藏启动器；
   - 按 `Ctrl+Enter` 或 `Ctrl+C`（macOS 为 `Cmd+Enter` / `Cmd+C`）复制，但保持启动器打开。
9. 切换到目标应用，使用系统粘贴快捷键（如 `Ctrl+V` / `Cmd+V`）粘贴；如果在设置里开启了 `Auto-paste after copy`，Kestrel 会在复制后自动尝试粘贴（Linux 需要 xdotool/ydotool，macOS 可能需要辅助功能权限）。

> 如果历史为空且功能处于关闭状态，使用 `clip`（或快捷键）会显示 “Clipboard history is off” 提示项；在该项上按 `Enter` 会直接打开 `Settings › Clipboard`。

## 3. 设置页详解

入口：`设置 › Clipboard`，页面说明为 “Privacy-first clipboard history and searchable text snippets.”（隐私优先的剪贴板历史与可搜索文本片段）。

### 3.1 Clipboard history 卡片

| 控件 | 默认值 | 作用与范围 |
| --- | --- | --- |
| `Record copied text` 开关 | 关闭 | 是否记录剪贴板文本。切换后立即生效：关闭后监控线程不再读取系统剪贴板；重新开启后会读取当前剪贴板中的文本并记入历史。关闭不会删除已有历史。 |
| `Maximum clips` 滑块 | 200 | 最多保留多少条历史。设置页滑块范围 `20–1000`。 |
| `Keep clips for days` 滑块 | 7 天 | 超过多少天的记录会被清理。范围为 `0–90`；`0` 表示永久保留（不受天数清理）。 |
| 状态文字 | — | 显示 “N clips stored · enter `clip` or press Ctrl+Shift+V in the launcher”（macOS 显示 `Cmd+Shift+V`），即当前条数、主关键字和启动器内快捷键。 |
| `Clear clipboard history` 按钮 | — | 清空 Kestrel 保存的全部历史记录，不可撤销。**只清空 Kestrel 的历史，不会清空系统当前剪贴板内容。** |

卡片下方还有一条提示：剪贴板记录是可选开启的，默认关闭；数据保存在本机的 `clipboard.json` 中，图片缓存为 `clip-images/` 下的 PNG，文件列表保存路径。`Auto-paste after copy` 默认关闭。

### 3.2 Snippets 卡片

同一页下方的 **Snippets** 是独立的文本片段功能，不属于剪贴板历史：

- 片段有自己的名称、关键字和内容，用片段关键字（默认 `snip`）搜索；
- 在片段上按 `Enter` 可复制其内容；
- 目前同样不支持全局按键自动展开；
- 当剪贴板历史已开启时，通过片段复制到系统剪贴板的内容也可能被剪贴板历史记录下来。

### 3.3 生效时机与自动保存

- 设置更改会自动保存（页面底部显示 “Changes are saved automatically.”），无需手动点击保存；按 `Esc` 或点击 `Done` 可返回启动器。
- `Record copied text` 开关会立即更新后台监控标志，不需要重启 Kestrel。
- 调小 `Maximum clips` 或 `Keep clips for days` 不会立刻删除磁盘上的全部旧记录；清理会在**下次启动 Kestrel 时**以及**下一条剪贴板记录写入时**执行。
- 保留天数清理不是后台定时任务：如果长时间没有新复制内容也不重启，过期条目可能暂时仍留在列表里。
- 手动编辑 `config.json` 后，可在启动器里输入 `reload` 并回车，或重启 Kestrel 使其生效。

### 3.4 config.json 中的相关字段

配置位于 `config.json`（路径见第 5 节）：

```json
{
  "clipboard_enabled": false,
  "clipboard_limit": 200,
  "clipboard_retention_days": 7,
  "clipboard_keyword": "clip",
  "clipboard_aliases": ["cb", "clipboard"]
}
```

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `clipboard_enabled` | `false` | 是否记录剪贴板文本。设置页开关对应此字段。 |
| `clipboard_limit` | `200` | 最大保留条数。手动编辑时会被限制到 `10–5000`（设置页滑块范围为 `20–1000`）。 |
| `clipboard_retention_days` | `7` | 保留天数。`0` 表示永久保留；手动编辑时会被限制到 `0–3650`（设置页滑块范围为 `0–90`）。 |
| `clipboard_keyword` | `"clip"` | 启动器中的主搜索关键字；快捷键填入的也是这个关键字。设置为空时会回退为 `clip`。设置页目前没有修改该关键字的输入框，需要手动编辑配置文件。 |
| `clipboard_aliases` | `["cb", "clipboard"]` | 额外的搜索关键字别名，可留空。加载时会去空白、去重并从别名中移除与主关键字重复的项。 |

旧配置兼容：如果旧版 `config.json` 仍保存默认的 `"clipboard_keyword": "clipboard"`，启动时会自动迁移为 `"clip"`，并保留 `cb`、`clipboard` 作为别名，因此 `clipboard`、`clip`、`cb` 都可以使用，快捷键也会填入较短的 `clip `。

自定义关键字时的注意事项：

- 关键字匹配不区分大小写；必须单独输入，或在关键字后跟空白字符再加过滤词，例如 `clip`、`clip foo`。`clipfoo` 不会触发剪贴板历史。
- 实际可用关键字由主关键字和全部别名组成；`clipboard`、`cb`、`clipboard foo` 等别名写法与主关键字等价。
- 若自定义关键字与 `open`、`find` 冲突，文件搜索优先；建议不要与其他内置搜索/片段关键字重复。
- 修改关键字后需要 `reload` 或重启 Kestrel；快捷键会自动使用新的主关键字。

## 4. 日常使用

### 4.1 记录哪些内容

- Kestrel 必须处于运行状态；窗口可见、最小化或驻留托盘时，后台监控线程都在运行。
- 监控线程每隔约 300 毫秒检查系统剪贴板是否是新的文本；只有**非空纯文本**会被记录。
- 保存纯文本、剪贴板图片（PNG）和文本/`file://` URI 形式的文件列表；富文本格式会退化为纯文本。
- 连续复制同一段文本不会产生重复条目；历史中已存在的相同文本会去重。再次复制历史中的旧文本时，该条会被视为最新一条。
- 单条文本最大保存 **200,000 字节**（UTF-8 字节数，中文约 6 万多字）；超出部分会在 UTF-8 字符边界处截断，仅保存截断后的内容。
- 系统剪贴板不可用，或读取失败时，本轮轮询会跳过，不会产生空记录。
- 如果关闭记录后再重新开启，当前系统剪贴板中的文本会被记为一条新记录（即使它是在关闭期间复制的）。
- Kestrel 自己写入系统剪贴板的文本也会被监听并记录，例如复制剪贴板历史条目、复制文本片段、扩展中的 `copy` 动作，以及搜索结果上的 `Ctrl+C`。
- 窗口处于最小化/隐藏状态时，监控线程抓到的文本会先进入事件队列，并在下次显示启动器时写入历史；如果在此期间直接通过托盘或 `Ctrl+Q` 退出 Kestrel，队列中尚未写入的内容可能来不及保存。因此建议在隐藏状态下复制后，至少再打开一次启动器，再从托盘退出。

### 4.2 搜索剪贴板历史

默认主关键字为 `clip`，默认别名是 `cb` 和 `clipboard`（可通过 `clipboard_keyword`、`clipboard_aliases` 修改）。剪贴板历史**不会混入普通应用/文件搜索**，必须使用关键字或启动器内快捷键进入。

**快捷键入口**：在启动器界面按 `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`），搜索框会自动填入 `clip ` 并列出全部剪贴板历史；继续输入文字即可过滤。再次按下快捷键会回到全部历史列表。快捷键只作用于启动器窗口，不是全局热键。

| 输入示例 | 效果 |
| --- | --- |
| `clip`（或 `cb`、`clipboard`） | 列出全部历史，按复制时间从新到旧排列（受 `max_results` 限制，默认最多显示 60 条）。 |
| `clip budget` | 在历史文本中模糊过滤，不区分大小写。 |
| `clip 合同 2026` | 多个空格分隔词需要全部命中，词序无关。 |
| `clip inv` | 子序列模糊匹配，可匹配 `invoice`、`inv_2026` 等。 |
| `cb budget` / `clipboard budget` | 别名支持相同的过滤语法。 |

说明：

- 过滤使用模糊子序列匹配：字符按顺序出现即可，不要求连续；多个词按 AND 关系分别匹配，顺序无关。
- 匹配扫描整条记录的完整文本，包括多行文本中后续行；但列表标题只显示第一条非空行（去首尾空白后截断到 76 个字符），所以匹配内容可能不完全显示在标题里。
- 非空过滤词下，结果按匹配分数从高到低排序；同分时保持“较新的在前”。
- 结果条目带有 `CLIP` 徽标，副标题格式为 `Clipboard · <复制时间> · <字符数> chars`：
  - 时间显示示例：`just now`、`20s ago`、`4m ago`、`3h ago`、`2d ago`；
  - 字符数是保存文本的字符数（条目标题被截断不影响复制完整文本）。
- 结果总数还受 `max_results` 配置限制（默认 60，手动编辑时限制在 `10–200`）。历史很多时，输入过滤词或调大该值可以找到更早的记录。

空状态说明：

| 状态 | 启动器显示 |
| --- | --- |
| 功能关闭且没有任何历史 | `Clipboard history is off`；按 `Enter` 打开 `Settings › Clipboard`。 |
| 功能开启但没有历史 | `No clipboard history yet`。 |
| 功能开启但没有匹配项 | `No matching clips`。 |

注意：如果之前记录过历史，后来关闭了 `Record copied text`，已有历史仍会保留，并且仍然可以用 `clip`（或快捷键）搜索和复制；只是不再记录新内容。

### 4.3 键盘与鼠标操作

| 操作 | 效果 |
| --- | --- |
| `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`） | 在启动器中直接打开剪贴板历史：搜索框填入主关键字（默认 `clip `）并列出全部历史。 |
| `↑` / `↓` / `PageUp` / `PageDown` | 在结果列表中移动选择。 |
| `Enter` | 将选中条目的完整文本写入系统剪贴板，并把启动器最小化隐藏。 |
| `Ctrl+Enter` / `Ctrl+C`（macOS 为 `Cmd+Enter` / `Cmd+C`） | 复制选中条目的完整文本到剪贴板，保持启动器打开，并显示 “Copied to clipboard” 提示。 |
| 鼠标单击条目 | 等同于按 `Enter`：复制并隐藏启动器。 |
| `Esc` | 最小化启动器并保留任务栏/Dock 图标。 |
| `Alt+Enter` / `Option+Enter` | 不适用于剪贴板条目（没有文件位置，会提示无可定位文件）。 |
| `Tab` | 不适用于剪贴板条目。 |

复制行为补充：

- 复制的是保存的完整文本（多行文本保持原有换行；如果原文本超过 200,000 字节，则复制的是截断后的保存版本）。
- 默认不自动粘贴；开启 `Auto-paste after copy` 后，`Enter` 复制并隐藏窗口，约 0.25 秒后尝试向先前聚焦的应用发送 Ctrl+V / Cmd+V。图片条目会把图片放回剪贴板，文件条目会写入系统文件列表（Windows 通过 PowerShell `Set-Clipboard`，macOS 通过 AppleScript，Linux 回退为多行路径文本）。
- 当记录功能开启时，这次由 Kestrel 发起的剪贴板写入也会被监控线程看到，已存在的条目可能会被更新为最近一条（移到顶部）。这是监听系统剪贴板的自然结果。

## 5. 数据与隐私

### 5.1 存放位置

剪贴板历史保存在数据目录下的 `clipboard.json`：

| 平台 | 路径 |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Kestrel\clipboard.json` |
| macOS | `~/Library/Application Support/Kestrel/clipboard.json` |
| Linux | `$XDG_DATA_HOME/kestrel/clipboard.json`，未设置 `XDG_DATA_HOME` 时为 `~/.local/share/kestrel/clipboard.json` |

可通过环境变量 `KESTREL_DATA_DIR` 覆盖数据目录（例如便携模式或隔离测试），此时文件位于 `%KESTREL_DATA_DIR%\clipboard.json` 或 `$KESTREL_DATA_DIR/clipboard.json`。配置目录也可通过 `KESTREL_CONFIG_DIR` 覆盖。

文件结构（实际文件为紧凑 JSON，下面为便于阅读的格式化示例）：

```json
{
  "items": [
    {
      "text": "最近复制的一段文本",
      "copied_at": 1763000000
    }
  ]
}
```

- `items` 按从新到旧排列；
- `text` 是保存的纯文本内容；
- `copied_at` 是 Unix 时间戳（秒），用于显示年龄和计算保留天数；
- 写入采用先写临时文件再原子替换的方式。

### 5.2 隐私说明

- 默认不会读取剪贴板；必须在设置中主动开启 `Record copied text`。
- 数据只保存在本机，不会上传，没有遥测或网络同步；也没有跨设备同步功能。
- 历史以**明文 JSON**保存，不加密。复制过的密码、API 密钥、验证码、令牌、身份证号等敏感内容都可能被原样保存。
- 一些密码管理器会在复制后自动清空系统剪贴板，但 Kestrel 可能在清空前的轮询中已经捕获并保存了该文本。
- 建议：处理敏感信息时关闭记录；使用后及时点击 `Clear clipboard history`；需要彻底重置时先退出 Kestrel 再删除 `clipboard.json`（应用运行中删除文件可能被内存中的历史再次写回）。
- `Clear clipboard history` 只清除 Kestrel 的历史文件内容，不会清除系统剪贴板当前内容，也不会清除其他剪贴板管理器保存的数据。
- 清空操作不可撤销；目前没有单条删除、回收站、加密或按应用排除功能。
- 如果数据目录不可写，历史将无法可靠持久化；请检查目录权限和磁盘空间。

## 6. 平台差异与功能限制

### 6.1 平台说明

- **Linux X11**：剪贴板文本历史已在真实 GUI 交互中验证可用。
- **Linux Wayland**：通过 `arboard` 的 `wayland-data-control` 支持读写剪贴板，依赖合成器暴露 data-control 协议。若合成器不支持，可能无法读取或写入剪贴板；可尝试改用 X11/XWayland 会话。写剪贴板失败时启动器会显示错误提示（如 `Clipboard is unavailable on this desktop session` 或 `Could not write to clipboard: …`）。
- **macOS**：代码路径已实现，但本仓库交付环境未在 macOS 主机验证；若遇系统剪贴板权限或沙箱限制，请检查应用运行环境。
- **Windows**：代码路径已实现并参与构建；功能矩阵标记为部分验证。

### 6.2 当前不支持的能力

- 不保留富文本格式（加粗/颜色等会丢失）。
- Linux 下文件列表写回依赖多行路径文本（arboard 不支持通用文件列表剪贴板格式）；自动粘贴需要安装 xdotool 或 ydotool。
- 只有启动器内快捷键，没有独立全局热键直接弹出剪贴板历史。
- 没有独立的剪贴板历史窗口、“最近使用”分组或置顶/收藏。
- 不支持删除单条记录（只能清空全部）。
- 不支持编辑历史文本、导入/导出、查询历史（搜索词历史）或使用统计。
- 不支持按应用排除、忽略密码字段、内容脱敏、加密存储。
- Kestrel 未运行时无法记录系统剪贴板的复制操作。
- 窗口最小化/隐藏期间积压的记录会在下次显示启动器时处理；在此期间退出可能丢失尚未写入的条目。
- `Maximum clips`/保留天数的减少不会立刻实时清理，而是在启动或下次写入时清理。
- 剪贴板历史关键字和别名不能在设置页直接编辑，需修改 `config.json` 的 `clipboard_keyword` 与 `clipboard_aliases`。

## 7. 与其他功能的关系

- **文本片段（Snippets）**：与剪贴板历史同处 `Settings › Clipboard` 页面，但属于独立功能，使用独立关键字（默认 `snip`）和独立内容配置。片段复制会写入系统剪贴板，因此在剪贴板历史开启时也可能被记录。
- **扩展**：扩展中的 `copy` 动作会把文本写入系统剪贴板；若剪贴板历史开启，这些写入同样可能被监听并记录。
- **设置搜索**：输入 `settings` 或 `preferences` 会列出各设置页，其中 `Settings · Clipboard` 可直接打开剪贴板页。
- **系统命令**：当前没有“清空剪贴板历史”的内置命令；请使用设置页的 `Clear clipboard history` 按钮，或在退出 Kestrel 后删除 `clipboard.json`。

## 8. 命令行与故障排查

### 8.1 命令行工具

以下命令不打开 GUI，可用于检查和排查（路径与配置读取自当前用户环境）：

```bash
# 在终端中搜索剪贴板历史（不会修改剪贴板，只打印结果）
kestrel search clip
kestrel search clip invoice

# 查看配置路径、数据路径、剪贴板历史条数和采集开关状态
kestrel doctor
```

`kestrel doctor` 会输出类似：

```text
clipboard history: 12 clips, collection enabled
```

如果显示 `collection disabled`，说明 `config.json` 中的 `clipboard_enabled` 为 `false`。

### 8.2 常见问题

| 现象 | 可能原因与处理 |
| --- | --- |
| 输入 `clip` 或按 `Ctrl+Shift+V` 显示 “Clipboard history is off” | 功能未开启。按 `Enter` 直接进入 `Settings › Clipboard`，打开 `Record copied text`。 |
| 开启后没有记录新内容 | 确认 Kestrel 正在运行；确认复制的是非空纯文本（不是图片或文件）；等待约 1 秒；检查是否复制了与上次完全相同的内容（不会重复记录）；Wayland 下确认合成器支持 data-control。 |
| 最小化/隐藏期间复制的文本看不到 | 先显示一次启动器让队列写入历史；不要在新内容入队后直接退出 Kestrel。 |
| 搜索不到较早的记录 | 历史可能已达到 `Maximum clips` 上限或被保留天数清理；结果列表还受 `max_results`（默认 60）限制，可输入更多过滤词缩小范围。 |
| 自定义关键字或别名不生效 | 检查 `config.json` 中的 `clipboard_keyword` 和 `clipboard_aliases`；关键字必须单独输入或后跟空格；修改后输入 `reload` 或重启；避免与 `open`/`find` 冲突。快捷键会自动使用主关键字。 |
| 复制回剪贴板失败 | 查看启动器提示。Wayland 下可能是桌面不支持 data-control，或剪贴板被其他程序占用；尝试切换到 X11/XWayland 会话或重试。 |
| 退出重启后历史丢失 | 检查 `clipboard.json` 所在数据目录是否可写；检查是否设置了 `KESTREL_DATA_DIR` 导致路径变化；运行 `kestrel doctor` 查看数据路径和条数。 |
| 历史里有不想保留的敏感内容 | 立即关闭 `Record copied text`，点击 `Clear clipboard history`；必要时退出 Kestrel 后删除 `clipboard.json`，并按需清空系统剪贴板。 |
| 超过保留天数的旧记录仍存在 | 清理只在启动时或下一次新增/更新记录时运行；重启 Kestrel 或复制一段新文本即可触发清理。 |

### 8.3 FAQ

**Q：最快打开剪贴板历史的方式是什么？**
A：在启动器窗口内按 `Ctrl+Shift+V`（macOS 为 `Cmd+Shift+V`），或输入短关键字 `clip`（也支持 `cb`、`clipboard`）。

**Q：剪贴板历史默认开启吗？**
A：不。默认关闭，必须在设置中主动开启。

**Q：会记录图片或复制的文件吗？**
A：不会，只保存纯文本。

**Q：会保存格式（加粗、颜色、表格）吗？**
A：不会，只保留纯文本内容；多行换行会保留。

**Q：按 Enter 后会自动粘贴到刚才的应用吗？**
A：不会。Enter 只负责把文本复制回系统剪贴板并隐藏启动器，需要手动粘贴。

**Q：关闭记录会删除已有历史吗？**
A：不会。关闭后已有历史仍可搜索和复制；需要清除时使用 `Clear clipboard history`。

**Q：重复复制同一段文字会生成很多条吗？**
A：不会。相同文本会去重；历史上已有相同文本时会更新为最近一条。

**Q：可以只删除某一条历史吗？**
A：当前不支持单条删除，只能清空全部。

**Q：剪贴板历史会同步到云端或其他设备吗？**
A：不会。数据只保存在本机 `clipboard.json`，没有网络上传或同步。

**Q：如何彻底重置剪贴板历史？**
A：先在设置页清除，或退出 Kestrel 后删除数据目录下的 `clipboard.json`，然后重新启动。
