# ChatGPT 安装助手 v1.11.1

本次为稳定性小版本，聚焦**双官方源检测的可靠性与提示准确度**。主页不再在已确认新版时额外显示冗余的“仅核对 …（… 暂不可达）”；单个官方源失败时会给出具体原因（如连接超时、代理连接失败、域名解析失败、HTTP 状态码），并写入诊断日志，便于排查网络或代理分流问题。v1.11.0 用户可直接在「设置 → 助手更新」一键验证并升级。

**[下载 x64 便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer.exe)** · **[下载 ARM64 便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer-arm64.exe)** · [x64 安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer_1.11.1_x64-setup.exe) · [ARM64 安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer_1.11.1_arm64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/SHA256SUMS.txt) · [Ed25519 发布签名](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/SHA256SUMS.sig)

## 修复与优化

- **主页版本卡片降噪**。已确认发现新版本或尚未安装时，只显示版本号与来源，不再把“仅核对 OpenAI CDN（Microsoft Store 暂不可达）”挤成两行；完整说明保留在悬停提示中。仅单源确认“已是最新”时仍会注明核对范围。
- **单源失败原因更准确**。此前超时、连接被拒、代理隧道失败、域名解析失败等都会显示为“暂不可达”，且微软商店返回 HTTP 错误时提示会夹带整段说明文字。现在会显示具体原因；环境检测中的网络项同样给出原因。
- **诊断日志可追溯**。检查更新时，任一官方源失败都会把原因与底层错误链（不含链接与签名参数）写入 `installer.log`，下载与自更新的网络错误也会保留底层原因。
- **微软商店目录查询更稳**。连接被重置等瞬时失败会短暂等待后再试另一市场，并且不再复用本地代理可能已静默断开的空闲连接。
- **官网下载链接容错**。从聊天软件复制时沾上的全角括号、引号、句号，或被编码进路径的 `?version=`，会自动跳转到正确的 `/dl/` 地址。

四个助手 EXE 暂未附带 Windows Authenticode 发布者签名，但均附带 `SHA256SUMS.txt`、Ed25519 发布签名 `SHA256SUMS.sig` 与 GitHub 构建溯源证明。

## English

A stability release focused on **dual-source check reliability and clearer status messages**. The home screen no longer appends a redundant “checked OpenAI CDN only (Microsoft Store unreachable)” note once an update is confirmed. When one official source fails, the helper now names the cause (timed out, proxy connection failed, DNS lookup failed, or an HTTP status) and records it in the diagnostic log. v1.11.0 users can verify and apply this update in **Settings → Installer updates**.

**[Portable (x64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer.exe)** · **[Portable (ARM64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer-arm64.exe)** · [Setup wizard (x64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer_1.11.1_x64-setup.exe) · [Setup wizard (ARM64)](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/chatgpt-installer_1.11.1_arm64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/SHA256SUMS.txt) · [Ed25519 signature](https://github.com/zktww/chatgpt-installer/releases/download/v1.11.1/SHA256SUMS.sig)

- **Quieter version card.** When an update is confirmed or ChatGPT is not installed, the card shows only the version and its source. The full scope note remains in the tooltip. A single-source “up to date” result still states which source was checked.
- **Accurate failure reasons.** Timeouts, refused connections, proxy tunnel failures and DNS errors were all reported as “unreachable”, and Microsoft Store HTTP errors could carry a whole sentence of hint text. Both the home screen and the network diagnostic now show the specific cause.
- **Traceable diagnostics.** Update checks log the reason and underlying error chain (without URLs or signed parameters) to `installer.log` whenever a source fails. Download and self-update network errors keep their underlying cause too.
- **Steadier Microsoft Store catalog lookups.** A momentary reset now waits briefly before trying the other market, and idle connections that a local proxy may have dropped are no longer reused.
- **Forgiving download links.** `/dl/` links that picked up trailing punctuation from a chat app, or arrive with `?version=` encoded into the path, now redirect to the correct file.

All four helper EXEs do not yet carry a Windows Authenticode certificate, and are accompanied by `SHA256SUMS.txt`, `SHA256SUMS.sig`, and GitHub OIDC build provenance attestations.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.11.0...v1.11.1)
