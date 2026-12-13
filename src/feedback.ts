import type { Diagnostics } from './backend';
import type { InstallerState } from './installer';
import { t } from './i18n';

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
  if (app?.registered_version) lines.push(msg.welcome.localPrefix + ' · v' + id(app.registered_version));
  const checks = report?.checks ?? (screen.step === 'environment' ? screen.checks : null);
  if (checks?.length) {
    lines.push('', label.checks, ...checks.map(c => id(c.id) + ' = ' + id(c.status)));
  }
  return lines.join('\n');
}
