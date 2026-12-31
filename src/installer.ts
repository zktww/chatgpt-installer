import { appError } from './backend';
import type {
  AppError, AppInfo, Architecture, PackageSourceId, Pending, ToolRequest, AutoMode, AutoUpdateInfo, DownloadProgress, DownloadStatus, EnvironmentCheck, FileDropPayload,
  InstallerBackend, InstallProgress, RepoTarget, ResumeAction, SelfUpdateDownload, SelfUpdateInfo, SelfUpdateKind, SelfUpdateProgress, UpdateCheck, VerifiedPackage,
} from './backend';
import { detectBrowserLocale, t } from './i18n';
import type { LanguagePref, Locale } from './i18n';

export type Step = 'welcome' | 'environment' | 'download' | 'verify' | 'install' | 'complete';
type InstallScope = 'user' | 'machine';
type Elevation = 'scope' | 'machine' | 'needed' | 'requesting' | 'repair' | null;
type Mode = 'guided' | 'quick' | 'download';
type Recovery = 'recheck' | 'retry' | 'reverify' | 'redownload' | 'repick';
type Retry = () => void | Promise<void>;

type Screen =
  | { step: 'welcome'; reviewUninstall?: boolean }
  | { step: 'environment'; checks: EnvironmentCheck[] | null; error?: AppError; suggestion?: string }
  | { step: 'download' }
  | { step: 'verify'; checking: boolean }
  | {
      step: 'install';
      progress: InstallProgress;
      skippedUser: boolean;
      skippedProvision: boolean;
      elevation: Elevation;
      confirmClose: boolean;
      forceShutdown: boolean;
      scope?: InstallScope;
      allowRepair: boolean;
      warnings: string[];
    }
  | { step: 'complete'; version: string; provisionedOnly: boolean; alreadyCurrent: boolean; warnings: string[] }
  | { step: 'uninstall'; text: string; elevation: Elevation }
  | { step: 'uninstalled'; warnings: string[] }
  | { step: 'error'; source: 'uninstall'; error: AppError; recovery: 'reconfirm' }
  | { step: 'error'; source: Step; error: AppError; retry: Retry; recovery: Recovery };

export type DownloadState = DownloadProgress & {
  status: 'idle' | 'connecting' | 'running' | 'pausing' | 'paused' | 'complete';
  filename: string | null;
  source?: PackageSourceId;
  version?: string;
  speed: number;
  resumedFrom: number;
  cached: boolean;
  completedWhilePausing?: boolean;
  manualReview?: boolean;
  network?: DownloadStatus & { retryAt: number };
  transferNote?: 'fallback' | 'restarting';
  newer_available?: string;
};

type UpdateState =
  | { status: 'idle' }
  | { status: 'checking' }
  | { status: 'checked'; result: UpdateCheck }
  | { status: 'failed'; error: AppError };

type Notice = { intent: 'success' | 'info' | 'error'; text: string };

export type SelfDownloadState =
  | { status: 'downloading'; version: string; kind: SelfUpdateKind; progress: SelfUpdateProgress }
  | { status: 'ready'; result: SelfUpdateDownload }
  | null;

export type InstallerState = {
  screen: Screen;
  mode: Mode;
  targetArch?: Architecture;
  pending: Pending | null;
  app: AppInfo | null;
  locale: Locale;
  languagePref: LanguagePref;
  keepMsix: boolean;
  localPackage: string | null;
  draggingFile: boolean;
  update: UpdateState;
  selfUpdate: SelfUpdateInfo | null;
  selfDownload: SelfDownloadState;
  selfUpdateDismissed: boolean;
  download: DownloadState;
  verified: VerifiedPackage | null;
  directory: string | null;
  autoUpdate: AutoUpdateInfo | null;
  notice: Notice | null;
  ready: boolean;
  launchStatus: 'idle' | 'pending' | 'confirmed' | 'failed';
  launchCode?: string;
};

// MSIX versions are four unsigned 16-bit integers. An ETag is not a version.
function newerVersion(candidate: string | null, installed: string | null) {
  const parse = (v: string | null) => v && /^\d{1,5}(?:\.\d{1,5}){3}$/.test(v) ? v.split('.').map(Number) : null;
  const a = parse(candidate);
  const b = parse(installed);
  if (!a || !b || a.some(n => n > 65535) || b.some(n => n > 65535)) return false;
  const diff = a.findIndex((n, i) => n !== b[i]);
  return diff >= 0 && a[diff] > b[diff];
}

export function confirmedUpgrade(check: UpdateCheck) {
  return check.installed && check.has_update && check.remote_confirmed &&
    newerVersion(check.latest_version, check.installed_version);
}

// The verified manifest can differ from an earlier probe (e.g. a cached package).
export function needsVersionReview({ verified, mode, localPackage, app, update }: InstallerState) {
  if (!verified || mode === 'download' || localPackage) return false;
  const check = update.status === 'checked' ? update.result : null;
  const installed = app?.registered_version ?? check?.installed_version;
  if (!installed && !check?.installed) return false;
  return !check || !confirmedUpgrade(check) || verified.version !== check.latest_version ||
    !newerVersion(verified.version, installed ?? null);
}

