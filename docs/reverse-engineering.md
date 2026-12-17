# Alfred 6.0.6 静态分析与 Kestrel 的重实现范围

本文记录对随请求提供的 macOS 安装包所做的**只读静态分析**、得到的行为/结构事实，以及这些事实如何影响 Kestrel 的实现。Kestrel 是独立实现：本仓库不包含从安装包复制出的可执行代码、Objective-C 实现、界面 nib、图标、字体、图片或本地化文本。

## 1. 分析对象

| 项目 | 值 |
| --- | --- |
| 文件 | `Alfred_6.0.6_3247.dmg` |
| SHA-256 | `30f5beb34481b57368efcd5b21a2efb3946d7cfbedf7a03fa4ce5361b100de07` |
| 大小 | 5,201,922 字节 |
| 容器 | DMG（内部为 HFS+ 磁盘映像，XZ 压缩；`7z` 识别为 Dmg，内含 `4.hfs`） |
| 镜像内应用 | `Alfred/Alfred 6.app` |
| 解包后应用体积 | 约 21 MiB（不含 HFS 元数据） |

方法：`7z` 解包 → `Info.plist` / 偏好默认 plist / 资源清单 → 二进制 `strings` 与 Mach-O 符号 → REA MCP 的 Hopper 适配器（x86_64 slice）枚举 Objective-C 类/方法元数据，以及 `decode_interface_builder` 解码 nib 资源图谱 → 对照 Alfred 官方帮助与 Script Filter JSON 文档。没有在 macOS 上运行原应用。

## 2. 应用包结构（观察到的事实）

`Contents/Info.plist` 的关键值：

- `CFBundleIdentifier = com.runningwithcrayons.Alfred`
- `CFBundleShortVersionString = 6.0.6`，`CFBundleVersion = 3247`
- `LSMinimumSystemVersion = 12`
- `LSUIElement = true`（无 Dock 常驻图标的后台代理）
- `NSPrincipalClass = AlfredApp`
- 文档类型：`.alfredpreferences`（preferences bundle）、`.alfredworkflow`（含 3/4/5 扩展名）、`.alfredappearance`、`.alfredsnippets`、`.alfredui`
- 自定义 URL scheme：`alfred`
- 用途声明：Apple Events、Music、Calendars、Contacts、Reminders

包内有六个可执行 Mach-O（均为 x86_64 + arm64 通用二进制）：

| 组件 | 大小（解包后） | 作用推断 |
| --- | ---: | --- |
| `Contents/Frameworks/Alfred Framework.framework/.../Alfred Framework` | 12,279,328 | 主体：搜索索引、功能、工作流引擎 |
| `Contents/MacOS/Alfred` | 449,312 | 入口/代理、热键、Alfred URL 处理 |
| `Contents/Alfred UI/Alfred UI.app/.../Alfred UI` | 137,136 | Alfred UI/自定义界面运行时 |
| `Contents/Preferences/Alfred Preferences.app/.../Alfred Preferences` | 1,096,752 | 偏好设置窗口 |
| Framework `Resources/Alfred Remote Server` | 257,248 | iOS Remote 配套服务 |
| Framework `Resources/Alfred Assistant` | 136,672 | 辅助/引导 |

Framework 资源包含大量 `AlfredWorkflow*.nib`、`AlfredFeature*.nib`、`AlfredPreferences*.nib`、多版本 `systemsettings*.json`（macOS 系统设置条目，用于系统设置搜索）以及脚本辅助（Index/Reindex）。这些 nib/资源名反映了功能面，而不是 Kestrel 复用的素材。

## 3. 主搜索与功能子系统

从 Objective-C 类名与偏好默认值可以看到的功能分类：

### 默认结果（Default Results）

