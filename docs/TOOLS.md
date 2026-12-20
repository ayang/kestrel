# 内联小工具、别名与自动补全

本文说明 Kestrel 输入框里除“应用 / 文件搜索”之外的三类本地能力：

1. 内联小工具（直接输入即可计算，结果出现在第一行）；
2. 别名与收藏（用短关键字或固定项触达路径、URL、应用等）；
3. 输入框内联自动补全（淡色虚影 + `Tab`，不占用结果列表空间）。

---

## 1. 内联小工具

小工具完全本地运行，不访问网络。匹配成功后结果固定在结果列表最上方（`CALC` 徽标），按 `Enter` 会复制答案。

### 计算器与单位换算

| 输入示例 | 结果 |
| --- | --- |
| `2+3*4` | `= 14` |
| `sqrt(144)` | `= 12` |
| `15% of 200` | `= 30` |
| `2(3 + 4)` | `= 14` |
| `10 km to mi` | 长度换算 |
| `100 f to c` | 温度换算 |
| `2 gb to mib` | 数据单位换算 |

支持括号、幂、一元负号、常用数学函数/常数和长度、质量、数据、时间、体积、速度、温度换算；输入上限 256 字节。

### 日期与时间戳

日期按 **UTC** 计算。

| 输入示例 | 结果示例 |
| --- | --- |
| `days until 2027-01-01` | `13 days`（相对今天） |
| `days since 2026-01-01` | `352 days` |
| `days between 2026-01-01 and 2026-12-19` | `352 days` |
| `2026-12-19 + 30 days` | `2027-01-18` |
| `2026-12-19 - 2 weeks` | `2026-12-05` |
| `unix 1700000000` | `2023-11-14 22:13:20 UTC` |
| `unix 2026-12-19` | `1797638400` |

`days until` / `days to` / `days since` / `days between ... and ...` 支持 `YYYY-MM-DD` 格式；加减日期支持 `days` / `weeks`（及 `d` / `w` 缩写）。

### 颜色转换

| 输入示例 | 结果 |
| --- | --- |
| `#ff8800` | `rgb(255 136 0) · hsl(32 100% 50%)` |
| `#f80` | 同上（三位简写自动展开） |
| `rgb(255, 136, 0)` | `#ff8800 · hsl(32 100% 50%)` |

### 编码与哈希

| 输入示例 | 结果 |
| --- | --- |
| `base64 encode hello world` | `aGVsbG8gd29ybGQ=` |
| `base64 decode aGVsbG8gd29ybGQ=` | `hello world` |
| `sha256 hello` | SHA-256 十六进制摘要 |

别名 `b64` 可用于 Base64；`encode` / `decode` 可简写为 `enc` / `dec`。

---

## 2. 别名与收藏

### 别名（Alias）

在 **设置 › Aliases** 中可增删改别名，默认提供 Google（`g`）、DuckDuckGo（`ddg`）、Wikipedia（`w`）、GitHub（`gh`）、YouTube（`yt`）、DeepSeek（`ds`）、ChatGPT（`gpt`）、豆包（`db`）、Documents（`docs`）和 Downloads（`dl`）等示例。别名将“关键字 + 可选参数”映射到一个目标动作，编辑时提供类型提示、重复/保留关键字/URL 校验与预览示例：

- 路径（Path）
- URL
- 应用（Application）
- 复制文本（Copy text）
- Shell
- 启动程序（Launch）
- 扩展命令（Extension）

与 `>` 前缀一致，Shell 别名/收藏会在外部终端中运行命令；可用 设置 › General 的 `Command line` 配置终端程序（`terminal`）和 shell（`shell`，留空时使用 `$SHELL`，再回退 `/bin/sh`）。

`{query}` 会替换为关键字后输入的文本；URL 目标中 `{query}` 会做百分号编码。

配置位于 `config/config.json` 的 `aliases` 数组，例如：

```json
{
  "aliases": [
    {
      "name": "Wikipedia",
      "keyword": "wk",
      "action": {
        "type": "url",
        "url": "https://en.wikipedia.org/w/index.php?search={query}"
      }
    },
    {
      "name": "Docs folder",
      "keyword": "docs",
      "action": { "type": "path", "path": "~/Documents" }
    },
    {
      "name": "GitHub search",
      "keyword": "ghq",
      "action": {
        "type": "url",
        "url": "https://github.com/search?q={query}"
      }
    }
  ]
}
```

行为：

- 关键字必须是完整输入，或后面跟一个空格再加参数；匹配不区分大小写。
- 命中别名时，别名结果置顶（`ALIAS` 徽标），同时保留下方仍匹配的应用和文件结果。
- 别名关键字会自动出现在输入框的**内联补全**里（见下一节）。

### 收藏（Favorite）

- 空查询时展开窗口会先显示收藏；
- 在任意结果上按 `Ctrl+K`（macOS `Cmd+K`）打开动作菜单，可“Pin to favorites”；
- 收藏同样支持路径、URL、应用、复制文本、shell、启动程序、扩展命令等目标；
- 在动作菜单中可再次取消固定。

---

## 3. 自动补全（搜索框内联虚影）

Kestrel 的补全**不弹出下拉框，也不占用结果列表**。它只出现在搜索框内：已输入文字之后会显示一段淡色虚影，后面跟一个很小的 `Tab` 键帽提示。

### 交互

| 操作 | 效果 |
| --- | --- |
| 继续输入 | 虚影实时匹配当前前缀；不匹配或输入了参数后自动消失 |
| `Tab` | 接受当前补全（把虚影内容填入输入框） |
| 连续 `Tab` | 在多个候选中循环切换；键帽会显示 `Tab 1/2`、`Tab 2/2` 等 |
| 继续编辑 | 清除循环状态，按新内容重新计算补全 |
| `Enter` | 仍执行当前结果列表选中的项，不会被补全改变语义 |

虚影与键帽只绘制在搜索框文字区域内，超出宽度会裁剪；不影响 `SETTINGS` 按钮、结果列表或快捷键。

### 补全来源

1. **内联小工具语法**
   - `days until `、`days since `、`days between `
   - `unix `、`timestamp `
   - `base64 encode `、`base64 decode `、`sha256 `
   - `rgb(`
2. **别名关键字**
   - `config.json` 中所有 `aliases[].keyword`，补全后自动追加一个空格。
3. **扩展命令关键字**
   - 所有已启用扩展的命令关键字（如 `text upper `、`pdf read `）；
   - 多命令扩展的扩展级菜单关键字（如 `pdf `）。
4. **扩展命令参数 `completions`**
   - 当命令输入了关键字 + 参数前缀时，按前缀匹配 `completions` 列表，在搜索框里补全参数；
   - 例如命令声明 `completions: ["hello", "help", "world"]`，输入 `text upper h` 时虚影显示 `ello`，按 `Tab` 可补全并在 `hello` / `help` 之间循环。

> 补全只做“前缀 → 后缀”的展示，不参与结果排序。结果列表始终只显示搜索/计算/扩展/应用/文件等推荐项，不会因补全多出额外行。

---

## 4. 扩展命令参数补全配置

在 `extension.json` 的命令上增加 `completions`（字符串数组）：

```json
{
  "id": "upper",
  "name": "Uppercase and copy",
  "keywords": ["text upper"],
  "input": "required",
  "handler": "upper",
  "completions": ["hello", "world"]
}
```

- 只在参数是 `completions` 某项的前缀时显示内联虚影；
- 命令关键字本身（`text upper `）同样通过内联补全输入；
- 声明式命令同样可以使用 `completions`。

更多扩展格式与权限说明见 [EXTENSIONS.md](EXTENSIONS.md)。