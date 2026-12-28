# ChatGPT 安装助手 v1.10.2

本次更新大幅缩短了**弱网单源挂起时的环境检测与选源耗时（从 `32–60 秒` 降至 `~3 秒`）**以及 **ChatGPT 运行中升级的关闭确认等待（从 `~5.8 秒` 降至 `~0.47 秒`）**，将 800+ MB 下载期间 WebView2 进度条重绘单核 CPU 占用从 **`~45%` 降至 `~2.3%`**，并修复了查版缓存过期且商店响应较慢时可能重复下载已装版本的问题。建议所有 Windows 用户升级。已安装的 ChatGPT 可继续正常使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/chatgpt-installer_1.10.2_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/SHA256SUMS.txt)

## 主要性能优化与修复

- **交互式双源 3 秒宽限与慢源防漏版/防重下保护**。在向导环境检测与首次下载中，任一官方源（OpenAI CDN 或 Microsoft Store）成功返回后仅再等待另一源 3 秒，并在 10 秒内跨步骤短时复用超时结果，避免单源不可达时卡顿 30–60 秒。按 `x64` 与 `ARM64` 分别记录进程内已知最高版本：只有快源版本严格高于本机已装版本且不低于已知最高版本时才直接采用，否则自动补等慢源，杜绝漏掉商店新版或重复下载已装版本；首选源在零进展前失败时也会自动补查备用源，完整包复用等待期间同样支持随时暂停。续传、指定版本、安装诊断与命令行查版保持完整探测。
- **升级前提前询问关闭应用 + 并行预热 AppX 注册查询**。一键更新且检测到 ChatGPT 正在运行时，若包清单、注册表与 AppX 均确认为旧版升新版，提前在 `~470ms` 弹出关闭确认（无需先花 `5.8s` 验完整个大包才提示），用户确认关闭后在部署前**仍执行完整四重数字签名与摘要校验**；取消确认后返回重验会停留在校验页供人工复核。验签期间后台并行预热隐藏 PowerShell 的 `Appx` 模块，待验签完成后立即读取最新注册状态。
- **下载进度条 CPU 降载与原生 Win32 SID / 并发查版加速**。移除下载卡片进度条在 `200ms` 高频进度事件下的 `300ms` CSS 宽度过渡重绘，WebView2 单核 CPU 占用由 `~45%` 降至 `~2.3%`。计划任务名称改用原生 Win32 `GetTokenInformation` 读取当前用户 SID（从 `~165ms` 降至 `29µs`）；手动查版与助手自身更新签名检查改为并行执行并缓存明确签名状态。
- **官网无版本号直链边缘缓存复用与三档响应式截图**。官网 `/dl/*` 无版本号直链自动复用 1 年不可变边缘二进制缓存并共享三级版本源回退，新增根路径 `/chatgpt-installer.exe` 容错跳转、`/api/latest` 边缘 `stale-while-revalidate` 后台异步刷新及 `720w / 1120w / 1880w` 响应式 WebP 首页截图（移动端首屏图片体积下降 61%）。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，可在旧版「设置 → 助手更新」直接高速下载并自动校验，退出旧助手后替换 EXE；安装向导版可直接运行新版安装程序。

## English

This performance and responsiveness release cuts **single-source network hang waits during environment checks and source selection from `32–60 s` down to `~3 s`**, reduces **running-app close confirmation latency during upgrades from `~5.8 s` to `~0.47 s`**, lowers **WebView2 download progress CPU usage from `~45%` of a core to `~2.3%`**, and prevents slow Store catalog responses from re-downloading an already-installed release. Recommended for all Windows users. You can keep ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/chatgpt-installer_1.10.2_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.2/SHA256SUMS.txt)

- **3-second interactive source grace period & slow-source version guard.** Interactive environment checks and fresh unpinned downloads wait at most 3 seconds for the second official source once one succeeds, briefly sharing connection timeouts across wizard steps instead of stalling for 30–60 seconds. Tracks the highest version seen per architecture (`x64` / `ARM64`) in memory and automatically waits for the slower source whenever a partial result is not newer than the installed app or trails a previously seen release, while also rescuing the alternate source on zero-progress failures and allowing pauses during cached-package checks. Resumes, pinned versions, diagnostics, and CLI checks continue running complete probes.
- **Early running-app upgrade prompt & parallel PowerShell AppX pre-warming.** When ChatGPT is running during an interactive upgrade and the manifest, registry, and AppX all confirm an older installed version, the close prompt now appears in `~470 ms` before full package hashing, while **full 4-step Authenticode & digest verification still runs prior to deployment** once confirmed (cancelling and re-checking stops cleanly on the verification review screen). Pre-warms a gated PowerShell `Appx` session alongside verification to read post-verification registration state immediately.
- **WebView2 progress repaint elimination & native Win32 SID / parallel checks.** Disables Fluent UI's perpetual `300 ms` CSS width transition against `200 ms` download progress ticks (`~45% → ~2.3%` single-core CPU), reads the scheduled task user SID natively via Win32 `GetTokenInformation` (`~165 ms → 29 µs`), and overlaps manual update checks with cached self-signature queries.
- **Edge-cached unversioned `/dl/*` downloads & responsive WebP screenshots.** Unversioned `/dl/*` links on `installer.zktww.cn` now resolve through the 3-tier release lookup and reuse the 1-year immutable Cloudflare Edge binary cache, alongside root `/chatgpt-installer.exe` redirects, edge `stale-while-revalidate` metadata refresh, and `720w / 1120w / 1880w` responsive WebP hero images (61% smaller mobile hero payload).

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.10.1...v1.10.2)