- 类：`AlfredFeatureDefaultSearch`、`AlfredDefaultResult`、`AlfredInternalSearch*Provider`、`AlfredFeatureFileSearch`、`AlfredFeatureWebSearch`、`AlfredFeatureWebBookmarks`、`AlfredFeatureDictionary`、`AlfredFeatureCalculator`、`AlfredFeatureClipboard`、`AlfredFeatureSnippets`、`AlfredFeatureContacts`、`AlfredFeatureSystem`、`AlfredFeatureUniversalActions`、`AlfredFeatureLargeType`、`AlfredFeaturePreviews`、`AlfredFeatureQueryHistory`、`AlfredFeatureTerminal`。
- 默认结果设置字段包括：`showDocuments`、`showFolders`、`showImages`、`showTextFiles`、`showArchives`、`showBookmarks`、`showContacts`、`showPreferences`、`showUserDefined`、`applicationCaching`、`applicationFuzzyType`、`applicationUseKeywords`、`fallbacksMode`、`fallbacks`。
- 作用：默认结果把应用、联系人、偏好设置、用户选择的文件类型与回退搜索组合在同一个无前缀查询中；不同类别由独立 provider 提供。

### 文件搜索

- 类：`AlfredFeatureFileSearch`、`AlfredFeatureFileSearchConfigNavigation`、相关 Troubleshooting/Guide 类；nib 名为 `AlfredFeatureFileSearch`。
- 默认值：`quicksearch = true`、`resultLimit = 0`、若干 ignore 类型（历史、邮件、消息、日历、联系人、书签、plist、源码等）、`touchAliases`、`touchFolders`。
- 方法名和字符串中能看到文件索引/隔离/Reindex 脚本；一个故障排查类的名字包含 MDQuery，暗示它使用 macOS 的系统文件搜索能力，但具体索引实现未在本次分析中验证，也不能直接移植到其它平台。

### 剪贴板历史

- 类：`AlfredFeatureClipboard`、`AlfredClipboardHelper`、`AlfredClipboardRenderer*`、`AlfredClipboardQL`。
- 默认值：`viewerKeyword = clipboard`、`snippetKeyword = snip`、`clearKeyword = clear`、`viewerItemCount = 15`、`limit = 0`、`persistFor = 1`、`autoPaste = true`、`ignoreConcealed = true`、`blacklist = [Keychain Access, SecurityAgent, 1Password, Wallet, Passwords]`、`snippetMatchFields = 0`、`snippetsAtTop = true`。
- 渲染器按文本/图片/文件分类，说明原实现支持富类型剪贴板记录；Kestrel 只实现文本。

### 计算器

- 类：`AlfredFeatureCalculator`、`AlfredSystemWorkflowCalculator`。
- 默认值：`enabled = true`、`advanced = true`、`inputType = 0`、`outputType = 0`、`inputIgnoreThousandsDelimiter = false`、`outputShowThousandsDelimiter = true`。
- 暗示高级运算和千位分隔符/输出格式选项；Kestrel 实现本地表达式解析和小数/千位格式，不依赖脚本或服务。

### 系统命令

- 默认值中列出的关键字：`eject`、`ejectall`、`emptytrash`、`forcequit`、`hide`、`lock`、`logout`、`quit`、`quitall`、`restart`、`screensaver`、`showtrash`、`shutdown`、`sleep`、`sleepdisplays`、`voldown`、`mute`、`volup`。
- 这是 macOS 专属能力集合；Kestrel 仅实现可跨平台安全映射的锁屏、睡眠、清空回收站，并提供重新索引/重载/退出等启动器命令。

### 网页搜索与书签

- 类：`AlfredFeatureWebSearch*`、`AlfredFeatureWebBookmarks*`、`AlfredWebBookmark*`（Safari/Chrome 适配器）。
- 默认值：`features.websearch.urls` 有五个条目、`features.webbookmarks` 与 `customSites`。Kestrel 实现通用关键字 URL 模板和用户自定义，不读取浏览器书签。

### 外观、大字体、查询历史

- 类：`AlfredTheme*`、`AlfredFeatureLargeType`、`AlfredFeatureQueryHistory`。
- `appearance.options`、`appearance.largetype`、`local.appearance`。
- `.alfredappearance` 是 JSON 文档类型（Info.plist 的 UTI 声明），说明主题是可交换数据；Kestrel 没有导入 `.alfredappearance`，而是用内置设计令牌。

## 4. 工作流模型（分析重点）

Framework 中的类名给出了完整的对象分类：

### 输入