// Keep the primary action aligned with the operation that will actually run.
export function homeAction({ app, update, pending }: Pick<InstallerState, 'app' | 'update' | 'pending'>) {
  if (app?.cross_account_admin && pending?.mode !== 'download') return 'guided';
  if (pending) return 'resume';
  const checked = update.status === 'checked' ? update.result : null;
  if (checked && confirmedUpgrade(checked)) return 'update';
  if (checked ? checked.installed : !!app?.registered_version) return 'open';
  if (update.status === 'failed' || update.status === 'checking') return 'guided';
  return 'install';
}

const rejectedPackage = new Set([
  'BAD_PACKAGE', 'BAD_MANIFEST', 'BAD_ARCH', 'BAD_IDENTITY', 'BAD_PUBLISHER', 'BAD_ISSUER', 'BAD_SIGNATURE', 'HASH_MISMATCH',
]);

const emptyDownload: DownloadState = {
  status: 'idle', filename: null, downloaded: 0, total: 0, percent: 0, speed: 0, resumedFrom: 0, cached: false,
};

export function environmentPassed(screen: Screen): boolean {
  return screen.step === 'environment' && !!screen.checks?.length && screen.checks.every((item) => item.status !== 'fail');
}

function downloading(state: DownloadState): boolean {
  return state.status === 'connecting' || state.status === 'running' || state.status === 'pausing';
}

function syncDocumentLocale(locale: Locale) {
  if (typeof document !== 'undefined') {
    document.documentElement.lang = locale === 'en' ? 'en' : 'zh-CN';
    document.title = t(locale).windowTitle;
  }
}

function scheduleReveal(cb: () => void) {
  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(cb);
  } else {
    setTimeout(cb, 0);
  }
}

export class Installer {
  private state: InstallerState = {
    screen: { step: 'welcome' },
    app: null,
    locale: detectBrowserLocale(),
    languagePref: 'auto',
    mode: 'guided',
    pending: null,
    keepMsix: false,
    localPackage: null,
    draggingFile: false,
    update: { status: 'checking' },
    selfUpdate: null,
    selfDownload: null,
    selfUpdateDismissed: false,
    download: emptyDownload,
    verified: null,
    directory: null,
    autoUpdate: null,
    notice: null,
    ready: false,
    launchStatus: 'idle',
  };
  private readonly subscribers = new Set<() => void>();
  private listeners: (() => void)[] = [];
  private starting = false;
  private autoRefreshPending = false;
  private updateRequest = 0;
  private selfUpdateRequest = 0;
  private downloadRequest = 0;
  private expectedUpdate?: string;
  private selectingLocal = false;
  private readonly backend: InstallerBackend;
  private samples: { time: number; bytes: number }[] = [];

  constructor(backend: InstallerBackend) {
    this.backend = backend;
    syncDocumentLocale(this.state.locale);
  }

  get demo() { return this.backend.demo; }

  getSnapshot = () => this.state;

  subscribe = (subscriber: () => void) => {
    this.subscribers.add(subscriber);
    return () => { this.subscribers.delete(subscriber); };
  };

  private patch(update: Partial<InstallerState>) {
    this.state = { ...this.state, ...update };
    for (const subscriber of this.subscribers) subscriber();
  }

  private show(screen: Screen, preserveNotice = false) {
    this.patch(preserveNotice ? { screen } : { screen, notice: null });
  }

  private fail(error: unknown, source: Step, retry: Retry, code?: string, recovery: Recovery = 'retry') {
    this.show({ step: 'error', source, error: appError(error, code), retry, recovery });
  }

  private canAcceptLocalPackage(): boolean {
    const { ready, app, screen, localPackage } = this.state;
    if (this.selectingLocal || !ready || app?.auto_update_running || this.state.launchStatus === 'pending') return false;
    if (screen.step === 'welcome') return true;
    if (screen.step === 'verify' && !screen.checking && localPackage !== null) return true;
    if (screen.step === 'error' && screen.source !== 'uninstall' && localPackage !== null) return true;
    return false;
  }

  private onFileDrop(event: FileDropPayload) {
    if (event.type === 'leave') {
      if (this.state.draggingFile) this.patch({ draggingFile: false });
      return;
    }
    if (!this.canAcceptLocalPackage()) {
      if (this.state.draggingFile) this.patch({ draggingFile: false });
      return;
    }
    if (event.type === 'over') {
      if (!this.state.draggingFile) this.patch({ draggingFile: true });
      return;
    }
    this.patch({ draggingFile: false });
    const msixPath = event.paths.find((p) => p.trim().toLowerCase().endsWith('.msix'));
    if (!msixPath) {
      if (event.paths.length > 0) {
        this.notify('error', t(this.state.locale).drop.invalidFile);
      }
      return;
    }
    void this.selectAndVerifyLocalPackage(msixPath);
  }

