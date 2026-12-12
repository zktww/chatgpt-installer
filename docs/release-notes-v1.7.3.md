# v1.7.3 发布说明

## 界面样式修复与按钮视觉精修

- **修复打包后 Fluent UI 组件样式丢失问题**：移除入口 `index.html` 中的内联 `<style>`，并在 Tauri 安全策略中显式锁定 `style-src` 不注入动态 `nonce`（`dangerousDisableAssetCspModification: ["style-src"]`），彻底修复打包成 `.exe` 后 WebView2 因 CSP 规则忽略 `'unsafe-inline'` 导致按钮、弹窗与开关退化为浏览器原始样式的问题。
- **全局操作按钮去图标化与 Fluent 2 层级精修**：移除顶栏、版本状态卡片、底部操作栏与设置弹窗中所有文字按钮的前后缀冗余小图标，统一按钮圆角（`6px`–`7px`）、字重与留白间距，梳理出清晰的「无框轻量顶栏 / 柔和淡绿胶囊与细边次级按钮 / 翡翠绿实心主按钮」三级视觉层次。
- **官网下载节点亚太加速**：将官网边缘函数执行区域由默认美东迁移至中国香港（`hkg1`）并延长边缘缓存周期，显著降低国内直连下载安装助手的首包延迟与冷缓存回源耗时。

## `v1.7` 系列新增核心特性回顾

- **无头命令行模式（Headless CLI）**：支持 `--check`（退出码 `0`=已确认最新、`10`=发现更新或未安装、`1`=离线或检查失败）、`--install --silent`（可选 `--force-close`、`--local-msix=<路径>`、`--pkg-dir=<目录>`）及 `--version` / `--help`；无头模式零 WebView2 窗口启动、零 `stderr` 噪音。
- **跨账号 UAC 提权安全接力与服务自愈**：标准用户借用管理员账号提权时自动暂存至 `%ProgramData%` 二次验签并整机预置（免重下大包、不错装账号）；环境检测新增 `AppXSvc` / `ClipSVC` 服务预检与提权自动恢复。
- **PowerShell 验签隔离、隐私脱敏与原生通知**：调用 Windows PowerShell 5.1 时自动隔离父终端继承的 `PSModulePath` 并区分 `VERIFY_COMPONENT_ERROR` 与 `BAD_SIGNATURE`；导出诊断日志自动脱敏本地用户名；后台静默自动更新完成后推送 Windows 原生无声 Toast 通知；发布产物随附 `SHA256SUMS.txt`。
