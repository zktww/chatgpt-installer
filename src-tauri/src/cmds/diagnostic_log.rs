use super::*;

fn replace_ascii_ci(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || input.len() < needle.len() {
        return input.to_string();
    }
    let n_bytes = needle.as_bytes();
    let h_bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i + n_bytes.len() <= h_bytes.len() {
        if input.is_char_boundary(i)
            && input.is_char_boundary(i + n_bytes.len())
            && h_bytes[i..i + n_bytes.len()].eq_ignore_ascii_case(n_bytes)
        {
            out.push_str(&input[last..i]);
            out.push_str(replacement);
            i += n_bytes.len();
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&input[last..]);
    out
}

fn redact_users_dir_segments(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut prev_alnum = false;

    for (i, ch) in input.char_indices() {
        if i < last {
            prev_alnum = ch.is_ascii_alphanumeric();
            continue;
        }
        let is_drive = ch.is_ascii_alphabetic() && !prev_alnum;
        prev_alnum = ch.is_ascii_alphanumeric();
        if !is_drive || i + 9 > bytes.len() {
            continue;
        }
        let sep_prefix = &bytes[i + 1..i + 9];
        let matched = sep_prefix.eq_ignore_ascii_case(b":\\users\\")
            || sep_prefix.eq_ignore_ascii_case(b":/users/");
        if !matched || !input.is_char_boundary(i + 9) {
            continue;
        }
        let seg_start = i + 9;
        let rest = &input[seg_start..];
        let line_bound = rest
            .find(['"', '\'', '\r', '\n', '\t'])
            .unwrap_or(rest.len());
        let token = &rest[..line_bound];
        let seg_len = if let Some(slash_pos) = token.find(['\\', '/']) {
            slash_pos
        } else {
            token
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | ',' | ';'))
                .unwrap_or(token.len())
        };
        if seg_len == 0 {
            continue;
        }
        let seg = &token[..seg_len];
        let keep = matches!(
            seg.to_ascii_lowercase().as_str(),
            "public" | "default" | "default user" | "all users" | "<redacted>"
        );
        if !keep {
            out.push_str(&input[last..seg_start]);
            out.push_str("<REDACTED>");
            last = seg_start + seg_len;
        }
    }
    out.push_str(&input[last..]);
    out
}

fn is_scheme_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')
}

fn has_open_paren(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches(|c: char| is_scheme_byte(c as u8));
    trimmed.len() < prefix.len() && trimmed.ends_with('(')
}

