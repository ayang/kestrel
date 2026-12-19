# 打包与发布

本文说明如何为各平台创建 Kestrel 发行包，以及如何把发行包发布到 GitHub Release。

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

## 安装包说明

- 发行包是未签名的本机构建；Windows SmartScreen 与 macOS Gatekeeper 可能提示风险，需要用户自行确认。
- Linux `.deb` 不声明外部运行时依赖；Kestrel 仍需要桌面环境提供的 X11/Wayland、OpenGL 与常见字体/系统库。
- 所有发行包只包含程序、图标、桌面入口、说明和安装脚本，不包含用户数据或配置。