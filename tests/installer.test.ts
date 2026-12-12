import assert from 'node:assert/strict';
import fs from 'node:fs';
import test from 'node:test';
import type {
  CommandHandlers,
  FileDropPayload,
  InstallerBackend,
  InstallerEvents,
} from '../src/backend.ts';
import { t } from '../src/i18n.ts';
import { environmentPassed, Installer } from '../src/installer.ts';

function createMockHarness(overrides: Partial<CommandHandlers> = {}) {
  const events = new EventTarget();
  let dropListener: ((payload: FileDropPayload) => void) | null = null;
  const calls: { name: string; args: unknown }[] = [];

  const emit = <K extends keyof InstallerEvents>(name: K, detail: InstallerEvents[K]) => {
    events.dispatchEvent(new CustomEvent(name, { detail }));
  };

  const defaults: CommandHandlers = {
    app_info: () => ({
      version: '1.6.0',
      arch: 'x86_64',
      admin: false,
      cross_account_admin: false,
      auto_update_running: false,
      check_self_update: true,
      keep_msix: false,
      language: 'zh',
      effective_lang: 'zh',
      local_msix: null,
    }),
    show_window: () => {},
    set_language: ({ language }) => (language === 'en' ? 'en' : 'zh'),
    take_resume_action: () => null,
    check_update: () => ({
      installed: true,
      installed_version: '1.2025.301.0',
      latest_version: '26.1201.5006.0',
      has_update: true,
      remote_confirmed: true,
      note: '发现新版本 v26.1201.5006.0',
    }),
    check_env: () => [
      { id: 'os', title: '操作系统', detail: 'Windows 11', status: 'ok' },
      { id: 'arch', title: 'CPU 架构', detail: 'x64', status: 'ok' },
      { id: 'disk', title: '磁盘空间', detail: '100 GB', status: 'ok' },
      { id: 'appx', title: '部署服务', detail: '正常', status: 'ok' },
      { id: 'net', title: '网络连通', detail: '60ms', status: 'ok' },
      { id: 'admin', title: '管理员权限', detail: '普通权限', status: 'warn' },
    ],
    get_pkg_dir: () => 'C:\\Users\\demo\\AppData\\Local\\com.github.chatgpt-installer',
    open_pkg_dir: () => {},
    pick_pkg_dir: () => 'D:\\Packages',
    set_pkg_dir: ({ path }) => path,
    set_keep_msix: () => {},
    pick_local_msix: () => 'D:\\Offline\\ChatGPT-x64.msix',
    set_local_msix: ({ path }) => path,
    clear_local_msix: () => {},
    start_download: () => ({
      url: 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix',
      dest: 'C:\\Pkg\\ChatGPT-x64.msix',
      resumed_from: 0,
      total: 100_000_000,
      complete: false,
    }),
    pause_download: () => {
      emit('download-paused', {});
    },
    discard_package: () => {},
    verify_package: () => ({
      signature: 'Valid',
      publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
      issuer: 'Microsoft Marketplace CA G 024',
      identity: 'OpenAI.Codex',
      version: '26.1201.5006.0',
      size: 727_711_744,
    }),
    install_package: () => {},
    restart_elevated_cmd: () => {},
    uninstall_package_cmd: () => [],
    get_auto_update: () => ({ mode: 'off', task_ok: false }),
    set_auto_update: ({ mode }) => ({ mode, task_ok: mode !== 'off' }),
    check_self_update: () => ({
      enabled: true,
      current_version: '1.6.0',
      latest_version: '1.6.0',
      has_update: false,
    }),
    set_self_update_check: () => {},
    open_repo_url: () => {},
    get_last_log: () => '===== Diagnostic Summary =====',
    launch_app: () => {},
    exit_app: () => {},
  };

  const handlers: CommandHandlers = { ...defaults, ...overrides };

  const backend: InstallerBackend = {
    demo: false,
    invoke: async (name, ...args) => {
      calls.push({ name, args: args[0] });
      return (handlers[name] as (...a: unknown[]) => unknown)(...args) as never;
    },
    listen: async (name, receive) => {
      const fn = (e: Event) => receive((e as CustomEvent).detail);
      events.addEventListener(name, fn);
      return () => events.removeEventListener(name, fn);
    },
    onFileDrop: async (receive) => {
      dropListener = receive;
      return () => {
        dropListener = null;
      };
    },
  };

  return {
    installer: new Installer(backend),
    emit,
    calls,
    drop: (payload: FileDropPayload) => dropListener?.(payload),
  };
}