  private async subscribeToBackend() {
    const subscriptions = await Promise.allSettled([
      this.backend.listen('download-source', (source) => {
        const { download } = this.state;
        if (!downloading(download)) return;
        this.samples = [];
        this.patch({
          download: {
            ...download,
            ...source,
            newer_available: source.newer_available,
            network: undefined,
            transferNote: undefined,
            speed: 0,
          },
        });
      }),
      this.backend.listen('download-status', status => this.onDownloadStatus(status)),
      this.backend.listen('download-progress', (progress) => this.onDownloadProgress(progress)),
      this.backend.listen('download-done', ({ total }) => this.finishDownload(total)),
      this.backend.listen('download-paused', () => {
        if (this.state.download.status === 'pausing') {
          this.patch({ download: { ...this.state.download, status: 'paused', speed: 0, network: undefined } });
        }
      }),
      this.backend.listen('download-error', (error) => this.failDownload(error)),
      this.backend.listen('install-progress', (progress) => {
        const { screen } = this.state;
        if (screen.step !== 'install' || screen.elevation || screen.confirmClose) return;
        this.patch({ screen: {
          ...screen,
          progress,
          skippedUser: screen.skippedUser || (progress.stage === 1 && progress.skipped),
          skippedProvision: screen.skippedProvision || (progress.stage === 2 && progress.skipped),
        } });
      }),
      this.backend.listen('install-warning', (warning) => {
        const { screen } = this.state;
        if (screen.step === 'install' || screen.step === 'complete') {
          this.patch({ screen: { ...screen, warnings: [...screen.warnings, warning] } });
        }
      }),
      this.backend.listen('uninstall-progress', ({ text }) => {
        const { screen } = this.state;
        if (screen.step === 'uninstall') this.patch({ screen: { ...screen, text } });
      }),
      this.backend.listen('auto-update-show', () => { void this.refreshAfterAutoUpdate(); }),
      this.backend.listen('self-update-progress', (progress) => {
        const cur = this.state.selfDownload;
        if (cur?.status === 'downloading') {
          this.patch({ selfDownload: { ...cur, progress } });
        }
      }),
      this.backend.onFileDrop((payload) => this.onFileDrop(payload)),
    ]);

    for (const subscription of subscriptions) {
      if (subscription.status === 'fulfilled') this.listeners.push(subscription.value);
    }
    const failed = subscriptions.find((subscription) => subscription.status === 'rejected');
    if (failed) {
      for (const unlisten of this.listeners.splice(0)) unlisten();
      throw failed.reason;
    }
  }

  async start() {
    if (this.starting || this.state.ready) return;
    this.starting = true;
    this.show({ step: 'welcome' });
    try {
      if (!this.listeners.length) await this.subscribeToBackend();
      const app = await this.backend.invoke('app_info');
      const resume = await this.backend.invoke('take_resume_action');
      syncDocumentLocale(app.effective_lang);
      this.patch({
        app,
        locale: app.effective_lang,
        languagePref: app.language,
        keepMsix: app.keep_msix,
        localPackage: app.local_msix,
        pending: app.pending ?? null,
        ready: true,
        selfUpdate: {
          enabled: app.check_self_update,
          current_version: app.version,
          latest_version: null,
          has_update: false,
        },
      });
      if (app.update_rolled_back) {
        this.notify('info', t(app.effective_lang).notices.updateRestored);
        this.dismissSelfUpdate();
      } else if (app.update_aborted) {
        this.notify('info', t(app.effective_lang).notices.updateAborted);
        this.dismissSelfUpdate();
      }
      void this.refreshDirectory();
      if (resume === 'install' || resume === 'install-force') {
        this.expectedUpdate = app.resume_update ?? undefined;
        if (app.resume_first_install) this.patch({ mode: 'quick' });
        // A new Windows session must never inherit permission to close other sessions.
        void this.install();
      }
      else if (resume === 'uninstall' || resume === 'uninstall-data') {
        // Command-line arguments can reopen the dialog, never grant consent.
        this.show({ step: 'welcome', reviewUninstall: true });
      }
      if (this.autoRefreshPending) void this.refreshAfterAutoUpdate();
      else if (app.skip_check) this.patch({ update: { status: 'idle' } });
      else if (!app.auto_update_running) {
        void this.checkUpdate(true);
        if (app.check_self_update) void this.checkSelfUpdate();
      }
      if (!app.auto_update_running) {
        // WebView2 can apply the Fluent theme after the first layout. Recheck
        // briefly without ever signaling readiness for an unstyled replacement.
        let retries = 30;
        const reveal = () => {
          const button = typeof document !== 'undefined' ? document.querySelector('.footer-actions .primary-cta') : null;
          const style = button && getComputedStyle(button);
          const styled = !!style && !!style.getPropertyValue('--colorBrandBackground').trim() && style.borderRadius !== '0px';
          if (!styled && typeof document !== 'undefined' && retries-- > 0) {
            setTimeout(reveal, 50);
            return;
          }
          void this.backend.invoke('show_window', { styled }).catch(() => {});
        };
        scheduleReveal(reveal);
      }
    } catch (error) {
      this.fail(error, 'welcome', () => this.start(), 'STARTUP_FAILED');
      scheduleReveal(() => { void this.backend.invoke('show_window', {}).catch(() => {}); });
    } finally {
      this.starting = false;
    }
  }

  private async refreshAfterAutoUpdate() {
    if (!this.state.ready) {
      this.autoRefreshPending = true;
      return;
    }
    this.autoRefreshPending = false;
    try {
      const app = await this.backend.invoke('app_info');
      syncDocumentLocale(app.effective_lang);
      this.patch({
        app,
        locale: app.effective_lang,
        languagePref: app.language,
        keepMsix: app.keep_msix,
        pending: app.pending ?? null,
      });
      if (this.state.screen.step === 'welcome' && !app.auto_update_running && !app.skip_check) {
        if (app.check_self_update && !this.state.selfUpdate?.latest_version) void this.checkSelfUpdate();
        await this.checkUpdate(true);
      }
    } catch (error) {
      this.reportError(error);
    }
  }

