# ChatGPT 安装助手 v1.11.0

本次更新带来三大核心升级：**OpenAI 固定版本直链下载与过半断点跨版本续传保护**、**Ed25519 公钥签名原位自更新（便携版与安装向导版均支持应用内一键安全升级）**，以及**原生 Windows ARM64 助手构建与双机真机验收**。建议所有 Windows x64 与 ARM64 用户升级。已安装的 ChatGPT 可继续正常使用，无需卸载。

**[下载 x64 便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer.exe)** · **[下载 ARM64 便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer-arm64.exe)** · [x64 安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer_1.11.0_x64-setup.exe) · [ARM64 安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer_1.11.0_arm64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/SHA256SUMS.txt) · [Ed25519 发布签名](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/SHA256SUMS.sig)

## 主要新特性与优化

- **OpenAI 固定版本直链下载与 ≥50% 大包断点保护**。通过 OpenAI CDN 下载时自动映射至不可变版本路径 `.../codex-app-prod/releases/<version>/ChatGPT-{x64|arm64}.msix`（404 时无感回退滚动直链），并以 `openai:<version>:<wire_etag>` 记录版本化检查点。下载途中即使上游推送新版也不会打断连接；暂停期间若上游发了新版且本地已下载达真实包体积的 ≥50%（高于本机已装版本），会继续通过固定版本直链下完当前版本并在下载页提示可稍后升级最新版，不再白白作废数百 MB 进度。
- **Ed25519 公钥签名原位自更新（支持便携版与安装向导版）**。发布流程在受 `v*` 标签保护的隔离环境中对版本与校验清单生成 `SHA256SUMS.sig` Ed25519 签名（客户端内置公钥数组校验，防篡改、防降级重放）。自本版起，普通权限下的便携版与安装向导版均可在「设置 → 助手更新」直接一键验证并原位升级：便携版具备 45 秒 UI 就绪握手、失败自动回滚与备份目录自动清理；向导版采用 `/UPDATE /S /D=<目录>` 静默覆盖，支持前置失败无损重开及中途失败还原程序、卸载器与注册表版本号。
- **原生 Windows ARM64 助手与跨架构自动迁移**。新增 `aarch64-pc-windows-msvc` 原生便携版（约 6.4 MB）与 NSIS 安装向导版，并在 GitHub Actions `windows-11-arm` 真机上通过 WebView2 渲染（热启动 ~421 ms，内存 ~29.6 MiB）、诊断与卸载全流程验收。若此前在 ARM64 电脑上安装了 x64 助手，后续在应用内执行自更新时会自动按物理 CPU 架构原地切换为原生 ARM64 助手。
- **边缘加速全路由覆盖**。`installer.zktww.cn` 同步上线 `/dl/chatgpt-installer-arm64.exe`、`/dl/chatgpt-installer-arm64-setup.exe` 与 `/dl/SHA256SUMS.sig` 边缘缓存路由及 HTTP → HTTPS 强制跳转。

四个助手 EXE 暂未附带 Windows Authenticode 发布者签名，但均附带 `SHA256SUMS.txt`、Ed25519 发布签名 `SHA256SUMS.sig` 与 GitHub 构建溯源证明。从 v1.10.x 或更早版本升级到 v1.11.0 请先手动下载替换一次；升级至 v1.11.0 后即可直接在助手内一键验证升级后续版本。

## English

This release introduces **immutable OpenAI versioned release URLs with ≥50% checkpoint protection**, **Ed25519-signed in-place self-updates for both portable and setup builds**, and **native Windows ARM64 helper binaries (`aarch64-pc-windows-msvc`) verified on real Windows 11 ARM64 runners**. Recommended for all Windows x64 and ARM64 users. You can keep ChatGPT installed.

**[Portable (x64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer.exe)** · **[Portable (ARM64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer-arm64.exe)** · [Setup wizard (x64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer_1.11.0_x64-setup.exe) · [Setup wizard (ARM64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/chatgpt-installer_1.11.0_arm64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/SHA256SUMS.txt) · [Ed25519 signature](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.0/SHA256SUMS.sig)

- **Immutable OpenAI versioned URLs & ≥50% checkpoint preservation.** OpenAI CDN transfers now resolve `.../codex-app-prod/releases/<version>/ChatGPT-{x64|arm64}.msix` (with automatic fallback to the rolling URL on `404`) and tag checkpoints as `openai:<version>:<wire_etag>`. Upstream rollouts no longer disrupt active transfers; if a new daily build ships while a download is paused at ≥50% of the verified file size (and newer than the installed app), the helper finishes the saved version first with an inline notice instead of discarding hundreds of megabytes.
- **Ed25519-signed in-place self-updates for portable & setup helpers.** Official releases now sign `v<version>` + `SHA256SUMS.txt` into `SHA256SUMS.sig` inside a tag-isolated GitHub `release` environment, verified against compiled-in Ed25519 public keys. Starting from v1.11.0, both standard-privilege portable and NSIS setup installations support one-click **Verify and update** in **Settings → Installer updates**: portable updates perform a 45-second UI readiness handshake with automatic rollback and backup folder cleanup, while setup updates run silent `/UPDATE /S /D=<installDir>` upgrades with pre-check abort recovery and full binary, uninstaller, and registry `DisplayVersion` rollback.
- **Native Windows ARM64 helper & x64 → ARM64 migration.** Ships native `aarch64-pc-windows-msvc` portable (~6.4 MB) and NSIS setup installers, end-to-end tested on `windows-11-arm` hardware (~421 ms warm WebView2 readiness, ~29.6 MiB working set). An x64 helper running on Windows ARM64 automatically migrates in-place to the native ARM64 build on its next self-update.
- **Edge distribution routes.** `installer.zktww.cn` now serves `/dl/chatgpt-installer-arm64.exe`, `/dl/chatgpt-installer-arm64-setup.exe`, and `/dl/SHA256SUMS.sig` with 1-year immutable edge caching on versioned assets and automatic HTTP → HTTPS redirects.

All four helper EXEs do not yet carry a Windows Authenticode publisher certificate, and are accompanied by `SHA256SUMS.txt`, `SHA256SUMS.sig`, and GitHub OIDC build provenance attestations. Upgrade manually once from v1.10.x to v1.11.0; future releases can be verified and applied directly in-app.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.10.2...v1.11.0)
