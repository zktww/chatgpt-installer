# 企业部署 / Managed deployment

适用于包含 `--export-offline` 的构建。先用 `--help` 确认版本支持。企业部署指 IT 人员通过已有的终端管理工具或登录脚本，在多台 Windows 电脑上重复执行相同的安装步骤。助手在每台电脑本地运行。分组、审批、分批下发和日志汇总由组织现有系统负责。无需搭建本项目的服务器，也不会创建 ChatGPT 账号或分配订阅。

## 先在一台联网电脑准备

使用可信的安装助手和专用缓存目录。x64 和 ARM64 分别导出。下例从当前目录运行便携版。PowerShell 管道便于读取 JSON，批处理需要可靠的进程退出码时请参考 [deploy.ps1](../scripts/deploy.ps1)。

```powershell
.\chatgpt-installer.exe --help | Out-Host
.\chatgpt-installer.exe --diagnose --json | ConvertFrom-Json
.\chatgpt-installer.exe --download-only --arch=arm64 --pkg-dir=D:\Cache --json | ConvertFrom-Json
$kit = .\chatgpt-installer.exe --export-offline --arch=x64 --pkg-dir=D:\Cache --json | ConvertFrom-Json
if ($null -eq $kit.exit_code -or $kit.exit_code -ne 0) { throw 'Export failed' }
$kit.path
```

`--download-only` 保留已验签的 MSIX。`--export-offline` 会下载或复用缓存，重新验签副本，联网获取授权文件，在 `path` 下生成以下文件。也可在「设置 → 安装包与缓存」里对已有安装包执行导出。

- `ChatGPT-x64.msix` 或 `ChatGPT-arm64.msix`
- `ChatGPT-License.xml`
- `SHA256SUMS.txt` 和 `README.txt`

在受控位置保留完整目录。另行分发已核对来源的 `chatgpt-installer.exe` 和 `deploy.ps1`。校验清单用于发现传输损坏。清单与文件一起被改写时，校验和本身无法证明来源。助手安装前仍会校验签名、发布者、包身份及本机架构，授权适用性由 Windows 在预置时判断。

## 在目标电脑试点

在组织允许的 Windows PowerShell 环境运行。将安装助手和脚本放在同一目录，以下示例假定套件位于 `C:\IT Kits\ChatGPT`。脚本要求两份文件均存在且摘要匹配，日志父目录需事先存在。

```powershell
.\deploy.ps1 -Bundle 'C:\IT Kits\ChatGPT' -Arch x64 -ValidateOnly
.\deploy.ps1 -Bundle 'C:\IT Kits\ChatGPT' -Arch x64 -Scope user
```

`-ValidateOnly` 只检查文件摘要。实际部署在以下两种方式中选择其一。

| 范围 | 执行身份 | 成功判定 |
| --- | --- | --- |
| `--scope=user` | 登录的目标用户 | 复查当前账户的注册版本。以 SYSTEM 身份运行无法替代目标用户登录。 |
| `--scope=machine` | 管理员 | 复查整机预置版本。用户登录后再确认个人注册和启动。 |

整机示例为 `.\deploy.ps1 -Bundle 'C:\IT Kits\ChatGPT' -Arch x64 -Scope machine`。显式指定范围，且验签后确认该范围已安装或已预置同版时，返回 `status=current`，无需关闭运行中的 ChatGPT。脚本不会自动提权、关闭应用或修改组织策略。建议先覆盖一台 x64、一台 ARM64 及一种受限用户环境，检查用户登录后的启动情况，再逐批扩大范围。失败时暂停下一批，保留套件和结果，先定位失败原因。助手不会通过卸载用户数据来强制降级。

直接接入自有部署工具时，可使用以下等价的单机命令。

```powershell
.\chatgpt-installer.exe --install --silent --scope=user --no-update-check --json '--local-msix=C:\IT Kits\ChatGPT\ChatGPT-x64.msix' '--log-file=C:\IT Logs\result.jsonl' | ConvertFrom-Json
```