  async setLanguage(pref: LanguagePref) {
    const effective = await this.backend.invoke('set_language', { language: pref });
    syncDocumentLocale(effective);
    const prevLocale = this.state.locale;
    this.patch({
      languagePref: pref,
      locale: effective,
      app: this.state.app ? { ...this.state.app, language: pref, effective_lang: effective } : null,
    });
    if (effective !== prevLocale) {
      const { screen } = this.state;
      if (screen.step === 'welcome' && !this.state.app?.skip_check) void this.checkUpdate(true);
      else if (screen.step === 'environment' && screen.checks !== null) void this.checkEnvironment();
    }
  }

  async quickToggleLanguage() {
    const next: LanguagePref = this.state.locale === 'zh' ? 'en' : 'zh';
    try {
      await this.setLanguage(next);
    } catch (error) {
      this.reportError(error);
    }
  }

  async checkUpdate(background = false) {
    if (!this.state.ready || this.state.app?.auto_update_running) return;
    if (!background && this.state.update.status === 'checking') return;
    const request = ++this.updateRequest;
    this.patch({ update: { status: 'checking' } });
    try {
      const result = await this.backend.invoke('check_update', { fresh: !background });
      if (request !== this.updateRequest) return;
      this.patch({
        update: { status: 'checked', result },
        app: this.state.app && { ...this.state.app, registered_version: result.installed_version },
      });
    } catch (error) {
      if (request === this.updateRequest) this.patch({ update: { status: 'failed', error: appError(error) } });
    }
  }

  async tools(request: ToolRequest) {
    const result = await this.backend.invoke('tools_action', request);
    if ('entries' in result) this.patch({ pending: result.pending });
    return result;
  }

  async dismissTask() {
    try { await this.tools({ action: 'dismiss' }); }
    catch (error) { this.reportError(error); }
  }

  async resumeTask() {
    const task = this.state.pending;
    if (!task) return;
    // Resume deployment only after a fresh check and explicit user confirmation.
    await this.begin(task.mode === 'download' ? 'download' : 'guided', task.arch, true);
  }

  async updateInstaller(version: string) {
    const update = this.state.selfUpdate;
    const eligible = update?.build_kind === 'signed' || update?.build_kind === 'portable' || update?.build_kind === 'setup';
    if (this.state.screen.step !== 'welcome' || this.state.app?.auto_update_running ||
        this.state.app?.admin || this.state.app?.cross_account_admin ||
        !update?.has_update || update.latest_version !== version || !eligible ||
        downloading(this.state.download) || this.state.selfDownload?.status === 'downloading') return;
    const kind: SelfUpdateKind = update.build_kind === 'setup' ? 'setup' : 'portable';
    this.patch({
      selfDownload: {
        status: 'downloading',
        version,
        kind,
        progress: { downloaded: 0, total: 0, percent: 0 },
      },
    });
    try {
      await this.backend.invoke('update_installer', { version });
    } finally {
      this.patch({ selfDownload: null });
    }
  }

  async downloadSelfUpdate(version: string, kind: SelfUpdateKind): Promise<SelfUpdateDownload | null> {
    const update = this.state.selfUpdate;
    const effectiveKind = update?.build_kind === 'scheduled' ? update.task_source : update?.build_kind;
    if (this.state.app?.auto_update_running || this.state.app?.admin || this.state.app?.cross_account_admin ||
        !update?.has_update || update.latest_version !== version || effectiveKind !== kind ||
        downloading(this.state.download) || this.state.selfDownload?.status === 'downloading') {
      return null;
    }
    this.patch({
      selfDownload: {
        status: 'downloading',
        version,
        kind,
        progress: { downloaded: 0, total: 0, percent: 0 },
      },
    });
    try {
      const result = await this.backend.invoke('download_self_update', { version, kind });
      this.patch({ selfDownload: { status: 'ready', result } });
      return result;
    } catch (error) {
      this.patch({ selfDownload: null });
      throw error;
    }
  }

  async revealSelfUpdate() {
    if (this.state.selfDownload?.status !== 'ready') return;
    await this.backend.invoke('reveal_self_update');
  }

  async begin(mode: Mode, arch?: Architecture, resume = false) {
    if (this.state.screen.step !== 'welcome' || !this.state.ready || this.state.app?.auto_update_running) return;
    if (this.selectingLocal || this.state.launchStatus === 'pending') return;
    if (this.state.app?.cross_account_admin && mode === 'quick') mode = 'guided';
    this.patch({ launchStatus: 'idle', mode, targetArch: mode === 'download' ? arch : undefined });
    await this.checkEnvironment(false, resume || mode !== 'guided');
  }

  private releasePackage() {
    void this.backend.invoke('clear_local_msix').catch(() => {});
  }

  async checkEnvironment(preserveNotice = false, advance = false) {
    if (!this.state.ready || this.state.app?.auto_update_running) return;
    if (this.state.localPackage !== null) {
      this.patch({ localPackage: null, verified: null });
      this.releasePackage();
    }
    const pending = { step: 'environment', checks: null } as const;
    this.show(pending, preserveNotice);
    try {
      const checks = await this.backend.invoke('check_env', {
        downloadOnly: this.state.mode === 'download', ...(this.state.targetArch && { arch: this.state.targetArch }),
      });
      if (this.state.screen !== pending) return;
      const result = { step: 'environment', checks } as const;
      this.show(result, preserveNotice);
      if (advance && environmentPassed(result)) this.enterDownload();
      else if (checks.some(c => c.id === 'disk' && c.status === 'fail')) {
        const data = await this.tools({ action: 'overview' }).catch(() => null);
        if (this.state.screen === result && data && 'entries' in data && data.suggestion)
          this.patch({ screen: { ...result, suggestion: data.suggestion } });
      }
    } catch (error) {
      if (this.state.screen === pending) this.show({ step: 'environment', checks: null, error: appError(error) }, preserveNotice);
    }
  }