function collectShape(obj: Record<string, unknown>, prefix = ''): string[] {
  const keys: string[] = [];
  for (const key of Object.keys(obj).sort()) {
    const val = obj[key];
    const full = prefix ? `${prefix}.${key}` : key;
    if (val && typeof val === 'object' && !Array.isArray(val)) {
      keys.push(...collectShape(val as Record<string, unknown>, full));
    } else {
      keys.push(`${full}:${Array.isArray(val) ? `array(${val.length})` : typeof val}`);
    }
  }
  return keys;
}

test('bilingual zh and en dictionaries have identical key structure and types', () => {
  const zhShape = collectShape(t('zh') as unknown as Record<string, unknown>);
  const enShape = collectShape(t('en') as unknown as Record<string, unknown>);
  assert.deepEqual(zhShape, enShape);
});

test('happy-path online check -> download -> pause/resume -> verify -> install -> complete', async () => {
  const { installer, emit } = createMockHarness();
  await installer.start();
  assert.equal(installer.getSnapshot().ready, true);
  assert.equal(installer.getSnapshot().screen.step, 'welcome');

  await installer.checkEnvironment();
  const envScreen = installer.getSnapshot().screen;
  assert.equal(envScreen.step, 'environment');
  assert.equal(environmentPassed(envScreen), true);

  installer.enterDownload();
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(installer.getSnapshot().download.status, 'running');

  emit('download-progress', { downloaded: 50_000_000, total: 100_000_000, percent: 50 });
  assert.equal(installer.getSnapshot().download.percent, 50);

  await installer.pauseDownload();
  assert.equal(installer.getSnapshot().download.status, 'paused');

  await installer.startDownload();
  emit('download-done', { total: 100_000_000 });
  assert.equal(installer.getSnapshot().download.status, 'complete');

  await installer.verify();
  assert.equal(installer.getSnapshot().screen.step, 'verify');
  assert.equal(installer.getSnapshot().verified?.version, '26.1201.5006.0');

  await installer.install();
  const doneScreen = installer.getSnapshot().screen;
  assert.equal(doneScreen.step, 'complete');
  if (doneScreen.step === 'complete') {
    assert.equal(doneScreen.version, '26.1201.5006.0');
  }
});

test('changing download directory on environment screen preserves saved notice banner', async () => {
  const { installer } = createMockHarness();
  await installer.start();
  await installer.checkEnvironment();

  const ok = await installer.changeDirectory('D:\\CustomPkg');
  assert.equal(ok, true);
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(installer.getSnapshot().directory, 'D:\\CustomPkg');
  assert.equal(installer.getSnapshot().notice?.intent, 'success');
  assert.equal(installer.getSnapshot().screen.step, 'environment');
});

test('running ChatGPT prompts confirm-close dialog and retries with forceShutdown=true', async () => {
  let attempts = 0;
  const { installer, calls } = createMockHarness({
    install_package: ({ forceShutdown }) => {
      attempts += 1;
      if (!forceShutdown) {
        throw { code: 'CHATGPT_RUNNING', message: 'ChatGPT 正在运行', hint: '请先保存工作' };
      }
    },
  });
  await installer.start();
  await installer.selectAndVerifyLocalPackage('D:\\Offline\\ChatGPT-x64.msix');
  assert.equal(installer.getSnapshot().screen.step, 'verify');

  await installer.install();
  const waiting = installer.getSnapshot().screen;
  assert.equal(waiting.step, 'install');
  if (waiting.step === 'install') {
    assert.equal(waiting.confirmClose, true);
  }

  installer.confirmCloseAndInstall();
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(attempts, 2);
  assert.equal(installer.getSnapshot().screen.step, 'complete');
  const lastInstallCall = calls.filter((c) => c.name === 'install_package').pop();
  assert.deepEqual(lastInstallCall?.args, { forceShutdown: true });
});

test('local .msix drag-and-drop rejects non-msix files and recovers from bad package error', async () => {
  let failVerify = true;
  const { installer, drop } = createMockHarness({
    verify_package: () => {
      if (failVerify) {
        throw { code: 'BAD_SIGNATURE', message: '数字签名无效', hint: '请更换官方安装包' };
      }
      return {
        signature: 'Valid',
        publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
        issuer: 'Microsoft Marketplace CA G 024',
        identity: 'OpenAI.Codex',
        version: '26.1201.5006.0',
        size: 727_711_744,
      };
    },
  });
  await installer.start();

  drop({ type: 'drop', paths: ['D:\\Downloads\\readme.txt'] });
  assert.equal(installer.getSnapshot().notice?.intent, 'error');
  assert.equal(installer.getSnapshot().screen.step, 'welcome');

  drop({ type: 'drop', paths: ['D:\\Downloads\\corrupted.msix'] });
  await new Promise((r) => setTimeout(r, 20));
  const errScreen = installer.getSnapshot().screen;
  assert.equal(errScreen.step, 'error');
  if (errScreen.step === 'error') {
    assert.equal(errScreen.source, 'verify');
  }
  assert.equal(installer.getSnapshot().localPackage, 'D:\\Downloads\\corrupted.msix');

  // Re-picking a valid .msix directly from the error screen succeeds
  failVerify = false;
  await installer.pickLocalPackage();
  assert.equal(installer.getSnapshot().screen.step, 'verify');
  assert.equal(installer.getSnapshot().localPackage, 'D:\\Offline\\ChatGPT-x64.msix');
});

