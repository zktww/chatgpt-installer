import { invoke, isTauri } from '@tauri-apps/api/core';
import type { InvokeArgs } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type AppError = { code: string; message: string; hint: string };
export type AppInfo = {
  version: string;
  arch: string;
  admin: boolean;
  auto_update_running: boolean;
  check_self_update: boolean;
};
export type ResumeAction = 'install' | 'install-force' | 'uninstall' | 'uninstall-data';
export type AutoMode = 'off' | 'notify' | 'auto';
export type AutoUpdateInfo = { mode: AutoMode; task_ok: boolean };
export type RepoTarget = 'repo' | 'releases' | 'issues';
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

type Commands = {
  app_info: [AppInfo];
  take_resume_action: [ResumeAction | null];
  check_update: [UpdateCheck];
  check_env: [EnvironmentCheck[]];
  get_pkg_dir: [string];
  pick_pkg_dir: [string | null];
  set_pkg_dir: [string, { path: string }];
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
  return { code: fallbackCode, message: String(error ?? '未知错误'), hint: '' };
}
