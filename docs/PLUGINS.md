# Kestrel 插件与工作流

工作流是 Kestrel 的扩展单位。每个工作流是数据目录下一个独立文件夹：

```text
<data>/workflows/<directory>/
  workflow.json      声明式图定义（必需）
  filter.py          任意辅助脚本、数据、图标（可选）
```

在设置 › Workflows 中可以导入、启用/禁用、打开目录或删除工作流；也可以使用：

```bash
kestrel import-native <包含 workflow.json 的目录>
kestrel import <file.alfredworkflow>
kestrel list-workflows
kestrel run-workflow <id> [query]     # 调试
kestrel remove-workflow <id>
```

## 1. 原生 `workflow.json`

完整示例见 [`examples/workflows/hello/workflow.json`](../examples/workflows/hello/workflow.json)。

### 顶层字段

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `schema` | 整数 | `1` | 目前只支持 `1`。 |
| `id` | 字符串 | 目录名 | 建议使用反向域名；同时用于脚本的 `alfred_workflow_*` 变量。 |
| `name` | 字符串 | `Workflow` | 显示名称。 |
| `version` | 字符串 | `1.0.0` | 任意版本字符串。 |
| `description` / `author` | 字符串 | 空 | 设置页显示。 |
| `bundle_id` | 字符串 | 无 | 兼容变量 `alfred_workflow_bundleid`；缺省用 `id`。 |
| `variables` | 对象 | 空 | 字符串变量；会导出为环境变量，并可用于 `{var:name}` / `{const:name}`。 |
| `triggers` | 数组 | 空 | 关键字触发器。 |
| `objects` | 对象（id → 对象） | 空 | 图节点。 |
| `connections` | 对象（id → id 数组） | 空 | 有向边；同一节点的多个后继都会执行。 |
| `source` / `warnings` | 字符串 / 数组 | 无 / 空 | 可选来源与导入警告元数据。 |

### 触发器

```json
{
  "keyword": "hello",
  "title": "Say hello",
  "subtitle": "Greet someone with style",
  "target": "filter",
  "with_space": true
}
```

- 关键字大小写不敏感；`with_space: true` 时允许“关键字 + 空白 + 参数”，`false` 只匹配完整关键字。
- 多个工作流/触发器匹配时优先最长关键字，其次按工作流名称排序。
- `target` 可以是 `script_filter`（显示动态结果）或任意动作对象（直接执行）。

### 对象

所有对象使用 `type` 标签：

#### `script_filter`（动态结果列表）

```json
{
  "type": "script_filter",
  "command": { "program": "python3", "args": ["filter.py"] },
  "input": "argv",
  "escaping": 0,
  "argument": "optional",
  "filter_results": true,
  "queue_delay_ms": 0,
  "timeout_ms": 5000,
  "placeholder_title": "Hello",
  "placeholder_subtitle": "Type a name to filter greetings",
  "environment": { "HELLO": "world" }
}
```

| 字段 | 说明 |
| --- | --- |
| `command` | 显式 `{ "program": "...", "args": [...], "cwd": "...", "env": {...} }`，或紧凑数组 `["python3", "filter.py"]`。`cwd` 相对于工作流目录。 |
| `input` | `argv`（默认，查询作为单个参数追加）或 `placeholder`（替换命令参数中的 `{query}` / `{arg}`）。 |
| `escaping` | 仅在 `placeholder` 模式生效的 shell 转义位掩码：`1` 空格、`2` 反引号、`4` 双引号、`8` 括号、`16` 分号、`32` 美元符号、`64` 反斜杠。与 Alfred 同值。 |
| `argument` | `required`（没有参数时不运行）、`optional`（默认）、`none`（有参数时显示提示而不运行）。 |
| `filter_results` | 为 `true` 时脚本只运行一次，后续按键在本地对结果做模糊过滤。 |
| `queue_delay_ms` | 按键后延迟多少毫秒再启动脚本（上限 2000ms）。 |
| `timeout_ms` | 脚本超时，默认 5000ms，最小 100ms。 |
| `placeholder_*` | 等待结果时显示的文字。 |
| `environment` | 额外环境变量。 |

脚本通过 stdout 输出 Alfred Script Filter JSON。示例：

```json
{
  "variables": { "session": "value" },
  "items": [
    {
      "uid": "unique-id",
      "title": "Result title",
      "subtitle": "Result subtitle",
      "arg": "value passed to the next object",
      "autocomplete": "text",
      "valid": true,
      "match": "optional alternate match text",
      "icon": { "path": "icon.png" },
      "variables": { "row": "value" }
    }
  ]
}
```

