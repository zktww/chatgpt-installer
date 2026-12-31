# Security Policy / 安全策略

**English** · [简体中文](#安全策略简体中文)

## Supported Versions

Only the latest minor release series receives security updates and bug fixes. Because `chatgpt-installer` is a standalone portable utility, upgrading simply means replacing the `.exe` binary (or running `winget upgrade zktww.ChatGPTInstaller`).

| Version | Supported |
| :--- | :--- |
| `1.11.x` (latest) | Yes |
| `< 1.11.0` | No — please upgrade to the latest release |

## Security Architecture & Trust Boundaries

`chatgpt-installer` is an independent open-source Windows utility. Its threat model is designed around **verifiable cryptographic trust** rather than trusting third-party servers:

1. **Zero Backend & Zero Telemetry**: The client contains no analytics SDKs, crash uploaders, or third-party package relays. All ChatGPT MSIX packages are fetched directly over HTTPS (system SChannel TLS) from two official distribution origins: OpenAI's official CDN (`https://persistent.oaistatic.com/codex-app-prod/`) and Microsoft Store's official catalog / SFS endpoints (`displaycatalog.mp.microsoft.com` and `sfsclient.delivery.mp.microsoft.com` for Product ID `9PLM9XGG6VKS`, strictly enforced over `https://*.delivery.mp.microsoft.com` with temporary signed query parameters stripped from logs and error messages).
2. **Mandatory Local Package Verification**: Packages fetched from Microsoft Store first verify exact byte length and full-file `SHA-256` against the matching DisplayCatalog and SFS digests before finalizing. Every downloaded or user-supplied `.msix` file is then verified locally on the user's machine before deployment (and re-verified after staging when running cross-account UAC elevation):
   - Windows Authenticode signature status must equal `Valid`;
   - Signer certificate subject must contain exact RDN `CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B` (OpenAI's official Microsoft Store publisher ID);
   - Signer certificate issuer must belong to `O=Microsoft Corporation` (Microsoft Marketplace Code Signing CA);
   - Internal `AppxManifest.xml` `<Identity>` must match `Name="OpenAI.Codex"`, publisher ID, and the host's native CPU architecture (`x64` or `arm64`).
3. **Strict External URL & Path Allowlisting**: Frontend IPC commands cannot open arbitrary URLs; `open_repo_url` only accepts a fixed allowlist of compile-time HTTPS constants.
4. **CI Build Provenance, Ed25519 Release Signatures & Checksums**: Official Windows binaries (x64 & ARM64) are built solely on GitHub-hosted runners in isolated read-only jobs (`.github/workflows/build-windows.yml`), published with `SHA256SUMS.txt`, an Ed25519 detached manifest signature `SHA256SUMS.sig`, and OIDC build provenance attestations (`gh attestation verify <file>.exe --repo zktww/chatgpt-installer`).
   - **Ed25519 Release Public Key**: `39e0af8878ffd3b63757b70ed601b475d6aa957ea80a499d0fac014c585c9923` (compiled into `src-tauri/src/self_update.rs` and `scripts/sign-release.mjs` as a multi-key array to support zero-downtime key rotation).
   - **Private Key Isolation**: The Ed25519 signing key is stored exclusively in the protected `release` GitHub Environment restricted to `v*` release tags; non-tag CI runs use disposable ephemeral keys and cannot access the production signing key.
   - **Signed Payload Format**: `SHA256SUMS.sig` signs the exact UTF-8 domain-separated message `chatgpt-installer-release-v1\nv<version>\n<LF-normalized SHA256SUMS.txt>`, preventing both asset tampering and cross-version downgrade replay during in-app self-updates.
5. **Diagnostic previews**. The default summary omits logs and file paths. Optional log exports mask common Windows profile paths, UNC server and share names, URL credentials and queries. Local raw logs may contain personal data. Review the exact preview and remove remaining sensitive information before sharing.

## Reporting a Vulnerability

Please **do not** open a public GitHub Issue for undisclosed security vulnerabilities.

Instead, report vulnerabilities privately through **GitHub Private Vulnerability Reporting**:
- Submit an advisory: https://github.com/zktww/chatgpt-installer/security/advisories/new

Please include affected version(s), Windows build/architecture, reproduction steps, and potential impact. We aim to acknowledge reports within **72 hours** and coordinate a fix and disclosure timeline with you.

---

## 安全策略（简体中文）

### 受支持的版本

仅当前最新的正式版本分支接收安全更新。由于本工具提供免安装单文件版，直接下载最新 `.exe` 替换旧文件即可完成升级。

| 版本范围 | 安全支持 |
| :--- | :--- |
| `1.11.x`（当前最新） | 支持 |
| `< 1.11.0` | 不再维护，请升级至最新版 |

### 安全架构与信任边界

1. **纯客户端、零遥测**：客户端不包含任何统计埋点、日志上传或第三方安装包中转服务器，仅通过系统原生 TLS 直连两大官方分发源拉取原版 MSIX——OpenAI 官方 CDN（`https://persistent.oaistatic.com/codex-app-prod/`）与 Microsoft Store 官方目录及 SFS 分发接口（`displaycatalog.mp.microsoft.com` / `sfsclient.delivery.mp.microsoft.com`，ProductId `9PLM9XGG6VKS`，强制白名单校验 `https://*.delivery.mp.microsoft.com` 并自动剥离日志与报错中的临时签名查询参数）。
2. **强制四重本地密码学验签（含商店源 SHA-256 完整性核验）**：从 Microsoft Store 下载的分片在转正前会先核对完整文件大小及目录与 SFS 双端一致的 `SHA-256` 摘要；无论是在线下载还是拖入本地 `.msix` 文件，安装前均在本机强制核验 Authenticode 数字签名有效性、OpenAI 官方发布者精确 RDN（`CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B`）、微软根证书链（`O=Microsoft Corporation`）以及包内 `AppxManifest.xml` 身份与架构；跨账号 UAC 提权暂存至 `%ProgramData%` 后还会对暂存副本做二次验签以消除 TOCTOU 风险。
3. **GitHub Actions 构建溯源、Ed25519 发布签名与校验和**：所有官方发布二进制（x64 与 ARM64）均在只读隔离的 GitHub Actions 环境中编译，附带 `SHA256SUMS.txt` 校验和文件、`SHA256SUMS.sig` Ed25519 签名清单与 GitHub OIDC 构建溯源证明（可通过 `gh attestation verify <文件名>.exe --repo zktww/chatgpt-installer` 离线核验）。
   - **Ed25519 官方发布公钥**：`39e0af8878ffd3b63757b70ed601b475d6aa957ea80a499d0fac014c585c9923`（以多公钥列表形式内置于 `src-tauri/src/self_update.rs` 与 `scripts/sign-release.mjs`，支持平滑密钥轮换）。
   - **私钥环境隔离**：生产签名私钥仅存于受 `v*` 标签策略保护的 GitHub `release` 环境中；普通分支或手动构建仅使用一次性临时密钥，无法触碰生产私钥。
   - **防降级签名绑定**：应用内原位自更新前强制校验 `chatgpt-installer-release-v1\nv<version>\n<SHA256SUMS.txt>` 的 Ed25519 签名与二进制 SHA-256，阻断传输篡改与跨版本重放。
4. **诊断内容预览**。默认摘要不含日志和文件路径。可选的日志导出会遮盖常见 Windows 用户目录、网络共享的主机和共享名、链接凭据及查询参数。本机原始日志可能含个人信息。分享前请检查预览内容，移除残留的敏感信息。

### 报告安全漏洞

请**不要**在公开的 GitHub Issues 中披露尚未修复的安全漏洞。

请通过 **GitHub 私密漏洞报告（Private Vulnerability Reporting）** 提交：
- 提交地址：https://github.com/zktww/chatgpt-installer/security/advisories/new

请在报告中附上受影响版本、Windows 系统构建号、复现步骤与潜在影响范围。我们通常会在 **72 小时内**响应并协调修复与披露节奏。
