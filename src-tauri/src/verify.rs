//! 安装前校验：Authenticode 签名 + 发布者 + 颁发者 + 包身份。
//!
//! 信任依据是**签名是否有效**，而非哈希比对——
//! 官方下载地址是固定 latest 指针，版本会变，哈希无法 pin。
#[cfg(windows)]
pub(crate) mod handoff;

use std::io::Read;
use std::path::Path;

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

#[cfg(any(windows, test))]
use crate::constants::*;
use crate::errors::AppError;
#[cfg(windows)]
use crate::i18n::current_lang;
use crate::i18n::{pick, tr, Lang};

#[derive(Debug, Clone, Serialize)]
pub struct VerifyInfo {
    /// "Valid" 等
    pub signature: String,
    pub publisher: String,
    /// 签名证书颁发者（Microsoft Marketplace CA）
    pub issuer: String,
    pub identity: String,
    pub version: String,
    pub size: u64,
}

/// Get-AuthenticodeSignature 的精简结果（一次 PowerShell 调用取全）。
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct SigInfo {
    #[serde(rename = "Status", default)]
    status: String,
    #[serde(rename = "Subject", default)]
    subject: Option<String>,
    #[serde(rename = "Issuer", default)]
    issuer: Option<String>,
}

/// 证书 DN（如 `CN=xxx, O=yyy`）中是否存在**完全相等**的某个 RDN。
/// 比 `contains` 更严格：防止 `CN=evil-<GUID>` 这类前后缀拼接混过去。
#[cfg_attr(not(windows), allow(dead_code))]
fn dn_has(dn: &str, rdn: &str) -> bool {
    dn.split(',')
        .map(str::trim)
        .any(|p| p.eq_ignore_ascii_case(rdn))
}

pub(crate) const MIN_PACKAGE_BYTES: u64 = 10 * 1024 * 1024;

pub fn verify_package(msix_path: &Path) -> Result<VerifyInfo, AppError> {
    verify_for_arch(msix_path, crate::sys::native_arch())
}

// Alternate architectures are accepted only for saving and exporting files.
// A handoff always starts with verify_package on the native architecture.
pub fn verify_for_arch(msix_path: &Path, host_arch: &str) -> Result<VerifyInfo, AppError> {
    #[cfg(not(windows))]
    {
        let _ = (msix_path, host_arch);
        Err(AppError::new(
            "UNSUPPORTED_OS",
            pick(
                "校验仅支持在 Windows 上执行",
                "Verification is only supported on Windows",
            ),
            pick(
                "请在 Windows 10（19041+）/ Windows 11 上运行本程序。",
                "Please run this installer on Windows 10 (build 19041+) or Windows 11.",
            ),
        ))
    }
    #[cfg(windows)]
    {
        crate::env_check::ensure_supported_windows_build()?;

        let lang = current_lang();
        let size = std::fs::metadata(msix_path).map(|m| m.len()).map_err(|e| {
            AppError::new(
                "IO_ERROR",
                pick("无法读取安装包", "Unable to read package file"),
                e.to_string(),
            )
        })?;
        verify_content(
            msix_path,
            size,
            host_arch,
            lang,
            query_authenticode_signature,
        )
    }
}