`AlfredWorkflowInputKeyword`、`ScriptFilter`（含 `ScriptJSONParser` / `ScriptXMLParser`）、`FileFilter`、`ListFilter`、`Direct`、`CalculatorFilter`、`SnippetFilter`、`ContactFilter`、`EmailFilter`、`WebBookmarkFilter`、`RunningAppsFilter`、`1PasswordFilter`。

### 动作

`ActionScript`、`ActionOpenURL`、`ActionOpenFile`、`ActionRevealFile`、`ActionLaunchFiles`、`ActionBrowseInAlfred`、`ActionBrowseInTerminal`、`ActionTerminalCommand`、`ActionAppleScript`、`ActionSystemCommand`、`ActionSystemWebSearch`、`ActionBuffer`、`ActioniTunes`、`ActionActionInAlfred` 等。

### 输出

`OutputClipboard`、`OutputNotification`、`OutputLargeType`、`OutputWriteFile`、`OutputPlaySound`、`OutputSpeak`、`OutputDispatchKeyCombo`、`OutputCallExternalTrigger`。

### 实用工具

`UtilityArgument`、`Conditional`、`Filter`、`JoinArguments`、`SplitArgument`、`JSON`、`Delay`、`Dialog`、`Expression`、`File`、`Junction`、`Random`、`Replace`、`Transform`、`ShowAlfred`、`HideAlfred`、`Debug`、`Contact`。

### 触发器与自动化

`TriggerHotkey`、`TriggerExternal`、`TriggerRemote`、`TriggerSnippet`、`TriggerUniversalAction`、`TriggerContact`、`Fallback`；`AutomationsAutomationTask`、`AutomationsRunShortcut`。

### 编辑器、远程与 Alfred UI

画布/节点/连接/选择/缩放等 `AlfredWorkflowEditor*` 类；`AlfredRemoteManager/Action/Page` 和 `AlfredRemoteServer`；`Alfred UI.app` 与 `.alfredui` 文档类型。这些表明 Alfred 6 的编辑器/UI 是相当重的图形子系统，而不仅是脚本配置界面。

### 从样本 `.alfredworkflow` 观察到的 plist 结构

