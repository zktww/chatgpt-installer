# <img src="src-tauri/icons/icon.png" width="34" height="34" align="top" alt="" /> ChatGPT Desktop Installer for Windows

An independent, open-source Windows installer. It compares the latest official ChatGPT desktop release across OpenAI's CDN and Microsoft Store, verifies the package locally on your PC, and installs or updates it without opening the Microsoft Store app. The project is unaffiliated with OpenAI and Microsoft.

[![Website](https://img.shields.io/badge/website-installer.zktww.cn-0f8f6e)](https://installer.zktww.cn/en/) [![Release](https://img.shields.io/badge/release-v1.11.1-0f8f6e)](../../releases) [![Downloads](https://img.shields.io/github/downloads/zktww/chatgpt-installer/total?color=0f8f6e&label=downloads&cacheSeconds=3600)](../../releases) [![WinGet](https://winget.zktww.cn/badge/pkg/zktww.ChatGPTInstaller.svg)](https://winget.zktww.cn/p/zktww.ChatGPTInstaller?lang=en) ![License](https://img.shields.io/badge/license-MIT-green) ![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(x64%20%26%20ARM64)-blue) ![Size](https://img.shields.io/badge/portable-~6.9MB%20single%20exe-0f8f6e)

[简体中文](README.md) · **English** · [Official Website](https://installer.zktww.cn/en/) · [Installation guides](https://installer.zktww.cn/en/#guides) · [Direct Portable Download (.exe)](https://installer.zktww.cn/dl/chatgpt-installer.exe) · [GitHub Releases](../../releases) · [Quick Start](#quick-start) · [Common Error Codes](#common-error-codes) · [Issues](../../issues)

**[What's new in v1.11.1](docs/release-notes-v1.11.1.md#english)** · A stability release: the version card drops a redundant single-source note, failed sources now report the specific cause (timeout, proxy, DNS, HTTP status) in the UI and diagnostic log, and Microsoft Store catalog lookups are steadier. Ed25519-signed in-app self-updates and native ARM64 helpers arrived in [v1.11.0](docs/release-notes-v1.11.0.md#english).

![The home screen offers Step by step, Local .msix, Download only and Install Now](website/assets/screenshot-home-en.png)

*Screenshots use demo data. The lower left shows the installer version. The middle panel shows the ChatGPT desktop app version.*

---

## Quick Start

1. Choose one way to get the installer. We recommend the portable version for first-time use.
   - **[Download Portable (x64)](https://installer.zktww.cn/dl/chatgpt-installer.exe)** (~7.1 MB, for Intel / AMD PCs) · **[Download Portable (ARM64)](https://installer.zktww.cn/dl/chatgpt-installer-arm64.exe)** (~6.4 MB, native for Snapdragon / Surface ARM64 PCs).
   - **[Download Setup Wizard (x64)](https://installer.zktww.cn/dl/chatgpt-installer-setup.exe)** · **[Download Setup Wizard (ARM64)](https://installer.zktww.cn/dl/chatgpt-installer-arm64-setup.exe)** (~2.4 MB, adds a Start menu shortcut).
   - **WinGet is pending review.** Use the downloads above until the [initial submission](https://github.com/microsoft/winget-pkgs/pull/482214) is approved.
   - **Download, verify the release checksum and launch from PowerShell**
     ```powershell
     $v=(Invoke-RestMethod 'https://installer.zktww.cn/api/latest?installer=1').version; if($v -notmatch '^\d+\.\d+\.\d+$'){throw 'Release unavailable'}; $b='https://installer.zktww.cn/dl'; $f="$env:TEMP\chatgpt-installer.exe"; curl.exe -fL "$b/chatgpt-installer.exe?version=$v" -o $f; if($LASTEXITCODE -ne 0){throw 'Download failed'}; $s=curl.exe -fsSL "$b/SHA256SUMS.txt?version=$v"; if($LASTEXITCODE -eq 0 -and $s -contains "$((Get-FileHash $f).Hash)  chatgpt-installer.exe"){Start-Process $f}else{throw 'SHA-256 verification failed'}
     ```
2. Choose a workflow on the home screen.
   - **Install Now / Update Now** checks the environment, downloads, verifies and installs. Closing ChatGPT, elevating privileges and changing system settings still require confirmation.
   - **Step by step** lets you inspect each stage. You can also drop a local .msix onto the window.
   - **Download only** saves a verified .msix without installing or changing your retention preference. Select the destination in Settings before downloading.
   - **Open ChatGPT** is the primary action for an installed copy without a confirmed update, including when the update server is unreachable.
   - **Resume task** repeats checks. Resuming an installation requires fresh confirmation.

> **Before you run the helper**, check the download source and compare the EXE hash against `SHA256SUMS.txt` in the matching [GitHub release](https://github.com/zktww/chatgpt-installer/releases). Stop if the source is unknown or the hash differs. Only the helper is portable. Windows still registers ChatGPT, and you sign in with your own account.
>
> **Architecture** Native **Windows x64** and **Windows ARM64** helper builds are both provided. Either build detects your PC's physical CPU architecture and downloads the matching native x64 or ARM64 ChatGPT package.
>
> **To upgrade the helper**, starting in v1.11.0 both standard-privilege portable and setup builds can verify the official Ed25519 release signature (`SHA256SUMS.sig`) and SHA-256 digest and upgrade in-place under **Settings → Installer updates** (upgrade manually once from v1.10.x or earlier to v1.11.0). You can keep ChatGPT installed. All four helper EXEs do not yet carry a Windows Authenticode certificate, so Windows may show “Unknown publisher”. The helper separately checks the signature of the ChatGPT package.
>
> [SmartScreen and file checks](https://installer.zktww.cn/en/guides/smartscreen/) · [Upgrade guide](https://installer.zktww.cn/en/guides/update/)

---

## Key Features

### 1. Dual Official Sources (OpenAI CDN + Microsoft Store) & In-Place Updates
- **Dual-Source Version Comparison**: Queries both OpenAI's official CDN (`persistent.oaistatic.com/codex-app-prod/`) and Microsoft Store's official catalog (`displaycatalog.mp.microsoft.com`, ProductId `9PLM9XGG6VKS`, strictly filtering official `OpenAI.Codex` packages and excluding Beta/framework dependencies). The higher four-part version wins. For equal versions, new downloads prefer OpenAI CDN and resumable downloads prefer their original source. The installer reports when it could check only one source.
- **Zero-Proxy HTTPS Delivery & SHA-256 Verification**: Store packages resolve temporary signed URLs via Microsoft SFS over HTTPS (`*.sf.tlu.dl.delivery.mp.microsoft.com`) and verify the full file SHA-256 against DisplayCatalog & SFS before finalizing — no third-party relays or binary modifications.
- **Millisecond Registry Lookup & In-Place Upgrade**: Reads the installed version from the Windows `AppModel` registry (~1 ms) and never auto-downgrades. Upgrades use `Add-AppxPackage` and preserve app data. You may need to sign in again.

### 2. Adaptive Parallel Range Acceleration + Resumable Checkpoints
- **Adaptive parallel downloads** use up to eight connections with `8 MiB` dynamic ranges. Transient socket stalls or drops reconnect locally inside that worker without interrupting sibling streams; if severe link instability reduces concurrency, rounds sustaining `≥ 4 MiB` step concurrency back up and reset the sliding retry window. A single stream reuses only the contiguous prefix.
- **Stall Watchdog & Crash-Safe Resume**: Each connection runs a 25-second read-stall watchdog with exponential backoff auto-retry. Segmented cursors are persisted to `.segments.json` so you can pause, lose Wi-Fi, or close the window and resume from the exact byte offset later.
- **Cross-Version Splice Guard & Immutable Release URLs**: OpenAI CDN downloads target immutable `releases/<version>/...` URLs so mid-transfer upstream rollouts never interrupt active downloads; if a new daily build ships while paused at ≥50% of the verified file size (and newer than the installed app), the helper finishes the saved version first instead of discarding hundreds of megabytes, while never splicing two versions together.
- **Custom Cache Drive & Offline Package Retention**: Move the download folder to `D:\` (with dual-drive free space pre-checks for both the cache drive and `C:\` system unpack space), and optionally toggle **"Keep downloaded `.msix` package after install"** for offline backup or other PCs.

### 3. Enforced 4-Step Local Security Verification (Plus Local `.msix` Drag-and-Drop)
Whether downloaded online or selected offline via **"Local `.msix`…"** / **dragging an `.msix` file onto the window**, every package must pass four local checks before touching Windows (user-provided local files are never deleted after installation):
1. **Authenticode Signature Validity**: `Get-AuthenticodeSignature` status must be strictly `Valid`;
2. **Exact OpenAI Publisher Match**: Certificate `Subject` must match OpenAI's official publisher CN (`CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B`);
3. **Microsoft Root CA Chain**: Certificate `Issuer` must belong to Microsoft Corporation's Marketplace Code Signing CA;
4. **Internal Manifest Inspection**: Parses `AppxManifest.xml` inside the MSIX archive to verify package identity (`OpenAI.Codex`), publisher, and native host CPU architecture.

### 4. Smart Diagnostics, True ARM64 Detection & Cross-Account UAC Relay
- **Physical CPU Architecture Detection**: Calls Win32 `IsWow64Process2` to detect the true hardware architecture — even when running under x64 emulation on **Surface / Snapdragon X Elite ARM64** devices, it automatically fetches the native `ChatGPT-arm64.msix`.
- **Least-Privilege & Cross-Account UAC Handover**:
  - Attempts standard-user registration first without UAC;
  - Requests elevation when necessary and asks before repairing local deployment services or enabling sideloading. Explicit Group Policy restrictions are respected. Silent installation returns exit code 2 when confirmation is required.
  - **Using a different administrator account**. The helper asks before provisioning ChatGPT for all users on the PC. The original user may need to sign in again. For a personal installation, exit and reopen the helper as the original user.
- **Verified removal** checks both app registration and machine-wide provisioning. Uninstalling permanently removes ChatGPT and its local data, including sign-in sessions, for all users. Back up first. Windows removes local data even if you leave the cleanup option unchecked in earlier versions of the installer.
- **Native Windows 11 Fluent 2 Bilingual UI**: Built with Rust, Tauri v2, and Fluent UI React v9 (~6.9 MB portable single `.exe`, ~2.4 MB NSIS setup). Auto-adapts to **English / Simplified Chinese** and system light/dark themes without startup white flash, with automatic PII username redaction in diagnostic logs.

### 5. Optional Scheduled Auto-Update (Off by Default)
Configure under **Settings → ChatGPT Auto-Update**:
- **Off**: Check only when you launch the installer;
- **Notify me**: Checks OpenAI's CDN every 1, 3 or 7 days via a standard-privilege Windows Scheduled Task and pops up when a new version is available;
- **Download & install automatically** requires a confirmed newer version. Before deployment the scheduler rechecks running apps, pending tasks, preferences and registration. The verified package must match the version offered. A version change leaves the file available for another check.

---

## Recovery and maintenance

Open **Settings → Diagnostics** to see failed checks first, followed by notes. Expand the passed checks for details. Select **Re-check** after a fix or **Preview feedback** to review what you want to share.

<details>
<summary>See an example with low disk space and a network failure</summary>

![Demo diagnostics showing two failed checks, two notes, six passed checks and the feedback preview button](docs/diagnostics-en.png)

</details>

- Resume an interrupted online task from Home. Installation requires fresh verification and confirmation. Dismissing the task keeps the files. Select external local files again after restarting.
- **Settings → Diagnostics** checks DNS, proxy configuration, CDN access, deployment and signing tools, current registration and the native cache. Switch to a suggested drive and recheck if needed.
- **Interrupted downloads** hide stale speed and time estimates. During recovery the installer shows the retry count, wait time and reusable data. It explains switches to a single connection or restarts after a package change.
- **Preview feedback** is available after a failure or under **Diagnostics**. The default summary omits logs, file paths and detailed error text. Optionally include the current session, recent logs across sessions, or diagnostic JSON. Review and edit the preview before copying. Nothing is submitted automatically.
- **Packages & Cache** lists x64 and ARM64 packages and partial downloads. Set an aggregate speed limit, reverify, export for offline use or confirm deletion. Export fetches the license online. Only native packages can be installed.
- **Update History** keeps the latest 30 events locally. Scheduled checks retry an unconfirmed version once and can retry an interrupted download once after a delay.
- A user-initiated **installer update** verifies the Ed25519 release signature (`SHA256SUMS.sig`, bound to the release tag and checksum manifest) and binary SHA-256 (plus matching Authenticode signer certificates when signed) on standard-privilege portable and setup builds, automatically selecting native x64 or ARM64 assets. Portable updates confirm a 45-second UI readiness handshake, automatically clean up the temporary backup folder once ready, and roll back to the verified backup on failure; setup updates run silent `/UPDATE /S /D=<installDir>` upgrades with pre-check abort recovery and binary, uninstaller, and registry `DisplayVersion` rollback on failure. Use Releases for elevated sessions or scheduled copies.

### Headless CLI Mode (Scripts & Enterprise Deployment)

See the [deployment guide](docs/enterprise-deployment.md) and [PowerShell wrapper](scripts/deploy.ps1). Check `--help` before rollout. Use `--scope=user` for the calling account or elevated `--scope=machine` for verified provisioning. Confirm individual registration after sign-in.

```powershell
.\chatgpt-installer.exe --diagnose --json | ConvertFrom-Json

# Export an ARM64 kit for a separate offline deployment
.\chatgpt-installer.exe --export-offline --arch=arm64 --pkg-dir=D:\Cache --json | ConvertFrom-Json

# Independent online install for the current user on this PC
.\chatgpt-installer.exe --install --silent --scope=user --log-file=D:\install.jsonl --json | ConvertFrom-Json

# Download and verify without installing
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--download-only","--pkg-dir=D:\Cache").ExitCode

# Machine-readable version check
.\chatgpt-installer.exe --check --json | ConvertFrom-Json

# Check installed vs latest official CDN version (exit codes: 0=up-to-date, 10=update available/not installed, 1=error)
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--check").ExitCode

# Headless parallel download, 4-step signature check, and silent install/update (exit codes: 0=ok, 2=action/UAC needed, 1=error)
# Optional flags: --force-close, --local-msix="D:\ChatGPT-x64.msix", --pkg-dir="D:\Cache"
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--install","--silent").ExitCode
```

---

## Core Safeguards in v1.9 – v1.10

- **In-app helper updates & edge acceleration.** Setup installations and portable copies without a confirmed signature can download the matching newer build over 6 parallel Range connections inside **Settings → Installer updates** (Cloudflare Edge `/dl/*` primary with GitHub Releases fallback), automatically verify `SHA256SUMS.txt`, and reveal the file in Explorer. Signed portable copies running without elevation can update in place after signer, version and checksum checks. Elevated sessions show manual instructions.

- **Uninstall confirmation.** Confirm removal of all users' local data before uninstalling. An elevated restart or retry requires fresh confirmation.
- **Scheduled updates.** Manual tasks for the native architecture take priority for 24 hours. Expired and future-dated entries allow updates to proceed. A successful install clears only the matching expired entry.
- **Dual official MSIX sources.** Added Microsoft Store (`9PLM9XGG6VKS`, `OpenAI.Codex`) alongside OpenAI CDN for version checks and direct MSIX downloads across GUI, CLI and scheduled updates. The higher four-part version wins. Resuming the same version keeps the original source. If that source is unreachable, the installer retries twice and keeps the partial download for later. Store downloads enforce HTTPS delivery allowlists and official SHA-256 verification, refresh expired temporary signed URLs automatically without logging query tokens, disclose single-source check scope when one source fails, and never claim up-to-date when both sources fail. Website `/api/latest` also compares both sources.
- **Installation scope.** Standard users register ChatGPT for their own account. Same-account administrators can choose Current user only or explicitly provision for all users. When using another administrator account, confirm provisioning or cancel. Check the target account after sign-in. The result shows the scope and whether the same version was already present.
- **Deployment scripts.** Omitting `--scope` no longer provisions automatically. Use an elevated session and explicit `--scope=machine` for provisioning. Use `--scope=user` for idempotent per-user deployments.
- **Local files.** Wait for verification before selecting or dropping a different file. Late results cannot replace the current screen.
- **Closing ChatGPT.** Elevation resets close permission. Save work in all sessions before confirming a machine-wide shutdown. Updates recheck the registered version immediately before deployment.
- **Manual checks.** Open Settings → Installer updates even with startup alerts off. Retry a failed check without changing preferences. The release notes, checksums and download point to the same version. Scheduled copies direct you to update the original helper.
- **Diagnostics.** Expand Helper and deployment details for signature, account type, provisioning, last deployment scope and recent error codes. Standard users skip machine provisioning queries.

## Downloads and installation in v1.10.2

- Interactive environment checks and fresh unpinned downloads wait at most 3 seconds for the second official source once one succeeds, adopting a partial report immediately only when its version exceeds the installed app and matches or exceeds the highest version seen in this session (otherwise waiting for both sources); resumes, pinned versions, diagnostics, and CLI checks wait for complete dual-source probes. Interactive upgrades prompt early when ChatGPT is running on a confirmed older version and still run full 4-step signature verification before deployment.

- Individual segment stalls, early disconnects, and retryable `5xx / 408 / 429` responses retry locally inside that worker without tearing down healthy parallel connections, while every `≥ 4 MiB` of net high-water progress resets the sliding retry window and steps concurrency back up after link recovery.

- Source probes, response header waits, and body streams all enforce a 25-second idle timeout while checking pause/cancel requests every 200 ms, and verify write/delete access to `.part.etag` and `.segments.json` before resizing `.part` so file-sharing locks never wipe partial progress.

- Package downloads use up to 8 independent `HTTP/1.1` TCP connections with `8 MiB` dynamic ranges and a 25-second per-chunk stall watchdog (without a 30-second wall-clock cap), keeping throughput high and avoiding premature resets during cold CDN cache fills.

- Queries OpenAI's official CDN and Microsoft Store (`9PLM9XGG6VKS`) in parallel, picking the higher 4-part version and preferring OpenAI CDN on ties. Store downloads verify full-file `SHA-256` against DisplayCatalog and SFS before finalizing, and refresh expired `401`/`403` temporary URLs seamlessly when resuming the same package.

- If the Store installs the same version during a first download, Install Now skips reinstallation and the prompt to close ChatGPT. You can still choose Reinstall.
- If the package version or account registration changes, choose **Check for updates again**. The helper keeps the package and waits for a new decision.
- Elevation with a different administrator account now requires confirmation before provisioning for the whole PC. For a personal install, exit and reopen the helper as the original user.
- Download only checks the package architecture and server file identifier before crediting saved progress. A matching partial download needs its remaining size plus 64 MiB. System drive requirements for installation stay the same.
- If the download finishes as you pause it, the helper keeps the file and waits for you to verify it and confirm installation.
- An ETag change alone leaves the version unconfirmed. One-click updates check the verified manifest again and stop for review if the package matches the installed version or differs from the expected update.
- Manual checks, `--check` and online silent installs verify the current user's AppX registration. When ChatGPT is already installed and an update cannot be confirmed, an online silent install returns `UPDATE_UNCONFIRMED` and exit code 1. Local packages, explicit skips and machine provisioning have separate flows.

## Building from Source

Prerequisites on Windows 10 / 11: Rust stable, MSVC C++ Build Tools, WebView2, and Node.js 20.19+ (22 / 24 LTS recommended). See [Tauri v2 Prerequisites](https://v2.tauri.app/start/prerequisites/).

```powershell
npm ci

# Start development mode
npm run tauri dev

# Build production binaries
npm run tauri -- build -- --locked
```

Build outputs:
- `src-tauri/target/release/chatgpt-installer.exe` — Single-file portable executable
- `src-tauri/target/release/bundle/nsis/*.exe` — NSIS setup installer

> - Run `npm run dev` and open `http://127.0.0.1:1420` (or `?lang=en`) to preview the UI in a browser using the mock backend.
> - Run `npm test` for frontend state-machine & bilingual dictionary tests, `npm run build` for TypeScript type-checking and frontend bundle build, and `cargo test --locked --manifest-path src-tauri/Cargo.toml` for Rust unit and HTTP Range integration tests.
> - The raw local log is at `%LOCALAPPDATA%\com.github.chatgpt-installer\installer.log`. Exported logs mask common profile paths, network shares, URL credentials and query strings. Check for sensitive filenames and other personal information before sharing.

---

## Project Structure

```text
chatgpt-installer/
├── index.html                # Vite entry point
├── website/                  # Bilingual responsive website (installer.zktww.cn)
├── src/                      # React 19 + TypeScript + Fluent UI v9
│   ├── App.tsx               # App shell, step navigation, drag-drop overlay & footer
│   ├── Screens.tsx           # Welcome, check, download, verify, install & result views
│   ├── FeedbackPreview.tsx   # Editable summaries and opt-in log previews
│   ├── DiagnosticsPanel.tsx  # Prioritized installation checks and re-checks
│   ├── ToolsPane.tsx         # Cache, history and self-update
│   ├── SettingsDialog.tsx    # Cache folder, package retention, auto-update, language & logs
│   ├── i18n.ts               # Bilingual dictionary (English & Simplified Chinese)
│   ├── installer.ts          # State machine & async IPC orchestration
│   ├── backend.ts            # Strongly-typed Tauri command & event bindings
│   └── demo.ts               # Browser preview mock backend
└── src-tauri/
    ├── src/
    │   ├── main.rs           # Tauri entry, UAC argument passthrough & single-instance lock
    │   ├── cmds.rs           # IPC commands and local MSIX handling
    │   ├── cmds/             # Diagnostic logs and update checks
    │   ├── i18n.rs           # Windows UI locale detection & backend bilingual helpers
    │   ├── constants.rs      # OpenAI official CDN endpoints & certificate constants
    │   ├── env_check.rs      # OS build, physical CPU arch, dual-drive space & dual-source check
    │   ├── cdn.rs            # Shared OpenAI CDN HTTP client and short-lived HEAD cache
    │   ├── store.rs          # Microsoft Store DisplayCatalog/SFS resolver & dual-source selector
    │   ├── transfer.rs       # Shared desktop, CLI and scheduled download workflow
    │   ├── deployment.rs     # Package checks, repair consent, staging and cleanup
    │   ├── maintenance.rs    # Task recovery, cache, offline export and history
    │   ├── diagnostics.rs    # Diagnostics and drive recommendations
    │   ├── self_update.rs    # Signed portable upgrades
    │   ├── download/         # Parallel and serial transfers, reader and tests
    │   ├── download.rs       # Adaptive parallel Range engine, checkpoints & watchdog
    │   ├── verify.rs         # 4-step Authenticode signature, CA chain & manifest check
    │   ├── install.rs        # MSIX deployment, 1ms registry version lookup & uninstaller
    │   ├── elevate.rs        # RunAs elevation & UAC cancellation handling
    │   ├── autoupdate.rs     # Optional scheduled update check & background updater
    │   ├── sys.rs            # Native Win32 APIs (admin, WOW64 arch, disk space, window icons)
    │   ├── ps.rs             # Windowless PowerShell runner & safe literal escaping
    │   ├── settings.rs       # Persistent settings (folder, language, package retention)
    │   └── errors.rs         # HRESULT deployment codes -> bilingual troubleshooting hints
    ├── icons/                # Multi-size DIB/PNG application icons
    ├── windows/hooks.nsh     # NSIS uninstaller hook (cleans up scheduled task)
    ├── capabilities/         # Tauri v2 least-privilege capabilities
    └── tauri.conf.json
```

---

Before rewriting malformed settings, the installer saves the original bytes in a sibling `settings-invalid-*.bak` file. Read failures leave the original file in place. Keep backups private because they may contain local paths.

## Common Error Codes

See [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/appxpkg/troubleshooting) for the full list of Windows deployment errors.

| Code | Meaning | Automatic Handling / Resolution |
| :--- | :--- | :--- |
| `0x80073CFD` | An installation prerequisite is missing | Check your Windows version, the package requirements and the AppXDeployment-Server event log |
| `0x80073CFF` | Sideloading or licensing requirements are unmet | On a managed device, contact your administrator. The installer only changes local sideloading settings if policy permits and you confirm the repair. |
| `0x80073D01` | Policy blocked installation | Give your administrator the error code and ask them to review deployment policy |
| `0x80073D02` | Required resources are in use | Save your work, close ChatGPT and any other apps listed in the error, then retry. You can also confirm the installer’s prompt to close ChatGPT. |
| `0x800B0109` | Untrusted certificate chain | Check the certificate chain and package source. Keep the original until you decide to replace it. |
| `0x80073D28` | A packaged service requires administrator privileges | Confirm the elevation prompt or ask your administrator to install the package |
| `0x80070070` / `0x80073CF4` | Insufficient disk space | Check the download and installation drives. Windows still needs space to unpack the MSIX on the installation drive if you move the download. |
| `0x80073CF9` | Package installation failed | Check the AppXDeployment-Server event log for the underlying cause |
| `0x80070422` | A required service cannot start | Run Diagnostics to check for disabled deployment services. On a managed device, contact your administrator. |
| `VERIFY_COMPONENT_ERROR` | Verification component unavailable | Check PowerShell in Diagnostics and reverify the original file |
| `REGISTRATION_UNKNOWN` | Cannot read registration | Check the Start menu and the deployment components for this user |
| `LAUNCH_UNCONFIRMED` | Process not confirmed | Try opening ChatGPT from Start and run Diagnostics if needed |
| `NEED_ELEVATION` | Elevation needed | Click **Continue** to relaunch elevated and resume seamlessly from the current step |
| `UAC_CANCELLED` | UAC prompt cancelled | Click **Retry** and approve the Windows UAC prompt |

---

## Code Signing Policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org) *(pending certificate provisioning; current release binaries are unsigned and can be verified via `SHA256SUMS.txt` and [GitHub Artifact Attestations](https://github.com/zktww/chatgpt-installer/attestations))*.

- **Authors, Committers & Reviewers**: [@zktww](https://github.com/zktww)
- **Approvers**: [@zktww](https://github.com/zktww)
- **Automated Build Provenance**: All official release binaries are built exclusively via [GitHub Actions](.github/workflows/build-windows.yml) from public source code in this repository.
- **Privacy Policy**: This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, except for the documented official catalog and release checks detailed below in [Privacy Policy & Disclaimer](#privacy-policy--disclaimer) (installer update checks can be disabled anytime under **Settings → Installer Update Alerts**).

---

## Privacy Policy & Disclaimer

- **Desktop installer** The app has no telemetry. Installation history and diagnostic logs stay local. Review paths and environment details before sharing logs in public.
- **Project website** This website uses Google Analytics to measure visits. Google Analytics also records download clicks, language changes and copy actions, including successful copies and manual fallbacks. Copy events exclude clipboard contents. Mobile links use a common source label. We count guide clicks, sharing actions, link opens and download clicks without recording recipients or message contents. Download clicks do not measure successful installations.
- **Transparent Network Requests**: Connects directly to two official distribution sources for startup checks, diagnostics, downloads, offline export and enabled scheduled checks: (1) OpenAI's official CDN (`https://persistent.oaistatic.com/codex-app-prod/` for `ChatGPT-x64.msix`, `ChatGPT-arm64.msix`, and `ChatGPT-License.xml`); and (2) Microsoft Store's official catalog and delivery endpoints (`https://displaycatalog.mp.microsoft.com`, `https://storeapps.api.cdp.microsoft.com`, and `https://*.dl.delivery.mp.microsoft.com`, keeping temporary signed query parameters in memory only and redacting them from logs). On startup, it checks the public release version endpoint (`https://installer.zktww.cn/api/latest?installer=1` with fallback to GitHub Releases `HEAD`) for new versions of the installer itself, which can be disabled anytime under **Settings → Installer Update Alerts**. User-initiated installer upgrades fetch versioned assets and checksums from the official edge mirror (`https://installer.zktww.cn/dl/`) with automatic fallback to GitHub Releases.
- **Non-Affiliation**: This is an independent open-source project and is not affiliated with, endorsed by, or sponsored by OpenAI or Microsoft. Using ChatGPT after installation requires signing in with your own OpenAI account.

---

## License

Released under the [MIT License](LICENSE).

The ChatGPT icon is used solely to identify the official target application being installed; ChatGPT and OpenAI trademarks belong to OpenAI ([OpenAI Brand Guidelines](https://openai.com/brand/)). Interface action icons are from [Fluent UI System Icons (MIT)](https://github.com/microsoft/fluentui-system-icons/blob/main/LICENSE).

---

## Star History

<a href="https://www.star-history.com/#zktww/chatgpt-installer&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date" width="100%" />
  </picture>
</a>
