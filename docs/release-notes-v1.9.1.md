# ChatGPT 安装助手 v1.9.1

本次更新重点优化了**国内 CDN 冷回源与跨境限速环境下的多线程下载速度与稳定性**，修复了单连接速率较低或新包刚上架回源时每 30 秒被总时长上限中断降速的问题。经常在国内直连环境或代理规则分流模式下更新 ChatGPT 的用户建议升级。已安装的 ChatGPT 可继续使用，无需卸载。

**[下载便携版](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer.exe)** · [下载安装向导版](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer_1.9.1_x64-setup.exe) · [SHA-256 校验清单](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/SHA256SUMS.txt)

## 主要优化与修复

- **移除大文件连接 30 秒总墙钟时长截断**。显式关闭底层阻塞下载客户端默认的 30 秒全请求总时长限制，统一交由 25 秒逐块空闲断流看门狗（`TimeoutReader`）检测静默假死；当遇到新版本刚上架国内边缘 CDN 冷回源或慢速网络时，只要持续有数据到达即可稳定传输直至完成，不再每 30 秒被误判超时重连。
- **启用独立 `HTTP/1.1` 多 TCP 并发连接**。双源（OpenAI CDN 与 Microsoft Store）大文件分片下载强制使用 `HTTP/1.1` 连接池，避免边缘节点在 `HTTP/2` 下将 8 个工作线程多路复用到同一条受限 TCP 连接上，真正建立 8 条独立 TCP 连接叠加带宽并同步触发冷节点多区块并行回源预热。
- **细化 `8 MiB` 分片调度与并发保护**。将 700–900 MB 安装包的并发度拉满至 8 路，分片粒度由 `32 MiB` 细化为 `8 MiB`（兼容已有 `.segments.json` 续传进度），快连接可持续抢占剩余区块以消除慢分片拖尾；单轮已稳定传输超过 `4 MiB` 后若偶发瞬断重连，不再永久减半并发连接数。详见[部署指南](https://github.com/zktww/chatgpt-installer/blob/v1.9.1/docs/enterprise-deployment.md)。

两个助手 EXE 均未附带 Windows 发布者签名。请先核对来源和同版 SHA-256 清单。升级便携版时，退出旧助手后替换 EXE。安装向导版可直接运行新版安装程序。

## English

This patch release significantly improves **multi-connection download speed and stability over per-connection throttled CDN edges and cold-cache origin backhauls**, fixing premature 30-second segment cutoffs on slower links. We recommend upgrading if you download or update ChatGPT in mainland China or over throttled/high-latency networks. You can leave ChatGPT installed.

**[Portable helper](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer.exe)** · [Setup wizard](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer_1.9.1_x64-setup.exe) · [SHA-256 checksums](https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/SHA256SUMS.txt)

- **Eliminate 30-second wall-clock segment cutoffs.** Explicitly disables `reqwest::blocking`'s default 30-second total request deadline on streaming package clients, delegating stall detection solely to the 25-second per-chunk `TimeoutReader` watchdog (`HEAD`, range probes, and license fetches retain dedicated request timeouts). Active slow streams and cold CDN cache fills now run uninterrupted without resetting every 30 seconds.
- **Independent `HTTP/1.1` multi-TCP connections.** Forces `HTTP/1.1` across both OpenAI CDN and Microsoft Store download pools so 8 workers open 8 independent TCP sockets instead of multiplexing onto a single throttled `HTTP/2` TCP connection, multiplying throughput and parallelizing cold edge cache warming.
- **Fine-grained `8 MiB` range scheduling and concurrency preservation.** Uses all 8 workers on 700–900 MB packages and reduces range units from `32 MiB` to `8 MiB` (while remaining backward-compatible with existing `.segments.json` checkpoints) to minimize straggler tail latency. Transient retries after transferring at least `4 MiB` no longer permanently halve active worker concurrency. See the [deployment guide](https://github.com/zktww/chatgpt-installer/blob/v1.9.1/docs/enterprise-deployment.md).

Both helper EXEs are unsigned. Verify the source and compare the file with the matching SHA-256 checksum. Close the portable helper before replacing its EXE, or run the new setup wizard.

[完整变更 / Full changelog](https://github.com/zktww/chatgpt-installer/compare/v1.9.0...v1.9.1)