/// The signature provider is the only platform dependency after file metadata
/// and OS checks. A result can be consumed once while the same file is locked.
#[cfg(any(windows, test))]
fn verify_content(
    msix_path: &Path,
    size: u64,
    host_arch: &str,
    lang: Lang,
    query_signature: impl FnOnce(&Path, Lang) -> Result<SigInfo, AppError>,
) -> Result<VerifyInfo, AppError> {
    if size < MIN_PACKAGE_BYTES {
        return Err(AppError::new(
            "BAD_PACKAGE",
            pick(
                "安装包体积异常（可能下载不完整）",
                "Abnormal package size (file may be incomplete)",
            ),
            pick(
                "请检查所选文件或删除安装包后重新下载。",
                "Check the selected file or re-download the package.",
            ),
        ));
    }

    // 0. 若存在商店下载写入的 `.sha256` 侧车文件，先做本地 SHA-256 完整性核验
    verify_sidecar_sha256(msix_path)?;

    // 1. 先读清单（纯本地、毫秒级）：格式/身份/架构不对就不必再启动 PowerShell
    let manifest = read_manifest(msix_path)?;
    if manifest.name != EXPECTED_IDENTITY {
        return Err(AppError::new(
            "BAD_IDENTITY",
            match lang {
                Lang::Zh => format!("包身份异常（{}）", manifest.name),
                Lang::En => format!("Unexpected package identity ({})", manifest.name),
            },
            pick(
                "该文件不是官方 ChatGPT 桌面版安装包，已中止安装。",
                "This file is not the official ChatGPT desktop package. Installation aborted.",
            ),
        ));
    }
    if !dn_has(&manifest.publisher, &format!("CN={EXPECTED_PUBLISHER_CN}")) {
        return Err(AppError::new(
            "BAD_PUBLISHER",
            pick(
                "包清单发布者与官方不一致",
                "Manifest publisher does not match OpenAI",
            ),
            match lang {
                Lang::Zh => {
                    format!("清单发布者：{}。为安全起见已中止安装。", manifest.publisher)
                }
                Lang::En => format!(
                    "Manifest publisher: {}. Installation aborted for safety.",
                    manifest.publisher
                ),
            },
        ));
    }
    if !arch_matches_host(&manifest.arch, host_arch) {
        return Err(AppError::new(
            "BAD_ARCH",
            match lang {
                Lang::Zh => format!("安装包架构与本机不匹配（包为 {}）", manifest.arch),
                Lang::En => {
                    format!(
                        "Package architecture mismatch (package is {})",
                        manifest.arch
                    )
                }
            },
            pick(
                "请选择或重新下载与本机 CPU 架构一致的版本。",
                "Please choose or download the package matching your CPU architecture.",
            ),
        ));
    }

    // 2. 一次 PowerShell 调用取签名状态 / 主体 / 颁发者
    //    （显式加载 Microsoft.PowerShell.Security 并开启 Stop 错误级别，区分组件加载故障与真签名无效）
    let sig = query_signature(msix_path, lang)?;

    // 3. 发布者必须精确等于 OpenAI 的商店发布者标识
    let subject = sig.subject.unwrap_or_default();
    if !dn_has(&subject, &format!("CN={}", EXPECTED_PUBLISHER_CN)) {
        return Err(AppError::new(
            "BAD_PUBLISHER",
            pick(
                "签名发布者与官方不一致",
                "Certificate publisher does not match OpenAI",
            ),
            match lang {
                Lang::Zh => format!("实际发布者：{subject}。为安全起见已中止安装。"),
                Lang::En => {
                    format!("Actual publisher: {subject}. Installation aborted for safety.")
                }
            },
        ));
    }

    // 4. 颁发者必须是微软（Microsoft Marketplace CA）：
    //    防止其他受信任 CA 给同名 CN 签发的证书混过去
    let issuer = sig.issuer.unwrap_or_default();
    if !dn_has(&issuer, EXPECTED_ISSUER_O) {
        return Err(AppError::new(
            "BAD_ISSUER",
            pick(
                "签名证书颁发者不是微软",
                "Certificate was not issued by Microsoft",
            ),
            match lang {
                Lang::Zh => format!("实际颁发者：{issuer}。为安全起见已中止安装。"),
                Lang::En => {
                    format!("Actual issuer: {issuer}. Installation aborted for safety.")
                }
            },
        ));
    }

    Ok(VerifyInfo {
        signature: sig.status.trim().to_string(),
        publisher: EXPECTED_PUBLISHER_CN.to_string(),
        issuer: issuer_cn(&issuer),
        identity: manifest.name,
        version: manifest.version,
        size,
    })
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn verify_sidecar_sha256(msix_path: &Path) -> Result<(), AppError> {
    let sidecar = msix_path.with_extension("sha256");
    let raw = match std::fs::read_to_string(&sidecar) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(AppError::new(
                "IO_ERROR",
                pick(
                    "无法读取安装包校验文件",
                    "Unable to read package checksum file",
                ),
                e.to_string(),
            ))
        }
    };
    let expected = raw
        .split_whitespace()
        .next()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            AppError::new(
                "HASH_MISMATCH",
                pick(
                    "安装包 SHA-256 校验记录异常",
                    "Invalid package SHA-256 sidecar",
                ),
                pick(
                    "请删除缓存包后重新下载。",
                    "Please delete the cached package and re-download.",
                ),
            )
        })?;
    let actual = crate::maintenance::sha256(msix_path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(AppError::new(
            "HASH_MISMATCH",
            pick(
                "安装包 SHA-256 校验未通过",
                "Package SHA-256 verification failed",
            ),
            pick(
                "本地文件哈希与微软商店官方摘要不一致，已阻止安装，请重新下载。",
                "Local file digest does not match the official Microsoft Store SHA-256. Installation blocked; please re-download.",
            ),
        ));
    }
    Ok(())
}

