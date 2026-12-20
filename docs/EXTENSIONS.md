# Kestrel 扩展开发与使用指南

Kestrel 的唯一扩展单位是 **Extension（扩展）**。一个扩展可以包含多个命令；简单命令使用声明式动作，复杂命令使用内嵌 JavaScript 处理器。扩展位于数据目录：

```text
data/extensions/<slug>/
  extension.json      # 必需
  main.js             # 可选
  assets/             # 可选
```

## 1. 清单格式 `extension.json`

```json
{
  "schema": 1,
  "id": "ai.deepseek",
  "name": "DeepSeek",
  "version": "1.0.0",
  "description": "Open DeepSeek and copy the query to the clipboard",
  "author": "Kestrel",
  "keywords": ["ds", "deepseek"],
  "permissions": ["clipboard.write", "open_url"],
  "commands": [
    {
      "id": "open",
      "name": "DeepSeek",
      "description": "Open DeepSeek and copy the query to the clipboard",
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

顶层字段：

| 字段 | 说明 |
| --- | --- |
| `schema` | 固定为 `1`。 |
| `id` | 扩展唯一标识，建议使用反向域名。 |
| `name` / `version` / `description` / `author` | 展示信息。 |
| `keywords` | 扩展级关键字。只有一个命令时作为该命令的关键字；多个命令时打开命令菜单。 |
| `permissions` | 扩展声明的权限列表；动作缺少对应权限时会被拒绝。 |
| `main` | 可选的 JavaScript 入口文件，相对于扩展目录。 |
| `commands` | 非空命令列表。 |

命令字段：

| 字段 | 说明 |
| --- | --- |
| `id` | 命令唯一标识。 |
| `name` / `description` | 展示信息。 |
| `keywords` | 直接触发关键字，可包含空格（如 `pdf read`）。 |
| `input` | `required`、`optional` 或 `none`。 |
| `actions` | 声明式动作列表；与 `handler` 二选一。 |
| `handler` | `main.js` 中要调用的函数名。 |
| `completions` | 可选的参数建议列表（如 `["hello","world"]`）；输入命令关键字或参数前缀时，以搜索框内联淡色虚影显示补全（`Tab` 接受、连续 `Tab` 循环候选），不占用结果列表。 |

关键字匹配不区分大小写；关键字必须是完整输入，或后面跟空白再加参数。多个关键字匹配时优先最长关键字。

## 2. 声明式动作

| 动作 | 权限 | 说明 |
| --- | --- | --- |
| `{"type":"copy","text":"{query}"}` | `clipboard.write` | 复制文本；替换后为空时自动跳过。 |
| `{"type":"open_url","url":"https://...","encode":true}` | `open_url` | 打开 URL；`{query}` 等占位符按 `encode` 决定是否百分号编码。 |
| `{"type":"open_path","path":"{query}"}` | `open_path` | 用系统默认程序打开路径。 |
| `{"type":"launch_app","app":"WorkBuddy AI"}` | `launch_app` | 按已扫描应用名称启动应用。 |
| `{"type":"launch_app","program":"C:\\path\\app.exe","args":["--prompt","{query}"]}` | `launch_app` | 直接启动程序，不经过 shell。 |
| `{"type":"notify","title":"Done","text":"{query}"}` | `notify` | 在启动器显示提示。 |

模板占位符：`{query}`、`{arg}`、`{keyword}`。动作按顺序执行，全部通过权限检查后才会生效。

## 3. JavaScript 处理器

命令设置 `handler` 后，Kestrel 会读取扩展的 `main` 文件，在嵌入式 QuickJS 中执行：

```js
function upper(ctx) {
  const text = String(ctx.query || "").toUpperCase();
  kestrel.copy(text);
  kestrel.notify("Text Tools", "Copied uppercase text");
  return { message: "Uppercased and copied" };
}
```

`ctx` 字段：

| 字段 | 说明 |
| --- | --- |
| `query` / `arg` | 关键字后的参数文本。 |
| `keyword` | 匹配到的关键字。 |
| `extensionId` / `extensionName` | 扩展开信息。 |
| `extensionDir` | 扩展目录。 |
| `dataDir` / `cacheDir` | 扩展专属数据/缓存目录。 |

宿主 API：

| API | 权限 | 说明 |
| --- | --- | --- |
| `kestrel.copy(text)` | `clipboard.write` | 复制文本。 |
| `kestrel.notify(title, text)` | `notify` | 显示提示。 |
| `kestrel.openUrl(url, encode?)` | `open_url` | 打开 URL。 |
| `kestrel.openPath(path)` | `open_path` | 打开路径。 |
| `kestrel.launchApp(app, args?)` | `launch_app` | 启动已扫描应用。 |
| `kestrel.log(message)` | — | 写入活动日志。 |
| `kestrel.readTextFile(path, maxBytes?)` | `filesystem.read` | 同步读取文本文件；相对路径基于扩展目录，支持 `~/`；默认 64 KiB，上限 1 MiB，超出时截断（UTF-8 无效字节会被替换）。 |
| `kestrel.fetch(url, options?)` | `network` | 同步 HTTP(S) 请求；`options` 支持 `method`（GET/POST/PUT/PATCH/DELETE/HEAD）、`headers`、`body`、`timeoutMs`（默认 10000，范围 500–30000）、`maxBytes`（默认 65536，上限 1 MiB）；返回 `{ ok, status, body, contentType, truncated }`，传输失败会抛出错误。 |
| `kestrel.storage.get/set/remove/keys` | `storage` | 扩展持久化 JSON 存储；保存在 `data/extension-data/<id>/storage.json`，整体上限 256 KiB，跨调用保留。 |

处理器也可以返回 `{ "actions": [ActionSpec...], "message": "..." }`；直接调用 `kestrel.*` 产生的动作与返回的动作都会经过权限检查。脚本在独立工作线程中同步执行，不支持 `async`/Promise；文件与网络访问需要声明对应权限并受上面的超时与大小上限约束。

## 4. 预设与 AI 创建

设置 › Extensions 内置预设：

- 本地 Agent：WorkBuddy AI（`wb`）、DeepSeek Harness（`dsh`）

DeepSeek（`ds`）、ChatGPT（`gpt`）、Doubao（`db`）、Qwen（`qw`）等 AI 网站默认作为轻量级别名提供（设置 › Aliases 可编辑），不需要安装扩展。

预设安装后是普通扩展，可以删除；本地 Agent 预设要求应用已被 Kestrel 扫描到。

“Create with AI” 提供两步桥接：

1. 点击 `Copy AI prompt`，把格式说明复制到任意外部 AI 对话中；
2. 把 AI 返回的 `extension.json` 粘贴回 Kestrel，点击 `Validate & install`。

Kestrel 不访问大模型、不保存 API Key；安装时会本地校验并默认设为禁用，用户确认权限后再启用。AI 目前只生成声明式 `extension.json`；带 JavaScript 的扩展需要把 `extension.json` 和 `main.js` 一起放入扩展目录。

## 5. 命令行

```text
kestrel list-presets
kestrel install-preset <preset-id|name|keyword>
kestrel install-extension <directory> [--enabled]
kestrel list-extensions
kestrel remove-extension <id>
kestrel run-extension <id> [command-id] [query] [--dry-run]
```

`run-extension --dry-run` 只打印效果；去掉 `--dry-run` 会实际执行。`install-extension` 默认禁用，需要 `--enabled` 或之后在设置页启用。

## 6. 示例

仓库中的示例扩展位于 `examples/extensions/text-tools/`，包含多命令和 JavaScript 处理器：

```bash
kestrel install-extension examples/extensions/text-tools --enabled
kestrel search text
kestrel search text upper hello
kestrel run-extension dev.kestrel.text-tools upper "hello qwen" --dry-run
```
