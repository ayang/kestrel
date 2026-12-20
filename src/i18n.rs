//! UI language selection and lightweight string translation.
//!
//! English literals act as translation keys. Unknown strings fall back to the
//! English text so untranslated dynamic messages (errors, extension names and
//! user data) still render safely.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English,
    ChineseSimplified,
}

impl Language {
    pub fn from_config(value: &str) -> Self {
        let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
        match normalized.as_str() {
            "zh" | "zh-cn" | "zh-hans" | "chinese" | "chinese-simplified" => {
                Self::ChineseSimplified
            }
            _ => Self::English,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::ChineseSimplified => "zh-CN",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::ChineseSimplified => "简体中文",
        }
    }

    pub fn all() -> [Self; 2] {
        [Self::English, Self::ChineseSimplified]
    }
}

static CURRENT_LANGUAGE: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    CURRENT_LANGUAGE.store(
        match language {
            Language::English => 0,
            Language::ChineseSimplified => 1,
        },
        Ordering::Relaxed,
    );
}

pub fn current_language() -> Language {
    match CURRENT_LANGUAGE.load(Ordering::Relaxed) {
        1 => Language::ChineseSimplified,
        _ => Language::English,
    }
}

pub fn tr(text: &str) -> &str {
    translate(current_language(), text)
}

fn translate(language: Language, text: &str) -> &str {
    if language == Language::English {
        return text;
    }
    for (english, chinese) in ZH_CN {
        if *english == text {
            return chinese;
        }
    }
    text
}