  pickLocalPackage() {
    return this.selectAndVerifyLocalPackage();
  }

  async selectAndVerifyLocalPackage(rawPath?: string) {
    if (!this.canAcceptLocalPackage()) return;
    // The native picker and drop handler write the same local MSIX override.
    const from = this.state.screen;
    this.selectingLocal = true;
    try {
      const path = rawPath === undefined
        ? await this.backend.invoke('pick_local_msix')
        : await this.backend.invoke('set_local_msix', { path: rawPath });
      if (!path) return;
      if (this.state.screen !== from) {
        await this.backend.invoke('clear_local_msix');
        return;
      }
      await this.verifyLocalPackage(path);
    } catch (error) {
      if (this.state.screen === from) this.reportError(error);
    } finally {
      this.selectingLocal = false;
    }
  }

  private async verifyLocalPackage(path: string) {
    this.expectedUpdate = undefined;
    const checking = { step: 'verify', checking: true } as const;
    this.patch({ mode: 'guided', targetArch: undefined, localPackage: path, verified: null, download: emptyDownload });
    this.show(checking);
    try {
      const verified = await this.backend.invoke('verify_package', {});
      if (this.state.screen !== checking) return;
      this.patch({ verified, screen: { step: 'verify', checking: false } });
    } catch (error) {
      if (this.state.screen !== checking) return;
      const problem = appError(error, 'VERIFY_FAILED');
      if (rejectedPackage.has(problem.code)) this.fail(problem, 'verify', () => this.pickLocalPackage(), undefined, 'repick');
      else this.fail(problem, 'verify', () => this.selectAndVerifyLocalPackage(path), undefined, 'reverify');
    }
  }

  home(fresh = false) {
    if (!this.state.ready) return;
    this.expectedUpdate = undefined;
    if (this.state.localPackage !== null || this.state.screen.step === 'verify') {
      this.releasePackage();
    }
    if (fresh) {
      // Supersede any startup probe and retire the obsolete task, keeping the file.
      ++this.updateRequest;
      this.patch({ pending: null, update: { status: 'idle' }, app: this.state.app && {
        ...this.state.app, registered_version: null,
      } });
    } else if (this.state.download.status !== 'idle' || this.state.mode !== 'guided' || this.state.screen.step === 'error') {
      void this.tools({ action: 'overview' }).catch(() => {});
    }
    this.patch({ launchStatus: 'idle', mode: 'guided', targetArch: undefined, download: emptyDownload, verified: null, localPackage: null });
    this.show({ step: 'welcome' });
    if (fresh || !this.state.app?.skip_check) void this.checkUpdate(!fresh);
  }

  back() {
    const { screen, download, localPackage } = this.state;
    if (screen.step === 'environment' || screen.step === 'error' || screen.step === 'uninstalled') this.home();
    else if (screen.step === 'download' && !downloading(download)) void this.checkEnvironment();
    else if (screen.step === 'verify' && !screen.checking) {
      if (localPackage !== null) this.home();
      else {
        this.releasePackage();
        // Retire the completion timer and keep the original quick-install target.
        // Returning to the package now requires an explicit Install action.
        this.patch({ verified: null, download: { ...download, manualReview: true } });
        this.show({ step: 'download' });
      }
    }
  }

  enterDownload() {
    if (!environmentPassed(this.state.screen)) return;
    this.show({ step: 'download' });
    if (this.state.download.status === 'idle') void this.startDownload();
  }

  async startDownload() {
    const { screen, download } = this.state;
    if (screen.step !== 'download' || downloading(download) || download.status === 'complete') return;
    const request = ++this.downloadRequest;
    this.samples = [];
    this.patch({ localPackage: null, verified: null, download: { ...download, status: 'connecting', source: undefined, version: undefined, newer_available: undefined, speed: 0, network: undefined, transferNote: undefined, resumedFrom: 0 } });
    try {
      const info = await this.backend.invoke('start_download', { mode: this.state.mode, arch: this.state.targetArch });
      if (request !== this.downloadRequest || !downloading(this.state.download)) return;
      const current = this.state.download;
      const filename = info.dest.split(/[\\/]/).pop() || null;
      const source = current.source ?? info.source;
      if (current.status === 'connecting') {
        this.patch({ download: {
          ...current, filename, source, status: 'running', resumedFrom: info.resumed_from,
          downloaded: info.resumed_from, total: info.total,
        } });
      } else {
        this.patch({ download: { ...current, filename, source } });
      }
      if (info.complete) this.finishDownload(info.total, true);
    } catch (error) {
      if (request === this.downloadRequest) this.failDownload(error);
    }
  }

