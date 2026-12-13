# 告别微软商店锁区与版本滞后：我用 Rust + Tauri 写了一个轻量的 ChatGPT Windows 官方桌面版安装与更新助手

> **开源仓库**：[https://github.com/zktww/chatgpt-installer](https://github.com/zktww/chatgpt-installer)  
> **最新版下载**：[GitHub Releases](https://github.com/zktww/chatgpt-installer/releases)  
> **协议**：MIT 开源 · 纯客户端零服务端 · 支持 Windows 10 / 11（x64 & ARM64）

---

## 一、为什么要做这个小工具？

OpenAI 早就推出了 Windows 原生桌面版 ChatGPT（支持 `Alt + Space` 全局快捷键呼出、截图提问、伴随窗口、高级语音模式等），体验比网页版顺手得多。

但在国内 Windows 环境下，想要**装上它**并**及时保持在官方最新版本**，却处处是坑：

1. **微软商店锁区 + 版本推送严重滞后**  
   Windows 默认处于中国区时，Microsoft Store 里根本搜不到 ChatGPT；即便手动把系统区域切到美区装上了，**微软商店渠道的版本更新也经常比 OpenAI 官方发布慢半拍**，官方出了新特性，商店里却迟迟刷不出更新。
2. **微软商店本身环境问题频发**  
   不少用户的 Microsoft Store 常年报 `0x80072EFD`、一直卡在“正在开始下载”；而使用 Windows 10/11 LTSC 或企业精简版系统的用户，电脑里甚至根本没有微软商店。
3. **手动下载官方 `.msix` 安装门槛高、容易踩坑**  
   OpenAI 官方 MSIX 安装包通常有几百 MB，网络不稳时下载可能中断。好不容易下完，双击安装又可能遇到缺少 `App Installer` 或安装前置条件未满足（`0x80073CFD`）等问题。只看错误码，很难判断下一步该做什么。
4. **第三方网盘搬运包不敢装**  
   网上有很多人分享所谓“网盘离线安装包 / 绿色版”，但对于涉及账号和隐私的 AI 客户端来说，没有经过数字签名校验的搬运包谁也不敢轻易双击。

为了彻底解决这些问题，我用 **Rust + Tauri v2** 开发并开源了这款 **「ChatGPT 桌面版安装助手」** —— 单文件便携版约 **5.9 MB**（安装向导版约 **2.1 MB**），双击即用，帮你直接从 OpenAI 官方 CDN 下载、验签、安装并随时更新到最新官方桌面版。

![ChatGPT 桌面版安装助手界面](screenshot-home.png)

---

## 二、它能帮你解决什么问题？

### 1. 直连 OpenAI 官方源，第一时间无损更新最新版
- **零中转直连**：程序内置 OpenAI 官方桌面端分发 CDN 地址（`persistent.oaistatic.com/codex-app-prod/`，x64 / ARM64 分别取对应安装包），所有字节直接从官方服务器拉取到本地，**不做任何二次打包、不经过任何第三方中转**。
- **秒级检测云端新版**：打开工具后发送一次 HTTP `HEAD` 请求，读取官方写在下载源上的版本号（`x-ms-meta-package_version`），与本机已安装版本精确比对。一旦发现 OpenAI 发了新版本，底部直接提示 **「发现新版本 → 开始更新」**，基于系统 `Add-AppxPackage` 原生升级机制覆盖安装，**完整保留你的登录状态与本地聊天记录**。

### 2. 1 GB+ 大包断点续传 + `If-Range` 防串包
- **随时暂停与续传**：支持手动暂停、断网重连、甚至关闭软件或重启电脑后从上次的进度继续下载，界面实时显示下载速度与预计剩余时间（ETA）。
- **跨版本续传防损坏**：如果今天下了一半暂停，明天继续下载时恰逢 OpenAI 发布了新版本怎么办？工具在续传时会自动携带 `If-Range: <ETag>` 请求头——一旦检测到官方包已更新，会自动丢弃旧分片并重拉完整新版，**绝不会把新旧两个版本的二进制流拼成损坏包**。
- **支持更改下载目录**：在首页的「设置」中选择目录，也可暂停下载后点击「更改目录」，把安装包缓存保存到其他分区。

### 3. 安装前「四重本地安全验签」，拒绝任何篡改包
在调用系统安装接口前，安装助手会在本地强制执行四道安全校验，任何一项不通过都会立即拦截并告警：
1. **Authenticode 签名完整性**：调用系统 `Get-AuthenticodeSignature` 确认文件签名状态必须为 `Valid`（防下载损坏或中间人篡改）；
2. **发布者精确匹配**：严格解析证书 DN，要求 `Subject` 的 `CN` 必须精确匹配 OpenAI 官方发布者标识（`CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B`）；
3. **微软根证书链核验**：证书颁发者（`Issuer`）必须来自 Microsoft Corporation 的 Marketplace 代码签名 CA（防止伪造同名自签名证书绕过检测）；
4. **MSIX 内部清单核验**：直接解析 MSIX 包内的 `AppxManifest.xml`，核对 `OpenAI.Codex`（官方 ChatGPT 桌面版的包名）包身份与目标 CPU 架构一致。

### 4. 环境诊断与按需修复
助手会在下载前检查环境，安装失败时根据 [Windows 部署错误码](https://learn.microsoft.com/en-us/windows/win32/appxpkg/troubleshooting)给出处理建议。
- **前置环境体检**：下载前先检查系统版本（需 Windows 10 19041+ / Windows 11）、目标盘剩余空间、以及 OpenAI 官方 CDN 连通性。
- **物理 CPU 原生架构识别**：通过 Win32 原生 API `IsWow64Process2` 检测机器真实的物理 CPU 架构——哪怕你使用的是 Surface Pro 或骁龙 X Elite 等 **ARM64 笔记本**，并以 x64 兼容模拟模式运行本安装器，它也能精准识别并为你安装原生 `ARM64` 架构的 ChatGPT。
- **最小权限原则 + 跨账号 UAC 无缝接力**：
  - 默认先为当前用户安装，需要管理员权限时再请求提权。
  - 遇到 `0x80073CFD`，先检查 Windows 版本和安装包要求。遇到 `0x80073D02`，说明安装所需的资源正被占用，请保存工作，退出 ChatGPT 和提示中列出的其他应用后重试。
  - 遇到 `0x80073CFF`，请核查旁加载或许可要求。只有策略允许且你确认修复时，助手才会修改本机旁加载设置。若设备由组织管理，或遇到策略阻止安装（`0x80073D01`），请联系管理员。
  - **支持企业/标准用户跨账号提权**：如果当前是标准用户，弹 UAC 时输入了另一个管理员账号的密码，提权后的进程会自动继承原用户的安装包目录与配置路径，不会在管理员账户下白白重下一遍 1 GB 安装包。
- **可选清理数据**：打开首页的「设置」卸载 ChatGPT，可选择是否清理 `%LOCALAPPDATA%` 下的应用数据。

### 5. 极速轻量，原生 Windows 11 Fluent 体验
- **Fluent 2 原生质感界面**：向导界面基于 Fluent UI React v9 构建，后端采用 Rust + Tauri v2，单文件便携版仅约 5.9 MB，一屏紧凑呈现全部安装步骤。
- **毫秒级环境响应**：管理员身份检测（`IsUserAnAdmin`）、CPU 原生架构（`IsWow64Process2`）、磁盘剩余空间（`GetDiskFreeSpaceExW`）与运行进程检测全部直接调用 Win32 API，彻底告别连开多个 PowerShell 进程带来的 1～2 秒黑框/冷启动卡顿；若检测到 ChatGPT 正在运行，安装前会主动提醒先保存工作再覆盖更新。
- **自适应浅色 / 深色模式**：自动跟随 Windows 系统主题切换，内置常见错误码中文排障提示与一键复制诊断日志功能。

### 6. 可选的定时自动更新与新版提醒
打开「设置」中的「ChatGPT 自动更新」可选择 **关闭 / 有新版时提醒我 / 自动下载并安装**。开启后，Windows 计划任务每天以普通权限检查官方版本；自动安装时若 ChatGPT 正在运行，安装助手会安全中止静默覆盖并弹窗提醒。同时安装助手也支持启动时静默检查自身的 GitHub Release 新版本提醒（可在「设置 → 安装助手新版提醒」中随时关闭）。

---

## 三、快速上手

### 方式零：winget（审核通过后可用）
```powershell
winget install zktww.ChatGPTInstaller
```

### 方式一：下载单文件版直接运行（推荐）
1. 前往 [GitHub Releases](https://github.com/zktww/chatgpt-installer/releases) 下载最新版的 **`chatgpt-installer.exe`**（单文件免安装版，双击即用）；
2. 双击运行，跟随向导走完 **环境检测 → 下载 → 安全校验 → 安装** 即可；
3. 以后想检查或升级新版本时，再次双击打开，点击右下角 **「开始更新」** 即可一键升级到 OpenAI 官方最新版。

> **💡 小贴士（跳过 Windows SmartScreen 提示）**：  
> 由于这是个人免费开源项目，暂未购买昂贵的商业 EV 代码签名证书，首次从浏览器下载双击时若弹出 Windows SmartScreen 蓝框，点 **「更多信息 → 仍要运行」** 即可；或者右键 `chatgpt-installer.exe` → **属性** → 勾选底部 **「解除锁定 (Unblock)」** 后确定，即可零弹窗运行。

### 方式二：PowerShell 一行命令启动（天然无 SmartScreen 弹窗）
在 Windows 终端（PowerShell）中复制粘贴以下命令回车，即可自动拉取并启动安装助手（不会触发浏览器下载标记弹窗）：

```powershell
curl.exe -L https://github.com/zktww/chatgpt-installer/releases/latest/download/chatgpt-installer.exe -o "$env:TEMP\chatgpt-installer.exe"; Start-Process "$env:TEMP\chatgpt-installer.exe"
```

---

## 四、完全开源与隐私承诺

作为一款辅助安装工具，**可信与透明**是底线：
- **100% 开源可审计**：全部 Rust 与前端源码公开在 GitHub，且所有 Release 安装包均由 [GitHub Actions](https://github.com/zktww/chatgpt-installer/blob/main/.github/workflows/build-windows.yml) 从公开源码自动编译产出，杜绝暗箱操作。
- **零服务端、零遥测**：本工具没有任何后端服务器，不收集任何用户信息、无统计埋点、无日志上传；网络请求仅用于直连 OpenAI 官方 CDN 与检查本项目 GitHub Release 新版本（可随时在设置中关闭）。

如果你也受困于微软商店锁区、报错或 ChatGPT 桌面版更新滞后，欢迎试用！如果觉得这个小工具帮到了你，欢迎去 GitHub 点个 **Star ⭐** 支持一下（攒够社区 Star 后我们就能申请下开源基金会的免费代码签名证书，让大家彻底告别 SmartScreen 弹窗）：

👉 **GitHub 仓库地址**：[https://github.com/zktww/chatgpt-installer](https://github.com/zktww/chatgpt-installer)