/// 取颁发者 DN 里的 CN 部分用于展示（取不到就原样返回）。
#[cfg_attr(not(windows), allow(dead_code))]
fn issuer_cn(dn: &str) -> String {
    dn.split(',')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("CN="))
        .unwrap_or(dn)
        .to_string()
}

#[cfg(windows)]
fn query_authenticode_signature(msix_path: &Path, lang: Lang) -> Result<SigInfo, AppError> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         Import-Module Microsoft.PowerShell.Security -ErrorAction Stop; \
         $s = Get-AuthenticodeSignature -LiteralPath {}; \
         [pscustomobject]@{{ Status = [string]$s.Status; \
         Subject = [string]$s.SignerCertificate.Subject; \
         Issuer = [string]$s.SignerCertificate.Issuer }} | ConvertTo-Json -Compress",
        crate::ps::quote_single(&msix_path.to_string_lossy())
    );
    let out = crate::ps::run(&script)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    parse_and_validate_sig_output(out.status.success(), &stdout, &stderr, lang)
}

fn verify_component_error(detail: &str, lang: Lang) -> AppError {
    let clean: String = detail
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(220)
        .collect();
    let reason = if clean.is_empty() {
        String::from(tr(lang, "无返回状态", "empty status"))
    } else {
        clean
    };
    AppError::new(
        "VERIFY_COMPONENT_ERROR",
        tr(
            lang,
            "系统数字签名校验组件加载失败",
            "System signature verification component failed to load",
        ),
        match lang {
            Lang::Zh => format!(
                "未能调用 Windows PowerShell 的 Microsoft.PowerShell.Security 验签模块（{reason}）。请尝试从资源管理器直接双击启动安装助手（避免继承异常的终端环境变量），或在管理员终端运行 sfc /scannow 修复系统组件后重试；未完成验签前已阻止安装。"
            ),
            Lang::En => format!(
                "Failed to run Windows PowerShell's Microsoft.PowerShell.Security module ({reason}). Launch the installer directly from File Explorer (to avoid inherited terminal environment conflicts) or run 'sfc /scannow' as Administrator. Installation remains blocked until verification succeeds."
            ),
        },
    )
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_and_validate_sig_output(
    exit_ok: bool,
    stdout: &str,
    stderr: &str,
    lang: Lang,
) -> Result<SigInfo, AppError> {
    let err_trimmed = stderr.trim();
    let out_trimmed = stdout.trim();
    let fallback_detail = if !err_trimmed.is_empty() {
        err_trimmed
    } else {
        out_trimmed
    };

    if !exit_ok {
        return Err(verify_component_error(fallback_detail, lang));
    }

    let sig: SigInfo = serde_json::from_str(out_trimmed)
        .map_err(|_| verify_component_error(fallback_detail, lang))?;

    let status = sig.status.trim();
    if status.is_empty() {
        return Err(verify_component_error(fallback_detail, lang));
    }

    if status != "Valid" {
        return Err(AppError::new(
            "BAD_SIGNATURE",
            match lang {
                Lang::Zh => format!("数字签名无效（{status}）"),
                Lang::En => format!("Invalid digital signature ({status})"),
            },
            tr(
                lang,
                "安装包可能已损坏或被篡改。请勿安装来源不明的安装包，或重新从官方源下载。",
                "The package may be corrupted or tampered with. Do not install untrusted files—re-download from the official CDN.",
            ),
        ));
    }

    Ok(sig)
}

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct ManifestIdentity {
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub arch: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn arch_matches_host(manifest_arch: &str, host_arch: &str) -> bool {
    let a = manifest_arch.trim();
    if a.is_empty() || a.eq_ignore_ascii_case("neutral") {
        return true;
    }
    match host_arch {
        "x86_64" | "x64" => a.eq_ignore_ascii_case("x64"),
        "aarch64" | "arm64" => a.eq_ignore_ascii_case("arm64"),
        _ => false,
    }
}

/// 从 MSIX（zip 格式）中读取 AppxManifest.xml 的 Identity 元数据（上限 1 MB，防畸形压缩流）。
pub(crate) fn read_manifest(path: &Path) -> Result<ManifestIdentity, AppError> {
    let file = std::fs::File::open(path).map_err(|e| {
        AppError::new(
            "IO_ERROR",
            pick("无法打开安装包", "Unable to open package file"),
            e.to_string(),
        )
    })?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| {
        AppError::new(
            "BAD_PACKAGE",
            pick("安装包格式错误", "Invalid MSIX archive format"),
            pick(
                "文件不是有效的 MSIX（zip）格式，请检查文件或重新下载。",
                "File is not a valid MSIX archive. Please check the file or re-download.",
            ),
        )
    })?;
    let entry = zip.by_name("AppxManifest.xml").map_err(|_| {
        AppError::new(
            "BAD_PACKAGE",
            pick(
                "安装包内缺少清单文件",
                "AppxManifest.xml missing in package",
            ),
            pick(
                "文件不完整，请重新获取官方安装包。",
                "Package archive is incomplete. Please obtain an intact official MSIX.",
            ),
        )
    })?;
    let mut xml = String::new();
    entry
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut xml)
        .map_err(|_| {
            AppError::new(
                "BAD_PACKAGE",
                pick("清单文件读取失败", "Failed to read AppxManifest.xml"),
                pick("请重新下载安装包。", "Please re-download the package."),
            )
        })?;
    if xml.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(AppError::new(
            "BAD_MANIFEST",
            pick("清单文件体积异常", "Abnormal manifest size"),
            pick(
                "请删除后重新下载安装包。",
                "Please discard and re-download.",
            ),
        ));
    }
    parse_identity(&xml)
}

