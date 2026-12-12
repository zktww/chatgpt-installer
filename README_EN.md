# <img src="src-tauri/icons/icon.png" width="34" height="34" align="top" alt="" /> ChatGPT Desktop Installer for Windows

An open-source Windows utility that connects directly to OpenAI's official CDN to **download, cryptographically verify, install, and update** the official ChatGPT Windows desktop app (`MSIX`) — **without Microsoft Store, region locks, or delayed Store rollouts**.

[![Website](https://img.shields.io/badge/website-installer.zktww.cn-0f8f6e)](https://installer.zktww.cn/en/) [![Release](https://img.shields.io/badge/release-v1.7.3-0f8f6e)](../../releases) [![Downloads](https://img.shields.io/github/downloads/zktww/chatgpt-installer/total?color=0f8f6e&label=downloads&cacheSeconds=3600)](../../releases) [![WinGet](https://winget.zktww.cn/badge/pkg/zktww.ChatGPTInstaller.svg)](https://winget.zktww.cn/p/zktww.ChatGPTInstaller) ![License](https://img.shields.io/badge/license-MIT-green) ![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(x64%20%26%20ARM64)-blue) ![Size](https://img.shields.io/badge/portable-~6.0MB%20single%20exe-0f8f6e)

[简体中文](README.md) · **English** · [Official Website](https://installer.zktww.cn/en/) · [Direct Portable Download (.exe)](https://github.com/zktww/chatgpt-installer/releases/latest/download/chatgpt-installer.exe) · [GitHub Releases](../../releases) · [Quick Start](#quick-start) · [Common Error Codes](#common-error-codes) · [Issues](../../issues)

![ChatGPT Desktop Installer Screenshot](website/assets/screenshot-home-en.png)

---

## Why This Tool?

Installing or updating the official ChatGPT Windows desktop client frequently runs into friction:

1. **Microsoft Store Region Locks & Rollout Delays**: The app is unavailable in restricted Store regions, and Microsoft Store rollouts often lag behind OpenAI's latest desktop release.
2. **Broken or Missing Microsoft Store**: Store downloads frequently fail with `0x80072EFD` or stall indefinitely on *"Starting download"*, while **Windows Enterprise LTSC** and stripped-down workstation images do not include Microsoft Store or `App Installer` at all.
3. **Fragile 700 MB+ Browser Downloads & Sideload Errors**: The official `.msix` bundle is ~700 MB–1 GB+ (~1.65 GB unpacked). Standard browser downloads restart from scratch on network drops, and double-clicking `.msix` files often fails when sideloading policy is disabled (`0x80073CFD`).
4. **Untrusted Third-Party Mirrors**: Repackaged "offline installers" shared on file-hosting sites have no built-in authenticity check, risking tampering and account theft.

| Capability | ChatGPT Desktop Installer | Microsoft Store | 3rd-Party Mirrors |
| :--- | :--- | :--- | :--- |
| **Region-free availability** | Works anywhere, no region switch | Region-restricted | Yes |
| **Release freshness** | Instant sync with OpenAI's CDN | Often lags behind | Manual re-uploads |
| **Windows LTSC / No Store** | Native support | Unavailable | Often fails on `0x80073CFD` |
| **Tamper protection** | Enforced 4-step local signature check | Store-verified | Unverified |
| **700 MB+ parallel pause & resume** | 4-connection Range + `ETag` guard | Can stall | Throttled / varies |

---

## Key Features

### 1. Direct OpenAI CDN & Lossless In-Place Updates
- **Zero-Proxy Official Source**: Pulls untouched `.msix` packages directly from OpenAI's official distribution bucket (`persistent.oaistatic.com/codex-app-prod/`, automatically matching `x64` or `ARM64`). No third-party relays, no binary modifications.
- **Millisecond Version Lookup & In-Place Upgrade**: Reads the installed version straight from the Windows `AppModel` registry (~1 ms, avoiding cold PowerShell startup) and compares it against OpenAI's live CDN metadata (`x-ms-meta-package_version`, with `ETag` fallback). Upgrades use native `Add-AppxPackage` semantics, **preserving your signed-in session and local chat history**.

### 2. 4-Connection Parallel Range Acceleration + Resumable Checkpoints
- **4x Multi-Range Streaming**: Automatically probes `Range` and `ETag` support to split 700 MB+ downloads across **4 concurrent connections** using lock-free offset writes (`FileExt::seek_write`), falling back seamlessly to single-stream download if a proxy blocks multi-range requests.
- **Stall Watchdog & Crash-Safe Resume**: Each connection runs a 25-second read-stall watchdog with exponential backoff auto-retry. Segmented cursors are persisted to `.segments.json` so you can pause, lose Wi-Fi, or close the window and resume from the exact byte offset later.
- **Cross-Version Splice Guard**: Validates `ETag` / `If-Range` across every segment. If OpenAI publishes a new release while your download is paused, stale segments are discarded automatically so two versions are never spliced together.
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
  - Requests one-time elevation when Windows requires admin rights (`0x80073D28` for packaged sandbox service registration, `0x80073CFD` to unlock `AllowAllTrustedApps`, or to automatically restore disabled `AppXSvc` / `ClipSVC` services);
  - **Cross-account elevation safety**: When a standard user elevates with a separate administrator account, stages the package in `%ProgramData%` with secondary signature verification and provisions machine-wide without polluting the administrator's personal profile or re-downloading 700 MB.
- **Clean Uninstaller**: Remove only the app package (keeping login session & chats) or wipe `%LOCALAPPDATA%` data completely in one click.
- **Native Windows 11 Fluent 2 Bilingual UI**: Built with Rust, Tauri v2, and Fluent UI React v9 (~6.0 MB portable single `.exe`, ~2.2 MB NSIS setup). Auto-adapts to **English / Simplified Chinese** and system light/dark themes without startup white flash, with automatic PII username redaction in diagnostic logs.

### 5. Optional Scheduled Auto-Update (Off by Default)
Configure under **Settings → ChatGPT Auto-Update**:
- **Off**: Check only when you launch the installer;
- **Notify me**: Checks OpenAI's CDN daily via a standard-privilege Windows Scheduled Task and pops up when a new version is available;
- **Download & install automatically**: Downloads, verifies, and updates silently in the background — **never force-closes an active ChatGPT window** (prompts cleanly instead if ChatGPT is running or elevation is required).

---

## Quick Start

1. Pick any installation method:
   - **WinGet** ([track package status](https://winget.zktww.cn/p/zktww.ChatGPTInstaller)):
     ```powershell
     winget install zktww.ChatGPTInstaller
     ```
   - **Portable `.exe` (Recommended)**: Download `chatgpt-installer.exe` from [GitHub Releases](../../releases) or the [Official Website](https://installer.zktww.cn/en/) and run directly — zero installation required.
   - **NSIS Setup Wizard**: Download `chatgpt-installer_x.x.x_x64-setup.exe` from [GitHub Releases](../../releases) (creates Start Menu shortcuts).
   - **One-Line PowerShell Verified Launch** (verifies SHA-256 against `SHA256SUMS.txt` before execution and avoids browser Mark-of-the-Web flags):
     ```powershell
     $f="$env:TEMP\chatgpt-installer.exe"; curl.exe -fL https://github.com/zktww/chatgpt-installer/releases/latest/download/chatgpt-installer.exe -o $f; if($LASTEXITCODE -eq 0 -and ((curl.exe -fsSL https://github.com/zktww/chatgpt-installer/releases/latest/download/SHA256SUMS.txt) -split '\s+') -contains (Get-FileHash $f).Hash){Start-Process $f}else{throw "SHA-256 verification failed"}
     ```
2. Launch the app to run the guided check, download, verification, and installation wizard — or drag a local `.msix` file onto the window for offline verification and installation.

> **Note on Windows SmartScreen on First Launch**:
> Because this is a free, independent open-source project without a paid commercial EV code-signing certificate, Windows Defender SmartScreen may show *"Windows protected your PC"* on first double-click:
> - **Option 1**: Click **More info → Run anyway**;
> - **Option 2**: Right-click `chatgpt-installer.exe` → **Properties** → check **Unblock** at the bottom → **OK**, or use the PowerShell command above.

### Headless CLI Mode (Scripts & Enterprise Deployment)

```powershell
# Check installed vs latest official CDN version (exit codes: 0=up-to-date, 10=update available/not installed, 1=error)
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--check").ExitCode

# Headless parallel download, 4-step signature check, and silent install/update (exit codes: 0=ok, 2=action/UAC needed, 1=error)
# Optional flags: --force-close, --local-msix="D:\ChatGPT-x64.msix", --pkg-dir="D:\Cache"
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--install","--silent").ExitCode
```

---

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
> - Diagnostic logs are stored at `%LOCALAPPDATA%\com.github.chatgpt-installer\installer.log`.

---

## Project Structure

```text
chatgpt-installer/
├── index.html                # Vite entry point
├── website/                  # Bilingual responsive website (installer.zktww.cn)
├── src/                      # React 19 + TypeScript + Fluent UI v9
│   ├── App.tsx               # App shell, step navigation, drag-drop overlay & footer
│   ├── Screens.tsx           # Welcome, check, download, verify, install & result views
│   ├── SettingsDialog.tsx    # Cache folder, package retention, auto-update, language & logs
│   ├── i18n.ts               # Bilingual dictionary (English & Simplified Chinese)
│   ├── installer.ts          # State machine & async IPC orchestration
│   ├── backend.ts            # Strongly-typed Tauri command & event bindings
│   └── demo.ts               # Browser preview mock backend
└── src-tauri/
    ├── src/
    │   ├── main.rs           # Tauri entry, UAC argument passthrough & single-instance lock
    │   ├── cmds.rs           # IPC commands, local MSIX handling & dual-source update check
    │   ├── i18n.rs           # Windows UI locale detection & backend bilingual helpers
    │   ├── constants.rs      # OpenAI official CDN endpoints & certificate constants
    │   ├── env_check.rs      # OS build, physical CPU arch, dual-drive space & CDN check
    │   ├── download.rs       # 4-connection parallel Range engine, checkpoints & watchdog
    │   ├── verify.rs         # 4-step Authenticode signature, CA chain & manifest check
    │   ├── install.rs        # MSIX deployment, 1ms registry version lookup & uninstaller
    │   ├── elevate.rs        # RunAs elevation & UAC cancellation handling
    │   ├── autoupdate.rs     # Optional scheduled daily update check & background updater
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

## Common Error Codes

| Code | Meaning | Automatic Handling / Resolution |
| :--- | :--- | :--- |
| `0x80073D02` | ChatGPT is currently running | Detected before deployment with an in-app confirmation dialog; click **Close & Install** to close cleanly and upgrade |
| `0x80073CFD` | App sideloading is disabled | Click **Continue** — the installer requests elevation once, enables `AllowAllTrustedApps`, and retries automatically |
| `0x800B0109` | Untrusted certificate chain | Corrupted package or missing Windows root certs; click **Retry** to discard and re-download |
| `0x80073D28` | Package requires admin rights | Initial registration of the packaged sandbox service requires UAC; click **Continue** to elevate and resume |
| `0x80070070` / `0x80073CF4` | Insufficient `C:` drive space | Windows unpacks ~2 GB into `C:\Program Files\WindowsApps` even when downloading to another drive; free up space on `C:` |
| `0x80073CF9` / `0x80070422` | Deployment service disabled | Open `services.msc` and set `AppXSvc`, `ClipSVC`, and `Windows Update` to **Manual**, then retry |
| `VERIFY_COMPONENT_ERROR` | System verification module failed to load | Launch directly from File Explorer (avoiding polluted terminal `PSModulePath`) or run `sfc /scannow` as Administrator |
| `NEED_ELEVATION` | Elevation needed | Click **Continue** to relaunch elevated and resume seamlessly from the current step |
| `UAC_CANCELLED` | UAC prompt cancelled | Click **Retry** and approve the Windows UAC prompt |

---

## Privacy Policy & Disclaimer

**This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.**

- **100% Local Execution**: Zero backend servers, zero user accounts, zero analytics, and zero telemetry.
- **Transparent Network Requests**: Connects directly to OpenAI's official CDN (`https://persistent.oaistatic.com/codex-app-prod/` for `ChatGPT-x64.msix`, `ChatGPT-arm64.msix`, and `ChatGPT-License.xml` during machine-wide provisioning) only when checking updates, checking environment connectivity, or downloading packages (plus once daily if you explicitly enable Scheduled Auto-Update). On startup, it checks the public release version endpoint (`https://installer.zktww.cn/api/latest` with fallback to GitHub Releases `HEAD`) for new versions of the installer itself, which can be disabled anytime under **Settings → Installer Update Alerts**.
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