- **范围兼容性**。v1.8.1 省略 `--scope` 时，同账户管理员可能同时尝试整机预置；从 v1.9.0 起，省略范围仅为当前用户安装，仍可重装同版。部署脚本请始终显式选择 `--scope=user` 或 `--scope=machine`。`--arch` 仅供下载和导出。
- 安装结果保留请求时的 `scope`，并以 `effective_scope` 返回实际生效范围（`user` 或 `machine`）。诊断结果的 `installer_kind` 区分安装向导版（`setup`）、已确认签名的便携版（`signed`）、未确认签名的便携版（`portable`）、计划任务副本（`scheduled`）和无法判断（`unknown`）。副本的原始类型见 `task_source`，签名状态见 `signature_status`。普通账户的 `provisioning=not_checked` 表示没有检查整机状态。
- 在线整机部署先比较双官方源（OpenAI CDN 与 Microsoft Store）最高版本与整机预置版本，同版直接返回 `current`，不会下载或要求关闭应用。显式本地包和 `--no-update-check` 跳过在线版本比较，按验签后的包版本判断。
- `--no-update-check` 跳过启动时的版本查询或静默安装前的在线版本比较。下载、导出、诊断和主动检查仍可能联网（在线模式下需放行 `persistent.oaistatic.com`、`displaycatalog.mp.microsoft.com`、`storeapps.api.cdp.microsoft.com` 与 `*.delivery.mp.microsoft.com` 的 HTTPS 访问）。任一官方源可用于查版和新下载。从 v1.10.0 起续传时若原来源持续不可达，会返回 `NETWORK_ERROR` 并保留进度。请稍后重试，或通过 `--pkg-dir` 指定新的空目录重新下载。直接使用整机安装命令时，如果本地 MSIX 旁缺少授权文件，会尝试联网获取。脚本会提前阻止这种情况。
- `--diagnose` 测试 DNS、双官方下载源连通性、代理配置、系统服务、策略、磁盘、PowerShell 组件和本机缓存。隔离网络下可能报告连通性失败。`--check` 比较当前用户的安装版本与双官方源最高正式版（`--json` 额外返回命中的 `source` / `source_label`，单源不可达时返回 `degraded_source` / `degraded_reason`），不能用于确认整机预置。
- **从 v1.8.1 起**　在线静默更新会通过 AppX 复查当前用户注册状态。已安装但远端版本未确认时，会以 `UPDATE_UNCONFIRMED` 和退出码 1 停止。若下载后的签名包与计划升级的版本不一致，会返回 `PACKAGE_VERSION_CHANGED`。请重新查版后再试。上方本地离线命令不依赖在线查版。
- **自动化参数**　安装请使用 `--install --silent`。从 v1.8.1 起，缺少 `--silent` 的安装命令或相互冲突的操作会返回 `BAD_ARGS` 和退出码 1。
- `--json` 为检查、诊断、下载、导出和安装返回单个 JSON 对象。`--log-file` 向 `.jsonl` 或 `.log` 追加已做路径脱敏的时间、退出码和摘要。标准输出可包含完整文件路径或错误详情，集中采集前请检查。默认脚本日志为 `%LOCALAPPDATA%\chatgpt-deploy.jsonl`。

| exit_code | 含义与处理 |
| --- | --- |
| 0 | 成功或确认已是最新版。检查 `status` 区分 `installed`、`provisioned` 和 `current`。 |
| 1 | 参数错误、校验或部署失败、版本未确认、日志写入失败等。检查 `error.code` 和 `log_error`。日志写入失败时先复查实际安装结果。 |
| 2 | 助手忙、应用运行中、需要管理员权限或修复确认。等任务结束或由用户处理后重试。 |
| 10 | 仅 `--check` 使用。远端已确认，存在新版或当前用户尚未安装。 |

## English deployment notes

Use a build whose `--help` lists `--export-offline`. IT can run the same local CLI from a login script or an existing device manager. Keep scheduling, rollout groups, log collection and access control in that system. The installer does not enroll devices or create accounts.

1. On a connected PC, run the export example above for each architecture. Distribute the directory returned in `path` from a managed location. Supply a trusted installer and [deploy.ps1](../scripts/deploy.ps1) separately. Checksums detect transfer damage. A trusted source for the manifest is essential.
2. Run `-ValidateOnly` to check the MSIX and license hashes. Actual deployment also checks the MSIX signature, publisher, identity and native architecture. Windows evaluates license applicability during provisioning.
3. In v1.8.1, omitting `--scope` can also provision for all users when elevated; starting with v1.9.0, omitting it only registers the current user and can reinstall the same version. Always specify the scope in scripts. The install result includes both the requested `scope` and the actual `effective_scope` (`user` or `machine`). Diagnostics include `installer_kind` (`setup`, `signed`, `portable`, `scheduled` or `unknown`), `task_source`, `signature_status`, `account`, `provisioning` and deployment history. Standard users return `not_checked` for provisioning. Online machine deployments compare the highest official version across OpenAI CDN and Microsoft Store against the provisioned version and can return `current` before downloading. Local packages and `--no-update-check` use the verified manifest. Choose `-Scope user` in the target user's session for per-user registration or `-Scope machine` from an elevated session for verified provisioning. An already registered or provisioned package of the same version returns `current` after verification. Confirm registration and launch after sign-in using the [Windows acceptance checklist](windows-acceptance.md). The script never forces application shutdown or approves a repair. Pilot both architectures before wider rollout.
4. `--no-update-check` skips startup or silent version comparisons. An online download, diagnostics, export, or a missing provisioning license can still cause HTTPS requests to `persistent.oaistatic.com` (OpenAI CDN) and `displaycatalog.mp.microsoft.com`, `storeapps.api.cdp.microsoft.com`, `*.delivery.mp.microsoft.com` (Microsoft Store). Either official source supports checks and new downloads. Starting with v1.10.0, a resume returns `NETWORK_ERROR` and preserves progress if the original source remains unreachable. Retry later or use `--pkg-dir` with a new empty directory to start over. The offline wrapper requires a complete local bundle. `--check` reports current-user status (including `source`, `source_label`, and single-source `degraded_source` / `degraded_reason` in `--json` mode).
5. Read the process status and the JSON `exit_code`. Zero means success, 1 means failure or unconfirmed status, 2 requires action, and 10 means an update or first install is available during `--check`. Review raw output for paths before forwarding. The optional `--log-file` appends a redacted summary in JSON Lines format. If logging failed, verify the installed version before retrying.
6. Starting with v1.8.1, online silent updates check the current user's AppX registration. If an installed app's update cannot be confirmed, expect `UPDATE_UNCONFIRMED`. A verified package that differs from the planned upgrade returns `PACKAGE_VERSION_CHANGED`. Check again before retrying. An incomplete `--install` command without `--silent` or conflicting commands return `BAD_ARGS`. All three errors use exit code 1.