  private onDownloadStatus(event: DownloadStatus) {
    const current = this.state.download;
    if (current.status !== 'running' && current.status !== 'connecting') return;
    this.samples = [];
    if (event.phase === 'transferring') {
      this.patch({ download: { ...current, network: undefined, speed: 0, resumedFrom: 0 } });
      return;
    }
    // Only reuse progress confirmed by the downloader, never a preallocated file's size.
    const downloaded = event.saved;
    const total = event.phase === 'restarting' ? 0 : current.total;
    this.patch({ download: {
      ...current, status: 'running', speed: 0, resumedFrom: 0, downloaded, total,
      percent: total ? Math.min(100, 100 * downloaded / total) : 0,
      network: { ...event, retryAt: performance.now() + event.delay_ms },
      transferNote: event.phase === 'retrying' ? current.transferNote : event.phase,
    } });
  }

  private onDownloadProgress(progress: DownloadProgress) {
    const current = this.state.download;
    if (!downloading(current)) return;
    if (current.network || current.status === 'pausing') {
      this.patch({ download: { ...current, ...progress, source: progress.source ?? current.source, speed: 0 } });
      return;
    }
    const now = performance.now();
    if (progress.downloaded < current.downloaded) this.samples = [];
    this.samples.push({ time: now, bytes: progress.downloaded });
    while (this.samples.length > 2 && now - this.samples[0].time > 5_000) this.samples.shift();
    const first = this.samples[0];
    const speed = now > first.time ? Math.max(0, (progress.downloaded - first.bytes) * 1_000 / (now - first.time)) : 0;
    this.patch({ download: {
      ...current, ...progress, source: progress.source ?? current.source, speed, status: 'running',
    } });
  }

  private finishDownload(total: number, cached = this.state.download.cached) {
    if (!downloading(this.state.download)) return;
    const completedWhilePausing = this.state.download.status === 'pausing';
    this.patch({ download: {
      ...this.state.download, status: 'complete', total, downloaded: total, percent: 100, speed: 0, network: undefined, transferNote: undefined, cached,
      completedWhilePausing,
    }, mode: completedWhilePausing && this.state.mode === 'quick' ? 'guided' : this.state.mode });
    // The file is complete, but a pause must win over automatic verification and deployment.
    if (completedWhilePausing) return;
    const complete = this.state.download;
    setTimeout(() => {
      if (this.state.screen.step === 'download' && this.state.download === complete) void this.verify();
    }, 500);
  }

  private failDownload(error: unknown) {
    if (!downloading(this.state.download)) return;
    this.patch({ download: emptyDownload });
    this.fail(error, 'download', () => {
      this.show({ step: 'download' });
      return this.startDownload();
    }, 'DOWNLOAD_FAILED');
  }

  async pauseDownload() {
    if (this.state.download.status !== 'running') return;
    this.patch({ download: { ...this.state.download, status: 'pausing', speed: 0 } });
    try {
      await this.backend.invoke('pause_download');
    } catch (error) {
      const current = this.getSnapshot().download;
      if (current.status === 'pausing') {
        this.patch({ download: { ...current, status: 'running' } });
        this.reportError(error);
      }
    }
  }

  async verify() {
    const { screen, download } = this.state;
    const canVerify = screen.step === 'download' || (screen.step === 'error' && screen.source === 'verify');
    if (!canVerify || download.status !== 'complete') return;
    if (this.state.verified) {
      this.show({ step: 'verify', checking: false });
      return;
    }
    const checking = { step: 'verify', checking: true } as const;
    this.show(checking);
    try {
      const verified = await this.backend.invoke('verify_package', { mode: this.state.mode, arch: this.state.targetArch });
      if (this.state.screen !== checking) return;
      const review = this.state.mode === 'quick' && needsVersionReview({ ...this.state, verified });
      this.expectedUpdate = !review && this.state.mode === 'quick' && this.state.app?.registered_version
        ? verified.version : undefined;
      this.patch({ verified, mode: review ? 'guided' : this.state.mode, screen: { step: 'verify', checking: false } });
      if (this.state.mode === 'quick' && !download.manualReview) await this.install();
    } catch (error) {
      if (this.state.screen !== checking) return;
      const problem = appError(error, 'VERIFY_FAILED');
      // A failed read or unavailable component is not evidence of a damaged download.
      if (this.state.mode === 'quick') this.patch({ mode: 'guided' });
      if (rejectedPackage.has(problem.code)) this.fail(problem, 'verify', () => this.redownload(), undefined, 'redownload');
      else this.fail(problem, 'verify', () => this.verify(), undefined, 'reverify');
    }
  }

  private async redownload() {
    this.show({ step: 'download' });
    this.patch({ download: { ...emptyDownload, status: 'connecting' } });
    try {
      await this.backend.invoke('discard_package', { mode: this.state.mode, arch: this.state.targetArch });
      this.patch({ download: emptyDownload });
      await this.startDownload();
    } catch (error) {
      this.patch({ download: emptyDownload });
      this.fail(error, 'verify', () => this.redownload(), 'CACHE_ERROR', 'redownload');
    }
  }

  private deploymentTarget() {
    if (this.expectedUpdate) return { expectedUpdate: this.expectedUpdate };
    return this.state.mode === 'quick' ? { firstInstall: true } : {};
  }

