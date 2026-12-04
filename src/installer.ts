import { appError } from './backend';
import type {
  AppError, AppInfo, AutoMode, AutoUpdateInfo, DownloadProgress, EnvironmentCheck,
  InstallerBackend, InstallProgress, RepoTarget, ResumeAction, SelfUpdateInfo, UpdateCheck, VerifiedPackage,
} from './backend';

export type Step = 'welcome' | 'environment' | 'download' | 'verify' | 'install' | 'complete';
type Elevation = 'needed' | 'requesting' | null;
type Retry = () => void | Promise<void>;

type Screen =
  | { step: 'welcome' }
  | { step: 'environment'; checks: EnvironmentCheck[] | null; error?: AppError }
  | { step: 'download' }
  | { step: 'verify'; checking: boolean }
  | {
      step: 'install';
      progress: InstallProgress;
      skippedProvision: boolean;
      elevation: Elevation;
      confirmClose: boolean;
      forceShutdown: boolean;
      warnings: string[];
    }
  | { step: 'complete'; version: string | null; warnings: string[] }
  | { step: 'uninstall'; text: string; removeData: boolean; elevation: Elevation }
  | { step: 'uninstalled'; removeData: boolean; warnings: string[] }
  | { step: 'error'; source: Step; error: AppError; retry: Retry };

export type DownloadState = DownloadProgress & {
  status: 'idle' | 'connecting' | 'running' | 'pausing' | 'paused' | 'complete';
  filename: string | null;
  speed: number;
  resumedFrom: number;
  cached: boolean;
};

type UpdateState =
  | { status: 'checking' }
  | { status: 'checked'; result: UpdateCheck }
  | { status: 'failed'; error: AppError };

type Notice = { intent: 'success' | 'info' | 'error'; text: string };

export type InstallerState = {
  screen: Screen;
  app: AppInfo | null;
  update: UpdateState;
  selfUpdate: SelfUpdateInfo | null;
  selfUpdateDismissed: boolean;
  download: DownloadState;
  verified: VerifiedPackage | null;
  directory: string | null;
  autoUpdate: AutoUpdateInfo | null;
  notice: Notice | null;
  ready: boolean;
};

const emptyDownload: DownloadState = {
  status: 'idle', filename: null, downloaded: 0, total: 0, percent: 0, speed: 0, resumedFrom: 0, cached: false,
};

export function environmentPassed(screen: Screen): boolean {
  return screen.step === 'environment' && !!screen.checks?.length && screen.checks.every((item) => item.status !== 'fail');
}

function downloading(state: DownloadState): boolean {
  return state.status === 'connecting' || state.status === 'running' || state.status === 'pausing';
}

export class Installer {
  private state: InstallerState = {
    screen: { step: 'welcome' },
    app: null,
    update: { status: 'checking' },
    selfUpdate: null,
    selfUpdateDismissed: false,
    download: emptyDownload,
    verified: null,
    directory: null,
    autoUpdate: null,
    notice: null,
    ready: false,
  };
  private readonly subscribers = new Set<() => void>();
  private listeners: (() => void)[] = [];
  private starting = false;
  private autoRefreshPending = false;
  private updateRequest = 0;
  private selfUpdateRequest = 0;
  private downloadRequest = 0;
  private samples: { time: number; bytes: number }[] = [];

  constructor(private readonly backend: InstallerBackend) {}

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

  private show(screen: Screen) {
    this.patch({ screen, notice: null });
  }

  private fail(error: unknown, source: Step, retry: Retry, code?: string) {
    this.show({ step: 'error', source, error: appError(error, code), retry });
  }

