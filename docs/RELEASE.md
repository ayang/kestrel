# 打包与发布

本文说明如何为各平台创建 Kestrel 发行包，以及如何把发行包发布到 GitHub Release 和百度网盘。

## 前置条件

- 先构建对应平台的 release 二进制：

```bash
cargo build --release --locked
```

- 打包脚本只负责把已构建的 `target/release/kestrel`（Windows 为 `kestrel.exe`）整理成发行包，不会修改源码或执行网络请求。
- 版本号默认从 `Cargo.toml` 的 `version` 读取，也可以用 `--version` 覆盖。
- 图标由 `examples/export_icon.rs` 调用内置 `kestrel::icons::app_icon_sized()` 生成，保证安装包图标与程序运行时图标一致。

## 各平台打包

产物统一写入 `dist/`（可用 `--out-dir` 或 `DIST_DIR` 修改）。

### Linux

```bash
bash scripts/package-linux.sh
```

生成：

- `kestrel-<version>-linux-<arch>.tar.gz`：包含 `kestrel`、`.desktop` 文件、256px PNG 图标、`LICENSE`、`README.md` 和用户级 `install.sh`（默认安装到 `~/.local`，可用 `PREFIX=...` 修改）。
- `kestrel_<version>_<arch>.deb`：当系统有 `dpkg-deb` 时生成，安装到 `/usr/bin`、`/usr/share/applications`、`/usr/share/icons/hicolor` 和 `/usr/share/doc/kestrel`。

### Windows

在 Windows PowerShell 中运行：

```powershell
./scripts/package-windows.ps1
```

生成 `kestrel-<version>-windows-<arch>.zip`，包含 `kestrel.exe`、`LICENSE`、`README.md` 和 `install.ps1`。`install.ps1` 会把程序复制到 `%LOCALAPPDATA%\Programs\Kestrel` 并在开始菜单创建快捷方式。

### macOS

在 macOS 上运行：

```bash
bash scripts/package-macos.sh
```

生成：

- `kestrel-<version>-macos-<arch>.tar.gz`：包含 `Kestrel.app`、`LICENSE`、`README.md`。
- `kestrel-<version>-macos-<arch>.dmg`：当系统有 `hdiutil` 时生成，内含 `Kestrel.app` 与 `Applications` 链接。

说明：macOS 应用包使用 `dev.kestrel.Kestrel` bundle id，会尝试生成 `kestrel.icns` 并做 ad-hoc 签名；没有 Developer ID 签名或 notarization。macOS 代码路径尚未在真机上验证，打包成功不等于 macOS 上已验证可用。

## 生成新版本

`scripts/new-release.sh` 用于一次性完成版本号升级、检查、提交和打标签，并可选推送到 GitHub，推送标签后由 `.github/workflows/release.yml` 自动构建各平台安装包并创建 GitHub Release：

```bash
# 查看将要发生什么（不修改文件）
bash scripts/new-release.sh --dry-run patch

# 升级补丁/次版本/主版本，或指定明确版本
bash scripts/new-release.sh patch
bash scripts/new-release.sh 0.2.0

# 检查通过后提交并打 v<version> 标签；加 --push 直接推送以触发 GitHub Release
bash scripts/new-release.sh patch --push
```

脚本会：

1. 检查 Git 工作区必须干净、当前不在 detached HEAD、存在 `origin` 远程，并校验新版本大于 `Cargo.toml` 当前版本、对应标签尚未存在（`--push` 时还会检查远程标签）；
2. 同步更新 `Cargo.toml` 与 `Cargo.lock` 中的 `kestrel` 版本号；
3. 依次运行 `cargo fmt --all -- --check`、`cargo clippy --all-targets --locked -- -D warnings`、`cargo test --locked`（测试使用临时 `KESTREL_*` 目录隔离）；任一步失败会自动恢复 `Cargo.toml`/`Cargo.lock` 并退出；
4. 提交 `release: v<version>` 并创建带注释的标签 `v<version>`；
5. 使用 `--push` 时推送当前分支和标签；标签推送会触发 GitHub Actions 的 `Release` 工作流，自动生成各平台安装包、`SHA256SUMS` 与 GitHub Release。