  async install(forceShutdown = false, allowRepair = false, scope?: InstallScope) {
    if (this.selectingLocal || this.state.mode === 'download') return;
    const current = this.state.screen;
    if (current.step === 'install' && !current.confirmClose && !current.elevation) return;
    const msg = t(this.state.locale);
    const cross = this.state.app?.cross_account_admin;
    const elevation = cross && scope !== 'machine' ? 'machine' : this.state.app?.admin && !scope ? 'scope' : null;
    this.show({
      step: 'install',
      progress: { stage: 0, text: msg.install.reVerifying, skipped: false },
      elevation, scope, allowRepair,
      confirmClose: false,
      forceShutdown,
      skippedUser: false,
      skippedProvision: false,
      warnings: [],
    });
    if (elevation) return;
    try {
      const result = await this.backend.invoke('install_package', {
        forceShutdown, ...(allowRepair && { allowRepair }), ...this.deploymentTarget(),
        ...(scope === 'machine' && { machineConfirmed: true }),
      });
      const { screen, app } = this.getSnapshot();
      if (screen.step === 'install') {
        ++this.updateRequest; // A pre-install CDN probe must not undo the deployment result.
        this.patch({
          launchStatus: 'idle',
          update: { status: 'idle' },
          app: app && { ...app, registered_version: result.provisioned_only ? null : result.version },
          pending: this.state.localPackage ? this.state.pending : null,
        });
        this.show({ step: 'complete', warnings: screen.warnings, version: result.version, provisionedOnly: result.provisioned_only, alreadyCurrent: result.already_current });
      }
    } catch (error) {
      const problem = appError(error, 'INSTALL_FAILED');
      const { screen } = this.getSnapshot();
      if (problem.code === 'CHATGPT_RUNNING' && screen.step === 'install') {
        this.patch({
          screen: {
            ...screen,
            confirmClose: true,
            progress: { stage: 0, text: msg.install.waitingConfirmText, skipped: false },
          },
        });
      } else if (problem.code === 'PACKAGE_VERSION_CHANGED' || problem.code === 'REGISTRATION_CHANGED') {
        this.expectedUpdate = undefined;
        this.fail(problem, 'install', () => this.home(true), undefined, 'recheck');
      } else if (problem.code === 'REPAIR_REQUIRED' && screen.step === 'install') {
        this.patch({ screen: { ...screen, elevation: 'repair', progress: { ...screen.progress, text: problem.hint } } });
      } else if (problem.code === 'NEED_ELEVATION' && screen.step === 'install') {
        this.patch({ screen: { ...screen, elevation: 'needed' } });
      } else {
        this.fail(problem, 'install', () => this.install());
      }
    }
  }

  confirmCloseAndInstall() {
    if (this.state.screen.step === 'install' && this.state.screen.confirmClose) {
      void this.install(true, this.state.screen.allowRepair, this.state.screen.scope);
    }
  }

  cancelCloseConfirm() {
    const { screen, verified } = this.state;
    if (screen.step !== 'install' || !screen.confirmClose) return;
    if (verified) this.show({ step: 'verify', checking: false });
    else this.home();
  }

  async uninstall(confirmed: boolean) {
    if (!confirmed || this.state.screen.step === 'uninstall') return;
    this.patch({ launchStatus: 'idle', launchCode: undefined });
    this.show({ step: 'uninstall', text: t(this.state.locale).uninstallScreen.uninstallingText, elevation: null });
    try {
      const warnings = await this.backend.invoke('uninstall_package_cmd', { confirmed });
      ++this.updateRequest;
      this.patch({ update: { status: 'idle' }, app: this.state.app && { ...this.state.app, registered_version: null } });
      this.show({ step: 'uninstalled', warnings });
    } catch (error) {
      const problem = appError(error, 'UNINSTALL_FAILED');
      const { screen } = this.getSnapshot();
      if (problem.code === 'NEED_ELEVATION' && screen.step === 'uninstall') {
        this.patch({ screen: { ...screen, elevation: 'needed' } });
      } else {
        this.uninstallFailed(problem);
      }
    }
  }

  private uninstallFailed(error: AppError) {
    // A failed attempt must not retain permission to delete local data.
    this.show({ step: 'error', source: 'uninstall', error, recovery: 'reconfirm' });
  }

  cancelElevation() {
    const { screen, verified } = this.state;
    if (screen.step === 'install' && screen.elevation && verified) {
      this.show({ step: 'verify', checking: false });
    } else {
      this.home();
    }
  }

  chooseScope(scope: InstallScope) {
    const { screen } = this.state;
    if (screen.step !== 'install' || screen.elevation !== 'scope') return;
    return this.install(false, false, scope);
  }

  async elevate() {
    const { screen } = this.state;
    if (screen.step === 'install' && (screen.elevation === 'machine' || screen.elevation === 'repair')) {
      return screen.elevation === 'machine' ? this.install(false, false, 'machine')
        : this.install(screen.forceShutdown, true, screen.scope);
    }
    if ((screen.step !== 'install' && screen.step !== 'uninstall') || screen.elevation !== 'needed') return;
    const action: ResumeAction = screen.step === 'install'
      ? 'install'
      : 'uninstall';
    this.patch({ screen: { ...screen, elevation: 'requesting' } });
    try {
      await this.backend.invoke('restart_elevated_cmd', { action, ...(screen.step === 'install' && this.deploymentTarget()) });
    } catch (error) {
      if (screen.step === 'uninstall') this.uninstallFailed(appError(error, 'ELEVATION_FAILED'));
      else this.fail(error, 'install', () => this.install(), 'ELEVATION_FAILED');
    }
  }

