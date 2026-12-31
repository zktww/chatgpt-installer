# <img src="src-tauri/icons/icon.png" width="34" height="34" align="top" alt="" /> ChatGPT 桌面版安装助手 (ChatGPT Desktop Installer)

独立开源的 Windows 安装助手。自动比对 OpenAI 官方 CDN 与 Microsoft Store 双官方源的最新版 ChatGPT 桌面应用，在本机完成四重数字签名校验后安装或更新，无需打开微软商店客户端。助手与 OpenAI、Microsoft 无隶属关系。

[![官网](https://img.shields.io/badge/官网-installer.zktww.cn-0f8f6e)](https://installer.zktww.cn) [![Release](https://img.shields.io/badge/release-v1.11.1-0f8f6e)](../../releases) [![Downloads](https://img.shields.io/github/downloads/zktww/chatgpt-installer/total?color=0f8f6e&label=downloads&cacheSeconds=3600)](../../releases) [![WinGet](https://winget.zktww.cn/badge/pkg/zktww.ChatGPTInstaller.svg)](https://winget.zktww.cn/p/zktww.ChatGPTInstaller) ![License](https://img.shields.io/badge/license-MIT-green) ![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(x64%20%26%20ARM64)-blue) ![Size](https://img.shields.io/badge/便携版-~6.9MB%20单文件-0f8f6e)

**简体中文** · [English](README_EN.md) · [官方网站](https://installer.zktww.cn/?lang=zh) · [安装指南](https://installer.zktww.cn/?lang=zh#guides) · [高速下载便携版 (.exe)](https://installer.zktww.cn/dl/chatgpt-installer.exe) · [GitHub Releases](../../releases) · [快速开始](#快速开始普通用户) · [常见错误码](#常见错误码速查) · [问题反馈](../../issues)

**[v1.11.1 更新说明](docs/release-notes-v1.11.1.md)** · 稳定性小版本：主页版本卡片不再显示冗余的单源提示，官方源失败时给出具体原因（超时、代理、DNS、HTTP 状态）并写入诊断日志，微软商店目录查询更稳。v1.11.0 起支持 Ed25519 签名的应用内一键原位自更新与原生 ARM64 助手（[v1.11.0 更新说明](docs/release-notes-v1.11.0.md)）。

![安装助手首页，提供分步安装、安装本地包、仅下载和一键安装](website/assets/screenshot-home.png)

*截图使用演示数据。左下角是助手版本，页面中间是 ChatGPT 桌面应用的版本。*

---

## 快速开始（普通用户）

1. 选一种方式获取助手。首次使用推荐便携版。
   - **[下载 x64 便携版](https://installer.zktww.cn/dl/chatgpt-installer.exe)**（约 7.1 MB，绝大多数 Intel / AMD 电脑适用）· **[下载 ARM64 便携版](https://installer.zktww.cn/dl/chatgpt-installer-arm64.exe)**（约 6.4 MB，骁龙 / Surface 等 ARM64 电脑原生运行）。
   - **[下载 x64 安装向导版](https://installer.zktww.cn/dl/chatgpt-installer-setup.exe)** · **[下载 ARM64 安装向导版](https://installer.zktww.cn/dl/chatgpt-installer-arm64-setup.exe)**（约 2.4 MB，安装后可从开始菜单打开助手）。
   - **WinGet 首次入库审核中**。请先使用上方的下载链接。[查看审核进度](https://github.com/microsoft/winget-pkgs/pull/482214)。
   - **PowerShell 下载并核对同版本 SHA-256 后启动**
     ```powershell
     $v=(Invoke-RestMethod 'https://installer.zktww.cn/api/latest?installer=1').version; if($v -notmatch '^\d+\.\d+\.\d+$'){throw 'Release unavailable'}; $b='https://installer.zktww.cn/dl'; $f="$env:TEMP\chatgpt-installer.exe"; curl.exe -fL "$b/chatgpt-installer.exe?version=$v" -o $f; if($LASTEXITCODE -ne 0){throw 'Download failed'}; $s=curl.exe -fsSL "$b/SHA256SUMS.txt?version=$v"; if($LASTEXITCODE -eq 0 -and $s -contains "$((Get-FileHash $f).Hash)  chatgpt-installer.exe"){Start-Process $f}else{throw 'SHA-256 verification failed'}
     ```
2. 双击运行，按需求选择入口。
   - **一键安装 / 一键更新** 会自动检测环境、下载、校验并安装。关闭正在运行的应用、提权或修复系统设置前会等待确认。
   - **分步安装** 允许逐步检查环境和校验结果。也可直接拖入本地 .msix 文件。
   - **仅下载** 会保留通过校验的 .msix 并提供打开目录的按钮，不执行安装，也不修改长期保留偏好。可先在设置中更改下载目录。
   - **打开 ChatGPT** 在已安装且没有明确更新时优先显示。即使远端查版失败，也可以尝试打开本机应用。
   - **继续任务** 会复查上次任务。若中断的是安装，会再次等待你确认。

> **运行前** 请核对下载来源，对照[同一版本发布页](https://github.com/zktww/chatgpt-installer/releases)的 `SHA256SUMS.txt` 校验 EXE。来源不明或摘要不符请勿运行。便携版只表示助手自身免安装，ChatGPT 仍需注册到 Windows 并登录你的账号。
>
> **架构支持**　助手自身现已原生提供 **Windows x64** 与 **Windows ARM64** 双架构版本；无论运行哪种助手，都会按机器真实物理 CPU 架构自动匹配对应的原生 x64 或 ARM64 版 ChatGPT。
>
> **从旧版升级助手** 时，v1.11.0 起普通权限下的便携版和安装向导版均可在「设置 → 助手更新」一键核验 Ed25519 发布签名（`SHA256SUMS.sig`）与 SHA-256 后原位升级（v1.10.x 及更早旧版请先手动下载替换一次至 v1.11.0），无需卸载 ChatGPT。四个助手 EXE 暂未附带 Windows 发布者签名，Windows 可能提示“未知发布者”。助手会另外检查 ChatGPT 安装包的签名。
>
> [SmartScreen 提示与文件校验](https://installer.zktww.cn/guides/smartscreen/) · [升级指南](https://installer.zktww.cn/guides/update/)

---

## 我们解决了哪些问题？

### 1. 双官方源直连（OpenAI CDN + Microsoft Store），第一时间更新官方最新版
- **双源查版与自动择优**：同时查询 OpenAI 官方 CDN（`persistent.oaistatic.com/codex-app-prod/`）与 Microsoft Store 官方目录（`displaycatalog.mp.microsoft.com`，ProductId `9PLM9XGG6VKS`，严格过滤正式版 `OpenAI.Codex` 主包并排除 Beta 与框架依赖），按四段整数版本号选择较高版本。版本相同时，新下载优先使用 OpenAI CDN，续传优先使用原来源。仅一个来源可用时，助手会标明核对范围。
- **零中转直连与 SHA-256 完整性核验**：商店源通过微软官方 SFS 接口解析临时分发地址并强制映射至 HTTPS 交付域名（`*.sf.tlu.dl.delivery.mp.microsoft.com`），落盘前严格核对目录与 SFS 双端一致的 SHA-256 摘要，不做任何二次打包、不经过任何第三方服务器。
- **版本对比与原位更新**：与本机已安装版本精确比对，绝不自动降级。发现新版时一键覆盖升级（使用 `Add-AppxPackage`，不主动清理应用数据，更新后可能需要重新登录）。

### 2. 多线程分段并发加速 + 断点续传 + `If-Range` 防串包
- **自适应并发下载**：根据包大小分配最多 8 个并发请求，空闲连接继续领取 `8 MiB` 分片。单连接瞬断或超时仅在该分片线程内原地重连，不打断其余健康连接；若整轮波动降并发，后续稳定推进 `≥ 4 MiB` 时自动阶梯恢复并发并重置滑动重试窗口。单连接回退仅复用首个缺口之前的有效数据。
- **随时暂停与续传**：分段进度实时落盘保存，支持手动暂停、25 秒断流看门狗自动重连以及关闭软件后下次精确续传，实时显示下载速度与预计剩余时间（ETA）。
- **跨版本续传保护**：OpenAI 官方源默认锁定不可变版本直链 `releases/<version>/...`，下载途中上游发版不会中断当前传输；暂停期间若上游推送新版，已下载达真实包体积 ≥50%（且高于本机已装版本）的分片会先完成当前版本安装，否则自动切换拉取完整新版，**绝不会把新旧两个版本的分片拼成损坏包**。
- **自定义缓存目录与保留离线包**：可在右上角「设置 → 下载目录」将安装包缓存改到 D 盘等非系统盘，并可开启「安装完成后保留 `.msix` 安装包」以便离线备份或拷贝给其他电脑。

### 3. 安装前四重本地安全验签（支持拖入本地 `.msix` 离线验签安装）
在线下载完成后或**在首页点击「安装本地包…」/ 直接将 `.msix` 文件拖入窗口**时，均强制在本地完成四项核验，任一不通过立即拦截并拒绝安装（外部本地文件安装后不会删除原文件）：
1. **Authenticode 数字签名完整性**：调用系统 `Get-AuthenticodeSignature` 验证签名状态必须为 `Valid`（防传输损坏或篡改）；
2. **发布者精确匹配**：签名证书 `Subject` 必须精确匹配 OpenAI 官方发布者 ID（`CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B`）；
3. **微软根证书链核验**：证书颁发者（`Issuer`）必须为 Microsoft Corporation 的 Marketplace 代码签名 CA（防伪造自签名证书）；
4. **MSIX 包内部清单校验**：直接解析 MSIX 内部 `AppxManifest.xml`，核对包身份（`OpenAI.Codex`，官方 ChatGPT 桌面版的包名）、发布者与目标 CPU 架构一致。

### 4. 环境诊断与按需修复
- **物理 CPU 原生架构识别**：通过 Win32 `IsWow64Process2` 识别机器真实的物理架构。哪怕在 Surface / 骁龙 X Elite 等 **ARM64 设备**上以 x64 模拟模式运行本安装器，也会自动匹配并下载原生 `ARM64` 版本的 ChatGPT。
- **最小权限原则 + 跨账号 UAC 无缝接力**：
  - 默认以普通用户权限安装，不弹 UAC；
  - 需要管理员权限时先请求提权。修复本地旁加载或恢复部署服务前会再次确认，安装助手不会改写组织策略。静默模式如需人工处理会返回退出码 2。
  - **跨账户提权**。如果使用另一个管理员账户通过 UAC，助手会说明整机预置会影响哪些用户。确认后才会继续，原账户可能需要重新登录。只想为自己安装时，请退出并用原账户重新打开助手。
- **卸载结果复查**：卸载会移除所有用户的 ChatGPT、整机预置和本地数据（含登录状态）。数据无法恢复，请先备份。即使在旧版助手中取消勾选数据清理，Windows 仍会删除本地数据。卸载后会检查应用包和整机预置。
- **轻量 Windows 11 Fluent 2 双语体验**：采用 Fluent UI React v9 构建，便携单文件版约 6.9 MB（安装向导版约 2.4 MB），原生支持**简体中文 / English 双语界面**（默认跟随系统语言，支持顶部栏与设置内实时切换），自适应系统浅色 / 深色主题（首帧无白屏闪烁）；版本查询、管理员检测、CPU 架构、部署服务和磁盘空间读取均走原生 Win32 / 注册表毫秒级完成，诊断日志导出前自动脱敏隐藏本地用户名。

### 5. 可选的定时自动更新（默认关闭）
打开「设置」，在「ChatGPT 自动更新」中选择模式：
- **关闭**：只在打开本程序时检查；
- **有新版时提醒我**：按所选间隔检查官方版本，发现新版时弹出安装助手，由你决定是否更新；
- **自动下载并安装**　只在确认有更高版本时后台安装。下载前后检查手动任务、应用运行状态和自动更新设置，安装前再次确认当前账户仍注册旧版，且已验签的安装包版本与查版结果一致。遇到版本变化时保留安装包，等待下次检查。

实现方式是为当前用户注册一个普通权限的 Windows 计划任务「ChatGPT Installer AutoUpdate <用户 SID>」（每 1、3 或 7 天在本地时间 12:00 执行，错过后在用户可用时补查），本程序会复制一份到 `%LOCALAPPDATA%\com.github.chatgpt-installer\bin\` 供任务调用。切回「关闭」即删除任务与副本；卸载安装版时也会自动删除任务。

---

## 任务恢复、诊断和缓存

在「设置 → 安装诊断」中先看未通过项，再看提醒。通过项可以展开查看。解决问题后点「重新检测」，需要求助时点「预览反馈内容」。

<details>
<summary>查看诊断示例（磁盘空间不足、网络连接失败）</summary>

![演示数据：两项未通过、两项提醒、六项通过，底部可预览反馈](docs/diagnostics-zh.png)

</details>

- **意外退出后**，首页可继续上次在线任务。继续安装会重新检查、验签并等待确认。忽略任务只清除任务记录。外部本地包请重新选择。
- **设置 → 安装诊断** 会检查 DNS、代理配置、官方 CDN、系统部署和验签组件、当前用户版本与缓存。磁盘空间不足时，可选择推荐的其他本地磁盘并重新检测。
- **下载中断时**，长时间没有新数据会暂停显示速度和剩余时间。自动重连时会显示重试次数、倒计时和可续传大小。连接不支持分段时切换单连接，如果源包变化导致进度失效，界面会说明重下原因。
- **预览反馈内容** 可从错误页或「设置 → 安装诊断」打开。默认只列步骤、版本、错误码或检查状态。可按需选择本次日志、含历史的近期日志，或在安装诊断中选择 JSON 详情。分享前可以编辑，点击「复制预览内容」只写入剪贴板。
- **设置 → 安装包与缓存** 可查看 x64 和 ARM64 包、已有分片和缓存占用，限制合计下载速度，重新验签，或确认后删除指定缓存。仅本机架构可安装。导出离线套件时会联网获取授权文件。
- **设置 → 更新历史** 保留最近 30 条本地记录。计划任务在远端版本不确定时最多补查一次，下载网络失败后最多追加一次延时重试。不会自动处理需要用户确认的系统修复。
- **安装助手自身更新** 需要用户主动操作。普通权限下的便携版与安装向导版均会核验官方 Ed25519 发布签名（`SHA256SUMS.sig`，绑定目标版本号与校验清单）及文件 SHA-256（若当前程序带有效 Authenticode 签名则同时校验签名者一致性），并自动按物理架构匹配 x64 或原生 ARM64 产物。便携版替换后通过 45 秒就绪握手确认界面正常，成功后自动清理临时备份目录，失败则校验原备份摘要后自动回滚；向导版通过 `/UPDATE /S /D=<目录>` 静默覆盖升级，支持前置失败无损重开与中途失败自动还原程序、卸载器及注册表版本号。提权会话或计划任务副本请从发布页手动更新。此还原仅针对助手。

### 命令行静默部署（脚本 / 企业运维）

企业可通过现有终端管理工具分批运行助手。详见[企业部署指南](docs/enterprise-deployment.md)和 [PowerShell 示例](scripts/deploy.ps1)。`--scope=user` 为当前用户注册，`--scope=machine` 需要管理员权限并复查整机预置，用户登录后应另行验证。请用 `--help` 确认当前构建包含所需参数。

安装器同时支持无界面命令行模式（在 PowerShell 中建议配合 `Start-Process -Wait -PassThru` 获取退出码）：

```powershell
# 诊断当前电脑
.\chatgpt-installer.exe --diagnose --json | ConvertFrom-Json

# 导出 ARM64 离线套件，供目标电脑单独部署
.\chatgpt-installer.exe --export-offline --arch=arm64 --pkg-dir=D:\Cache --json | ConvertFrom-Json

# 独立示例，在本机为当前用户在线安装，不使用上面的离线套件
.\chatgpt-installer.exe --install --silent --scope=user --log-file=D:\install.jsonl --json | ConvertFrom-Json

# 仅下载并验签，不安装
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--download-only","--pkg-dir=D:\Cache").ExitCode

# 查询版本并输出 JSON（可用于自动化脚本）
.\chatgpt-installer.exe --check --json | ConvertFrom-Json

# 无界面检查本机与云端版本（退出码：0=已是最新，10=有新版或未安装，1=失败）
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--check").ExitCode

# 无界面并发下载、四重验签并静默安装/升级（退出码：0=完成，2=运行中或需提权，1=失败）
# 可追加 --force-close 自动关闭运行中的 ChatGPT，或 --local-msix="D:\ChatGPT-x64.msix"
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--install","--silent").ExitCode
```

---

## v1.9 – v1.10 核心更新与机制

- **助手应用内升级与边缘加速**。安装向导版和未确认签名的便携版可在「设置 → 助手更新」通过 6 路分片高速下载对应新版并自动核对官方 `SHA256SUMS.txt`（优先走 Cloudflare 边缘镜像 `/dl/*`，失败自动回退 GitHub Releases），一键在资源管理器定位。普通权限下有有效签名的便携版可验证后原位更新。管理员模式会引导你退出提权或查看发布说明。

- **卸载确认**。卸载前必须勾选确认删除所有用户的本地数据。提权重启或重试时需要重新确认。
- **自动更新**。本机架构的手动任务在 24 小时内优先。过期任务或时间戳晚于当前时间的任务不会阻止更新，安装成功后只清除与原记录匹配的过期任务。
- **双官方源查版与下载**。新增 Microsoft Store 官方正式版（`9PLM9XGG6VKS`）作为第二直接下载源，与 OpenAI CDN 并发比对四段版本号：更高版本优先。同版本续传时保留原来源。原来源暂时不可达时会重试两次，仍失败则保留分片，等待稍后继续。商店源全程强制 HTTPS、校验交付域名白名单与官方 SHA-256 摘要，临时签名 URL 过期自动重取续传且绝不写入日志。单源不可达时明确标注已核对范围；双源均失败时绝不误报“已是最新版”。官网 `/api/latest` 同步支持双源版本展示。
- **安装范围**。普通权限仅为当前用户安装。同账户管理员可选择「仅当前用户」或「确认整机预置」。借用其他管理员账户时只能明确确认整机预置或取消。预置后请用目标账户登录 Windows 验证。完成页会注明实际范围及是否跳过了同版本安装。
- **脚本兼容性**。省略 `--scope` 将不再自动预置。需要整机部署时请在管理员会话显式指定 `--scope=machine`。当前用户的重复部署建议指定 `--scope=user`。
- **本地文件**。选择、拖放和校验串行处理，先完成当前校验再更换文件。离开校验页后，旧结果不会覆盖新页面。
- **提权与关闭确认**。提权后会重新检查运行状态。整机操作需要关闭应用时，请确认所有登录账户都已保存工作。更新前会再次确认当前账户仍注册了旧版本。
- **检查助手更新**。即使关闭启动提醒，也能在「设置 → 助手更新」手动检查和重试。下载、发布说明和校验清单对应同一版本。计划任务副本会提示更新原助手。
- **安装诊断**。展开「助手版本与部署记录」可查看签名、权限、预置状态、上次部署范围和最近失败代码。普通权限不查询整机预置。

## v1.10.2 的下载与安装行为

- 向导环境检测与首次下载在任一官方源成功后最多再等另一源 3 秒，仅当快源版本严格高于本机已装版本且不低于本次运行已知最高版本时才直接采用，否则自动补等完整查询；续传、指定版本、诊断与 CLI 保持完整双源探测。一键更新遇到 ChatGPT 运行且确认为旧版升新版时提前提示关闭应用，确认后在安装前仍执行完整四重验签。

- 单个分片连接遇到 25 秒静默断流、提前断开或 `5xx / 408 / 429` 时仅在当前工作线程内指数退避续传，不中断其余活跃连接；每新增 `≥ 4 MiB` 净进度自动重置滑动重试窗口并在网络恢复后阶梯回升并发连接数。

- 等待响应头、探测下载源与读取正文全程配备 25 秒空闲断流超时与 200 毫秒暂停检查；改动 `.part` 前先校验 `.part.etag` 写权限与 `.segments.json` 删除权限，避免文件被占用时误清空已下载分片。

- 双源大文件下载强制使用独立 `HTTP/1.1` 多 TCP 连接与 `8 MiB` 细粒度分片（最多 8 路并发），并通过 25 秒逐块空闲看门狗替代固定总时长上限，避免国内边缘节点首次冷回源或单路限速时被中断降速。

- 并行查询 OpenAI 官方 CDN 与 Microsoft Store 正式版目录（`9PLM9XGG6VKS`），四段版本号高者优先，同版优先 OpenAI CDN。从商店源下载的分片在转正前会先核对目录与 SFS 双端一致的 `SHA-256` 摘要，若临时签名链接过期（`401`/`403`）会自动重取并在同包下续传。

- 若下载期间商店已装好同一版本，一键安装会跳过重复安装和关闭应用的提示。仍可主动选择重新安装。
- 若安装前检测到更新包版本或账户注册状态已变化，可选择“重新检查更新”。助手会保留安装包，重新查询后等待确认。
- 使用另一管理员账户提权时，助手会说明整机预置的影响，确认后才继续。仅需个人安装时，请退出并用原账户重新打开。
- 仅下载时，助手会按当前架构和服务器文件标识核对续传进度。可复用的分片按剩余字节加 64 MiB 余量检查磁盘，安装所需的系统盘空间保持不变。
- 若点击暂停时下载恰好完成，助手会保留文件，等待你主动校验和确认安装。
- 只有 ETag 变化时，助手会提示版本待确认。已安装 ChatGPT 时，一键更新还会对照验签后的实际版本，发现同版或与预期不符时暂停自动安装。
- 手动检查、`--check` 和在线静默安装会复查当前用户的 AppX 注册。已安装但无法确认更新时，在线静默安装返回 `UPDATE_UNCONFIRMED` 和退出码 1。显式指定本地包、跳过查版或整机预置的流程保持独立。

## 开发者构建

在 Windows 10 / 11 上安装 Rust stable、MSVC C++ 构建工具、WebView2 和 Node.js 20.19+（推荐 22 / 24 LTS）。依赖要求见 [Tauri v2 文档](https://v2.tauri.app/start/prerequisites/)。

```powershell
npm ci
```

### 启动开发环境

```powershell
npm run tauri dev
```

### 构建发布包

```powershell
npm run tauri -- build -- --locked
```

构建产物：
- `src-tauri/target/release/chatgpt-installer.exe` — 单文件免安装版（Windows 10/11 自带 WebView2 运行时）
- `src-tauri/target/release/bundle/nsis/*.exe` — NSIS 安装向导版

> - 运行 `npm run dev` 后，在浏览器打开 [本地演示](http://127.0.0.1:1420) 可使用模拟数据预览向导。
> - 运行 `npm test` 执行前端状态机与双语字典单元测试；运行 `npm run build` 检查 TypeScript 并生成 `dist/`。Windows 原生检查使用 `cargo test --locked --manifest-path src-tauri/Cargo.toml`。
> - 诊断日志保存在 `%LOCALAPPDATA%\com.github.chatgpt-installer\installer.log`。原始日志仅供本机排查。预览导出时会隐藏常见用户目录、网络共享名称和链接中的凭据及查询参数。仍请检查文件名和其他个人信息。

---

## 项目结构

```text
chatgpt-installer/
├── index.html                # Vite 页面入口
├── website/                  # 双语响应式官网 (installer.zktww.cn)
├── src/                      # React + TypeScript + Fluent UI v9
│   ├── App.tsx               # 应用布局、步骤导航、拖放蒙层与操作栏
│   ├── Screens.tsx           # 安装、校验、下载与结果页面
│   ├── FeedbackPreview.tsx   # 反馈摘要、日志选择与复制前编辑
│   ├── DiagnosticsPanel.tsx  # 安装诊断、问题排序和重新检测
│   ├── ToolsPane.tsx         # 缓存、更新历史和助手升级
│   ├── SettingsDialog.tsx    # 下载目录、保留离线包、自动更新、语言与诊断日志
│   ├── i18n.ts               # 前端中/英双语词典与语言检测
│   ├── installer.ts          # 安装向导状态与异步流程
│   ├── backend.ts            # 类型化的 Tauri 命令与事件
│   └── demo.ts               # 浏览器演示的模拟后端
└── src-tauri/
    ├── src/
    │   ├── main.rs           # Tauri 入口、跨账号提权参数透传、单实例锁
    │   ├── cmds.rs           # 前端 IPC 命令与本地包管理
    │   ├── cmds/             # 诊断日志和更新检查
    │   ├── i18n.rs           # 后端系统界面语言识别与双语辅助
    │   ├── constants.rs      # OpenAI 官方 CDN 地址与签名证书常量
    │   ├── env_check.rs      # 系统版本、原生架构、双盘空间与双源网络检测
    │   ├── cdn.rs            # OpenAI CDN 连接池与短期 HEAD 缓存
    │   ├── store.rs          # Microsoft Store 官方目录/SFS 解析与双源选版
    │   ├── transfer.rs       # 图形界面、命令行、计划任务共用的下载流程
    │   ├── deployment.rs     # 安装检查、系统修复确认、提权暂存与清理
    │   ├── maintenance.rs    # 任务恢复、缓存清理、离线导出与历史记录
    │   ├── diagnostics.rs    # 诊断报告与下载目录建议
    │   ├── self_update.rs    # 签名便携版升级
    │   ├── download/         # 并发与单连接传输、读取超时与测试
    │   ├── download.rs       # 自适应分段并发下载、断点检查点与云端版本对比
    │   ├── verify.rs         # Authenticode 签名/发布者/颁发者/Manifest 四重校验
    │   ├── install.rs        # MSIX 安装、注册表毫秒查版、旁加载开启与卸载
    │   ├── elevate.rs        # RunAs 提权重启与 UAC 取消识别
    │   ├── autoupdate.rs     # 可选的定时自动更新（计划任务 + 后台检查/安装）
    │   ├── sys.rs            # 原生 Win32 API（管理员检测/原生架构/磁盘空间/任务栏图标）
    │   ├── ps.rs             # 无窗口 PowerShell 调用封装与安全转义
    │   ├── settings.rs       # 下载目录、语言偏好与版本指纹持久化
    │   └── errors.rs         # HRESULT 错误码 → 中英双语排障提示映射
    ├── icons/                # 标准多尺寸 DIB/PNG 应用图标
    ├── windows/hooks.nsh     # NSIS 卸载钩子（删除自动更新计划任务）
    ├── capabilities/         # Tauri v2 最小权限配置
    └── tauri.conf.json
```

---

配置写入中断或损坏时，助手会在下一次改写前把无法解析的原始配置保存在同目录的 `settings-invalid-*.bak` 中。读取失败时保留原文件。请勿公开分享包含本机路径的配置备份。

## 常见错误码速查

Windows 部署错误码的完整说明见 [Microsoft Learn](https://learn.microsoft.com/en-us/windows/win32/appxpkg/troubleshooting)。

| 错误码 | 含义 | 自动处理 / 解决方式 |
| :--- | :--- | :--- |
| `0x80073CFD` | 安装前置条件未满足 | 检查 Windows 版本和安装包要求，查看 AppXDeployment-Server 事件日志中的具体原因 |
| `0x80073CFF` | 旁加载或许可要求未满足 | 受管设备请联系管理员。只有策略允许且你确认修复时，助手才会修改本机旁加载设置 |
| `0x80073D01` | 策略阻止了安装 | 将错误码提供给管理员，由管理员核查部署策略 |
| `0x80073D02` | 安装所需的资源正被占用 | 保存工作后，退出 ChatGPT 和提示中列出的其他应用再重试。助手提示时也可选择「关闭并安装」以关闭 ChatGPT |
| `0x800B0109` | 签名证书链不受信任 | 检查证书链与包来源。保留原文件，只有确认需要更换时再重新下载 |
| `0x80073D28` | 安装包中的服务需要管理员权限 | 按提示确认提权，或联系管理员安装 |
| `0x80070070` / `0x80073CF4` | 磁盘空间不足 | 检查下载目录和应用安装盘的剩余空间。更换下载目录后，安装盘仍需有足够空间展开 MSIX |
| `0x80073CF9` | 应用包安装失败 | 查看 AppXDeployment-Server 事件日志中的具体原因 |
| `0x80070422` | 所需的服务无法启动 | 运行安装诊断，检查部署服务是否被禁用。受管设备请联系管理员 |
| `VERIFY_COMPONENT_ERROR` | 验签组件异常 | 打开「安装诊断」检查 PowerShell，处理后重新校验原包 |
| `REGISTRATION_UNKNOWN` | 读取安装状态失败 | 在开始菜单查看应用，检查当前用户的部署组件 |
| `LAUNCH_UNCONFIRMED` | 未确认应用进程正在运行 | 稍等后从开始菜单打开。如仍无法启动，请运行安装诊断 |
| `NEED_ELEVATION` | 当前操作需要管理员权限 | 点击页面按钮，程序会自动提权重启并无缝续跑当前步骤 |
| `UAC_CANCELLED` | 取消了 UAC 权限确认 | 点击「重试」并在系统弹窗中点「是」 |

---

## Code Signing Policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)（证书签发配置中；当前发布产物暂未附带 Windows 发布者签名，可通过同版本 `SHA256SUMS.txt` 与 [GitHub 构建溯源证明](https://github.com/zktww/chatgpt-installer/attestations) 独立核验）。

- **Authors, Committers & Reviewers（提交与审核者）**：[@zktww](https://github.com/zktww)
- **Approvers（签名审批者）**：[@zktww](https://github.com/zktww)
- **自动化构建溯源**：所有正式发布二进制文件均仅通过 [GitHub Actions](.github/workflows/build-windows.yml) 从本仓库公开源码自动构建。
- **隐私承诺（Privacy Policy）**：This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, except for the documented official catalog and release checks detailed below（详见下方「隐私与安全声明」，启动时的助手版本检查可在「设置 → 安装助手新版提醒」中随时关闭）。

---

## 隐私与安全声明 (Privacy Policy)

- **桌面助手**不含统计埋点，不上传安装历史和诊断日志。将日志贴到公开问题前请检查路径及环境信息。
- **项目网站**使用 Google Analytics 统计访问。Google Analytics 还记录下载点击、语言切换和复制操作，区分自动复制成功和转入手动复制。复制事件不包含剪贴板内容。手机链接只附带通用来源标记。我们统计指南点击、分享操作、链接打开和下载点击，不记录分享对象或消息内容。下载点击数不能代表安装成功数。
- **网络请求完全透明**：程序在启动查版、环境诊断、下载或导出离线套件时，仅直连两类官方源：① OpenAI 官方 CDN（`https://persistent.oaistatic.com/codex-app-prod/` 下的 `ChatGPT-x64.msix` / `ChatGPT-arm64.msix`，整机预置或导出时按需获取 `ChatGPT-License.xml`）；② Microsoft Store 官方目录与分发服务（`https://displaycatalog.mp.microsoft.com`、`https://storeapps.api.cdp.microsoft.com` 及微软 HTTPS 交付节点 `https://*.dl.delivery.mp.microsoft.com`，临时签名查询串仅驻留内存且导出日志自动脱敏）。开启「ChatGPT 自动更新」后，计划任务按所选间隔查版。此外，窗口启动时会请求本项目官网公开版本接口（`https://installer.zktww.cn/api/latest?installer=1`，失败时回退 GitHub Releases `HEAD`）以检查安装助手自身是否有新版本（可在「设置 → 安装助手新版提醒」中随时关闭）。主动升级助手时会优先通过官网边缘加速镜像（`https://installer.zktww.cn/dl/`，失败时自动回退 GitHub Releases）获取指定版本的文件和校验清单。
- **非官方声明**：本项目为独立开源工具，与 OpenAI 及 Microsoft 无任何隶属关系；安装完成后使用 ChatGPT 仍需登录你自己的 OpenAI 账号。

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源，可自由使用、修改与分发。

ChatGPT 图标用于标识要安装的应用，商标归 OpenAI 所有。图标来自 [OpenAI 帮助中心](https://help.openai.com/en/articles/20001723-using-the-new-experience-in-the-chatgpt-mobile-app)，使用遵循 [OpenAI 品牌指南](https://openai.com/brand/)。

界面内的操作图标来自 Microsoft，采用 [Fluent UI System Icons MIT 许可证](https://github.com/microsoft/fluentui-system-icons/blob/main/LICENSE)。

---

## 社区与友链

- [LINUX DO](https://linux.do/) — 新的理想型技术社区

---

## Star History

<a href="https://www.star-history.com/#zktww/chatgpt-installer&Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date&theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=zktww/chatgpt-installer&type=Date" width="100%" />
  </picture>
</a>