可用参数：`--dry-run`（只校验并打印计划）、`--skip-checks`（跳过检查步骤）、`--push`（推送分支与标签）、`-h`/`--help`。不带 `--push` 时脚本只做本地修改、提交和打标签，不会访问远程仓库，并打印后续推送命令。

## 发布到 GitHub Release

### 方式一：推送版本标签触发自动发布

`.github/workflows/release.yml` 会在推送 `v*` 标签时运行：

1. 在 `ubuntu-latest`、`macos-latest`、`windows-latest` 上分别构建并运行对应打包脚本；
2. 收集所有发行包，生成 `SHA256SUMS`；
3. 创建或更新对应的 GitHub Release 并上传所有发行包与校验和。

```bash
git tag v0.1.0
git push origin v0.1.0
```

也可以在 GitHub Actions 页面手动触发 `Release` workflow，填入已存在的标签。

### 方式二：本地打包后发布

各平台产物都放入 `dist/` 后（例如从 CI artifact 下载后汇总），使用 GitHub CLI 发布：

```bash
gh auth login
bash scripts/publish-release.sh v0.1.0
```

脚本会匹配 `dist/kestrel-*.tar.gz`、`kestrel-*.zip`、`kestrel-*.dmg`、`kestrel_*.deb`，生成 `SHA256SUMS`，并在 Release 已存在时用 `--clobber` 上传。发布前请确认标签与 `Cargo.toml` 版本一致。

## 同步到百度网盘

`scripts/upload-release-baidu.sh` 会从 GitHub 拉取最新 Release（`/releases/latest`）的全部资产，校验 `SHA256SUMS`（文件存在时），再用 [BaiduPCS-Go](https://github.com/qjfoidnh/BaiduPCS-Go) 上传到百度网盘。网盘目录结构：

- `/分享/kestrel/<tag>/`：每个版本一个目录，上传后保留（例如 `/分享/kestrel/v0.1.2/`）。
- `/分享/kestrel/latest/`：始终只放最新版；每次上传前会清空该目录中的旧文件，再从版本目录复制最新资产过去。

```bash
# 前提：本机已安装并登录 BaiduPCS-Go（只需一次）
BaiduPCS-Go login -bduss=<BDUSS> -stoken=<STOKEN>

bash scripts/upload-release-baidu.sh
```

可用参数：

- `--repo <owner/repo>`：GitHub 仓库，默认从 `git remote get-url origin` 解析。
- `--remote-dir <path>`：网盘根目录，默认 `/分享/kestrel`；不存在的多级目录会自动创建。
- `--latest-name <name>`：根目录下“最新版”子目录名，默认 `latest`（可改为例如 `最新版`）。
- `--local-dir <dir>`：把下载的资产保留在本地目录（默认使用临时目录并在结束后清理）。
- `--policy <skip|overwrite|rsync>`：上传同名文件策略，默认 `overwrite`；旧于 v4.0.0 的 BaiduPCS-Go 不支持该参数时可传 `--policy ""`。
- `--pcs <path>`：BaiduPCS-Go 可执行文件路径，默认取 `$BAIDUPCS_GO` 或 PATH 中的 `BaiduPCS-Go`。

Release 信息优先通过已登录的 `gh` CLI 获取；没有 `gh` 时回退到 GitHub REST API，可设置 `GITHUB_TOKEN` 或 `GH_TOKEN` 环境变量（匿名 API 有速率限制）。脚本不保存任何凭据，登录态由 `gh` 和 BaiduPCS-Go 自己管理。

## 安装包说明

- 发行包是未签名的本机构建；Windows SmartScreen 与 macOS Gatekeeper 可能提示风险，需要用户自行确认。
- Linux `.deb` 不声明外部运行时依赖；Kestrel 仍需要桌面环境提供的 X11/Wayland、OpenGL 与常见字体/系统库。
- 所有发行包只包含程序、图标、桌面入口、说明和安装脚本，不包含用户数据或配置。