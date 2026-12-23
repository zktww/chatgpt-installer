# ChatGPT 安装助手 v1.10.1

本次更新重点修复了 **800+ MB 大体积 MSIX 多线程并发下载在中途偶发单连接断流时掉速至 `0.1–0.2 MB/s` 的问题**：将单分片网络瞬断隔离在当前工作线程内部原地续传（不再连坐中断其余 7 个健康连接），引入基于净进度水位线的滑动重试窗口与并发连接数阶梯自愈，并加固稀疏分片探测保护。建议所有 Windows 用户升级。已安装的 ChatGPT 可继续正常使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/chatgpt-installer_1.10.1_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/SHA256SUMS.txt)

## 主要优化与修复

- **单分片独立原地重连，告别“一断全断”掉速**。在 8 路并发分片下载（OpenAI CDN / Microsoft Store）中，当单个工作线程遇到 25 秒响应头/正文静默超时、TCP 提前断流或 `5xx / 408 / 429` 瞬时错误时，仅由**当前分片线程**在本地执行指数退避（`1s → 2s → 4s`，每 `50ms` 响应暂停或全局取消）并从最新游标 `Range: bytes=<cursor>-<end>` 原地续传（分片每推进 `≥ 256 KiB` 自动重置本地重试计数），**其余 7 个健康连接全程保持满速流式传输**，彻底消除因频繁销毁连接池与 TCP 拥塞窗口导致的中途骤降。
- **并发连接数阶梯自愈与商店签名刷新保并发**。当整轮网络剧烈抖动触发并发连接数折半（如 `8 → 4 → 2`）后，只要后续单轮稳定传输达到 `≥ 4 MiB`，并发数将自动阶梯恢复回 `8` 路上限，不再单向锁定在低并发或单线程；微软商店临时签名链接（`401 / 403`）自动刷新续传时保持原有并发连接数不变。
- **滑动进度重试窗口，避免 800+ MB 大包误触重试上限**。将固定 8 次累计重试上限升级为基于净进度水位线的滑动窗口：每新增 `≥ 4 MiB` 落盘净进度即自动重置窗口重试计数，同时保留连续无进展 `3` 次上限与全局硬上限，既确保跨境弱网下的超大安装包能稳定跑完，又防止异常服务端无限循环。
- **稀疏检查点探测保护，防止误降级单流丢弃分片**。将并行探测（`HEAD` / `Range: bytes=0-0`）的重试判定由累计重试次数改为**当前连续无进展重试次数**，避免大文件在中途经历过数次有进展的重连后，因单次探测超时被误判为不支持 `Range` 而永久退化为单流并截断非连续分片。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，可在旧版「设置 → 助手更新」直接高速下载并自动校验，退出旧助手后替换 EXE；安装向导版可直接运行新版安装程序。

## English

This performance and resilience release fixes **mid-download speed drops (`0.1–0.2 MB/s`) during 800+ MB parallel MSIX transfers** by isolating transient socket stalls and resets to the affected segment worker, adding automatic concurrency recovery and a high-water sliding retry window, and protecting sparse checkpoints during transient probes. Recommended for all Windows users. You can keep ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/chatgpt-installer_1.10.1_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.10.1/SHA256SUMS.txt)

- **Per-segment local reconnects without tearing down healthy workers.** When a single parallel worker hits a 25-second header/chunk stall, early TCP EOF, or retryable `5xx / 408 / 429` response, only that worker backs off locally (`1s → 2s → 4s`, checking pause/abort signals every `50ms`) and reconnects from its latest byte cursor (`Range: bytes=<cursor>-<end>`, resetting its local counter every `256 KiB` gained) while the other 7 workers keep streaming at full TCP congestion window speed.
- **Automatic concurrency self-recovery.** If severe link instability temporarily halves active connections (`8 → 4 → 2`), subsequent rounds transferring `≥ 4 MiB` step concurrency back up toward `8` instead of remaining permanently throttled; Microsoft Store temporary SFS URL refreshes (`401 / 403`) preserve full concurrency.
- **High-water sliding retry budget for 800+ MB packages.** Resets the 8-retry window whenever net saved progress advances the high-water mark by `≥ 4 MiB`, preventing large transfers on lossy cross-border links from hitting an artificial lifetime retry ceiling while keeping strict bounds on zero-progress or flip-flopping servers.
- **Sparse checkpoint probe protection.** Evaluates parallel target probe retries against *consecutive* zero-progress failures rather than cumulative lifetime retries, ensuring existing `.segments.json` sparse downloads never falsely fall back to single-stream truncation on a transient probe hiccup.

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.10.0...v1.10.1)