const ZH_CN: &[(&str, &str)] = &[
    // Launcher chrome and status.
    ("Search apps, files and extensions…", "搜索应用、文件和扩展…"),
    ("Open settings (Ctrl+,)", "打开设置 (Ctrl+,)"),
    ("No results", "无结果"),
    ("1 result", "1 个结果"),
    ("No matches", "没有匹配项"),
    (
        "Try another spelling, or enable web fallbacks in Settings",
        "尝试其他拼写，或在设置中启用网页搜索回退",
    ),
    ("Actions · ↑↓ select · Enter run · Esc close", "操作 · ↑↓ 选择 · Enter 运行 · Esc 关闭"),
    (
        "↑↓  ·  Enter Open  ·  Alt+Enter Reveal  ·  Ctrl+Enter Copy  ·  Ctrl+K Actions  ·  Ctrl+P Preview  ·  Esc Hide",
        "↑↓  ·  Enter 打开  ·  Alt+Enter 定位  ·  Ctrl+Enter 复制  ·  Ctrl+K 操作  ·  Ctrl+P 预览  ·  Esc 隐藏",
    ),
    (
        "↑↓  ·  Enter Open  ·  Ctrl+K Actions  ·  Esc Hide",
        "↑↓  ·  Enter 打开  ·  Ctrl+K 操作  ·  Esc 隐藏",
    ),
    (
        "↑↓  ·  Enter Open  ·  Option+Enter Reveal  ·  Cmd+Enter Copy  ·  Cmd+K Actions  ·  Cmd+P Preview  ·  Esc Hide",
        "↑↓  ·  Enter 打开  ·  Option+Enter 定位  ·  Cmd+Enter 复制  ·  Cmd+K 操作  ·  Cmd+P 预览  ·  Esc 隐藏",
    ),
    (
        "↑↓  ·  Enter Open  ·  Cmd+K Actions  ·  Esc Hide",
        "↑↓  ·  Enter 打开  ·  Cmd+K 操作  ·  Esc 隐藏",
    ),
    ("Extension running", "扩展运行中"),
    ("File index off", "文件索引已关闭"),
    ("File index not built", "文件索引尚未建立"),
    (" · limit reached", " · 已达条目上限"),
    ("Done", "完成"),
    ("Settings", "设置"),
    ("Local-first · no telemetry", "本地优先 · 无遥测"),
    ("Changes are saved automatically.", "更改会自动保存。"),
    ("Hotkey recording cancelled", "已取消快捷键录制"),
    ("PREVIEW", "预览"),
    ("(empty file)", "（空文件）"),
    ("… preview truncated", "… 预览已截断"),
    ("Could not decode this image", "无法解码此图片"),
    ("(empty folder)", "（空文件夹）"),
    (
        "No text preview is available for this file type.",
        "此文件类型没有可用的文本预览。",
    ),
    // Settings tabs and descriptions.
    ("General", "通用"),
    ("Appearance", "外观"),
    ("Files", "文件"),
    ("Clipboard", "剪贴板"),
    ("Extensions", "扩展"),
    ("About", "关于"),
    (
        "Hotkey, search behaviour and the health of your local indexes.",
        "全局快捷键、搜索行为和本地索引状态。",
    ),
    (
        "Theme, accent colour and panel transparency. The preview updates as you edit.",
        "主题、强调色和面板透明度。预览会随设置实时更新。",
    ),
    (
        "Choose where Kestrel looks for files and how much it indexes.",
        "选择 Kestrel 搜索文件的位置以及索引范围。",
    ),
    (
        "Privacy-first clipboard history and searchable text snippets.",
        "隐私优先的剪贴板历史与可搜索的文本片段。",
    ),
    (
        "Add AI shortcuts, local agent launchers and scriptable capabilities. Presets install with one click; custom extensions use extension.json and optional JavaScript.",
        "添加 AI 快捷入口、本地 Agent 启动器和可脚本化能力。预设可一键安装；自定义扩展使用 extension.json 和可选的 JavaScript。",
    ),
    (
        "Version, shortcuts and how Kestrel relates to the tools that inspired it.",
        "版本、快捷键以及 Kestrel 与启发它的工具之间的关系。",
    ),
    // General settings.
    ("Language", "语言"),
    (
        "Interface language. Most UI text updates immediately in Settings.",
        "界面语言；设置页中的大部分文案会立即更新。",
    ),
    ("Global hotkey", "全局快捷键"),
    (
        "Summon Kestrel from any application. Works on Windows, macOS and X11 desktops.",
        "在任意应用中唤起 Kestrel。支持 Windows、macOS 和 X11 桌面。",
    ),
    ("Apply", "应用"),
    ("Reset to default", "恢复默认"),
    ("Recording…", "录制中…"),
    ("Record shortcut", "录制快捷键"),
    (
        "Press the new key combination now (for example Ctrl+Shift+K). Press Esc to cancel.",
        "现在按下新的组合键（例如 Ctrl+Shift+K）。按 Esc 取消。",
    ),
    ("Startup", "启动"),
    ("Launch at login", "登录时启动"),
    (
        "Start Kestrel automatically when you sign in. Uses the Windows Run key, a freedesktop autostart entry or a macOS LaunchAgent.",
        "登录时自动启动 Kestrel。使用 Windows 启动项、freedesktop 自启动条目或 macOS LaunchAgent。",
    ),
    ("Kestrel will start when you sign in", "Kestrel 将在登录时启动"),
    ("Kestrel will no longer start automatically", "Kestrel 将不再自动启动"),
    ("Command line", "命令行"),
    (
        "Type `>` in the launcher to open a terminal, or `> command` to run a command there. Terminal and shell can be left empty to auto-detect.",
        "在启动器中输入 `>` 打开终端，或输入 `> command` 在其中运行命令。终端和 Shell 可以留空以自动检测。",
    ),
    ("Terminal", "终端"),
    ("Auto-detect ($TERMINAL, gnome-terminal…)", "自动检测（$TERMINAL、gnome-terminal…）"),
    ("Shell", "Shell"),
    ("Auto-detect ($SHELL, fallback sh)", "自动检测（$SHELL，回退到 sh）"),
    (
        "Shell priority: this setting → $SHELL → /bin/sh (Unix); configured shell → COMSPEC/cmd.exe (Windows).",
        "Shell 优先级：此设置 → $SHELL → /bin/sh（Unix）；配置的 shell → COMSPEC/cmd.exe（Windows）。",
    ),
    ("Aliases & favorites", "别名与收藏"),
    (
        "Aliases appear when you type their keyword (for example `docs` or `gh q {query}`); `{query}` is replaced with the text after the keyword. Pin any result to favorites with Ctrl+K in the launcher.",
        "输入别名关键词即可显示对应条目（例如 `docs` 或 `gh q {query}`）；`{query}` 会替换为关键词后的文本。可在启动器中按 Ctrl+K 将任意结果固定到收藏。",
    ),
    ("Name", "名称"),
    ("keyword", "关键词"),
    ("Remove", "删除"),
    ("Add alias", "添加别名"),
    ("Favorites", "收藏"),
    ("Window", "窗口"),
    ("Hide when switching apps", "切换应用时隐藏"),
    (
        "Automatically hide the launcher when another application gets focus.",
        "当其他应用获得焦点时自动隐藏启动器。",
    ),
    ("Hide window to tray", "隐藏到托盘"),
    (
        "Give Kestrel no taskbar button; when idle only the tray icon remains, and the tray icon, global hotkey or `kestrel --show` brings the window back. Restart Kestrel to apply.",
        "不在任务栏显示 Kestrel 按钮；空闲时仅保留托盘图标，可通过托盘图标、全局快捷键或 `kestrel --show` 重新显示窗口。重启 Kestrel 后生效。",
    ),
    (
        "The system tray icon is unavailable in this session, so the window stays in the taskbar instead.",
        "当前会话无法使用系统托盘图标，因此窗口会保留在任务栏中。",
    ),
    ("Search results", "搜索结果"),
    ("Web fallbacks", "网页搜索回退"),
    (
        "Offer web searches when nothing local matches.",
        "本地没有匹配结果时提供网页搜索。",
    ),
    ("Usage ranking", "使用频率排序"),
    (
        "Learn from usage and rank frequently used results higher.",
        "根据使用习惯，将经常使用的结果排在前面。",
    ),
    ("Disable input method in search", "在搜索框中禁用输入法"),
    (
        "Send keystrokes directly to the search box without activating the system IME; pinyin matching still finds Chinese apps and files. Restart Kestrel to apply.",
        "将按键直接发送到搜索框而不激活系统输入法；拼音匹配仍可查找中文应用和文件。重启 Kestrel 后生效。",
    ),
    ("Maximum results", "最大结果数"),
    ("Scanning…", "扫描中…"),
    ("Status", "状态"),
    ("Applications", "应用程序"),
    ("Commands", "命令"),
    ("Files indexed", "已索引文件"),
    ("File index disabled", "文件索引已禁用"),
    ("File index is rebuilding in the background", "文件索引正在后台重建"),
    ("File index has not been built yet", "文件索引尚未建立"),
    ("Refresh applications", "刷新应用程序"),
    ("Reload extensions", "重新加载扩展"),
    ("Scanning applications…", "正在扫描应用程序…"),
    // Appearance.
    ("Theme", "主题"),
    ("Dark", "深色"),
    ("Light", "浅色"),
    ("Accent colour", "强调色"),
    ("Panel opacity", "面板不透明度"),
    (
        "Transparency requires a compositing window manager. The launcher stays readable at every setting.",
        "透明效果需要合成窗口管理器；所有透明度设置下启动器都保持可读。",
    ),
    ("Preview", "预览"),
    ("Fast, local and keyboard-first", "快速、本地优先、键盘优先"),
    (
        "Typography uses your system UI font with a CJK fallback for Chinese, Japanese and Korean names.",
        "字体使用系统 UI 字体，并为中文、日文和韩文名称提供 CJK 回退字体。",
    ),
    // Files.
    ("File search", "文件搜索"),
    ("Background file index", "后台文件索引"),
    ("Search files and folders by name from the launcher.", "在启动器中按名称搜索文件和文件夹。"),
    ("Include hidden files", "包含隐藏文件"),
    ("Also index dotfiles and hidden folders.", "同时索引以点开头的文件和隐藏文件夹。"),
    ("Maximum indexed entries", "最大索引条目数"),
    ("Maximum folder depth", "最大文件夹深度"),
    (
        "Symbolic links and common build/vendor folders (node_modules, target, .git, Library, AppData) are skipped to keep indexing fast.",
        "为提高索引速度，会跳过符号链接和常见构建/依赖目录（node_modules、target、.git、Library、AppData）。",
    ),
    ("Portable apps & AppImage", "便携应用与 AppImage"),
    (
        "Extra folders scanned for `.AppImage` files, executable programs, `.desktop` entries (Linux), `.app` bundles (macOS) or `.exe`/`.lnk`/`.url` (Windows). Defaults such as ~/Applications and ~/Apps are also scanned. One folder per line; ~ is expanded automatically.",
        "额外扫描的文件夹，用于查找 `.AppImage`、可执行程序、`.desktop`（Linux）、`.app`（macOS）或 `.exe`/`.lnk`/`.url`（Windows）。默认也会扫描 ~/Applications、~/Apps 等目录。每行一个文件夹，`~` 会自动展开。",
    ),
    ("Apply & refresh apps", "应用并刷新应用列表"),
    ("Search roots", "搜索根目录"),
    (
        "One folder per line. Leave empty to use your home folder. ~ is expanded automatically.",
        "每行一个文件夹。留空则使用主目录。`~` 会自动展开。",
    ),
    ("Apply & reindex", "应用并重建索引"),
    ("File index rebuild started in the background", "文件索引已在后台开始重建"),
    (
        "The file index is disabled. Enable it and apply to rebuild.",
        "文件索引已禁用。请先启用再应用以重建索引。",
    ),
    ("No index yet", "尚无索引"),
    ("Index status", "索引状态"),
    ("Rebuild now", "立即重建"),
    ("File index rebuild started", "已开始重建文件索引"),
    // Clipboard.
    ("Clipboard history", "剪贴板历史"),
    ("Record copied text", "记录复制的文本"),
    (
        "Save text copies while Kestrel is running for quick recall.",
        "在 Kestrel 运行期间保存复制的文本以便快速查找。",
    ),
    ("Maximum clips", "最大记录数"),
    ("Keep clips for days", "保留天数"),
    ("0 keeps clips forever.", "0 表示永久保留。"),
    ("Auto-paste after copy", "复制后自动粘贴"),
    (
        "After Enter copies a result or clipboard item, send the platform paste shortcut to the previously focused app. macOS may request Accessibility permission; on Linux this uses X11 XTest in X11 sessions and never opens a desktop remote-control session.",
        "按 Enter 复制结果或剪贴板条目后，向先前聚焦的应用发送系统粘贴快捷键。macOS 可能需要辅助功能权限；Linux 在 X11 会话中使用 X11 XTest，不会打开桌面远程控制会话。",
    ),
    (
        "Auto-paste is unavailable on Wayland and Kestrel does not open a desktop remote-control session. Copying puts the item on the clipboard; press Ctrl+V in the target app.",
        "Wayland 下不提供自动粘贴，Kestrel 也不会打开桌面远程控制会话；复制后请在目标应用中按 Ctrl+V。",
    ),
    (
        "Clipboard recording is opt-in and off by default. Data stays on this device in clipboard.json; images are cached as PNG in clip-images/ and file lists are stored as paths.",
        "剪贴板记录默认关闭，需要主动开启。数据仅保存在本机的 clipboard.json；图片以 PNG 缓存在 clip-images/，文件列表保存为路径。",
    ),
    ("Clear clipboard history", "清空剪贴板历史"),
    ("Clipboard history cleared", "剪贴板历史已清空"),
    // Snippets and extensions.
    ("Snippets", "文本片段"),
    (
        "Search snippets with your snippet keyword and press Enter to copy. Global auto-expansion is not implemented yet.",
        "使用片段关键词搜索片段并按 Enter 复制。尚未实现全局自动展开。",
    ),
    ("Keyword", "关键词"),
    ("Content to copy", "要复制的内容"),
    ("Add snippet", "添加片段"),
    ("New snippet", "新片段"),
    ("Presets", "预设"),
    (
        "One-click AI website shortcuts and local agent launchers. Installed presets become regular extensions that can be removed or edited.",
        "一键添加 AI 网站快捷入口和本地 Agent 启动器。安装后的预设会变成普通扩展，可删除或编辑。",
    ),
    ("Create with AI", "用 AI 创建"),
    (
        "Copy the format prompt into any AI chat, then paste the returned extension.json here. Kestrel validates the manifest locally and installs it disabled so you can review permissions before enabling it.",
        "将格式提示词复制到任意 AI 对话中，再把生成的 extension.json 粘贴到这里。Kestrel 会在本地校验清单，并默认以禁用状态安装，方便你检查权限后再启用。",
    ),
    ("Copy AI prompt", "复制 AI 提示词"),
    ("Clear", "清空"),
    ("Paste extension.json here", "在此粘贴 extension.json"),
    ("Validate & install", "校验并安装"),
    ("Loader messages", "加载器消息"),
    ("No extensions installed yet", "尚未安装扩展"),
    ("Open folder", "打开文件夹"),
    ("Confirm removal", "确认删除"),
    ("Cancel", "取消"),
    ("Enabled", "已启用"),
    ("Activity log", "活动日志"),
    (
        "Recent extension actions, script output and errors. Long lines are truncated.",
        "最近的扩展动作、脚本输出和错误信息。过长内容会被截断。",
    ),
    ("No extension activity yet.", "暂无扩展活动。"),
    ("Clear log", "清空日志"),
    ("Open extensions folder", "打开扩展目录"),
    // About.
    (
        "A fast, local-first launcher for Linux, Windows and macOS. Search applications and files, calculate inline, keep clipboard history, and extend everything with extensions.",
        "面向 Linux、Windows 和 macOS 的快速本地优先启动器。搜索应用和文件、内联计算、保留剪贴板历史，并可通过扩展增强功能。",
    ),
    (
        "Built with Rust, egui/eframe (OpenGL), global-hotkey, arboard, and an embedded JavaScript extension runtime. No telemetry, no account, no network calls except the web searches you explicitly trigger.",
        "使用 Rust、egui/eframe（OpenGL）、global-hotkey、arboard 和内嵌 JavaScript 扩展运行时构建。无遥测、无账号，除你主动触发的网页搜索外不会发起网络请求。",
    ),
    ("Shortcuts", "快捷键"),
    ("Toggle the launcher (show, raise, or hide)", "切换启动器（显示、置前或隐藏）"),
    ("Open the selected result", "打开选中的结果"),
    ("Reveal the selected file", "在文件管理器中定位选中的文件"),
    ("Copy the selected result", "复制选中的结果"),
    ("Open clipboard history", "打开剪贴板历史"),
    ("Accept inline completion (press again to cycle)", "接受行内补全（再次按下切换下一个）"),
    ("Open settings", "打开设置"),
    ("Minimize the launcher and keep its taskbar icon", "最小化启动器并保留任务栏图标"),
    (
        "Type `>` to open a terminal (or `> command` to run a command there), `open`/`find` or `f` for files, `fm` for media files, `a` for applications, `settings`, or any extension command keyword. Default aliases such as `g`, `ds` and `docs` open searches, AI sites or folders; edit them on the Aliases page.",
        "输入 `>` 打开终端（或 `> command` 在其中运行命令），输入 `open`/`find` 或 `f` 搜索文件，输入 `fm` 搜索媒体文件，输入 `a` 搜索应用，输入 `settings` 或任意扩展命令关键词。默认别名 `g`、`ds`、`docs` 等可打开搜索、AI 站点或文件夹，可在“别名”页面编辑。",
    ),
    ("Independence and attribution", "独立性与归属"),
    (
        "Kestrel is an independent, clean-room implementation. It is not affiliated with, endorsed by, or derived from the source code or visual assets of other launcher applications. Installed extensions remain the work of their respective authors.",
        "Kestrel 是独立、净室实现的启动器，与其它启动器应用无关联、未获其背书，也未使用其源代码或视觉素材。已安装扩展的版权归各自作者所有。",
    ),
    // Model labels and built-in results.
    ("Application", "应用"),
    ("File", "文件"),
    ("Folder", "文件夹"),
    ("Calculator", "计算器"),
    ("Web Search", "网页搜索"),
    ("History", "历史"),
    ("Info", "信息"),
    ("Error", "错误"),
    ("Lock Screen", "锁定屏幕"),
    ("Sleep", "睡眠"),
    ("Empty Trash", "清空回收站"),
    ("Lock this session", "锁定当前会话"),
    ("Put the computer to sleep", "让电脑进入睡眠"),
    ("Permanently delete items in the trash", "永久删除回收站中的项目"),
    // Search result sections and messages.
    ("Searching files…", "正在搜索文件…"),
    (
        "Results appear as soon as the background search finishes",
        "后台搜索完成后会立即显示结果",
    ),
    ("Open terminal", "打开终端"),
    ("Press Enter to open a terminal", "按 Enter 打开终端"),
    ("Run in terminal: {}", "在终端中运行：{}"),
    (
        "Press Enter to open a terminal and run this command",
        "按 Enter 打开终端并运行此命令",
    ),
    ("Open Kestrel settings", "打开 Kestrel 设置"),
    ("Reload extensions and applications", "重新加载扩展和应用程序"),
    (
        "Re-read extensions, the application index, and configuration",
        "重新读取扩展、应用程序索引和配置",
    ),
    ("Rebuild the file index", "重建文件索引"),
    ("Rescan your configured file search roots", "重新扫描配置的文件搜索根目录"),
    ("Quit Kestrel", "退出 Kestrel"),
    ("Stop the launcher and its background helpers", "停止启动器及后台辅助进程"),
    ("Search {}", "搜索 {}"),
    ("Type a query after “{} ”", "在 “{} ” 后输入查询内容"),
    ("No applications indexed yet", "尚未索引任何应用程序"),
    (
        "Use Settings › General to refresh, or check that desktop entries are installed",
        "可在 设置 › 通用 中刷新，或检查是否已安装桌面条目",
    ),
    ("Kestrel Settings", "Kestrel 设置"),
    ("Hotkey, appearance, files, clipboard and plugins", "快捷键、外观、文件、剪贴板和插件"),
    ("Favorites & Applications", "收藏与应用程序"),
    ("Quick Launch", "快速启动"),
    ("Pinned favorite", "已固定的收藏"),
    ("Web Searches", "网页搜索"),
    ("Applications & Files", "应用程序与文件"),
    ("Find a file or folder", "查找文件或文件夹"),
    ("Open a file or folder", "打开文件或文件夹"),
    ("Type a name after the keyword", "在关键词后输入名称"),
    ("File indexing is disabled", "文件索引已禁用"),
    ("Enable it in Settings › Files to search files by name", "请先在 设置 › 文件 中启用以按名称搜索文件"),
    ("Still indexing files…", "仍在索引文件…"),
    (
        "Results will appear here as soon as the background scan finishes",
        "后台扫描完成后结果会显示在这里",
    ),
    ("Clipboard history is off", "剪贴板历史已关闭"),
    ("Enable it in Settings › Clipboard to start recording copies", "请在 设置 › 剪贴板 中启用以记录复制内容"),
    ("No clipboard history yet", "暂无剪贴板历史"),
    ("No matching clips", "没有匹配的剪贴板记录"),
    ("Copy some text, an image or files, then search again", "复制一些文本、图片或文件后重新搜索"),
    ("Clipboard History", "剪贴板历史"),
    ("No snippets configured", "尚未配置文本片段"),
    ("No matching snippets", "没有匹配的片段"),
    ("Add snippets in Settings › Clipboard, then search again", "请在 设置 › 剪贴板 中添加片段后重新搜索"),
    ("No matching commands", "没有匹配的命令"),
    ("Type an argument for {}", "为 {} 输入参数"),
    ("{} takes no arguments", "{} 不接受参数"),
    ("Clear the text after `{keyword}`", "请清空 `{keyword}` 后的文本"),
    // Tray.
    ("Show / Hide Kestrel", "显示 / 隐藏 Kestrel"),
    ("Settings…", "设置…"),
    ("Kestrel launcher", "Kestrel 启动器"),
    // Completion and calculator errors.
    ("Invalid expression", "表达式无效"),
    ("Cannot evaluate this expression", "无法计算此表达式"),
    // Action palette and alias kinds.
    ("Open", "打开"),
    ("Open with…", "打开方式…"),
    ("Reveal in file manager", "在文件管理器中定位"),
    ("Copy", "复制"),
    ("Copy file name", "复制文件名"),
    ("Copy parent folder path", "复制上级文件夹路径"),
    ("Remove from favorites", "取消收藏"),
    ("Pin to favorites", "固定到收藏"),
    ("Toggle preview", "切换预览"),
    ("Path", "路径"),
    ("URL", "网址"),
    ("Copy text", "复制文本"),
    ("Launch", "启动"),
    ("Example syntax: Ctrl+Space · Alt+Space · Super+K · Ctrl+Shift+P (currently {})", "示例格式：Ctrl+Space · Alt+Space · Super+K · Ctrl+Shift+P（当前 {}）"),
    (
        "Target: path, URL, app name, text, command or extension:command",
        "目标：路径、URL、应用名称、文本、命令或 extension:command",
    ),
    // Launcher counters, status and preview placeholders.
    ("Search", "搜索"),
    ("{} results", "{} 个结果"),
    ("{} files indexed{}", "{} 个文件已索引{}"),
    ("Indexing files · {}", "正在索引文件 · {}"),
    ("File index ready · {} entries", "文件索引就绪 · {} 个条目"),
    ("Indexing… {} entries discovered so far", "正在索引… 已发现 {} 个条目"),
    ("Indexer error: {error}", "索引器错误：{error}"),
    (" (entry limit reached)", "（已达条目上限）"),
    ("{} entries indexed{}", "已索引 {} 个条目{}"),
    (
        "{} clips stored · enter `{}` or press {} in the launcher",
        "已存储 {} 条记录 · 可在启动器中输入 `{}` 或按 {}",
    ),
    (
        "Select a file, folder, image or clipboard item to preview it here.",
        "选择文件、文件夹、图片或剪贴板条目即可在此预览。",
    ),
    ("Version", "版本"),
    (
        "Toggle the launcher (show, raise, or hide; configurable)",
        "切换启动器（显示、置前或隐藏；可配置）",
    ),
    (
        "Minimize the launcher and keep its Dock icon",
        "最小化启动器并保留 Dock 图标",
    ),
    // Toasts and dynamic settings messages.
    (
        "The extension finished without producing an action",
        "扩展执行完毕但没有产生动作",
    ),
    ("An extension action is already running", "已有扩展动作正在运行"),
    ("The extension is no longer installed", "该扩展已不再安装"),
    ("The extension is disabled", "该扩展已禁用"),
    ("The extension command no longer exists", "该扩展命令已不存在"),
    ("Running {}…", "正在运行 {}…"),
    (
        "Could not start the extension worker: {error}",
        "无法启动扩展工作线程：{error}",
    ),
    (
        "Clipboard is unavailable on this desktop session",
        "当前桌面会话无法使用剪贴板",
    ),
    ("Rebuilding the file index…", "正在重建文件索引…"),
    (
        "Reloaded configuration and extensions; refreshing apps…",
        "已重新加载配置和扩展；正在刷新应用…",
    ),
    ("This result has nothing to copy", "此结果没有可复制的内容"),
    ("Copied to clipboard", "已复制到剪贴板"),
    ("This result has no file location", "此结果没有文件位置"),
    ("Copied file name", "已复制文件名"),
    ("Copied folder path", "已复制文件夹路径"),
    ("Removed from favorites", "已从收藏中移除"),
    ("This result cannot be pinned", "无法固定此结果"),
    ("Pinned to favorites", "已固定到收藏"),
    ("This result has no preview", "此结果没有可用的预览"),
    ("Hotkey recording cancelled", "已取消快捷键录制"),
    ("Tab", "Tab"),
    ("Tab {}", "Tab {}"),
    ("Tab {}/{}", "Tab {}/{}"),
    ("Tab 1/{}", "Tab 1/{}"),
    ("Unknown preset `{}`", "未知预设 `{}`"),
    ("Installed preset “{}”", "已安装预设“{}”"),
    (
        "Installed “{name}” (disabled). Review the permissions and enable it when ready.",
        "已安装“{name}”（已禁用）。请检查权限后再启用。",
    ),
    (
        "Paste an extension.json document first",
        "请先粘贴 extension.json 内容",
    ),
    ("Invalid extension.json: {error}", "extension.json 无效：{error}"),
    (
        "Copied the extension format prompt. Paste it into any AI chat, then paste the returned extension.json below.",
        "已复制扩展格式提示词。请粘贴到任意 AI 对话中，再把生成的 extension.json 粘贴到下方。",
    ),
    ("Add {}", "添加 {}"),
    (
        "{} was not detected among installed applications",
        "未在已安装应用中找到 {}",
    ),
    ("{} is already installed", "{} 已安装"),
    ("…and {} more", "…以及另外 {} 条"),
    (
        "Add a preset above, or paste an extension.json generated by AI. Extensions live in {}",
        "请在上方添加预设，或粘贴 AI 生成的 extension.json。扩展目录位于 {}",
    ),
    ("no keyword", "无关键词"),
    ("JavaScript: {}", "JavaScript：{}"),
    ("no actions", "无动作"),
    ("none", "无"),
    ("Permissions: {}", "权限：{}"),
    ("note: {}", "提示：{}"),
    ("enabled", "已启用"),
    ("disabled", "已禁用"),
    ("Extension {id} {}", "扩展 {id} {}"),
    ("Removed extension {}", "已移除扩展 {}"),
    ("Reloaded {} extensions", "已重新加载 {} 个扩展"),
    // Search result details.
    ("Clipboard · Image", "剪贴板 · 图片"),
    ("Clipboard · {} file · {age}", "剪贴板 · {} 个文件 · {age}"),
    ("Clipboard · {} files · {age}", "剪贴板 · {} 个文件 · {age}"),
    ("Image {}", "图片 {}"),
    ("Snippet · {}", "片段 · {}"),
    ("Snippet · {} · {}", "片段 · {} · {}"),
    ("Alias", "别名"),
    ("Alias · {}", "别名 · {}"),
    ("Extension", "扩展"),
    ("press Enter", "按 Enter"),
    ("Type an argument for", "输入参数："),
    ("Clear the text after `{}`", "请清空 `{}` 后的文本"),
    ("Clear the text after `{keyword}`", "请清空 `{keyword}` 后的文本"),
    ("Image", "图片"),
    ("Could not start the application scan: {error}", "无法启动应用扫描：{error}"),
    ("Scanned {} applications", "已扫描 {} 个应用程序"),
    ("Refreshed applications · {} installed", "已刷新应用程序 · 已安装 {} 个"),
    ("Wayland shortcut active: {trigger}", "Wayland 快捷键已激活：{trigger}"),
    (
        "Requesting {} from the desktop's GlobalShortcuts portal — confirm it in the system dialog",
        "正在向桌面的 GlobalShortcuts portal 请求 {} — 请在系统对话框中确认",
    ),
    ("Global hotkey set to {}", "全局快捷键已设置为 {}"),
    (
        "Restart Kestrel to apply the input method setting",
        "重启 Kestrel 后输入法设置生效",
    ),
    ("New alias", "新别名"),
    ("Search {} for “{}”", "在 {} 中搜索“{}”"),
    ("Snippet", "片段"),
    ("Command", "命令"),
    ("Aliases", "别名"),
    (
        "Reusable keyword shortcuts for searches, AI sites, folders, apps and commands. Default aliases like g, ds and docs can be edited, removed or extended.",
        "可复用的关键词快捷方式，用于搜索、AI 网站、文件夹、应用和命令。默认的 g、ds、docs 等别名都可以编辑、删除或扩展。",
    ),
    ("Keyword aliases", "关键词别名"),
    (
        "Type a keyword and optional arguments in the launcher (for example `g rust`, `docs` or `gh repo {query}`). Aliases can open URLs (with `{query}` percent-encoded), open paths or apps, copy text, run a shell command or launcher, or invoke an extension command.",
        "在启动器中输入关键词及可选参数（例如 `g rust`、`docs` 或 `gh repo {query}`）。别名可以打开 URL（`{query}` 会进行 URL 编码）、打开路径或应用、复制文本、运行 shell 命令或启动程序，或调用扩展命令。",
    ),
    ("Examples", "示例"),
    ("Example", "示例"),
    ("Name is required", "名称为必填项"),
    ("Keyword is required", "关键词为必填项"),
    ("This keyword is reserved by a built-in prefix", "该关键词已被内置前缀占用"),
    (
        "Duplicate keyword: only the first matching alias is used",
        "关键词重复：只会使用第一个匹配的别名",
    ),
    ("Target is required", "目标为必填项"),
    ("URL aliases must start with http:// or https://", "URL 别名必须以 http:// 或 https:// 开头"),
    ("Folder or file path (~/Documents)", "文件夹或文件路径（如 ~/Documents）"),
    ("Application name", "应用名称"),
    ("Text to copy (supports {query})", "要复制的文本（支持 {query}）"),
    ("Shell command (supports {query})", "Shell 命令（支持 {query}）"),
    ("Program and arguments (supports {query})", "程序及参数（支持 {query}）"),
    ("extension-id:command-id", "extension-id:command-id"),
    (
        "Pin any result from the launcher's action menu. Favorites appear first when the query is empty.",
        "可通过启动器的动作菜单固定任意结果。查询为空时收藏会排在最前。",
    ),
    ("No favorites yet", "暂无收藏"),
    ("Open the actions menu", "打开动作菜单"),
    ("Toggle the quick preview", "切换快速预览"),
    (
        "{} clips stored · enter `{}` in the launcher",
        "已存储 {} 条记录 · 可在启动器中输入 `{}`",
    ),
    (
        "Web searches such as Google are ordinary URL aliases. Edit or add them on the Aliases page.",
        "Google 等网页搜索只是普通的 URL 别名，可在“别名”页面编辑或添加。",
    ),
    (
        "Press the new key combination now (for example Cmd+Shift+K). Press Esc to cancel.",
        "现在按下新的组合键（例如 Cmd+Shift+K）。按 Esc 取消。",
    ),
    (
        "Example syntax: Cmd+Space · Option+Space · Cmd+Shift+P (currently {})",
        "示例格式：Cmd+Space · Option+Space · Cmd+Shift+P（当前 {}）",
    ),
    ("Media", "媒体"),
    ("Searching media files…", "正在搜索媒体文件…"),
    ("Open a media file", "打开媒体文件"),
    ("No matching applications", "没有匹配的应用程序"),
    (
        "Try another app name, alias or pinyin",
        "尝试其他应用名、别名或拼音",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_parses_common_chinese_aliases() {
        assert_eq!(Language::from_config("en"), Language::English);
        assert_eq!(Language::from_config("zh-CN"), Language::ChineseSimplified);
        assert_eq!(Language::from_config("zh_CN"), Language::ChineseSimplified);
        assert_eq!(Language::from_config("unknown"), Language::English);
    }

    #[test]
    fn translate_uses_table_and_falls_back_to_english() {
        assert_eq!(translate(Language::English, "Settings"), "Settings");
        assert_eq!(translate(Language::ChineseSimplified, "Settings"), "设置");
        assert_eq!(
            translate(Language::ChineseSimplified, "Untranslated value"),
            "Untranslated value"
        );
    }
}
