//! 统一错误类型：错误码 + 中英文说明 + 修复建议，前端可直接展示。
use serde::Serialize;

use crate::i18n::{current_lang, pick, tr, Lang};

#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
    pub hint: String,
}

impl AppError {
    pub fn new(code: &str, message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            hint: hint.into(),
        }
    }

    pub fn need_elevation() -> Self {
        Self::new(
            "NEED_ELEVATION",
            pick("安装需要管理员权限", "Administrator privileges required"),
            pick(
                "点击确定后程序将请求提权并自动继续安装，这是安装应用包的常规要求。",
                "Click Continue to grant elevation and resume automatically.",
            ),
        )
    }

    pub fn uac_cancelled() -> Self {
        Self::new(
            "UAC_CANCELLED",
            pick("未获得管理员权限", "Administrator permission was not granted"),
            pick(
                "系统权限确认窗口被取消或拒绝。点击「重试」可再次请求；如果你的账号不是管理员，请联系电脑管理员。",
                "The UAC prompt was cancelled or denied. Click Retry to try again, or contact your IT administrator if your account lacks admin rights.",
            ),
        )
    }

    pub fn busy() -> Self {
        Self::new(
            "BUSY",
            pick("下载正在进行中", "A download is currently in progress"),
            pick(
                "请等待当前下载完成或暂停后再操作。",
                "Please wait for the download to finish or pause it first.",
            ),
        )
    }

    pub fn cancelled() -> Self {
        Self::new(
            "CANCELLED",
            pick("已取消", "Cancelled"),
            pick(
                "下载已停止，进度已保留，随时可以继续。",
                "Download stopped. Progress has been saved and can be resumed anytime.",
            ),
        )
    }

    pub fn paused() -> Self {
        Self::new(
            "PAUSED",
            pick("已暂停", "Paused"),
            pick(
                "下载已暂停，进度已保留，点击继续可恢复下载。",
                "Download paused. Progress is saved—click Resume to continue.",
            ),
        )
    }

    pub fn chatgpt_running() -> Self {
        Self::new(
            "CHATGPT_RUNNING",
            pick("ChatGPT 正在运行", "ChatGPT is currently running"),
            pick(
                "继续安装将关闭正在运行的 ChatGPT，请先保存工作。",
                "Continuing will close the running ChatGPT app. Please save your work first.",
            ),
        )
    }

    /// 把 PowerShell / 部署工具的原始输出映射到已知错误码（按当前生效语言输出说明）。
    pub fn from_deploy_output(output: &str) -> Self {
        Self::from_deploy_output_lang(output, current_lang())
    }

    pub fn from_deploy_output_lang(output: &str, lang: Lang) -> Self {
        // 注意：先转大写再匹配，模式串必须也是大写（"0x" 会变成 "0X"）
        let o = output.to_uppercase();
        if o.contains("0X80073D02") {
            Self::new(
                "0x80073D02",
                tr(
                    lang,
                    "ChatGPT 正在运行中，无法覆盖安装",
                    "ChatGPT is currently running and cannot be updated in place",
                ),
                tr(
                    lang,
                    "请完全退出程序（含右下角托盘图标）后重试；或在任务管理器中结束 ChatGPT.exe。",
                    "Quit ChatGPT completely (including its system tray icon) or end ChatGPT.exe in Task Manager, then retry.",
                ),
            )
        } else if o.contains("0X80073CFD") {
            Self::new(
                "0x80073CFD",
                tr(
                    lang,
                    "系统禁止安装本地应用包（旁加载被禁用）",
                    "App sideloading is disabled on this system",
                ),
                tr(
                    lang,
                    "可能受企业组策略限制，请手动前往「设置 → 系统 → 开发者选项」检查，或联系系统管理员开启应用旁加载。",
                    "This device may be restricted by Group Policy. Check Settings → System → For developers, or ask your IT administrator to enable app sideloading.",
                ),
            )
        } else if o.contains("0X800B0109") {
            Self::new(
                "0x800B0109",
                tr(lang, "安装包签名不受信任", "Package certificate is not trusted"),
                tr(
                    lang,
                    "安装包可能在传输中损坏。请删除安装包后重新下载；若反复出现请更换网络环境。",
                    "The package may have been corrupted in transit. Discard and re-download it, or check your system root certificates.",
                ),
            )
        } else if o.contains("0X80073D28") {
            Self::new(
                "0x80073D28",
                tr(
                    lang,
                    "安装需要管理员权限",
                    "Administrator privileges required for installation",
                ),
                tr(
                    lang,
                    "请以管理员身份运行本程序后重试。",
                    "Please run this installer as Administrator and try again.",
                ),
            )
        } else if o.contains("0X80070005") {
            Self::new(
                "0x80070005",
                tr(lang, "拒绝访问", "Access denied"),
                tr(
                    lang,
                    "可能是权限不足或安全软件拦截。请以管理员身份运行，或暂时关闭拦截后重试。",
                    "Insufficient permissions or blocked by security software. Run as Administrator or temporarily disable interference and retry.",
                ),
            )
        } else if o.contains("0X80073CF3") {
            Self::new(
                "0x80073CF3",
                tr(
                    lang,
                    "安装包依赖缺失或冲突",
                    "Missing or conflicting package dependencies",
                ),
                tr(
                    lang,
                    "请先通过 Windows 更新把系统补到最新，再重试安装。",
                    "Install the latest Windows Updates first, then try installing again.",
                ),
            )
        } else if o.contains("0X80073D06") {
            Self::new(
                "0x80073D06",
                tr(
                    lang,
                    "已安装更新版本的 ChatGPT",
                    "A newer version of ChatGPT is already installed",
                ),
                tr(
                    lang,
                    "当前安装包版本低于已安装版本，无需重复安装。",
                    "The selected package version is older than the installed version.",
                ),
            )
        } else if o.contains("0X80070070") || o.contains("0X80073CF4") {
            let code = if o.contains("0X80073CF4") {
                "0x80073CF4"
            } else {
                "0x80070070"
            };
            Self::new(
                code,
                tr(
                    lang,
                    "系统盘可用空间不足，无法展开应用包",
                    "Not enough free space on system drive to unpack MSIX",
                ),
                tr(
                    lang,
                    "即使下载目录改到了其他盘，Windows 安装 MSIX 仍需在 C 盘（WindowsApps）解压约 2 GB 文件。请清理 C 盘空间后重试。",
                    "Even when downloading to another drive, Windows unpacks ~2 GB into C:\\Program Files\\WindowsApps. Free up space on C: and retry.",
                ),
            )
        } else if o.contains("0X80073CF9") {
            Self::new(
                "0x80073CF9",
                tr(
                    lang,
                    "Windows 应用部署服务异常（精简版系统常见）",
                    "Windows AppX Deployment Service error",
                ),
                tr(
                    lang,
                    "请按 Win+R 输入 services.msc，确认 AppX Deployment Service (AppXSvc)、Client License Service (ClipSVC) 与 Windows Update 未被禁用，或重启电脑后重试。",
                    "Press Win+R → services.msc and ensure AppX Deployment Service (AppXSvc), Client License Service (ClipSVC), and Windows Update are not disabled, or restart Windows.",
                ),
            )
        } else if o.contains("0X80070422") {
            Self::new(
                "0x80070422",
                tr(
                    lang,
                    "系统关键安装服务被禁用",
                    "Required Windows deployment service is disabled",
                ),
                tr(
                    lang,
                    "系统优化工具或精简版镜像禁用了 AppXSvc / ClipSVC / Windows Update 服务。请在 services.msc 中将其启动类型恢复为「手动」后重试。",
                    "AppXSvc, ClipSVC, or Windows Update was disabled. Set their Startup Type back to Manual in services.msc and retry.",
                ),
            )
        } else if o.contains("0X80073CF6") {
            Self::new(
                "0x80073CF6",
                tr(lang, "应用包注册失败", "AppX package registration failed"),
                tr(
                    lang,
                    "可能是旧版包缓存冲突或系统组件异常。建议重启电脑后重试，或先在右上角「设置 → 卸载 ChatGPT」清理后再安装。",
                    "Possible stale package cache conflict. Restart your PC and retry, or run Settings → Uninstall ChatGPT first.",
                ),
            )
        } else {
            // 未知错误：保留原始输出片段，方便排错
            let snippet: String = output.chars().take(400).collect();
            let trimmed = snippet.trim();
            Self::new(
                "INSTALL_FAILED",
                tr(lang, "安装失败（未知错误）", "Installation failed (unknown error)"),
                match lang {
                    Lang::Zh => format!("可在「预览反馈内容」中检查问题摘要。以下是本机返回的详细信息，请勿直接分享敏感内容。\n{trimmed}"),
                    Lang::En => format!(
                        "Use \"Preview feedback\" to review the summary. Check the following local details for private information before sharing.\n{trimmed}"
                    ),
                },
            )
        }
    }

    pub fn network(detail: impl Into<String>) -> Self {
        let d = detail.into();
        match current_lang() {
            Lang::Zh => Self::new(
                "NETWORK_ERROR",
                "网络连接失败",
                format!(
                    "无法连接到官方下载源（{d}）。请检查网络或代理后重试。助手会复用仍然有效的下载进度。"
                ),
            ),
            Lang::En => Self::new(
                "NETWORK_ERROR",
                "Network connection failed",
                format!(
                    "Unable to reach the official CDN ({d}). Check the network or proxy and retry. Valid checkpoints will be reused."
                ),
            ),
        }
    }

    /// 该错误是否暗示“换管理员身份重试可能成功”。
    /// 注意：已提权仍报此类错误时，应直接返回原始错误，避免提权死循环。
    pub fn is_elevation_error(&self) -> bool {
        matches!(
            self.code.as_str(),
            "0x80073CFD" | "0x80073D28" | "0x80070005"
        )
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_known_deploy_codes_case_insensitively() {
        assert_eq!(
            AppError::from_deploy_output("HRESULT: 0x80073d02 ...").code,
            "0x80073D02"
        );
        assert_eq!(
            AppError::from_deploy_output("error 0x80073CFD").code,
            "0x80073CFD"
        );
        assert_eq!(
            AppError::from_deploy_output("error 0x80073D06").code,
            "0x80073D06"
        );
        assert_eq!(
            AppError::from_deploy_output("HRESULT 0x80070070 disk full").code,
            "0x80070070"
        );
        assert_eq!(
            AppError::from_deploy_output("Deployment failed with 0x80073cf4").code,
            "0x80073CF4"
        );
        assert_eq!(
            AppError::from_deploy_output("Install failed 0x80073cf9").code,
            "0x80073CF9"
        );
        assert_eq!(
            AppError::from_deploy_output("Service disabled 0x80070422").code,
            "0x80070422"
        );
        assert_eq!(
            AppError::from_deploy_output("Package could not be registered 0x80073CF6").code,
            "0x80073CF6"
        );
    }

    #[test]
    fn localizes_deploy_errors_in_english() {
        let en = AppError::from_deploy_output_lang("error 0x80073CFD", Lang::En);
        assert_eq!(en.code, "0x80073CFD");
        assert!(en.message.contains("sideloading"));
    }

    #[test]
    fn unknown_output_keeps_snippet() {
        let e = AppError::from_deploy_output("something odd happened");
        assert_eq!(e.code, "INSTALL_FAILED");
        assert!(e.hint.contains("something odd happened"));
    }

    #[test]
    fn elevation_errors() {
        assert!(AppError::from_deploy_output("0x80073CFD").is_elevation_error());
        assert!(AppError::from_deploy_output("0x80073D28").is_elevation_error());
        assert!(AppError::from_deploy_output("0x80070005").is_elevation_error());
        assert!(!AppError::from_deploy_output("0x80073D02").is_elevation_error());
    }
}