  async refreshDirectory() {
    try {
      const directory = await this.backend.invoke('get_pkg_dir');
      if (this.state.directory === null) this.patch({ directory });
    } catch {
      // 设置页仍可手动选择一个可用目录。
    }
  }

  async openDirectory() {
    try {
      await this.backend.invoke('open_pkg_dir');
    } catch (error) {
      this.reportError(error);
    }
  }

  async changeDirectory(path?: string) {
    const directory = path === undefined
      ? await this.backend.invoke('pick_pkg_dir')
      : await this.backend.invoke('set_pkg_dir', { path });
    if (!directory) return false;
    if (directory === this.state.directory) return true;
    const external = this.state.localPackage !== null;
    this.patch(external ? { directory } : { directory, download: emptyDownload, verified: null, pending: null });
    this.notify('success', t(this.state.locale).notices.dirSaved);
    const { screen } = this.state;
    if (!external && (screen.step === 'environment' || screen.step === 'download' || screen.step === 'verify' ||
      (screen.step === 'error' && screen.source !== 'welcome' && screen.source !== 'uninstall'))) {
      await this.checkEnvironment(true);
    }
    return true;
  }

  async toggleKeepMsix(enabled: boolean) {
    await this.backend.invoke('set_keep_msix', { enabled });
    this.patch({
      keepMsix: enabled,
      app: this.state.app ? { ...this.state.app, keep_msix: enabled } : null,
    });
    const notices = t(this.state.locale).notices;
    this.notify('success', enabled ? notices.keepOnSaved : notices.keepOffSaved);
  }

  async loadAutoUpdate() {
    this.patch({ autoUpdate: await this.backend.invoke('get_auto_update') });
  }

  async saveAutoUpdate(mode: AutoMode, days = 1) {
    this.patch({ autoUpdate: await this.backend.invoke('set_auto_update', { mode, days }) });
    const notices = t(this.state.locale).notices;
    this.notify('success', mode === 'off' ? notices.autoOffSaved : notices.autoOnSaved);
  }

  async checkSelfUpdate(manual = false) {
    const previous = this.state.selfUpdate;
    if (!previous || !this.state.ready || this.state.app?.auto_update_running ||
        previous.status === 'checking' || (!manual && !previous.enabled)) return;
    const request = ++this.selfUpdateRequest;
    const cleared = { ...previous, latest_version: null, has_update: false };
    this.patch({ selfUpdate: { ...cleared, status: 'checking' } });
    try {
      const result = await this.backend.invoke('check_self_update', { manual });
      if (request !== this.selfUpdateRequest) return;
      const keepReady = this.state.selfDownload?.status === 'ready' &&
        this.state.selfDownload.result.version === result.latest_version;
      this.patch({
        selfDownload: this.state.selfDownload?.status === 'downloading' || keepReady ? this.state.selfDownload : null,
        selfUpdate: { ...result, checkedAt: Date.now(), status: result.latest_version ? 'checked' : 'failed' },
      });
    } catch {
      if (request === this.selfUpdateRequest) {
        this.patch({ selfUpdate: { ...cleared, checkedAt: Date.now(), status: 'failed' } });
      }
    }
  }

  async toggleSelfUpdateCheck(enabled: boolean) {
    await this.backend.invoke('set_self_update_check', { enabled });
    ++this.selfUpdateRequest;
    const currentVersion = this.state.app?.version ?? '';
    this.patch({
      selfUpdateDismissed: enabled ? false : this.state.selfUpdateDismissed,
      selfUpdate: {
        enabled,
        current_version: currentVersion,
        latest_version: enabled ? (this.state.selfUpdate?.latest_version ?? null) : null,
        has_update: enabled ? (this.state.selfUpdate?.has_update ?? false) : false,
      },
    });
    if (enabled) {
      void this.checkSelfUpdate();
    }
  }

  dismissSelfUpdate() {
    this.patch({ selfUpdateDismissed: true });
  }

  async openRepoUrl(target: RepoTarget) {
    try {
      await this.backend.invoke('open_repo_url', { target });
    } catch (error) {
      this.reportError(error);
    }
  }

  readLog(currentOnly = true) {
    return this.backend.invoke('get_last_log', { currentOnly });
  }

  async launch() {
    const { screen, launchStatus, app } = this.state;
    if (launchStatus === 'pending' || app?.cross_account_admin || app?.auto_update_running) return;
    if (screen.step !== 'welcome' && (screen.step !== 'complete' || screen.provisionedOnly)) return;
    this.patch({ launchStatus: 'pending', launchCode: undefined, notice: null });
    try {
      await this.backend.invoke('launch_app');
      this.patch({ launchStatus: 'confirmed' });
      const current = this.state.screen;
      if (current.step === 'complete' && !current.warnings.length) await this.exit();
    } catch (error) {
      this.patch({ launchStatus: 'failed', launchCode: appError(error).code });
      this.reportError(error);
    }
  }

  async exit() {
    if (this.demo) this.home();
    else {
      try {
        await this.backend.invoke('exit_app');
      } catch (error) {
        this.reportError(error);
      }
    }
  }

  notify(intent: Notice['intent'], text: string) {
    this.patch({ notice: { intent, text } });
  }

  reportError(error: unknown) {
    this.notify('error', appError(error).message);
  }

  dismissNotice() {
    this.patch({ notice: null });
  }
}
