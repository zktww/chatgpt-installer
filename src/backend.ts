import { invoke, isTauri } from '@tauri-apps/api/core';
import type { InvokeArgs } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { LanguagePref, Locale } from './i18n';

export type AppError = { code: string; message: string; hint: string };
export type AppInfo = {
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
export type AutoUpdateInfo = { mode: AutoMode; task_ok: boolean };
export type RepoTarget = 'website' | 'repo' | 'releases' | 'issues';
export type SelfUpdateInfo = {
  enabled: boolean;
  current_version: string;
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

export type UpdateCheck = {
  installed: boolean;
  installed_version: string | null;
  latest_version: string | null;
  has_update: boolean;
  remote_confirmed: boolean;
  note: string;
};

export type DownloadInfo = {
  url: string;
  dest: string;
  resumed_from: number;
  total: number;
  complete: boolean;
};

export type DownloadProgress = { downloaded: number; total: number; percent: number };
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
  show_window: [void];
  set_language: [Locale, { language: LanguagePref }];
  take_resume_action: [ResumeAction | null];
  check_update: [UpdateCheck];
  check_env: [EnvironmentCheck[]];
  get_pkg_dir: [string];
  open_pkg_dir: [void];
  pick_pkg_dir: [string | null];
  set_pkg_dir: [string, { path: string }];
  set_keep_msix: [void, { enabled: boolean }];
  pick_local_msix: [string | null];
  set_local_msix: [string, { path: string }];
  clear_local_msix: [void];
  start_download: [DownloadInfo];
  pause_download: [void];
  discard_package: [void];
  verify_package: [VerifiedPackage];
  install_package: [void, { forceShutdown?: boolean }];
  restart_elevated_cmd: [void, { action: ResumeAction }];
  uninstall_package_cmd: [string[], { removeData: boolean }];
  get_auto_update: [AutoUpdateInfo];
  set_auto_update: [AutoUpdateInfo, { mode: AutoMode }];
  check_self_update: [SelfUpdateInfo];
  set_self_update_check: [void, { enabled: boolean }];
  open_repo_url: [void, { target: RepoTarget }];
  get_last_log: [string];
  launch_app: [void];
  exit_app: [void];
};

export type InstallerEvents = {
  'download-progress': DownloadProgress;
  'download-done': { total: number };
  'download-paused': Record<string, never>;
  'download-error': AppError;
  'install-progress': InstallProgress;
  'install-warning': string;
  'uninstall-progress': { text: string };
  'auto-update-show': Record<string, never>;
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
