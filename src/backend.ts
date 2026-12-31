import { invoke, isTauri } from '@tauri-apps/api/core';
import type { InvokeArgs } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { LanguagePref, Locale } from './i18n';

export type AppError = { code: string; message: string; hint: string };
export type Architecture = 'x64' | 'arm64';
export type Pending = { arch: Architecture; mode: 'guided' | 'quick' | 'download'; phase: 'download' | 'verify' | 'install'; time: number; directory: string };
export type PackageRequest = { arch?: Architecture; mode?: Pending['mode'] };
export type ToolRequest = {
  action: 'overview' | 'diagnose' | 'limit' | 'clean-part' | 'clean-file' | 'verify' | 'export' | 'dismiss';
  arch?: Architecture; value?: number;
};
export type CacheEntry = { arch: Architecture; file: string; version: string | null; bytes: number; partial: number; saved: number; stale: boolean | null };
export type HistoryEntry = { time: number; source: string; status: string; version: string | null; code: string | null };
export type Overview = {
  entries: CacheEntry[]; suggestion: string | null; pending: Pending | null; directory: string; limit: number;
  history: HistoryEntry[]; last_install: number | null; last_provision?: number | null; last_check: number | null;
};
export type BuildKind = 'portable' | 'signed' | 'setup' | 'scheduled' | 'unknown';
type Profile = { signature_status?: 'valid' | 'unsigned' | 'unknown'; task_source?: 'setup' | 'portable' | null };
export type Diagnostics = Profile & {
  installer_kind?: BuildKind;
  account?: 'admin' | 'cross_admin' | 'user';
  installed_version?: string | null;
  provisioning?: 'provisioned' | 'absent' | 'unknown' | 'not_checked';
  provisioned_version?: string | null;
  history?: { last_scope: 'user' | 'machine' | null; last_failure: { stage: string; code: string } | null };
  checks: EnvironmentCheck[]; suggestion: string | null; ok: boolean; os: string; installer: string; architecture: string };
export type ToolResult = Overview | Diagnostics | VerifiedPackage | { path: string; verified: VerifiedPackage };
export type AppInfo = {
  os?: string;
  registered_version?: string | null;
  resume_first_install?: boolean;
  resume_update?: string | null;
  skip_check?: boolean;
  update_rolled_back?: boolean;
  update_aborted?: boolean;
  pending?: Pending | null;
  version: string;
  arch: string;
  admin: boolean;
  cross_account_admin: boolean;
  auto_update_running: boolean;
  check_self_update: boolean;
  keep_msix: boolean;
  language: LanguagePref;
  effective_lang: Locale;
  local_msix: string | null;
};
export type ResumeAction = 'install' | 'install-force' | 'uninstall' | 'uninstall-data';
export type AutoMode = 'off' | 'notify' | 'auto';
export type AutoUpdateInfo = { mode: AutoMode; task_ok: boolean; days?: number };
export type RepoTarget = 'website' | 'repo' | 'releases' | 'issues' | `download:${'setup' | 'portable' | 'release' | 'checksums'}:${string}`;
export type SelfUpdateKind = 'portable' | 'setup';
export type SelfUpdateDownload = {
  version: string;
  kind: SelfUpdateKind;
  filename: string;
  path: string;
  sha256: string;
  size: number;
};
export type SelfUpdateProgress = {
  downloaded: number;
  total: number;
  percent: number;
};
export type SelfUpdateInfo = Profile & {
  status?: 'checking' | 'failed' | 'checked';
  checkedAt?: number;
  enabled: boolean;
  current_version: string;
  build_kind?: BuildKind | null;
  latest_version: string | null;
  has_update: boolean;
};
export type CheckStatus = 'ok' | 'warn' | 'fail';

export type EnvironmentCheck = {
  id: string;
  title: string;
  detail: string;
  status: CheckStatus;
};

export type PackageSourceId = 'openai' | 'store';

export type UpdateCheck = {
  installed: boolean;
  installed_version: string | null;
  latest_version: string | null;
  source?: PackageSourceId | null;
  source_label?: string | null;
  degraded_source?: string | null;
  degraded_reason?: string | null;
  has_update: boolean;
  remote_confirmed: boolean;
  note: string;
};

export type DownloadInfo = {
  url: string;
  dest: string;
  source?: PackageSourceId;
  source_label?: string;
  resumed_from: number;
  total: number;
  complete: boolean;
};

export type DownloadStatus = {
  phase: 'retrying' | 'fallback' | 'restarting' | 'transferring';
  retry: number;
  max_retries: number;
  delay_ms: number;
  saved: number;
};
export type DownloadProgress = { downloaded: number; total: number; percent: number; source?: PackageSourceId };
export type InstallProgress = { stage: number; text: string; skipped: boolean };

