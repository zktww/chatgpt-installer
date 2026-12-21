import type { BuildKind, Diagnostics } from './backend';
import type { InstallerState } from './installer';
import { t } from './i18n';

export function helperLabel(zh: boolean, kind: BuildKind | null | undefined, signature: Diagnostics['signature_status'], source: Diagnostics['task_source']) {
  const portable = zh ? '便携版' : 'Portable';
  const setup = zh ? '安装向导版' : 'Setup';
  const task = zh ? '计划任务副本' : 'Scheduled copy';
  const origin = source === 'setup' ? setup : source === 'portable' ? portable : '';
  const name = kind === 'scheduled' ? [task, origin].filter(Boolean).join(' · ')
    : kind === 'setup' ? setup : kind === 'portable' || kind === 'signed' ? portable : zh ? '类型未确认' : 'Unknown type';
  const status = signature === 'valid' ? (zh ? '签名有效' : 'Valid signature')
    : signature === 'unsigned' ? (zh ? '未签名' : 'Unsigned') : zh ? '签名未确认' : 'Signature unconfirmed';
  return name + ' · ' + status;
}

export function diagnosticContext(zh: boolean, report: Diagnostics) {
  const lines: string[] = [];
  if (report.installer_kind) lines.push(helperLabel(zh, report.installer_kind, report.signature_status, report.task_source));
  if (report.account) lines.push({
    user: zh ? '普通权限' : 'Standard user', admin: zh ? '管理员权限' : 'Administrator',
    cross_admin: zh ? '跨账户提权' : 'Different administrator account',
  }[report.account]);
  const machine = report.provisioning;
  if (machine) {
    const version = report.provisioned_version;
    const status = machine === 'not_checked' ? (zh ? '未检查（需管理员权限）' : 'Not checked (requires elevation)')
      : machine === 'absent' ? (zh ? '未预置' : 'Absent')
      : machine === 'provisioned' && version && /^\d+(\.\d+){3}$/.test(version) ? 'v' + version
      : zh ? '未确认' : 'Unconfirmed';
    lines.push((zh ? '整机预置' : 'Provisioning') + ' · ' + status);
  }
  const scope = report.history?.last_scope;
  if (scope) lines.push(scope === 'machine' ? (zh ? '上次部署 · 整机预置' : 'Last deployment · Machine')
    : (zh ? '上次部署 · 当前用户' : 'Last deployment · Current user'));
  const failure = report.history?.last_failure;
  if (failure && /^(check|install|verify|download|uninstall|scheduled|cli|gui)$/.test(failure.stage)
      && /^[A-Z0-9_x]{1,48}$/.test(failure.code)) {
    lines.push((zh ? '上次失败' : 'Last failure') + ' · ' + failure.stage + ' · ' + failure.code);
  }
  return lines;
}

// Construct a fresh allowlist. Error descriptions, paths, check details, URLs and
// backend logs are deliberately excluded from this shareable summary.
export function feedbackSummary(state: InstallerState, report?: Diagnostics) {
  const { screen, app, locale } = state;
  const msg = t(locale);
  const label = msg.feedbackPreview;
  const id = (s?: string | null) => s && /^[\w.-]{1,64}$/.test(s) ? s : '?';
  const rawOs = report?.os ?? app?.os ?? '';
  const os = /^Windows (?:10|11)(?: [\w.-]+)?(?: \(Build \d+\))?$/.test(rawOs) ? rawOs : 'Windows';
  const arch = (app?.arch ?? report?.architecture ?? '').replace(/^x86_64$/, 'x64').replace(/^aarch64$/, 'arm64');
  const step = screen.step === 'error' ? screen.source : screen.step;
  const stage = state.launchStatus === 'failed' ? msg.footer.launchChatGPT
    : step === 'uninstall' || step === 'uninstalled' ? msg.uninstallScreen.title : msg.steps[step];
  const code = screen.step === 'error' ? screen.error.code : screen.step === 'environment' ? screen.error?.code
    : state.launchStatus === 'failed' ? state.launchCode
    : step === 'welcome' && state.update.status === 'failed' ? state.update.error.code : null;
  const lines = [
    'ChatGPT Installer v' + id(app?.version ?? report?.installer),
    os + ' · ' + id(arch),
    label.stage + ' · ' + stage,
  ];
  if (step !== 'uninstall' && step !== 'uninstalled') {
    if (state.localPackage) lines.push(label.source + ' · ' + msg.verify.localBadge);
    if (state.mode === 'download') lines.push(msg.footer.downloadOnly + ' · ' + id(state.targetArch ?? arch));
  }
  if (code) lines.push(label.code + ' · ' + id(code));
  const installed = report && 'installed_version' in report ? report.installed_version : app?.registered_version;
  if (installed) lines.push(msg.welcome.localPrefix + ' · v' + id(installed));
  if (report) lines.push(...diagnosticContext(locale === 'zh', report));
  const checks = report?.checks ?? (screen.step === 'environment' ? screen.checks : null);
  if (checks?.length) {
    lines.push('', label.checks, ...checks.map(c => id(c.id) + ' = ' + id(c.status)));
  }
  return lines.join('\n');
}