test('NEED_ELEVATION enters elevation prompt and passes resume action to restart_elevated_cmd', async () => {
  const { installer, calls } = createMockHarness({
    install_package: () => {
      throw { code: 'NEED_ELEVATION', message: '安装需要管理员权限', hint: '' };
    },
  });
  await installer.start();
  await installer.selectAndVerifyLocalPackage('D:\\Offline\\ChatGPT-x64.msix');
  await installer.install();

  const s = installer.getSnapshot().screen;
  assert.equal(s.step, 'install');
  if (s.step === 'install') {
    assert.equal(s.elevation, 'needed');
  }

  await installer.elevate();
  const elevateCall = calls.find((c) => c.name === 'restart_elevated_cmd');
  assert.deepEqual(elevateCall?.args, { action: 'install' });
});

test('VERIFY_COMPONENT_ERROR retries verification in-place without discarding downloaded package', async () => {
  let failOnce = true;
  const { installer, emit, calls } = createMockHarness({
    verify_package: () => {
      if (failOnce) {
        failOnce = false;
        throw {
          code: 'VERIFY_COMPONENT_ERROR',
          message: '系统数字签名校验组件加载失败',
          hint: 'CouldNotAutoloadMatchingModule',
        };
      }
      return {
        signature: 'Valid',
        publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
        issuer: 'Microsoft Marketplace CA G 024',
        identity: 'OpenAI.Codex',
        version: '26.1201.5006.0',
        size: 727_711_744,
      };
    },
  });
  await installer.start();
  await installer.checkEnvironment();
  installer.enterDownload();
  await new Promise((r) => setTimeout(r, 10));
  emit('download-done', { total: 100_000_000 });

  await installer.verify();
  const errScreen = installer.getSnapshot().screen;
  assert.equal(errScreen.step, 'error');
  if (errScreen.step === 'error') {
    assert.equal(errScreen.error.code, 'VERIFY_COMPONENT_ERROR');
    await errScreen.retry();
  }

  assert.equal(calls.some((c) => c.name === 'discard_package'), false);
  assert.equal(installer.getSnapshot().screen.step, 'verify');
  assert.equal(installer.getSnapshot().verified?.signature, 'Valid');
});

test('Rust tauri crate and npm @tauri-apps packages stay on the same major.minor release', () => {
  const pkgLock = JSON.parse(fs.readFileSync(new URL('../package-lock.json', import.meta.url), 'utf8'));
  const apiVer = String(pkgLock.packages['node_modules/@tauri-apps/api'].version);
  const cliVer = String(pkgLock.packages['node_modules/@tauri-apps/cli'].version);
  const cargoLock = fs.readFileSync(new URL('../src-tauri/Cargo.lock', import.meta.url), 'utf8');
  const match = cargoLock.match(/name = "tauri"\r?\nversion = "(\d+\.\d+)\.\d+"/);
  assert.ok(match, 'tauri entry must exist in Cargo.lock');
  const rustMajorMinor = match[1];
  assert.equal(apiVer.split('.').slice(0, 2).join('.'), rustMajorMinor);
  assert.equal(cliVer.split('.').slice(0, 2).join('.'), rustMajorMinor);
});

test('Tauri CSP preserves runtime style-src unsafe-inline for Fluent UI CSS-in-JS', () => {
  const html = fs.readFileSync(new URL('../index.html', import.meta.url), 'utf8');
  assert.equal(
    /<style[\s>]/i.test(html),
    false,
    'index.html must not contain inline <style> tags that cause Tauri to inject style-src nonces',
  );
  const tauriConf = JSON.parse(
    fs.readFileSync(new URL('../src-tauri/tauri.conf.json', import.meta.url), 'utf8'),
  );
  const disabled = tauriConf?.app?.security?.dangerousDisableAssetCspModification;
  assert.equal(Array.isArray(disabled) && disabled.includes('style-src'), true);
  assert.equal(String(tauriConf?.app?.security?.csp).includes("style-src 'self' 'unsafe-inline'"), true);
});