export type VerifiedPackage = {
  signature: string;
  publisher: string;
  issuer: string;
  identity: string;
  version: string;
  size: number;
};

export type FileDropPayload =
  | { type: 'over' }
  | { type: 'leave' }
  | { type: 'drop'; paths: string[] };

type Commands = {
  app_info: [AppInfo];
  tools_action: [ToolResult, ToolRequest];
  update_installer: [void, { version: string }];
  download_self_update: [SelfUpdateDownload, { version: string; kind: SelfUpdateKind }];
  reveal_self_update: [void];
  show_window: [void, { styled?: boolean }];
  set_language: [Locale, { language: LanguagePref }];
  take_resume_action: [ResumeAction | null];
  check_update: [UpdateCheck, { fresh: boolean }];
  check_env: [EnvironmentCheck[], { downloadOnly: boolean; arch?: Architecture }];
  get_pkg_dir: [string];
  open_pkg_dir: [void];
  pick_pkg_dir: [string | null];
  set_pkg_dir: [string, { path: string }];
  set_keep_msix: [void, { enabled: boolean }];
  pick_local_msix: [string | null];
  set_local_msix: [string, { path: string }];
  clear_local_msix: [void];
  start_download: [DownloadInfo, PackageRequest];
  pause_download: [void];
  discard_package: [void, PackageRequest];
  verify_package: [VerifiedPackage, PackageRequest];
  install_package: [{ version: string; provisioned_only: boolean; already_current: boolean }, { forceShutdown?: boolean; allowRepair?: boolean; machineConfirmed?: boolean; firstInstall?: boolean; expectedUpdate?: string }];
  restart_elevated_cmd: [void, { action: ResumeAction; firstInstall?: boolean; expectedUpdate?: string }];
  uninstall_package_cmd: [string[], { confirmed: boolean }];
  get_auto_update: [AutoUpdateInfo];
  set_auto_update: [AutoUpdateInfo, { mode: AutoMode; days: number }];
  check_self_update: [SelfUpdateInfo, { manual: boolean }];
  set_self_update_check: [void, { enabled: boolean }];
  open_repo_url: [void, { target: RepoTarget }];
  get_last_log: [string, { currentOnly: boolean }];
  launch_app: [void];
  exit_app: [void];
};

export type InstallerEvents = {
  'download-source': {
    source: PackageSourceId;
    version: string;
    cached: boolean;
    newer_available?: string;
  };
  'download-status': DownloadStatus;
  'download-progress': DownloadProgress;
  'download-done': { total: number };
  'download-paused': Record<string, never>;
  'download-error': AppError;
  'install-progress': InstallProgress;
  'install-warning': string;
  'uninstall-progress': { text: string };
  'auto-update-show': Record<string, never>;
  'self-update-progress': SelfUpdateProgress;
};

type CommandName = keyof Commands;
type CommandParams<K extends CommandName> = Commands[K] extends [unknown, infer Params extends InvokeArgs] ? [Params] : [];

export type CommandHandlers = {
  [K in CommandName]: (...args: CommandParams<K>) => Commands[K][0] | Promise<Commands[K][0]>;
};

export interface InstallerBackend {
  readonly demo: boolean;
  invoke<K extends CommandName>(command: K, ...args: CommandParams<K>): Promise<Commands[K][0]>;
  listen<K extends keyof InstallerEvents>(event: K, listener: (payload: InstallerEvents[K]) => void): Promise<() => void>;
  onFileDrop(listener: (payload: FileDropPayload) => void): Promise<() => void>;
}

export async function connectBackend(): Promise<InstallerBackend> {
  if (!isTauri()) {
    const { createDemoBackend } = await import('./demo');
    return createDemoBackend();
  }

  return {
    demo: false,
    invoke: (command, ...args) => invoke(command, args[0]),
    listen: <K extends keyof InstallerEvents>(name: K, listener: (payload: InstallerEvents[K]) => void) =>
      listen<InstallerEvents[K]>(name, ({ payload }) => listener(payload)),
    onFileDrop: (listener) =>
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        if (payload.type === 'enter' || payload.type === 'over') {
          listener({ type: 'over' });
        } else if (payload.type === 'drop') {
          listener({ type: 'drop', paths: payload.paths });
        } else {
          listener({ type: 'leave' });
        }
      }),
  };
}

export function appError(error: unknown, fallbackCode = 'UNKNOWN'): AppError {
  if (typeof error === 'object' && error !== null && 'message' in error) {
    return {
      code: 'code' in error ? String(error.code) : fallbackCode,
      message: String(error.message),
      hint: 'hint' in error ? String(error.hint ?? '') : '',
    };
  }
  return { code: fallbackCode, message: String(error ?? 'Unknown error'), hint: '' };
}