支持与忽略：

- `title` 是唯一必需字段（缺失时回退为 “Untitled result”）；`subtitle`、`uid`、`valid`、`autocomplete`、`match`、`arg`（字符串或字符串数组）、`variables`、`icon.path/type` 会被读取。
- `icon.path` 相对于工作流目录，支持 PNG/JPEG；会以圆角遮罩显示。`fileicon`/`filetype` 图标类型暂不解析。
- 顶层 `variables` 成为本次工作流会话变量；条目级 `variables` 覆盖会话变量并传递给后续动作。
- 顶层 `skipknowledge`、`rerun`、`cache` 可被解析但不参与调度（没有 Alfred 的知识排序/自动重跑）。
- 无效 JSON、空输出或非零退出会显示为工作流错误，并在设置 › Workflows › Debug log 中记录截断后的 stdout/stderr。

#### `run_script`（动作）

```json
{ "type": "run_script", "command": ["sh", "-c", "printf '%s' \"$1\""], "input": "argv", "timeout_ms": 5000 }
```

执行脚本；成功时 stdout 去掉末尾空白后成为下一个节点的参数。如果 stdout 为空，保留进入该节点时的参数。失败或超时不会继续沿该分支执行。

#### `open_url`

```json
{ "type": "open_url", "url": "https://example.com/search?q={query}", "encode": true }
```

`encode` 为 `true` 时对替换值做 RFC 3986 百分号编码；如果 URL 本身就是 `{query}` 传入的完整地址，保持 `false`。

#### `open_path`

```json
{ "type": "open_path", "path": "{query}" }
```

`path` 为空时使用传入参数。系统默认处理器打开路径。

#### `copy`

```json
{ "type": "copy", "text": "Copied: {query}" }
```

`text` 为空时复制传入参数；剪贴板写入通过网络无关的 `arboard` 完成。

#### `notify`

```json
{ "type": "notify", "title": "Done", "text": "{query}" }
```

在 Kestrel 浮层显示通知 pill（不是系统通知中心通知），约 1.9 秒后自动隐藏。

### 输入与参数规则

- `input: "argv"`：把进入节点的参数逐个追加到命令参数末尾；`{var:name}` 与 `{const:name}` 仍会替换。
- `input: "placeholder"`：把参数拼成一个字符串，应用转义掩码后替换 `program` 和 `args` 中的 `{query}`、`{arg}`、`{var:name}`、`{const:name}`。
- 脚本动作在 `argv` 模式下通常应把 shell 解释器作为 `program`，并把 `-c`、脚本文本和一个 `$0` 占位符（例如 `kestrel`）放进 `args`。这样追加的参数会成为 `$1`。
- 动作链最多 32 步；检测到环会报错。一个节点多个后继会按数组顺序依次执行，每个后继收到相同的当前参数。

### 结果选中后的行为

Script Filter 结果的 `arg` 成为首个连接对象的输入。没有连接对象时按 Enter 会提示 “No action is connected”。

`valid: false` 的条目不会执行；如果带 `autocomplete`，按 `Tab` 或 `Enter` 会用 `关键字 + 空格 + autocomplete` 填回搜索框。`Tab` 也适用于所有带 `autocomplete` 的有效结果。

## 2. 脚本环境

每次执行脚本会注入：

| 变量 | 值 |
| --- | --- |
| `kestrel_version` | Kestrel 版本 |
| `kestrel_workflow_id` / `kestrel_workflow_dir` | 工作流 id 与目录 |
| `alfred_workflow_bundleid` | 配置的 bundle id 或工作流 id |
| `alfred_workflow_name` / `description` / `version` / `uid` | 工作流元数据 |
| `alfred_workflow_data` / `alfred_workflow_cache` | 数据/缓存目录（引擎会自动创建） |
| `alfred_workflow_keyword` | 触发该 Script Filter 的关键字 |
| `alfred_version` / `alfred_version_build` | `6.0.6` / `3247`（兼容 ABI 标记） |
| `alfred_preferences` / `alfred_preferences_localhash` | 配置目录 / `kestrel` |
| `alfred_theme*` | 当前主题的兼容值 |
| `KESTREL_QUERY` / `KESTREL_WORKFLOW_QUERY` | 本次查询（Script Filter） |
| `alfred_debug` | 仅在 `KESTREL_DEBUG=1` 时设置 |