结合公开的 Alfred 工作流示例（如 [cdzombak/AlfredSwitchWindows](https://github.com/cdzombak/AlfredSwitchWindows) 的 `info.plist`）与 Alfred 官方文档：

- `objects` 是数组，每项有 `uid`、`type`、`version`、`config`；
- `connections` 以源 UID 为键，值是 `{destinationuid, modifiers, modifiersubtext, vitoclose}` 数组；
- Script Filter 的 `config` 使用 `keyword`、`title`、`subtext`、`withspace`、`argumenttype`、`type`、`script`、`scriptargtype`、`scriptfile`、`escaping`、`alfredfiltersresults`、`queuedelaymode`、`queuedelaycustom` 等键；
- Script Filter 的 `type` 0 是 bash，5 是 zsh；`scriptargtype` 0 用 `{query}` 插值，1 用 argv；`argumenttype` 2 表示无参数、1 可选、0 必需；`escaping` 位掩码为 spaces=1、backquotes=2、double-quote=4、brackets=8、semicolons=16、dollars=32、backslashes=64（例如 102 = 反引号+双引号+美元符号+反斜杠；68 = 双引号+反斜杠）。这些值被用于 Kestrel 导入器的映射。
- 运行时类 `AlfredWorkflowInputScriptJSONParser` 以及官方文档确认 Script Filter 的 JSON 输出包含 `items`、`variables` 及 item 的 `uid`、`title`、`subtitle`、`arg`、`autocomplete`、`icon`、`valid`、`match` 等字段。
- `alfred_workflow_*` 预置环境变量（bundleid/name/description/version/uid/data/cache/keyword）以及 `alfred_version`、`alfred_preferences`、`alfred_theme_*` 的命名与语义在官方帮助中列出，并被 Kestrel 兼容层采用。

## 5. 哪些观察进入了 Kestrel

| Alfred 观察到的设计 | Kestrel 的实现 | 差异/边界 |
| --- | --- | --- |
| 无前缀统一搜索汇入应用、文件、计算与回退搜索 | `src/search.rs::core_search` | 不读联系人、日历、音乐、浏览器书签或系统设置数据库。 |
| 文件类型/范围大量可配置 | `Config` 的根目录、深度、隐藏文件、数量上限；索引器跳过 vendor/build/隐藏目录 | 非 Spotlight/MDQuery；跨平台自有索引与 JSON 缓存。 |
| 剪贴板历史关键字、条数/时长、默认关闭隐私取向 | `clipboard` 模块 + 设置页；默认关闭；文本存储 | 无图片/文件列表、无密码应用黑名单检测、无自动粘贴。 |
| 计算器与单位/函数 | 自研递归下降解析器、单位表 | 无货币实时汇率、无日期/时区运算。 |
| 系统命令关键字 | lock/sleep/emptytrash 跨平台映射 | 不复制 Alfred 的 macOS 专属命令全集。 |
| 工作流是类型化节点图 + 连接 | `Workflow`（objects + connections）；动作链解释器 | 仅 Script Filter/Run Script/Open URL/Open Path/Copy/Notify；无通用 If/Else、Join/Split 等工具节点。 |
| 关键字触发 + Script Filter JSON/环境变量 | 原生 `workflow.json` + Script Filter JSON 解析 + 兼容环境变量 | 不支持 Script Filter XML 输出（会给出 JSON 解析错误）；没有 UID 知识学习/结果学习排序。 |
| 编辑器、`alfred.workflow.*` plist、导入/导出 | 只读翻译导入器 + 原生 JSON | 没有可视化编辑器；导入只覆盖已列出的对象。 |
| Hotkey/External/Remote/Snippet 触发器 | 尚未实现 | 仅关键字触发器和一个全局唤起热键。 |
| 主题 `.alfredappearance` JSON | 内置主题令牌，可切换明/暗与 accent | 不导入 Alfred 主题。 |
| Universal Actions、Large Type、Quick Look | 尚未实现 | 见 [PLATFORM.md](PLATFORM.md)。 |

## 6. 干净室边界

- 仅使用公开可观察的接口和行为：plist 键名/默认值、类名、公开 JSON 格式、官方帮助文档。类名/字段名是互操作性所必需的行为表面，不构成对实现代码的复制。
- 没有从包内提取图标、nib 内容、界面截图、本地化字符串或 Objective-C 方法体到交付物中；`strings`/Hopper 结果只用于理解结构，没有复制进仓库。
- Kestrel 的名称、标志、图标绘制、主题色和界面布局均为原创设计；README 和 About 中明确声明与 Alfred 无关联。
- 示例 `.alfredworkflow` 为仓库作者原创，仅用于展示导入器；不包含第三方工作流。

## 7. 未解决的未知项

- 原程序内部索引格式、结果打分的具体参数、剪贴板加密/数据库细节没有逆向（也不影响本实现）。
- 动态执行行为（如原程序如何合并 modifier 动作、如何在 macOS 上自动粘贴）没有在运行环境中验证；Kestrel 的对应规则是设计选择，并在文档中标明。
- 大型真实工作流（复杂变量、对话框、AppleScript、GUI 对象）的兼容性未覆盖；导入器会显式列出不支持项。

## 8. 资料来源

- 安装包 `Info.plist`、`Alfred Preferences Defaults.plist`、nib 名称、字符串与 Hopper 元数据（本地静态分析）。
- [Alfred — Productivity App for macOS](https://www.alfredapp.com/)
- [Alfred Help: Workflows](https://www.alfredapp.com/help/workflows/)
- [Script Filter JSON Format](https://www.alfredapp.com/help/workflows/inputs/script-filter/json/)
- [Prepopulated Environment Variables](https://www.alfredapp.com/help/workflows/prepopulated-environment-variables/)
- [Alfred Help: Clipboard History](https://www.alfredapp.com/help/features/clipboard/)
- [Alfred Help: Default Results](https://www.alfredapp.com/help/features/default-results/)
- 公开工作流样本：[cdzombak/AlfredSwitchWindows](https://github.com/cdzombak/AlfredSwitchWindows)（仅用于理解 plist 结构；未包含其代码/资源）

Alfred 是 Running with Crayons Ltd. 的注册商标。本文仅用于互操作性与功能对比分析。
