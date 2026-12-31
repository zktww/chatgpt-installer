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

    #[cfg(windows)]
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
        // Policy and prerequisite failures take precedence over secondary
        // access errors so that mixed diagnostics never trigger a repair.
        // https://learn.microsoft.com/windows/win32/appxpkg/troubleshooting
        if o.contains("0X80073D01") {
            Self::new(
                "0x80073D01",
                tr(lang, "系统策略阻止了应用部署", "Policy blocked app deployment"),
                tr(
                    lang,
                    "请将错误码提供给系统管理员，确认当前账户和设备是否允许安装此应用。安装助手不会更改组织策略。",
                    "Ask your administrator whether this account and device can install the app. Include the error code. Organization policy will be left unchanged.",
                ),
            )
        } else if o.contains("0X80073CFD") {
            Self::new(
                "0x80073CFD",
                tr(
                    lang,
                    "未满足安装包的前置条件",
                    "An installation prerequisite was not met",
                ),
                tr(
                    lang,
                    "请在环境检查中核对 Windows 版本和系统组件，并查看 Windows 部署日志中列出的具体要求。",
                    "Check the Windows version and system components in diagnostics. Review the Windows deployment log for the specific requirement.",
                ),
            )
        } else if o.contains("0X80073D02") {
            Self::new(
                "0x80073D02",
                tr(
                    lang,
                    "安装所需的资源正在使用中",
                    "Resources needed for installation are in use",
                ),
                tr(
                    lang,
                    "请保存工作并退出占用资源的应用（包括可能仍在托盘中运行的 ChatGPT），然后重试。",
                    "Save your work and close the affected apps, including ChatGPT if it is still in the system tray, then retry.",
                ),
            )
        } else if o.contains("0X80073CFF") {
            Self::new(
                "0x80073CFF",
                tr(
                    lang,
                    "未满足应用旁加载或许可要求",
                    "App sideloading or licensing requirements were not met",
                ),
                tr(
                    lang,
                    "请检查设备是否允许安装受信任的应用包，以及许可是否适用。受管理的设备请联系系统管理员。",
                    "Check whether the device allows trusted app packages and has the required license. For managed devices, contact your administrator.",
                ),
            )
        } else if o.contains("0X800B0109") {
            Self::new(
                "0x800B0109",
                tr(lang, "安装包签名不受信任", "Package certificate is not trusted"),
                tr(
                    lang,
                    "请核对安装包来源和系统证书链，解决信任问题后重新验签。受管理的设备请联系管理员。",
                    "Check the package source and the system certificate chain before verifying again. For managed devices, contact your administrator.",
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
                    "请确认当前账户有权读取安装包，并检查 Windows 安全中心的保护历史记录。受管理的设备请联系管理员。",
                    "Check read access to the package and review Protection History in Windows Security. For managed devices, contact your administrator.",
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
                    "可用空间不足，无法展开应用包",
                    "Not enough free space to unpack the MSIX",
                ),
                tr(
                    lang,
                    "请检查应用安装盘和系统盘的剩余空间。更换下载目录后，安装盘仍需有足够空间展开 MSIX。",
                    "Check free space on the installation and system drives. Moving the download still requires space on the installation drive to unpack the MSIX.",
                ),
            )
        } else if o.contains("0X80073CF9") {
            Self::new(
                "0x80073CF9",
                tr(
                    lang,
                    "Windows 无法安装应用包",
                    "Windows could not install the app package",
                ),
                tr(
                    lang,
                    "请运行安装诊断，并查看事件查看器中 AppXDeployment-Server 日志的具体错误。",
                    "Run diagnostics and check the AppXDeployment-Server log in Event Viewer for the underlying error.",
                ),
            )
        } else if o.contains("0X80070422") {
            Self::new(
                "0x80070422",
                tr(
                    lang,
                    "所需的 Windows 服务无法启动",
                    "A required Windows service could not start",
                ),
                tr(
                    lang,
                    "请运行安装诊断，检查部署服务是否被禁用。受管理的设备请联系管理员。",
                    "Run diagnostics to check for disabled deployment services. For managed devices, contact your administrator.",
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
        let raw = detail.into();
        let d = crate::cmds::redact_url_secrets(&raw);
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

    /// A network error that keeps the reason. `reqwest::Error` itself only
    /// prints "error sending request", hiding timeouts, refused connections
    /// and proxy failures behind one message.
    pub fn request(e: &reqwest::Error) -> Self {
        Self::network(describe_request_error(e))
    }

    /// 该错误是否暗示“换管理员身份重试可能成功”。
    /// 注意：已提权仍报此类错误时，应直接返回原始错误，避免提权死循环。
    pub fn is_elevation_error(&self) -> bool {
        matches!(self.code.as_str(), "0x80073D28" | "0x80070005")
    }
}

/// Short English description of a failed request: a stable leading kind
/// (`timed out`, `connect failed`, `HTTP 503`, ...) followed by the source
/// chain. URLs are never included, so signed query strings cannot leak.
pub fn describe_request_error(e: &reqwest::Error) -> String {
    use std::error::Error as _;
    if let Some(status) = e.status() {
        return format!("HTTP {}", status.as_u16());
    }
    let kind = if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "connect failed"
    } else if e.is_body() {
        "response body interrupted"
    } else if e.is_decode() {
        "invalid response"
    } else if e.is_redirect() {
        "redirect rejected"
    } else {
        "request failed"
    };
    let mut out = String::from(kind);
    let mut source = e.source();
    for _ in 0..6 {
        let Some(err) = source else { break };
        let text = err.to_string();
        let text = text.trim();
        if !text.is_empty() && !out.contains(text) {
            out.push_str(": ");
            out.push_str(text);
        }
        source = err.source();
    }
    out.chars().take(240).collect()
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
    fn distinguishes_policy_prerequisites_and_licensing_before_suggesting_elevation() {
        for (output, code, zh, en) in [
            (
                "0x80070005 0x80073d01 0x80073cff",
                "0x80073D01",
                "策略",
                "Policy",
            ),
            (
                "0x80073cff 0x80073cfd 0x80070005",
                "0x80073CFD",
                "前置条件",
                "prerequisite",
            ),
            ("0x80073cff", "0x80073CFF", "旁加载", "sideloading"),
            ("0x80073d02", "0x80073D02", "资源", "Resources"),
        ] {
            for (lang, message) in [(Lang::Zh, zh), (Lang::En, en)] {
                let error = AppError::from_deploy_output_lang(output, lang);
                assert_eq!(error.code, code);
                assert!(error.message.contains(message));
                assert!(!error.is_elevation_error());
            }
        }
    }

    #[test]
    fn unknown_output_keeps_snippet() {
        let e = AppError::from_deploy_output("something odd happened");
        assert_eq!(e.code, "INSTALL_FAILED");
        assert!(e.hint.contains("something odd happened"));
    }

    #[test]
    fn elevation_errors() {
        assert!(AppError::from_deploy_output("0x80073D28").is_elevation_error());
        assert!(AppError::from_deploy_output("0x80070005").is_elevation_error());
        assert!(!AppError::from_deploy_output("0x80073D02").is_elevation_error());
    }

    fn blocking_client(timeout: std::time::Duration) -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(timeout)
            .build()
            .unwrap()
    }

    #[test]
    fn request_errors_keep_the_failure_kind_without_the_url() {
        // A port nobody listens on: the connection is refused.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = closed.local_addr().unwrap();
        drop(closed);
        let refused = blocking_client(std::time::Duration::from_secs(10))
            .get(format!("http://{addr}/pkg?P4=secret"))
            .send()
            .unwrap_err();
        let text = describe_request_error(&refused);
        assert!(text.starts_with("connect failed"), "{text}");
        assert!(!text.contains("secret") && !text.contains("/pkg"));

        // A server that accepts but never answers: the request times out.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = silent.local_addr().unwrap();
        let held = std::thread::spawn(move || {
            let conn = silent.accept();
            std::thread::sleep(std::time::Duration::from_millis(600));
            drop(conn);
        });
        let slow = blocking_client(std::time::Duration::from_millis(150))
            .get(format!("http://{addr}/pkg"))
            .send()
            .unwrap_err();
        let err = AppError::request(&slow);
        assert_eq!(err.code, "NETWORK_ERROR");
        assert!(describe_request_error(&slow).starts_with("timed out"));
        assert!(err.hint.contains("timed out"));
        held.join().unwrap();
    }

    #[test]
    fn network_error_never_leaks_signed_query_strings_or_proxy_credentials() {
        let err = AppError::network(
            "error sending request for url (https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg?P1=1797840000&P4=topSecretToken): connection reset",
        );
        assert!(!err.hint.contains("topSecretToken"));
        assert!(!err.hint.contains("P1="));
        let expected_url =
            "https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/pkg";
        assert!(err.hint.contains(expected_url));
    }
}