  private async subscribeToBackend() {
    const subscriptions = await Promise.allSettled([
      this.backend.listen('download-progress', (progress) => this.onDownloadProgress(progress)),
      this.backend.listen('download-done', ({ total }) => this.finishDownload(total)),
      this.backend.listen('download-paused', () => {
        if (this.state.download.status === 'pausing') {
          this.patch({ download: { ...this.state.download, status: 'paused', speed: 0 } });
        }
      }),
      this.backend.listen('download-error', (error) => this.failDownload(error)),
      this.backend.listen('install-progress', (progress) => {
        const { screen } = this.state;
        if (screen.step !== 'install' || screen.elevation || screen.confirmClose) return;
        this.patch({ screen: {
          ...screen, progress, skippedProvision: screen.skippedProvision || (progress.stage === 2 && progress.skipped),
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
      this.patch({
        app,
        ready: true,
        selfUpdate: {
          enabled: app.check_self_update,
          current_version: app.version,
          latest_version: null,
          has_update: false,
        },
      });
      void this.refreshDirectory();
      if (resume === 'install' || resume === 'install-force') void this.install(resume === 'install-force');
      else if (resume === 'uninstall' || resume === 'uninstall-data') void this.uninstall(resume === 'uninstall-data');
      if (this.autoRefreshPending) void this.refreshAfterAutoUpdate();
      else if (!app.auto_update_running) {
        void this.checkUpdate(true);
        if (app.check_self_update) void this.checkSelfUpdate();
      }
    } catch (error) {
      this.fail(error, 'welcome', () => this.start(), 'STARTUP_FAILED');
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
      this.patch({ app });
      if (this.state.screen.step === 'welcome' && !app.auto_update_running) {
        if (app.check_self_update && !this.state.selfUpdate?.latest_version) void this.checkSelfUpdate();
        await this.checkUpdate(true);
      }
    } catch (error) {
      this.reportError(error);
    }
  }

  async checkUpdate(refresh = false) {
    if (!this.state.ready || this.state.app?.auto_update_running) return;
    if (!refresh && this.state.update.status === 'checking') return;
    const request = ++this.updateRequest;
    this.patch({ update: { status: 'checking' } });
    try {
      const result = await this.backend.invoke('check_update');
      if (request === this.updateRequest) this.patch({ update: { status: 'checked', result } });
    } catch (error) {
      if (request === this.updateRequest) this.patch({ update: { status: 'failed', error: appError(error) } });
    }
  }

  async checkEnvironment() {
    if (!this.state.ready || this.state.app?.auto_update_running) return;
    const pending = { step: 'environment', checks: null } as const;
    this.show(pending);
    try {
      const checks = await this.backend.invoke('check_env');
      if (this.state.screen === pending) this.show({ step: 'environment', checks });
    } catch (error) {
      if (this.state.screen === pending) this.show({ step: 'environment', checks: null, error: appError(error) });
    }
  }

  home() {
    if (!this.state.ready) return;
    this.patch({ download: emptyDownload, verified: null });
    this.show({ step: 'welcome' });
    void this.checkUpdate(true);
  }

  back() {
    const { screen, download } = this.state;
    if (screen.step === 'environment' || screen.step === 'error' || screen.step === 'uninstalled') this.home();
    else if (screen.step === 'download' && !downloading(download)) void this.checkEnvironment();
    else if (screen.step === 'verify' && !screen.checking) this.show({ step: 'download' });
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
    this.patch({ verified: null, download: { ...download, status: 'connecting', speed: 0, resumedFrom: 0 } });
    try {
      const info = await this.backend.invoke('start_download');
      if (request !== this.downloadRequest || !downloading(this.state.download)) return;
      const current = this.state.download;
      const filename = info.dest.split(/[\\/]/).pop() || null;
      if (current.status === 'connecting') {
        this.patch({ download: {
          ...current, filename, status: 'running', resumedFrom: info.resumed_from,
          downloaded: info.resumed_from, total: info.total,
        } });
      } else {
        this.patch({ download: { ...current, filename } });
      }
      if (info.complete) this.finishDownload(info.total, true);
    } catch (error) {
      if (request === this.downloadRequest) this.failDownload(error);
    }
  }

  private onDownloadProgress(progress: DownloadProgress) {
    const current = this.state.download;
    if (!downloading(current)) return;
    const now = performance.now();
    if (progress.downloaded < current.downloaded) this.samples = [];
    this.samples.push({ time: now, bytes: progress.downloaded });
    while (this.samples.length > 2 && now - this.samples[0].time > 5_000) this.samples.shift();
    const first = this.samples[0];
    const speed = now > first.time ? Math.max(0, (progress.downloaded - first.bytes) * 1_000 / (now - first.time)) : 0;
    this.patch({ download: {
      ...current, ...progress, speed, status: current.status === 'pausing' ? 'pausing' : 'running',
    } });
  }

  private finishDownload(total: number, cached = false) {
    if (!downloading(this.state.download)) return;
    this.patch({ download: {
      ...this.state.download, status: 'complete', total, downloaded: total, percent: 100, speed: 0, cached,
    } });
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
    this.patch({ download: { ...this.state.download, status: 'pausing' } });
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
    if (this.state.screen.step !== 'download' || this.state.download.status !== 'complete') return;
    if (this.state.verified) {
      this.show({ step: 'verify', checking: false });
      return;
    }
    this.show({ step: 'verify', checking: true });
    try {
      const verified = await this.backend.invoke('verify_package');
      this.patch({ verified, screen: { step: 'verify', checking: false } });
    } catch (error) {
      this.fail(error, 'verify', () => this.redownload(), 'VERIFY_FAILED');
    }
  }

  private async redownload() {
    this.show({ step: 'download' });
    this.patch({ download: { ...emptyDownload, status: 'connecting' } });
    try {
      await this.backend.invoke('discard_package');
      this.patch({ download: emptyDownload });
      await this.startDownload();
    } catch (error) {
      this.patch({ download: emptyDownload });
      this.fail(error, 'verify', () => this.redownload(), 'CACHE_ERROR');
    }
  }

  async install(forceShutdown = false) {
    const current = this.state.screen;
    if (current.step === 'install' && !current.confirmClose && !current.elevation) return;
    this.show({
      step: 'install',
      progress: { stage: 0, text: '正在重新核验安装包…', skipped: false },
      elevation: null,
      confirmClose: false,
      forceShutdown,
      skippedProvision: false,
      warnings: [],
    });
    try {
      await this.backend.invoke('install_package', { forceShutdown });
      const { screen, verified } = this.getSnapshot();
      if (screen.step === 'install') {
        this.show({ step: 'complete', warnings: screen.warnings, version: verified?.version ?? null });
      }
    } catch (error) {
      const problem = appError(error, 'INSTALL_FAILED');
      const { screen } = this.getSnapshot();
      if (problem.code === 'CHATGPT_RUNNING' && screen.step === 'install') {
        this.patch({
          screen: {
            ...screen,
            confirmClose: true,
            progress: { stage: 0, text: '等待确认关闭运行中的 ChatGPT…', skipped: false },
          },
        });
      } else if (problem.code === 'NEED_ELEVATION' && screen.step === 'install') {
        this.patch({ screen: { ...screen, elevation: 'needed' } });
      } else {
        this.fail(problem, 'install', () => this.install(forceShutdown));
      }
    }
  }

  confirmCloseAndInstall() {
    if (this.state.screen.step === 'install' && this.state.screen.confirmClose) {
      void this.install(true);
    }
  }

  cancelCloseConfirm() {
    const { screen, verified } = this.state;
    if (screen.step !== 'install' || !screen.confirmClose) return;
    if (verified) this.show({ step: 'verify', checking: false });
    else this.home();
  }

  async uninstall(removeData: boolean) {
    if (this.state.screen.step === 'uninstall') return;
    this.show({ step: 'uninstall', text: '正在卸载 ChatGPT…', removeData, elevation: null });
    try {
      const warnings = await this.backend.invoke('uninstall_package_cmd', { removeData });
      this.show({ step: 'uninstalled', warnings, removeData });
    } catch (error) {
      const problem = appError(error, 'UNINSTALL_FAILED');
      const { screen } = this.getSnapshot();
      if (problem.code === 'NEED_ELEVATION' && screen.step === 'uninstall') {
        this.patch({ screen: { ...screen, elevation: 'needed' } });
      } else {
        this.fail(problem, 'welcome', () => this.uninstall(removeData));
      }
    }
  }

  cancelElevation() {
    const { screen, verified } = this.state;
    if (screen.step === 'install' && screen.elevation === 'needed' && verified) {
      this.show({ step: 'verify', checking: false });
    } else {
      this.home();
    }
  }

  async elevate() {
    const { screen } = this.state;
    if ((screen.step !== 'install' && screen.step !== 'uninstall') || screen.elevation !== 'needed') return;
    const action: ResumeAction = screen.step === 'install'
      ? (screen.forceShutdown ? 'install-force' : 'install')
      : screen.removeData ? 'uninstall-data' : 'uninstall';
    const retry = screen.step === 'install'
      ? () => this.install(screen.forceShutdown)
      : () => this.uninstall(screen.removeData);
    this.patch({ screen: { ...screen, elevation: 'requesting' } });
    try {
      await this.backend.invoke('restart_elevated_cmd', { action });
    } catch (error) {
      this.fail(error, screen.step === 'install' ? 'install' : 'welcome', retry, 'ELEVATION_FAILED');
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

  async changeDirectory(path?: string) {
    const directory = path === undefined
      ? await this.backend.invoke('pick_pkg_dir')
      : await this.backend.invoke('set_pkg_dir', { path });
    if (!directory) return false;
    if (directory === this.state.directory) return true;
    this.patch({ directory, download: emptyDownload, verified: null });
    const { step } = this.state.screen;
    if (step === 'environment' || step === 'download') void this.checkEnvironment();
    this.notify('success', '下载目录已保存');
    return true;
  }

  async loadAutoUpdate() {
    this.patch({ autoUpdate: await this.backend.invoke('get_auto_update') });
  }

  async saveAutoUpdate(mode: AutoMode) {
    this.patch({ autoUpdate: await this.backend.invoke('set_auto_update', { mode }) });
    this.notify('success', mode === 'off' ? '已关闭定时检查' : '已保存自动更新设置');
  }

  async checkSelfUpdate() {
    if (!this.state.ready || this.state.app?.auto_update_running) return;
    const request = ++this.selfUpdateRequest;
    try {
      const selfUpdate = await this.backend.invoke('check_self_update');
      if (request === this.selfUpdateRequest) this.patch({ selfUpdate });
    } catch {
      // 安装助手自身更新检查失败时静默忽略，不影响主流程。
    }
  }

  async toggleSelfUpdateCheck(enabled: boolean) {
    const request = ++this.selfUpdateRequest;
    await this.backend.invoke('set_self_update_check', { enabled });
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
    if (enabled && request === this.selfUpdateRequest) {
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

  readLog() {
    return this.backend.invoke('get_last_log');
  }

  async launch() {
    try {
      await this.backend.invoke('launch_app');
      await this.exit();
    } catch (error) {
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