// Network errors may include a proxy URL or a signed CDN redirect. Preserve
// ordinary source URLs, but never share URL credentials, queries or fragments.
fn redact_locations(input: &str, redact_unc: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last = 0;
    for (i, ch) in input.char_indices() {
        if i < last || !matches!(ch, ':' | '/' | '\\') {
            continue;
        }
        let rest = &input[i..];
        if let Some(url) = rest.strip_prefix("://") {
            let end = url
                .find(|c: char| c.is_whitespace() || c == '"')
                .unwrap_or(url.len());
            let raw = &url[..end];
            let (value, trail) = if has_open_paren(&input[..i]) {
                raw.strip_suffix("):")
                    .map(|s| (s, "):"))
                    .or_else(|| raw.strip_suffix(')').map(|s| (s, ")")))
                    .unwrap_or((raw, ""))
            } else {
                (raw, "")
            };
            let clean = value.split(['?', '#']).next().unwrap_or_default();
            let host_end = clean.find('/').unwrap_or(clean.len());
            out.push_str(&input[last..i + 3]);
            if clean[..host_end].contains('@') {
                out.push_str("<REDACTED>");
                out.push_str(&clean[host_end..]);
            } else {
                out.push_str(clean);
            }
            out.push_str(trail);
            last = i + 3 + end;
        } else if redact_unc && (rest.starts_with(r"\\") || rest.starts_with("//")) {
            // UNC server and share names can identify an organization or a
            // home directory. Keep the package path following the share.
            let unc = if rest
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case(r"\\?\UNC\"))
            {
                &rest[8..]
            } else if rest.starts_with(r"\\?\") || rest.starts_with(r"\\.\") {
                continue;
            } else {
                &rest[2..]
            };
            let Some((server, share)) = unc.split_once(['\\', '/']) else {
                continue;
            };
            if server.is_empty() || server.contains(char::is_whitespace) {
                continue;
            }
            let share_name = share
                .split(['\\', '/', '"', '\r', '\n', '\t'])
                .next()
                .unwrap_or_default();
            // Share labels allow spaces. Preserve a trailing HRESULT when the
            // logged path ends at the share root instead of a package file.
            let end = share_name.find(" 0x").unwrap_or(share_name.len());
            out.push_str(&input[last..i]);
            out.push_str("%NETWORK_SHARE%");
            last = input.len() - share.len() + end;
        }
    }
    out.push_str(&input[last..]);
    out
}

pub(crate) fn redact_url_secrets(input: &str) -> String {
    redact_locations(input, false)
}

fn redact_network_locations(input: &str) -> String {
    redact_locations(input, true)
}

/// 诊断导出和 CLI 日志共用，隐藏常见用户目录、网络共享及链接凭据。
pub(crate) fn redact_log_pii(raw: &str, known_roots: &[(String, &'static str)]) -> String {
    let mut sorted: Vec<(String, &'static str)> = known_roots
        .iter()
        .filter_map(|(path, tag)| {
            let trimmed = path.trim().trim_end_matches(['\\', '/']).to_string();
            (trimmed.len() >= 4).then_some((trimmed, *tag))
        })
        .collect();
    // 长路径优先替换（例如先替换 `%LOCALAPPDATA%` 再替换 `%USERPROFILE%`）
    sorted.sort_by_key(|a| std::cmp::Reverse(a.0.len()));

    let mut text = raw.to_string();
    for (root, placeholder) in &sorted {
        let backslash = root.replace('/', "\\");
        let slash = root.replace('\\', "/");
        text = replace_ascii_ci(&text, &backslash, placeholder);
        if slash != backslash {
            text = replace_ascii_ci(&text, &slash, placeholder);
        }
    }
    redact_network_locations(&redact_users_dir_segments(&text))
}

pub(crate) fn collect_redaction_roots(app: &AppHandle) -> Vec<(String, &'static str)> {
    let mut roots = Vec::new();
    if let Some(orig) = data_dir_override(app) {
        let s = orig.to_string_lossy().into_owned();
        if let Some(profile) = orig.parent().and_then(|p| p.parent()) {
            roots.push((profile.to_string_lossy().into_owned(), "%ORIG_USERPROFILE%"));
        }
        roots.push((s, "%ORIG_LOCALAPPDATA%"));
    }
    for (var, tag) in [
        ("LOCALAPPDATA", "%LOCALAPPDATA%"),
        ("APPDATA", "%APPDATA%"),
        ("USERPROFILE", "%USERPROFILE%"),
    ] {
        if let Ok(val) = std::env::var(var) {
            if !val.trim().is_empty() {
                roots.push((val, tag));
            }
        }
    }
    roots
}

fn diagnostic_header(app: &AppHandle) -> String {
    let (appx, clip, gpo, unlock) = crate::env_check::inspect_appx_state();
    format!(
        "===== Diagnostic Summary (PII Redacted) =====\n\
         Installer : v{} (arch={}, admin={}, cross_account={}, lang={})\n\
         OS        : {}\n\
         AppX      : AppXSvc={:?}, ClipSVC={:?}, GPO={:?}, Unlock={:?}\n\
         =============================================\n",
        env!("CARGO_PKG_VERSION"),
        crate::sys::native_arch(),
        is_admin(),
        is_cross_account_elevation(app),
        current_lang().as_str(),
        crate::env_check::os_summary_line(),
        appx,
        clip,
        gpo,
        unlock,
    )
}

fn select_log(
    current_only: bool,
    state: &LogState,
    history: impl FnOnce() -> Option<String>,
) -> String {
    if !current_only {
        if let Some(log) = history().filter(|text| !text.trim().is_empty()) {
            return log;
        }
    }
    state.mem.lock().map(|l| l.clone()).unwrap_or_default()
}

/// 当前会话只读取进程内日志。兼容旧调用，省略选项时仍包含提权前后的历史。
#[tauri::command]
pub async fn get_last_log(app: AppHandle, current_only: Option<bool>) -> Result<String, AppError> {
    blocking(move || {
        let current_only = current_only.unwrap_or(false);
        let state: State<LogState> = app.state();
        let raw = select_log(current_only, &state, || {
            log_path(&app).and_then(|p| read_tail(&p, 200_000))
        });
        if !current_only && raw.trim().is_empty() {
            return Ok(String::new());
        }
        let roots = collect_redaction_roots(&app);
        let sanitized = redact_log_pii(&raw, &roots);
        Ok(format!("{}{}", diagnostic_header(&app), sanitized))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_tail_never_starts_halfway_through_a_sensitive_line() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let last = "复查 0x80070005\n";
        let original = format!("private URL https://example.test/?sig=token\n{last}");
        std::fs::write(temp.path(), &original).unwrap();
        assert_eq!(read_tail(temp.path(), original.len()).unwrap(), original);
        assert_eq!(read_tail(temp.path(), last.len()).unwrap(), last);
        assert_eq!(read_tail(temp.path(), last.len() + 4).unwrap(), last);
        assert_eq!(read_tail(temp.path(), 3).unwrap(), "");
    }

    #[test]
    fn current_session_never_reads_history_even_when_empty() {
        let state = LogState::default();
        let forbidden = || panic!("current-only preview accessed disk history");
        assert_eq!(select_log(true, &state, forbidden), "");
        state.mem.lock().unwrap().push_str("current");
        assert_eq!(select_log(true, &state, forbidden), "current");
        assert_eq!(select_log(false, &state, || Some("prior".into())), "prior");
        assert_eq!(select_log(false, &state, || None), "current");
        assert_eq!(select_log(false, &state, || Some(" ".into())), "current");
    }

    #[test]
    fn network_secrets_are_removed_without_losing_error_context() {
        let line = "代理 SOCKS5://user:p%40ss@corp.local:8080 HTTP 407\n\
                    https://cdn.example/file.msix?sig=private&expires=123#key 0x80072EFD\n\
                    https://cdn.example/public https://cdn.example/file#token";
        let result = redact_log_pii(line, &[]);
        assert_eq!(
            result,
            "代理 SOCKS5://<REDACTED> HTTP 407\n\
                           https://cdn.example/file.msix 0x80072EFD\n\
                           https://cdn.example/public https://cdn.example/file"
        );
        let reqwest_err = "error sending request for url (https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/id?P1=1797840000&P4=sig)WithParen%2B1): connection reset";
        assert_eq!(
            redact_url_secrets(reqwest_err),
            "error sending request for url (https://storeapps.sf.tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/id): connection reset"
        );
    }

    #[test]
    fn network_shares_are_hidden_but_local_drives_are_preserved() {
        let line = r#"\\内部主机\研发 团队\file.msix //server/share/pkg.msix "\\?\UNC\corp\private" 0x80070005 \\?\D:\Public\file.msix"#;
        let result = redact_log_pii(line, &[]);
        assert_eq!(
            result,
            r#"%NETWORK_SHARE%\file.msix %NETWORK_SHARE%/pkg.msix "%NETWORK_SHARE%" 0x80070005 \\?\D:\Public\file.msix"#
        );
        assert_eq!(
            redact_log_pii(r"\\host\team files 0x80070005", &[]),
            "%NETWORK_SHARE% 0x80070005"
        );
    }
}
