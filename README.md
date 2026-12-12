# <img src="src-tauri/icons/icon.png" width="34" height="34" align="top" alt="" /> ChatGPT 桌面版安装助手 (ChatGPT Desktop Installer)

直连 OpenAI 官方源，在 Windows 上一键**下载、验签、安装与更新**官方 ChatGPT 桌面客户端的开源小工具——**无需打开微软商店，告别区域限制与商店版本滞后**。

[![官网](https://img.shields.io/badge/官网-installer.zktww.cn-0f8f6e)](https://installer.zktww.cn) [![Release](https://img.shields.io/badge/release-v1.7.3-0f8f6e)](../../releases) [![Downloads](https://img.shields.io/github/downloads/zktww/chatgpt-installer/total?color=0f8f6e&label=downloads&cacheSeconds=3600)](../../releases) [![WinGet](https://winget.zktww.cn/badge/pkg/zktww.ChatGPTInstaller.svg)](https://winget.zktww.cn/p/zktww.ChatGPTInstaller) ![License](https://img.shields.io/badge/license-MIT-green) ![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20(x64%20%26%20ARM64)-blue) ![Size](https://img.shields.io/badge/便携版-~6.0MB%20单文件-0f8f6e)

**简体中文** · [English](README_EN.md) · [官方网站](https://installer.zktww.cn) · [高速下载便携版 (.exe)](https://installer.zktww.cn/dl/chatgpt-installer.exe) · [GitHub Releases](../../releases) · [快速开始](#快速开始普通用户) · [常见错误码](#常见错误码速查) · [问题反馈](../../issues)

![应用截图](docs/screenshot-home.png)

---

## 为什么做这个工具？

在 Windows 上安装或更新官方 ChatGPT 桌面版时，国内用户经常遇到以下痛点：

1. **微软商店区域限制与版本滞后**：Windows 默认处于中国区时无法在 Microsoft Store 直接获取；即便修改地区安装后，微软商店渠道的版本推送也常常**落后于 OpenAI 官方最新版本**，无法第一时间体验新功能。
2. **微软商店本身环境问题多**：商店常出现 `0x80072EFD` 网络报错、一直卡在“正在开始下载”，而 Windows LTSC / 企业精简版系统甚至没有预装微软商店。
3. **手动下载 `.msix` 安装门槛高、易中断**：官方安装包体积较大（约 **700 MB～1 GB+**，解压展开后约 1.6 GB），浏览器直接下载一旦网络波动就得从头再来；下载后双击安装还常因缺少 `App Installer` 或系统未开启“开发人员旁加载策略”（`0x80073CFD`）而报错失败。
4. **第三方网盘搬运包真假难辨**：网上流传的各类“网盘离线包 / 绿色安装包”无法直观确认是否被二次打包篡改，存在账号与隐私安全隐患。

| 对比维度 | ChatGPT 安装助手 | Microsoft Store | 第三方网盘离线包 |
| :--- | :--- | :--- | :--- |
| **国内默认区域可用** | 直接可用，免改区 | 国区锁区下架 | 可用 |
| **版本更新时效** | 同步 OpenAI 官方源 | 商店审核常滞后 | 依赖他人手动搬运 |
| **LTSC / 无商店精简版** | 原生支持 | 无法使用 | 常因缺旁加载报错 |
| **防篡改安全保障** | 本机四重数字签名强校验 | 微软商店签名保证 | 无法确认是否重打包 |
| **700 MB+ 大包断点续传** | 支持（含 `If-Range` 防串包） | 偶发卡在开始下载 | 视网盘限速而定 |

---

## 我们解决了哪些问题？

### 1. 直连 OpenAI 官方 CDN，第一时间更新官方最新版
- **零中转直连**：直接从 OpenAI 官方分发源（`persistent.oaistatic.com/codex-app-prod/`，按 CPU 架构选择 x64 / ARM64 包）拉取最新安装包，不做任何二次打包、不经过任何第三方服务器。
- **云端版本对比与无损升级**：打开软件即发送一次 `HEAD` 请求，读取官方写在下载源上的版本号（`x-ms-meta-package_version`），与本机已安装版本精确比对（版本号缺失时回退到 `ETag` 对比）。发现新版时一键覆盖升级（基于 `Add-AppxPackage` 原生升级语义，**完整保留已有登录状态与本地聊天记录**）。

### 2. 多线程分段并发加速 + 断点续传 + `If-Range` 防串包
- **4 连接并发加速**：自动探测官方源 `Range` 与 `ETag` 支持并开启 4 分段并发下载（不支持时无缝回退单连接），充分利用家庭宽带跑满下载速度。
- **随时暂停与续传**：分段进度实时落盘保存，支持手动暂停、25 秒断流看门狗自动重连以及关闭软件后下次精确续传，实时显示下载速度与预计剩余时间（ETA）。
- **跨版本续传保护**：续传时全程校验 `ETag` / `If-Range`。若续传期间 OpenAI 恰好发布了新版本，自动丢弃旧分片并重新拉取完整新版，**绝不会把新旧两个版本的分片拼成损坏包**。
- **自定义缓存目录与保留离线包**：可在右上角「设置 → 下载目录」将安装包缓存改到 D 盘等非系统盘，并可开启「安装完成后保留 `.msix` 安装包」以便离线备份或拷贝给其他电脑。

### 3. 安装前四重本地安全验签（支持拖入本地 `.msix` 离线验签安装）
在线下载完成后或**在首页点击「安装本地包…」/ 直接将 `.msix` 文件拖入窗口**时，均强制在本地完成四项核验，任一不通过立即拦截并拒绝安装（外部本地文件安装后不会删除原文件）：
1. **Authenticode 数字签名完整性**：调用系统 `Get-AuthenticodeSignature` 验证签名状态必须为 `Valid`（防传输损坏或篡改）；
2. **发布者精确匹配**：签名证书 `Subject` 必须精确匹配 OpenAI 官方发布者 ID（`CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B`）；
3. **微软根证书链核验**：证书颁发者（`Issuer`）必须为 Microsoft Corporation 的 Marketplace 代码签名 CA（防伪造自签名证书）；
4. **MSIX 包内部清单校验**：直接解析 MSIX 内部 `AppxManifest.xml`，核对包身份（`OpenAI.Codex`，官方 ChatGPT 桌面版的包名）、发布者与目标 CPU 架构一致。

### 4. 智能环境诊断与疑难杂症自动修复
- **物理 CPU 原生架构识别**：通过 Win32 `IsWow64Process2` 识别机器真实的物理架构。哪怕在 Surface / 骁龙 X Elite 等 **ARM64 设备**上以 x64 模拟模式运行本安装器，也会自动匹配并下载原生 `ARM64` 版本的 ChatGPT。
- **最小权限原则 + 跨账号 UAC 无缝接力**：
  - 默认以普通用户权限安装，不弹 UAC；
  - 仅在系统禁用旁加载（`0x80073CFD`）、关键部署服务（`AppXSvc` / `ClipSVC`）被禁用或首次注册策略受限时，才请求一次管理员提权，自动恢复服务并完成整机预置（`Add-AppxProvisionedPackage`）；
  - **企业/标准用户跨账号提权保护**：当标准用户借用另一个管理员账号通过 UAC 提权时，自动将原用户的安装包暂存至 `%ProgramData%` 二次验签后执行整机预置，既无需重复下载 700 MB 安装包，也不会把应用错装到管理员个人账户名下。
- **一键干净卸载**：打开右上角「设置 → 卸载 ChatGPT」，可自由选择「仅卸载程序（保留登录态与聊天记录）」或「彻底卸载并清理 `%LOCALAPPDATA%` 下的应用数据」。
- **轻量 Windows 11 Fluent 2 双语体验**：采用 Fluent UI React v9 构建，便携单文件版约 6.0 MB（安装向导版约 2.2 MB），原生支持**简体中文 / English 双语界面**（默认跟随系统语言，支持顶部栏与设置内实时切换），自适应系统浅色 / 深色主题（首帧无白屏闪烁）；版本查询、管理员检测、CPU 架构、部署服务和磁盘空间读取均走原生 Win32 / 注册表毫秒级完成，诊断日志导出前自动脱敏隐藏本地用户名。

### 5. 可选的定时自动更新（默认关闭）
打开「设置」，在「ChatGPT 自动更新」中选择模式：
- **关闭**：只在打开本程序时检查；
- **有新版时提醒我**：每天检查一次官方版本，发现新版时弹出安装助手，由你决定是否更新；
- **自动下载并安装**：发现新版后在后台下载、四重校验并为当前用户安装；**ChatGPT 正在运行、需要管理员权限或磁盘空间不足时，不会强行处理，而是弹窗提醒**。

实现方式是为当前用户注册一个普通权限的 Windows 计划任务「ChatGPT Installer AutoUpdate」（每天 12:00，错过则开机后补查），本程序会复制一份到 `%LOCALAPPDATA%\com.github.chatgpt-installer\bin\` 供任务调用。切回「关闭」即删除任务与副本；卸载安装版时也会自动删除任务。

---

## 快速开始（普通用户）

1. 任选一种方式获取：
   - **winget**（[查看包状态与审核进度](https://winget.zktww.cn/p/zktww.ChatGPTInstaller)）：`winget install zktww.ChatGPTInstaller`
   - **便携版（推荐）**：[官网高速直连下载](https://installer.zktww.cn/dl/chatgpt-installer.exe) 或前往 [GitHub Releases](../../releases) 下载 `chatgpt-installer.exe`，双击即用，无需安装
   - **安装版**：[官网高速直连下载](https://installer.zktww.cn/dl/chatgpt-installer-setup.exe) 或前往 [GitHub Releases](../../releases) 下载 `chatgpt-installer_x.x.x_x64-setup.exe`（会创建开始菜单快捷方式）
   - **PowerShell 一行校验启动**（下载后自动核验官方发布 `SHA256SUMS.txt`，且命令行下载不带浏览器标记，零 SmartScreen 蓝框打扰）：
     ```powershell
     $f="$env:TEMP\chatgpt-installer.exe"; curl.exe -fL https://installer.zktww.cn/dl/chatgpt-installer.exe -o $f; if($LASTEXITCODE -eq 0 -and ((curl.exe -fsSL https://installer.zktww.cn/dl/SHA256SUMS.txt) -split '\s+') -contains (Get-FileHash $f).Hash){Start-Process $f}else{throw "SHA-256 verification failed"}
     ```
2. 双击运行，按向导完成环境检测、下载、安全校验和安装。后续可在首页检查更新，或通过「设置」管理下载目录、自动更新和卸载。

> **关于首次运行 Windows SmartScreen 提示**：
> 由于本项目为免费个人开源项目，暂未购买昂贵的商业 EV 代码签名证书，首次双击时 Windows 可能会弹出蓝框提示“Windows 已保护你的电脑”。你可以任选以下一种方式运行：
> - **方式一**：点击弹窗上的 **「更多信息」→「仍要运行」**；
> - **方式二（零弹窗）**：右键下载好的 `chatgpt-installer.exe` → **「属性」** → 勾选底部的 **「解除锁定 (Unblock)」** → 确定，之后双击就不会再弹提示。

### 命令行静默部署（脚本 / 企业运维）

安装器同时支持无界面命令行模式（在 PowerShell 中建议配合 `Start-Process -Wait -PassThru` 获取退出码）：

```powershell
# 无界面检查本机与云端版本（退出码：0=已是最新，10=有新版或未安装，1=失败）
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--check").ExitCode

# 无界面并发下载、四重验签并静默安装/升级（退出码：0=完成，2=运行中或需提权，1=失败）
# 可追加 --force-close 自动关闭运行中的 ChatGPT，或 --local-msix="D:\ChatGPT-x64.msix"
(Start-Process -Wait -PassThru .\chatgpt-installer.exe -ArgumentList "--install","--silent").ExitCode
```

---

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
> - 诊断日志保存在 `%LOCALAPPDATA%\com.github.chatgpt-installer\installer.log`（安装失败页点击「复制诊断日志」即可一键复制）。

---

## 项目结构

```text
chatgpt-installer/
├── index.html                # Vite 页面入口
├── website/                  # 双语响应式官网 (installer.zktww.cn)
├── src/                      # React + TypeScript + Fluent UI v9
│   ├── App.tsx               # 应用布局、步骤导航、拖放蒙层与操作栏
│   ├── Screens.tsx           # 安装、校验、下载与结果页面
│   ├── SettingsDialog.tsx    # 下载目录、保留离线包、自动更新、语言与诊断日志
│   ├── i18n.ts               # 前端中/英双语词典与语言检测
│   ├── installer.ts          # 安装向导状态与异步流程
│   ├── backend.ts            # 类型化的 Tauri 命令与事件
│   └── demo.ts               # 浏览器演示的模拟后端
└── src-tauri/
    ├── src/
    │   ├── main.rs           # Tauri 入口、跨账号提权参数透传、单实例锁
    │   ├── cmds.rs           # 前端 IPC 命令、本地包管理与双源版本检查
    │   ├── i18n.rs           # 后端系统界面语言识别与双语辅助
    │   ├── constants.rs      # OpenAI 官方 CDN 地址与签名证书常量
    │   ├── env_check.rs      # 系统版本、原生架构、双盘空间与网络检测
    │   ├── download.rs       # 4 连接分段并发下载、断点检查点与云端版本对比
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

## 常见错误码速查

| 错误码 | 含义 | 自动处理 / 解决方式 |
| :--- | :--- | :--- |
| `0x80073D02` | ChatGPT 正在运行中 | 安装前自动检测并在应用内弹窗提醒，点击「关闭并安装」即可自动关闭并继续（若仍占用，退出托盘图标后点「重试」） |
| `0x80073CFD` | 系统未开启应用旁加载 | 点击「继续」，安装器会自动请求一次管理员权限开启旁加载并继续安装 |
| `0x800B0109` | 签名证书链不受信任 | 安装包损坏或系统根证书缺失，点「重试」会自动清理坏包并重新下载 |
| `0x80073D28` | 策略要求管理员权限 | 点击「继续」或右键以管理员身份运行 |
| `0x80070070` / `0x80073CF4` | 系统盘（C 盘）空间不足 | 即使下载目录改到其他盘，MSIX 仍需在 C 盘展开约 2 GB，清理 C 盘后点「重试」 |
| `0x80073CF9` / `0x80070422` | 应用部署服务被禁用（精简版常见） | 在 `services.msc` 中将 `AppXSvc`、`ClipSVC` 与 `Windows Update` 设为「手动」后重试 |
| `VERIFY_COMPONENT_ERROR` | 系统签名校验组件加载异常 | 从资源管理器直接双击启动安装助手（避免继承异常终端 `PSModulePath`），或在管理员终端执行 `sfc /scannow` 修复系统组件 |
| `NEED_ELEVATION` | 当前操作需要管理员权限 | 点击页面按钮，程序会自动提权重启并无缝续跑当前步骤 |
| `UAC_CANCELLED` | 取消了 UAC 权限确认 | 点击「重试」并在系统弹窗中点「是」 |

---

## 隐私与安全声明 (Privacy Policy)

**本程序承诺绝不向任何第三方或开发者服务器上传、收集任何用户数据。**  
*(This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.)*

- **纯本地运行**：本工具无任何后端服务器、无账号体系、无统计埋点、无遥测回传。
- **网络请求完全透明**：程序仅在用户触发「检查更新」、「环境检测」或「下载安装包」时，直接连接 OpenAI 官方 CDN（`https://persistent.oaistatic.com/codex-app-prod/` 下的 `ChatGPT-x64.msix` / `ChatGPT-arm64.msix`，整机预置时另取 `ChatGPT-License.xml`）；开启「ChatGPT 自动更新」后，计划任务每天会做一次同样的版本检查。此外，窗口启动时会请求本项目官网公开版本接口（`https://installer.zktww.cn/api/latest`，失败时回退 GitHub Releases `HEAD`）以检查安装助手自身是否有新版本（可在「设置 → 安装助手新版提醒」中随时关闭）。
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
