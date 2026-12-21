# ChatGPT 安装助手 v1.9.0

本次更新新增 **Microsoft Store** 作为第二官方 MSIX 下载源，支持与 OpenAI 官方 CDN 双源并行查版、自动择优与断连回退。无论是在上游两处版本发布进度不一致（如微软商店先于 CDN 上架新版），还是单一分发节点超时受阻的环境下，都能第一时间获取并校验最新官方正式版。已安装的 ChatGPT 可继续使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/chatgpt-installer_1.9.0_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/SHA256SUMS.txt)

## 主要更新

- **双官方源查版与择优（OpenAI CDN + Microsoft Store）**。首页检查更新、`--check [--json]`、`--download-only`、`--export-offline`、`--install --silent` 与定时自动更新均同时比对 OpenAI 官方 CDN 与 Microsoft Store 正式版目录（`9PLM9XGG6VKS`，严格限定 `OpenAI.Codex` 主包，自动排除资源附属包、框架依赖与 Beta 预览版）。四段版本号更高者优先，同版本优先使用 OpenAI CDN，永不自动降级；单源不可达时自动回退并标明核对范围，双源均不可达时绝不误报“已是最新版”。
- **微软商店 HTTPS 安全直连、续传与 SHA-256 核验**。商店源通过微软官方 SFS 接口解析临时分发地址，强制映射并校验 `https://*.delivery.mp.microsoft.com` 交付域名与重定向白名单，不回退明文 HTTP；支持多线程分段并发下载、单连接回退及临时链接过期（`401`/`403`）自动重取续传。分片转正前强制核对文件字节数与目录/SFS 双端一致的 `SHA-256` 摘要，安装前继续执行完整的四重本地数字签名与 `AppxManifest.xml` 校验。
- **安装范围确认与部署复核**。以管理员权限运行或命令行省略 `--scope` 时，默认仅为当前用户安装，整机预置需显式选择；提权后会重新确认是否关闭正在运行的 ChatGPT，部署前再次复核目标版本与本机注册状态。详见[部署指南](https://github.com/zktww/chatgpt-installer/blob/v1.9.0/docs/enterprise-deployment.md)。
- **助手升级引导与启动稳定性**。按安装向导版、已签名便携版、未签名便携版及计划任务副本提供对应的升级入口；React 完成挂载后再检测 Fluent UI 样式就绪状态，提升冷启动可靠性；底层网络报错与运行日志统一剥离 URL 凭据与临时签名查询参数。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，退出旧助手后替换 EXE。安装向导版可直接运行新版安装程序。

## English

This release adds **Microsoft Store** as a second official MSIX source alongside OpenAI's CDN, enabling dual-source version comparison, automatic fallback, and pre-install SHA-256 verification. We recommend upgrading if you want immediate access to the newest official release whenever one official channel updates ahead of the other, or if your network intermittently blocks one origin. You can leave ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/chatgpt-installer_1.9.0_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.0/SHA256SUMS.txt)

- **Dual-source version checks (`OpenAI CDN` + `Microsoft Store`).** The desktop UI, `--check [--json]`, `--download-only`, `--export-offline`, `--install --silent`, and scheduled auto-updates now compare 4-part versions across OpenAI's CDN and Microsoft Store (`9PLM9XGG6VKS`, strictly `OpenAI.Codex`, excluding satellite resource packs, framework dependencies, and Beta builds). Higher version wins, ties prefer OpenAI CDN, and the helper never auto-downgrades. Single-source fallbacks disclose the checked scope, and dual-source outages never falsely report "Up to date".
- **HTTPS Store delivery, seamless resume, and SHA-256 verification.** Store downloads resolve temporary URLs via Microsoft SFS over allowlisted `https://*.delivery.mp.microsoft.com` hosts without plaintext HTTP fallback, reuse multi-range parallel acceleration, and refresh expired `401`/`403` URLs while preserving verified partial bytes. Every Store download verifies exact byte length and full-file `SHA-256` against both DisplayCatalog and SFS before passing through the mandatory 4-step Authenticode, publisher, Microsoft CA, and `AppxManifest.xml` checks.
- **Explicit installation scope and deployment rechecks.** Running elevated or omitting `--scope` on the command line now defaults to current-user registration unless machine-wide provisioning is explicitly selected. Elevation renews shutdown consent for running ChatGPT instances and rechecks the target deployment state. See the [deployment guide](https://github.com/zktww/chatgpt-installer/blob/v1.9.0/docs/enterprise-deployment.md).
- **Tailored helper upgrades, startup readiness, and log redaction.** Upgrade guidance adapts to setup installs, signed/unsigned portable builds, and scheduled task copies; Fluent UI style readiness runs after React mounts; and network error messages and local logs strip URL credentials and temporary signed query strings.

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.8.1...v1.9.0)
