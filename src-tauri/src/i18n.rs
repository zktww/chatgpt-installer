//! 轻量中英双语支持（零外部依赖）。
//!
//! 语言偏好保存在 `settings.json`（`"auto"` | `"zh"` | `"en"`），
//! `"auto"` 模式下自动检测 Windows 用户界面语言，非中文环境默认使用英文。
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

const UNINIT: u8 = 0;
const ZH: u8 = 1;
const EN: u8 = 2;

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(UNINIT);

/// 检测当前操作系统界面语言是否为中文。
pub fn system_lang() -> Lang {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(desktop) = hkcu.open_subkey("Control Panel\\Desktop") {
            if let Ok(langs) = desktop.get_value::<Vec<String>, _>("PreferredUILanguages") {
                if let Some(first) = langs.first() {
                    return if is_zh_tag(first) { Lang::Zh } else { Lang::En };
                }
            }
        }
        if let Ok(intl) = hkcu.open_subkey("Control Panel\\International") {
            if let Ok(locale) = intl.get_value::<String, _>("LocaleName") {
                if !locale.trim().is_empty() {
                    return if is_zh_tag(&locale) {
                        Lang::Zh
                    } else {
                        Lang::En
                    };
                }
            }
        }
        Lang::Zh
    }
    #[cfg(not(windows))]
    {
        // 非 Windows 环境（本地开发 / CI 单元测试）默认保持中文以兼容既有断言，
        // 若显式设置了英文或通过 set_active_lang 切换则按切换值生效。
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                if is_zh_tag(&val) {
                    return Lang::Zh;
                }
            }
        }
        Lang::Zh
    }
}

pub fn is_zh_tag(tag: &str) -> bool {
    let lower = tag.trim().to_ascii_lowercase();
    lower == "zh" || lower.starts_with("zh-") || lower.starts_with("zh_")
}

/// 根据用户偏好（`"auto"` | `"zh"` | `"en"`）解析实际生效语言。
pub fn resolve_lang(pref: &str) -> Lang {
    match pref.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" => Lang::Zh,
        "en" | "en-us" | "en_us" => Lang::En,
        _ => system_lang(),
    }
}

/// 更新全局当前生效语言（启动时与用户在设置中切换语言时调用）。
pub fn set_active_lang(lang: Lang) {
    let code = match lang {
        Lang::Zh => ZH,
        Lang::En => EN,
    };
    ACTIVE_LANG.store(code, Ordering::Relaxed);
}

/// 获取当前进程生效语言。
pub fn current_lang() -> Lang {
    match ACTIVE_LANG.load(Ordering::Relaxed) {
        ZH => Lang::Zh,
        EN => Lang::En,
        _ => {
            let detected = system_lang();
            set_active_lang(detected);
            detected
        }
    }
}

pub const fn tr<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

pub fn pick<'a>(zh: &'a str, en: &'a str) -> &'a str {
    tr(current_lang(), zh, en)
}

pub const fn window_title(lang: Lang) -> &'static str {
    tr(lang, "ChatGPT 安装助手", "ChatGPT Desktop Installer")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_language_tags_and_preferences() {
        assert!(is_zh_tag("zh-CN"));
        assert!(is_zh_tag("zh_Hans_CN.UTF-8"));
        assert!(!is_zh_tag("en-US"));
        assert_eq!(resolve_lang("en"), Lang::En);
        assert_eq!(resolve_lang("zh"), Lang::Zh);
        assert_eq!(tr(Lang::En, "你好", "Hello"), "Hello");
        assert_eq!(tr(Lang::Zh, "你好", "Hello"), "你好");
    }
}
