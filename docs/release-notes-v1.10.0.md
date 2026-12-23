# ChatGPT 安装助手 v1.10.0

本次更新新增了**应用内 6 线程高速自更新与 Cloudflare 全球边缘分片加速**，并全面加固了**断点续传文件锁保护、全阶段即时暂停、卸载数据删除知情确认、PowerShell 弯引号路径转义以及跨权限会话互斥锁**。建议所有 Windows 用户升级。已安装的 ChatGPT 可继续正常使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/chatgpt-installer_1.10.0_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/SHA256SUMS.txt)

## 主要新特性与修复

- **应用内 6 线程自更新与 Cloudflare 边缘加速**。在「设置 → 助手更新」中可直接通过 6 路独立 `HTTP/1.1` 分片连接高速下载新版便携版或安装向导版，下载完成后自动对照官方 `SHA256SUMS.txt` 完成 `SHA-256` 完整性核验（不匹配立即丢弃临时文件），支持一键在资源管理器中定位文件。官网 `installer.zktww.cn` 与 `/dl/*` 下载直链已迁移至 Cloudflare Workers 全球边缘节点，支持 `HTTP 206` 边缘缓存分片加速与 `/api/latest` 三级版本源自动回退兜底。
- **断点续传锁保护与全阶段即时暂停**。下载与源探测切入异步可中断传输层，等待响应头与读取正文均配备 25 秒无进展断流超时，且每 200 毫秒响应暂停或取消请求并释放底层连接。改动 `.part` 文件前先校验 `.part.etag` 写权限与 `.segments.json` 删除权限，避免杀毒软件或外部进程占用导致已下载分片被截断丢失。同版本续传优先锁定原来源并重试探测两次，仍不可达时保留分片供稍后继续；OpenAI CDN 下载新增 `https://persistent.oaistatic.com/codex-app-prod/` 重定向白名单。
- **卸载知情确认与 PowerShell 弯引号安全转义**。明确说明 Windows 卸载会为所有用户移除 ChatGPT 应用、整机预置及本地数据（含登录状态），必须勾选知情确认后才启用卸载按钮，且提权重启或重试后需重新确认。同时补齐 Windows PowerShell 5.1 对全部 Unicode 弯引号（`‘ ’ ‚ ‛ “ ” „`）路径字符的字面量转义。
- **跨权限会话互斥锁与自动更新 24 小时过期治理**。GUI、提权恢复窗口与写入型 CLI 共享带中等完整性 `SDDL` 的会话命名互斥锁：提权恢复窗口自动等待原进程退出，并发 CLI 写入稳定返回 `BUSY` 与退出码 `2`。计划自动更新仅礼让 24 小时内的本机架构手动任务，过期或异常时间戳不再永久阻塞自动更新，后台安装完成后自动清理匹配的过期记录并刷新首页操作。详见[部署指南](https://github.com/zktww/chatgpt-installer/blob/v1.10.0/docs/enterprise-deployment.md)。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，退出旧助手后替换 EXE。安装向导版可直接运行新版安装程序。

## English

This feature and reliability release introduces an **in-app 6-connection installer updater backed by Cloudflare global edge Range caching**, alongside major Windows hardening for **locked-file resume protection, cancellable header waits, explicit all-user uninstall confirmation, PowerShell typographic quote escaping, and cross-integrity session locking**. Recommended for all users. You can keep ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/chatgpt-installer_1.10.0_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.0/SHA256SUMS.txt)

- **In-app 6-connection self-update & Cloudflare Edge acceleration.** Download newer portable or setup installer builds directly inside **Settings → Installer updates** over 6 parallel `HTTP/1.1` Range connections with automatic `SHA256SUMS.txt` verification and one-click Explorer reveal. `installer.zktww.cn` and `/dl/*` now run on Cloudflare Workers with global `HTTP 206` edge caching and multi-tier `/api/latest` release lookup fallbacks.
- **Resume lock safety & prompt 200 ms pause across headers and probes.** Network waits during source probes, response headers, and body chunks enforce a 25-second idle timeout while checking pause/cancel requests every 200 ms and dropping stalled sockets cleanly. Write and delete access on `.part.etag` and `.segments.json` is verified before resizing `.part` so Windows file-sharing locks never wipe partial downloads. Equal-version resumes stay on their original source across two probe retries and preserve progress if unreachable; OpenAI CDN redirects are restricted to `https://persistent.oaistatic.com/codex-app-prod/`.
- **Explicit uninstall confirmation & PowerShell smart-quote escaping.** Uninstalling ChatGPT requires explicit acknowledgment that Windows removes machine provisioning, app registrations, and local data (including sign-in sessions) for all users; elevated restarts and retries require fresh confirmation. Escapes all Unicode typographic quotes (`‘ ’ ‚ ‛ “ ” „`) treated as string delimiters by Windows PowerShell 5.1.
- **Cross-integrity session mutex & 24-hour scheduled update expiry.** GUI windows, elevated resume instances, and mutating CLI commands share one medium-integrity `SDDL` named mutex (`BUSY`, exit code `2` on CLI collisions). Scheduled updates yield only to native-architecture manual tasks created within the last 24 hours, clear matching expired records after installation, and refresh the home screen action automatically. See the [deployment guide](https://github.com/zktww/chatgpt-installer/blob/v1.10.0/docs/enterprise-deployment.md).

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.9.1...v1.10.0)