/// 从 MSIX（zip 格式）中读取 AppxManifest.xml 的 Identity Name / Version。
pub(crate) fn read_manifest_identity(path: &Path) -> Result<(String, String), AppError> {
    let m = read_manifest(path)?;
    Ok((m.name, m.version))
}

pub(crate) fn valid_package_version(version: &str) -> bool {
    let mut parts = version.split('.');
    (0..4).all(|_| {
        parts
            .next()
            .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok())
    }) && parts.next().is_none()
}

fn parse_identity(xml: &str) -> Result<ManifestIdentity, AppError> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(e)) | Ok(Event::Start(e)) if e.name().into_inner() == "Identity" => {
                let mut name = String::new();
                let mut version = String::new();
                let mut publisher = String::new();
                let mut arch = String::new();
                for attr in e.attributes() {
                    let attr = attr.map_err(|_| {
                        AppError::new(
                            "BAD_MANIFEST",
                            pick("清单解析失败", "Failed to parse manifest XML"),
                            pick("请重新下载安装包。", "Please re-download the package."),
                        )
                    })?;
                    let val = || {
                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                            .map(|v| v.into_owned())
                            .map_err(|_| {
                                AppError::new(
                                    "BAD_MANIFEST",
                                    pick("清单属性无效", "Invalid manifest attribute"),
                                    "Identity",
                                )
                            })
                    };
                    match attr.key.into_inner() {
                        "Name" => name = val()?,
                        "Version" => version = val()?,
                        "Publisher" => publisher = val()?,
                        "ProcessorArchitecture" => arch = val()?,
                        _ => {}
                    }
                }
                if !valid_package_version(&version) {
                    return Err(AppError::new(
                        "BAD_MANIFEST",
                        pick("清单中的版本号无效", "Invalid package version in manifest"),
                        pick(
                            "请检查所选文件或重新下载。",
                            "Check the selected package or download it again.",
                        ),
                    ));
                }
                return Ok(ManifestIdentity {
                    name,
                    version,
                    publisher,
                    arch,
                });
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                return Err(AppError::new(
                    "BAD_MANIFEST",
                    pick("清单解析失败", "Failed to parse manifest XML"),
                    pick("请重新下载安装包。", "Please re-download the package."),
                ))
            }
            _ => {}
        }
        buf.clear();
    }
    Err(AppError::new(
        "BAD_MANIFEST",
        pick(
            "清单中未找到包身份",
            "Package Identity not found in manifest",
        ),
        pick("请重新下载安装包。", "Please re-download the package."),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE_BYTES: u64 = 12 * 1024 * 1024;
    const IDENTITY: &str = r#"<Package><Identity Name="OpenAI.Codex" Version="26.1.2.0" Publisher="CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B" ProcessorArchitecture="x64"/></Package>"#;

    fn archive(entry: &str, content: &[u8]) -> tempfile::NamedTempFile {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut archive = zip::ZipWriter::new(file.as_file_mut());
        archive
            .start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(content).unwrap();
        archive.finish().unwrap();
        file
    }

    #[test]
    fn reject_invalid_manifest_or_wrong_architecture_before_starting_powershell() {
        for (xml, code) in [
            (IDENTITY.replace(EXPECTED_IDENTITY, "Other"), "BAD_IDENTITY"),
            (IDENTITY.replace(EXPECTED_PUBLISHER_CN, ""), "BAD_PUBLISHER"),
            (IDENTITY.replace("x64", "arm64"), "BAD_ARCH"),
            (IDENTITY.replace("26.1.2.0", "26.1"), "BAD_MANIFEST"),
            (IDENTITY.replace("26.1.2.0", "26.70000.2.0"), "BAD_MANIFEST"),
            (IDENTITY.replace("26.1.2.0", "26.x.2.0"), "BAD_MANIFEST"),
            (IDENTITY.replace("x64", "&bogus;"), "BAD_MANIFEST"),
            ("<Package/>".into(), "BAD_MANIFEST"),
        ] {
            let file = archive("AppxManifest.xml", xml.as_bytes());
            for lang in [Lang::Zh, Lang::En] {
                let result = verify_content(file.path(), PACKAGE_BYTES, "x64", lang, |_, _| {
                    panic!("unexpected signature query")
                });
                assert_eq!(result.unwrap_err().code, code, "{xml}");
            }
        }
    }

    #[test]
    fn unreadable_or_truncated_archives_never_reach_signature_queries() {
        let code = |path: &Path, size| {
            verify_content(path, size, "x64", Lang::En, |_, _| {
                panic!("unexpected signature query")
            })
            .unwrap_err()
            .code
        };
        let empty = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(code(empty.path(), 0), "BAD_PACKAGE");
        assert_eq!(code(empty.path(), PACKAGE_BYTES), "BAD_PACKAGE");
        let missing = archive("NotManifest.xml", b"");
        assert_eq!(code(missing.path(), PACKAGE_BYTES), "BAD_PACKAGE");
        let invalid = archive("AppxManifest.xml", &[0xff]);
        assert_eq!(code(invalid.path(), PACKAGE_BYTES), "BAD_PACKAGE");
        let oversized = archive(
            "AppxManifest.xml",
            &vec![b' '; MAX_MANIFEST_BYTES as usize + 1],
        );
        assert_eq!(code(oversized.path(), PACKAGE_BYTES), "BAD_MANIFEST");
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            code(&dir.path().join("missing.msix"), PACKAGE_BYTES),
            "IO_ERROR"
        );
    }

    #[test]
    fn matching_manifest_still_requires_valid_signature_subject_and_issuer() {
        let file = archive("AppxManifest.xml", IDENTITY.as_bytes());
        let subject = format!("CN={EXPECTED_PUBLISHER_CN}");
        let issuer = format!("CN=Marketplace CA, {EXPECTED_ISSUER_O}");
        let verify = |status: &str, subject: &str, issuer: &str, lang| {
            verify_content(
                file.path(),
                PACKAGE_BYTES,
                "x86_64",
                lang,
                |path, locale| {
                    assert_eq!(path, file.path());
                    let output = serde_json::json!({ "Status": status, "Subject": subject, "Issuer": issuer });
                    parse_and_validate_sig_output(true, &output.to_string(), "", locale)
                },
            )
        };
        for lang in [Lang::Zh, Lang::En] {
            assert_eq!(
                verify("HashMismatch", &subject, &issuer, lang)
                    .unwrap_err()
                    .code,
                "BAD_SIGNATURE"
            );
            assert_eq!(
                verify("Valid", "", &issuer, lang).unwrap_err().code,
                "BAD_PUBLISHER"
            );
            assert_eq!(
                verify("Valid", &subject, "O=Other", lang).unwrap_err().code,
                "BAD_ISSUER"
            );
            let result = verify("Valid", &subject, &issuer, lang).unwrap();
            assert_eq!(result.issuer, "Marketplace CA");
            assert_eq!(result.version, "26.1.2.0");
            assert_eq!(result.publisher, EXPECTED_PUBLISHER_CN);
            assert_eq!(result.size, PACKAGE_BYTES);
        }
    }

    #[test]
    fn sidecar_sha256_mismatch_is_rejected_before_powershell() {
        let file = archive("AppxManifest.xml", IDENTITY.as_bytes());
        let dir = tempfile::tempdir().unwrap();
        let msix = dir.path().join("ChatGPT-x64.msix");
        std::fs::copy(file.path(), &msix).unwrap();
        let real_sha = crate::maintenance::sha256(&msix).unwrap();

        // Wrong SHA-256 sidecar must fail with HASH_MISMATCH without calling PowerShell
        std::fs::write(
            msix.with_extension("sha256"),
            "0000000000000000000000000000000000000000000000000000000000000000",
        )
        .unwrap();
        let err = verify_content(&msix, PACKAGE_BYTES, "x64", Lang::Zh, |_, _| {
            panic!("unexpected signature query on hash mismatch")
        })
        .unwrap_err();
        assert_eq!(err.code, "HASH_MISMATCH");

        // Matching SHA-256 sidecar proceeds to Authenticode verification
        std::fs::write(msix.with_extension("sha256"), &real_sha).unwrap();
        let subject = format!("CN={EXPECTED_PUBLISHER_CN}");
        let issuer = format!("CN=Marketplace CA, {EXPECTED_ISSUER_O}");
        let ok = verify_content(&msix, PACKAGE_BYTES, "x64", Lang::En, |_, locale| {
            let out =
                serde_json::json!({ "Status": "Valid", "Subject": subject, "Issuer": issuer });
            parse_and_validate_sig_output(true, &out.to_string(), "", locale)
        })
        .unwrap();
        assert_eq!(ok.version, "26.1.2.0");
    }

    #[test]
    fn dn_exact_match() {
        let dn = "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B, O=Foo";
        assert!(dn_has(dn, "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B"));
        assert!(!dn_has(
            "CN=evil-50BDFD77-8903-4850-9FFE-6E8522F64D5B",
            "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B"
        ));
        assert!(dn_has(
            "CN=Microsoft Marketplace CA G 024, O=Microsoft Corporation, L=Redmond, S=Washington, C=US",
            EXPECTED_ISSUER_O
        ));
    }

    #[test]
    fn issuer_cn_extracts() {
        assert_eq!(
            issuer_cn("CN=Microsoft Marketplace CA G 024, O=Microsoft Corporation"),
            "Microsoft Marketplace CA G 024"
        );
    }

    #[test]
    fn parses_identity_and_arch() {
        let m = parse_identity(IDENTITY).unwrap();
        assert_eq!(m.name, "OpenAI.Codex");
        assert_eq!(m.version, "26.1.2.0");
        assert_eq!(m.publisher, "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B");
        assert_eq!(m.arch, "x64");
        assert!(arch_matches_host(&m.arch, "x86_64"));
        assert!(!arch_matches_host(&m.arch, "aarch64"));
        assert!(arch_matches_host("arm64", "aarch64"));
        assert!(arch_matches_host("neutral", "aarch64"));
    }

    #[test]
    fn distinguishes_component_failure_from_invalid_signature() {
        // 1. 模块加载失败（非零退出码或空 Status）必须报 VERIFY_COMPONENT_ERROR 而非 BAD_SIGNATURE
        let autoload_err = parse_and_validate_sig_output(
            false,
            "",
            "Get-AuthenticodeSignature : The 'Get-AuthenticodeSignature' command was found in the module 'Microsoft.PowerShell.Security', but the module could not be loaded. (CouldNotAutoloadMatchingModule)",
            Lang::Zh,
        )
        .unwrap_err();
        assert_eq!(autoload_err.code, "VERIFY_COMPONENT_ERROR");
        assert!(autoload_err.hint.contains("CouldNotAutoloadMatchingModule"));

        let empty_status_err = parse_and_validate_sig_output(
            true,
            r#"{"Status":"","Subject":"","Issuer":""}"#,
            "CouldNotAutoloadMatchingModule",
            Lang::En,
        )
        .unwrap_err();
        assert_eq!(empty_status_err.code, "VERIFY_COMPONENT_ERROR");

        // 2. 真正的无签名或哈希篡改必须继续拒绝并报 BAD_SIGNATURE
        let tampered = parse_and_validate_sig_output(
            true,
            r#"{"Status":"HashMismatch","Subject":"CN=foo","Issuer":"CN=bar"}"#,
            "",
            Lang::Zh,
        )
        .unwrap_err();
        assert_eq!(tampered.code, "BAD_SIGNATURE");
        assert!(tampered.message.contains("HashMismatch"));

        let unsigned = parse_and_validate_sig_output(
            true,
            r#"{"Status":"NotSigned","Subject":"","Issuer":""}"#,
            "",
            Lang::En,
        )
        .unwrap_err();
        assert_eq!(unsigned.code, "BAD_SIGNATURE");
        assert!(unsigned.message.contains("NotSigned"));

        // 3. 有效签名正常通过
        let valid = parse_and_validate_sig_output(
            true,
            r#"{"Status":"Valid","Subject":"CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B","Issuer":"O=Microsoft Corporation"}"#,
            "",
            Lang::Zh,
        )
        .unwrap();
        assert_eq!(valid.status, "Valid");
    }

    #[cfg(windows)]
    #[test]
    fn powershell_signature_query_accepts_smart_quotes_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("‘资料’“测试”.exe");
        std::fs::copy(crate::ps::powershell_exe(), &target).unwrap();
        let signature = query_authenticode_signature(&target, Lang::Zh).unwrap();
        assert_eq!(signature.status.trim(), "Valid");
    }

    #[cfg(windows)]
    #[test]
    fn powershell_signature_query_ignores_polluted_psmodulepath() {
        let prev = std::env::var_os("PSModulePath");
        std::env::set_var("PSModulePath", r"C:\__broken_nonexistent_ps_modules__");
        let target = crate::ps::powershell_exe();
        let res = query_authenticode_signature(&target, Lang::Zh);
        match prev {
            Some(v) => std::env::set_var("PSModulePath", v),
            None => std::env::remove_var("PSModulePath"),
        }
        let sig = res.expect("powershell.exe signature check must succeed");
        assert_eq!(sig.status.trim(), "Valid");
    }
}