工作流的 `variables` 和 Script Filter 输出/条目变量中符合 `[A-Za-z_][A-Za-z0-9_]*` 的键也会作为环境变量导出。数据目录位于：

```text
<data>/workflow-data/<slug>/
<cache>/workflow-cache/<slug>/
```

其中 `<slug>` 是工作流 id 的 slug 化形式。

所有脚本继承当前进程的 `PATH`，并额外把 `~/.local/bin`、`~/.cargo/bin`（macOS 为 `/opt/homebrew/bin`、`/usr/local/bin`）加到前面（若目录存在）。

## 3. 导入 `.alfredworkflow`

导入器只做静态 ZIP 解包与 `info.plist` 翻译，不执行导入包内的内容；导入成功后由用户触发才执行脚本。

支持翻译的 Alfred 对象：

| Alfred `info.plist` 对象 | Kestrel |
| --- | --- |
| `alfred.workflow.input.keyword` | `Trigger`；取第一个非修饰键连接作目标 |
| `alfred.workflow.input.scriptfilter` | `script_filter` + 触发器 |
| `alfred.workflow.action.script` (type 0/5) | `run_script` |
| `alfred.workflow.action.openurl` | `open_url` |
| `alfred.workflow.action.openfile` / `launchfiles` | `open_path` |
| `alfred.workflow.output.clipboard` | `copy` |
| `alfred.workflow.output.notification` | `notify` |

映射细节：

- 内联脚本只支持语言 `type: 0`（bash）和 `type: 5`（zsh）。优先用对应 shell，不存在时回退到 `sh` 并给出警告；没有 POSIX shell 时仍可导入但执行会失败。
- `scriptargtype: 0` → `placeholder` 模式并保留 `escaping` 位掩码；`scriptargtype: 1` → `argv` 模式。
- `argumenttype`: `0` required，`1` optional，`2` none。
- `withspace`、`title`、`subtext`、`runningsubtext`、`alfredfiltersresults`、`queuedelaymode`/`queuedelaycustom` 会被尽力映射。
- `scriptfile` 非空且内联 `script` 为空时，作为外部脚本导入：读取 shebang / 扩展名，选择解释器，并以 argv 方式接收查询。
- 只保留 `modifiers == 0` 的连接；修饰键替代动作不会被导入。
- `userconfigurationconfig` 非空时给出“需手动编辑 workflow.json 变量”的提示。

明确不支持并会出现在导入报告中的类型包括：AppleScript、JavaScript for Automation、非 bash/zsh 内联语言、Hotkey/External/Remote/Snippet 触发器、File Filter、List Filter、条件/变量工具对象、GUI 对象和其它未列出的 Alfred 类型。包含它们的连接会被移除，触发器若因此失去目标则被跳过。

安全边界：

- ZIP 总解压大小上限 256 MiB，文件数上限 5000，单文件受声明大小约束；
- 拒绝绝对路径和 `..` 路径穿越（`enclosed_name`）；忽略 `__MACOSX/` 与 `.DS_Store`；
- 保留可执行位；同名工作流会被替换；
- 导入的脚本仍是不可信代码，与原 Alfred 工作流一样，执行前应确认来源。

## 4. 示例

### 原生 Hello

```bash
kestrel import-native examples/workflows/hello
```

输入 `hello`，选择一条问候，按 Enter 复制。设置页 › Workflows 可看到关键字、启用开关和调试日志。

### Alfred 兼容 Fruit Finder

```bash
kestrel import examples/AlfredCompatSample.alfredworkflow
```

输入 `fruit ap` 应显示 Apple 与 Apricot；按 Enter 复制名称。该包是仓库原创的兼容性测试夹具；`examples/alfred-compat/` 下保留了 `info.plist` 与 `filter.py` 源文件。

## 5. 调试建议

- 用 `kestrel run-workflow <id> <query>` 直接查看 Script Filter 的原始 JSON 和日志。
- 在 GUI 设置页 › Workflows › Debug log 查看脚本退出、stderr 摘要和动作错误；日志最多保留 80 行。
- 设置 `KESTREL_DEBUG=1` 可让脚本看到 `alfred_debug=1`。
- `timeout_ms` 到期会杀死子进程并显示超时错误；如果脚本常做网络请求，请显式调大。
- 依赖 Python/Node 等工作流时，请确保这些运行时已在 Kestrel 的 `PATH` 中。Linux 从桌面启动时可能缺少 shell 初始化文件，本项目会把常见用户工具目录前置。

