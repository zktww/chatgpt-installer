import assert from 'node:assert/strict';
import fs from 'node:fs';
import test from 'node:test';
import type {
  AppInfo,
  CommandHandlers,
  FileDropPayload,
  InstallerBackend,
  InstallerEvents,
} from '../src/backend.ts';
import { t } from '../src/i18n.ts';
import { feedbackSummary } from '../src/feedback.ts';
import { environmentPassed, homeAction, Installer, needsVersionReview } from '../src/installer.ts';

function createMockHarness(overrides: Partial<CommandHandlers> = {}, app: Partial<AppInfo> = {}) {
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
      ...app,
    }),
    tools_action: () => ({ directory: 'D:\\Cache', entries: [], limit: 0, pending: null, suggestion: null, history: [], last_check: null, last_install: null }),
    update_installer: () => {},
    download_self_update: ({ version, kind }) => ({
      version,
      kind,
      filename: kind === 'setup' ? `chatgpt-installer_${version}_x64-setup.exe` : `chatgpt-installer_v${version}.exe`,
      path: `C:\\Users\\demo\\Downloads\\chatgpt-installer_${version}.exe`,
      sha256: 'a'.repeat(64),
      size: 7_055_872,
    }),
    reveal_self_update: () => {},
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
    install_package: () => ({ version: '26.1201.5006.0', provisioned_only: false, already_current: false }),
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

test('opening the installer after a scheduled install retires the completed recovery action', async () => {
  const app: Partial<AppInfo> = {
    auto_update_running: true, skip_check: true,
    pending: { mode: 'guided', phase: 'install', time: 1, directory: 'D:\\Cache', arch: 'x64' },
  };
  const { installer, emit } = createMockHarness({}, app);
  await installer.start();
  assert.equal(homeAction(installer.getSnapshot()), 'resume');
  app.auto_update_running = false;
  app.pending = null;
  app.registered_version = '2.0.0.0';
  emit('auto-update-show', {});
  await tick();
  assert.equal(homeAction(installer.getSnapshot()), 'open');
});

test('early fallback source and version survive the initial reply and cached completion', async () => {
  const { installer, emit } = createMockHarness({
    start_download: () => {
      emit('download-source', { source: 'openai', version: '2.0.0.0', cached: true });
      return { source: 'store', url: '', dest: 'ChatGPT-x64.msix', resumed_from: 0, total: 0, complete: false };
    },
  });
  await installer.start();
  await installer.checkEnvironment();
  installer.enterDownload();
  await tick();
  emit('download-done', { total: 123 });
  const { download } = installer.getSnapshot();
  assert.equal(download.source, 'openai');
  assert.equal(download.version, '2.0.0.0');
  assert.equal(download.cached, true);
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
      return { version: '26.1201.5006.0', provisioned_only: false, already_current: false };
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
    assert.equal(errScreen.source, 'verify');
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

const tick = () => new Promise<void>((resolve) => setImmediate(resolve));

test('manual verification after cancelling a quick install cannot trigger deployment', async () => {
  for (const code of ['CHATGPT_RUNNING', 'NEED_ELEVATION']) {
    const { installer, emit, calls } = createMockHarness({
      install_package: () => { throw { code, message: 'Confirmation needed' }; },
    });
    await installer.start();
    await tick();
    await installer.begin('quick');
    emit('download-done', { total: 100 });
    await installer.verify();
    assert.equal(installer.getSnapshot().screen.step, 'install');
    if (code === 'CHATGPT_RUNNING') installer.cancelCloseConfirm();
    else installer.cancelElevation();
    installer.back();
    assert.equal(installer.getSnapshot().screen.step, 'download');
    await installer.verify();
    assert.equal(installer.getSnapshot().screen.step, 'verify');
    assert.equal(calls.filter(c => c.name === 'install_package').length, 1);
    await installer.install();
    assert.deepEqual(calls.filter(c => c.name === 'install_package').at(-1)?.args,
      { forceShutdown: false, expectedUpdate: '26.1201.5006.0' });
  }
});

test('leaving the verification page releases the package and returning verifies it again', async () => {
  const { installer, calls, emit } = createMockHarness();
  await installer.start();
  await installer.begin('guided');
  installer.enterDownload();
  await tick();
  emit('download-done', { total: 100_000_000 });
  await installer.verify();
  assert.ok(installer.getSnapshot().verified);
  installer.back();
  assert.equal(installer.getSnapshot().verified, null);
  assert.equal(calls.at(-1)?.name, 'clear_local_msix');
  await installer.verify();
  assert.equal(calls.filter(c => c.name === 'verify_package').length, 2);
  installer.home();
  assert.equal(calls.filter(c => c.name === 'clear_local_msix').length, 2);
});

test('a pending pause wins over completion and duplicate native events in every mode', async () => {
  await Promise.all((['quick', 'guided', 'download'] as const).map(async mode => {
    const { installer, calls, emit } = createMockHarness({ pause_download: () => {} });
    await installer.start();
    await installer.begin(mode);
    if (mode === 'guided') installer.enterDownload();
    await tick();
    await installer.pauseDownload();
    assert.equal(installer.getSnapshot().download.status, 'pausing');
    emit('download-done', { total: 100 });
    emit('download-paused', {});
    emit('download-done', { total: 100 });
    await new Promise(resolve => setTimeout(resolve, 550));
    const state = installer.getSnapshot();
    assert.equal(state.screen.step, 'download');
    assert.equal(state.download.status, 'complete');
    assert.equal(state.download.completedWhilePausing, true);
    assert.equal(state.mode, mode === 'download' ? 'download' : 'guided');
    assert.ok(!calls.some(c => c.name === 'verify_package' || c.name === 'install_package'));
    await installer.verify();
    assert.equal(installer.getSnapshot().screen.step, 'verify');
    assert.equal(calls.filter(c => c.name === 'verify_package').length, 1);
    assert.ok(!calls.some(c => c.name === 'install_package'));
    await installer.install();
    assert.equal(calls.filter(c => c.name === 'install_package').length, mode === 'download' ? 0 : 1);
  }));
});

test('a completion received after pause acknowledgement does not start verification', async () => {
  const { installer, calls, emit } = createMockHarness();
  await installer.start();
  await installer.begin('quick');
  await tick();
  await installer.pauseDownload();
  emit('download-done', { total: 100 });
  assert.equal(installer.getSnapshot().download.status, 'paused');
  await installer.verify();
  assert.ok(!calls.some(c => c.name === 'verify_package' || c.name === 'install_package'));
});

test('quick updates require an actual newer version and the expected verified manifest', async () => {
  const installed = '26.9.23.0';
  for (const [latest, file, offer, install] of [
    [null, installed, false, false],
    [installed, installed, false, false],
    ['26.8.99.0', '26.8.99.0', false, false],
    ['26.10.0.x', '26.10.0.x', false, false],
    ['26.65536.0.0', installed, false, false],
    ['26.10.0.0', installed, true, false],
    ['26.10.0.0', '26.8.99.0', true, false],
    ['26.10.0.0', '26.11.0.0', true, false],
    ['26.10.0.0', '26.10.0.0', true, true],
  ] as const) {
    const { installer, calls, emit } = createMockHarness({
      check_update: () => ({
        installed: true, installed_version: installed, latest_version: latest,
        has_update: true, remote_confirmed: true, note: '',
      }),
      verify_package: () => ({
        version: file, signature: 'Valid', publisher: 'publisher', issuer: 'issuer', identity: 'OpenAI.Codex', size: 100,
      }),
    });
    await installer.start();
    await tick();
    assert.equal(homeAction(installer.getSnapshot()), offer ? 'update' : 'open');
    await installer.begin('quick');
    emit('download-done', { total: 100 });
    await installer.verify();
    assert.equal(calls.some(c => c.name === 'install_package'), install, String(latest) + '/' + file);
    if (install) {
      assert.deepEqual(calls.find(c => c.name === 'install_package')?.args, {
        forceShutdown: false, expectedUpdate: latest,
      });
    } else {
      const state = installer.getSnapshot();
      assert.equal(state.screen.step, 'verify');
      assert.equal(state.mode, 'guided');
      assert.equal(needsVersionReview(state), true);
    }
  }
});

test('a first install does not require an existing registration', async () => {
  const { installer, emit, calls } = createMockHarness({
    check_update: () => ({
      installed: false, installed_version: null, latest_version: '26.1201.5006.0',
      has_update: false, remote_confirmed: true, note: '',
    }),
  });
  await installer.start();
  await tick();
  assert.equal(homeAction(installer.getSnapshot()), 'install');
  await installer.begin('quick');
  emit('download-done', { total: 100 });
  await installer.verify();
  assert.deepEqual(calls.find(c => c.name === 'install_package')?.args, { forceShutdown: false, firstInstall: true });
});

test('leaving verification discards late results from a previous task', async () => {
  const { installer, emit, calls } = createMockHarness();
  await installer.start();
  await installer.begin('quick');
  emit('download-done', { total: 100 });
  const verify = installer.verify();
  installer.home();
  await verify;
  assert.equal(installer.getSnapshot().screen.step, 'welcome');
  assert.equal(installer.getSnapshot().verified, null);
  assert.ok(!calls.some(c => c.name === 'install_package'));
});

test('quick install advances once, including when the verified package was cached', async () => {
  const { installer, calls } = createMockHarness({
    start_download: () => ({ url: '', dest: 'D:\\Cache\\ChatGPT-x64.msix', resumed_from: 16, total: 16, complete: true }),
  });
  await installer.start();
  await installer.begin('quick');
  await tick();
  assert.equal(installer.getSnapshot().download.cached, true);
  await installer.verify();
  assert.equal(installer.getSnapshot().screen.step, 'complete');
  assert.deepEqual(calls.filter(c => ['check_env', 'start_download', 'verify_package', 'install_package'].includes(c.name))
    .map(c => c.name), ['check_env', 'start_download', 'verify_package', 'install_package']);
});

test('download-only automatically verifies, keeps the file, and cannot dispatch installation', async () => {
  const { installer, calls, emit } = createMockHarness();
  await installer.start();
  await installer.begin('download');
  await tick();
  emit('download-done', { total: 140 });
  await new Promise(r => setTimeout(r, 550));
  assert.deepEqual(calls.find(c => c.name === 'check_env')?.args, { downloadOnly: true });
  assert.equal(installer.getSnapshot().verified?.signature, 'Valid');
  await installer.install();
  assert.equal(installer.getSnapshot().screen.step, 'verify');
  assert.ok(!calls.some(c => ['install_package', 'discard_package', 'set_keep_msix'].includes(c.name)));
  installer.home();
  assert.equal(installer.getSnapshot().mode, 'guided');
});

test('cross-architecture downloads check, fetch and verify only the requested ARM64 package', async () => {
  const { installer, calls } = createMockHarness({
    start_download: () => ({ url: '', dest: 'ChatGPT-arm64.msix', resumed_from: 16, total: 16, complete: true }),
  });
  await installer.start();
  await installer.begin('download', 'arm64');
  await tick();
  await installer.verify();
  assert.deepEqual(calls.filter(c => ['check_env', 'start_download', 'verify_package', 'install_package'].includes(c.name)), [
    { name: 'check_env', args: { downloadOnly: true, arch: 'arm64' } },
    { name: 'start_download', args: { mode: 'download', arch: 'arm64' } },
    { name: 'verify_package', args: { mode: 'download', arch: 'arm64' } },
  ]);
});

test('check failure and returning home during a pending quick check cannot begin a download', async () => {
  for (const back of [false, true]) {
    const { installer, calls } = createMockHarness({
      check_env: async () => [{ id: 'disk', title: '', detail: '', status: back ? 'ok' : 'fail' }],
    });
    await installer.start();
    const running = installer.begin('quick');
    if (back) installer.back();
    await running;
    assert.equal(installer.getSnapshot().screen.step, back ? 'welcome' : 'environment');
    assert.ok(!calls.some(c => c.name === 'start_download'));
  }
});

test('changing cache directory after verification resets online steps only', async () => {
  for (const local of [false, true]) {
    const { installer, emit } = createMockHarness();
    await installer.start();
    if (local) await installer.pickLocalPackage();
    else {
      await installer.begin('guided');
      installer.enterDownload();
      await tick();
      emit('download-done', { total: 1234 });
      await installer.verify();
    }
    const verified = installer.getSnapshot().verified;
    assert.ok(verified);
    await installer.changeDirectory('D:\\New');
    const state = installer.getSnapshot();
    assert.equal(state.screen.step, local ? 'verify' : 'environment');
    assert.equal(state.verified, local ? verified : null);
    if (!local) {
      assert.ok(environmentPassed(state.screen));
      installer.enterDownload();
      await tick();
      assert.equal(installer.getSnapshot().download.status, 'running');
    }
  }
});

test('repair requires an explicit continuation, even in quick mode', async () => {
  const { installer, calls, emit } = createMockHarness({
    install_package: ({ allowRepair }) => {
      if (!allowRepair) throw { code: 'REPAIR_REQUIRED', message: 'Repair', hint: 'Restore service' };
      return { version: '26.1201.5006.0', provisioned_only: false, already_current: false };
    },
  });
  await installer.start();
  await installer.begin('quick');
  await tick();
  emit('download-done', { total: 100 });
  await installer.verify();
  const screen = installer.getSnapshot().screen;
  assert.equal(screen.step, 'install');
  if (screen.step === 'install') assert.equal(screen.elevation, 'repair');
  assert.equal(calls.filter(c => c.name === 'install_package').length, 1);
  await installer.elevate();
  assert.equal(installer.getSnapshot().screen.step, 'complete');
  assert.ok(!calls.some(c => c.name === 'restart_elevated_cmd'));
});

test('uninstall requires fresh consent even after an elevated restart', async () => {
  for (const resume of [null, 'uninstall', 'uninstall-data'] as const) {
    const { installer, calls } = createMockHarness({ take_resume_action: () => resume });
    await installer.start();
    await installer.uninstall(false);
    assert.equal(calls.filter(c => c.name === 'uninstall_package_cmd').length, 0);
    const { screen } = installer.getSnapshot();
    assert.ok(screen.step === 'welcome');
    assert.equal(!!screen.reviewUninstall, !!resume);
  }
});

test('uninstall failure never shows success and cleanup warnings remain visible', async () => {
  for (const failed of [true, false]) {
    const { installer } = createMockHarness({
      uninstall_package_cmd: () => {
        if (failed) throw { code: 'UNINSTALL_FAILED', message: 'Still registered', hint: '' };
        return ['Cleanup incomplete'];
      },
    });
    await installer.start();
    await installer.uninstall(true);
    const screen = installer.getSnapshot().screen;
    assert.equal(screen.step, failed ? 'error' : 'uninstalled');
    if (screen.step === 'uninstalled') assert.deepEqual(screen.warnings, ['Cleanup incomplete']);
  }
});

test('uninstall failure and cancelled UAC discard delete permission and report the correct stage', async () => {
  for (const elevation of [false, true]) {
    const { installer, calls } = createMockHarness({
      launch_app: () => { throw { code: 'LAUNCH_UNCONFIRMED', message: 'failed' }; },
      uninstall_package_cmd: () => {
        throw { code: elevation ? 'NEED_ELEVATION' : 'UNINSTALL_FAILED', message: 'failed' };
      },
      restart_elevated_cmd: () => { throw { code: 'UAC_CANCELLED', message: 'cancelled' }; },
    });
    await installer.start();
    await installer.launch();
    await installer.uninstall(true);
    if (elevation) {
      await installer.elevate();
      assert.deepEqual(calls.find(c => c.name === 'restart_elevated_cmd')?.args, { action: 'uninstall' });
    }
    const state = installer.getSnapshot();
    const { screen } = state;
    assert.ok(screen.step === 'error' && screen.source === 'uninstall');
    assert.equal(screen.recovery, 'reconfirm');
    assert.ok(!('retry' in screen) && !('removeData' in screen));
    assert.match(feedbackSummary(state), /步骤 · 卸载 ChatGPT/);
    assert.equal(screen.error.code, elevation ? 'UAC_CANCELLED' : 'UNINSTALL_FAILED');
    await installer.changeDirectory('D:\\Other');
    assert.equal(installer.getSnapshot().screen, screen);
    assert.equal(calls.filter(c => c.name === 'uninstall_package_cmd').length, 1);
  }
});

test('recovering a quick install rechecks and verifies without replaying deployment consent', async () => {
  const { installer, calls, emit } = createMockHarness({}, {
    pending: { mode: 'quick', phase: 'install', time: 12, directory: 'D:\\Cache', arch: 'x64' },
  });
  await installer.start();
  await installer.resumeTask();
  emit('download-done', { total: 123 });
  await installer.verify();
  assert.equal(installer.getSnapshot().mode, 'guided');
  assert.equal(installer.getSnapshot().verified?.signature, 'Valid');
  assert.ok(calls.some(c => c.name === 'check_env'));
  assert.ok(!calls.some(c => ['install_package', 'restart_elevated_cmd'].includes(c.name)));
});

test('skip startup comparisons leaves explicit fresh checks available', async () => {
  const { installer, calls } = createMockHarness({}, { skip_check: true });
  await installer.start();
  installer.home();
  await installer.setLanguage('en');
  assert.ok(!calls.some(c => ['check_update', 'check_self_update'].includes(c.name)));
  await installer.checkUpdate();
  assert.deepEqual(calls.find(c => c.name === 'check_update')?.args, { fresh: true });
});

test('low disk space offers an alternate drive and waits for approval and a recheck', async () => {
  let checks = 0;
  const suggestion = 'D:\\ChatGPT-Downloads';
  const { installer, calls } = createMockHarness({
    check_env: () => [{ id: 'disk', status: ++checks === 1 ? 'fail' : 'ok', detail: '', title: 'Space' }],
    tools_action: () => ({ directory: 'C:\\Cache', entries: [], limit: 0, pending: null, suggestion, history: [], last_check: null, last_install: null }),
  });
  await installer.start();
  await installer.begin('quick');
  const screen = installer.getSnapshot().screen;
  assert.ok(screen.step === 'environment' && screen.suggestion === suggestion);
  assert.ok(!calls.some(c => ['start_download', 'set_pkg_dir'].includes(c.name)));
  await installer.changeDirectory(suggestion);
  assert.equal(checks, 2);
  assert.ok(environmentPassed(installer.getSnapshot().screen));
});

test('home prioritizes unfinished work, then confirmed updates and opening the registered app', async () => {
  const { installer } = createMockHarness();
  await installer.start();
  await tick();
  const state = installer.getSnapshot();
  assert.equal(homeAction(state), 'update');
  assert.equal(homeAction({ ...state, pending: { arch: 'x64', mode: 'download', phase: 'verify', directory: 'D:\\Cache', time: 2 } }), 'resume');
  assert.equal(homeAction({ ...state, update: { status: 'checking' } }), 'open');
  assert.equal(homeAction({ ...state, app: null, update: { status: 'checking' } }), 'guided');
  assert.ok(state.update.status === 'checked');
  for (const remote_confirmed of [true, false]) {
    const result = { ...state.update.result, remote_confirmed, has_update: false };
    assert.equal(homeAction({ ...state, update: { status: 'checked', result } }), 'open');
  }
});

test('an install retry never replays force-close permission after a failure or cancelled UAC', async () => {
  for (const elevation of [true, false]) {
    const { installer, calls } = createMockHarness({
      install_package: ({ forceShutdown }) => {
        throw { code: !forceShutdown ? 'CHATGPT_RUNNING' : elevation ? 'NEED_ELEVATION' : 'INSTALL_FAILED', message: 'failed' };
      },
      restart_elevated_cmd: () => { throw { code: 'UAC_CANCELLED', message: 'cancelled' }; },
    });
    await installer.start();
    await installer.pickLocalPackage();
    await installer.install();
    installer.confirmCloseAndInstall();
    await tick();
    if (elevation) await installer.elevate();
    const screen = installer.getSnapshot().screen;
    assert.equal(screen.step, 'error');
    assert.ok(screen.step === 'error' && screen.source === 'install');
    await screen.retry();
    const retry = installer.getSnapshot().screen;
    assert.ok(retry.step === 'install' && retry.confirmClose);
    assert.deepEqual(calls.filter(c => c.name === 'install_package').map(c => c.args), [
      { forceShutdown: false }, { forceShutdown: true }, { forceShutdown: false },
    ]);
  }
});

test('only rejected downloads offer explicit cache removal, IO errors recheck the current file', async () => {
  for (const local of [false, true]) {
    for (const code of ['BAD_SIGNATURE', 'IO_ERROR', 'VERIFY_COMPONENT_ERROR']) {
      const { installer, calls, emit } = createMockHarness({
        verify_package: () => { throw { code, message: 'failed', hint: '' }; },
      });
      await installer.start();
      if (local) await installer.pickLocalPackage();
      else {
        await installer.begin('quick');
        await tick();
        emit('download-done', { total: 42 });
        await installer.verify();
      }
      const screen = installer.getSnapshot().screen;
      assert.ok(screen.step === 'error' && screen.source === 'verify');
      assert.equal(screen.recovery, code === 'BAD_SIGNATURE' ? local ? 'repick' : 'redownload' : 'reverify');
      assert.equal(calls.some(c => c.name === 'discard_package'), false);
      await screen.retry();
      assert.equal(calls.some(c => c.name === 'discard_package'), !local && code === 'BAD_SIGNATURE');
      assert.equal(calls.some(c => c.name === 'install_package'), false);
      assert.equal(installer.getSnapshot().mode, 'guided');
    }
  }
});

test('a quick update carries its verified target across elevation and clears it for a new task', async () => {
  const expectedUpdate = '26.1201.5006.0';
  const first = createMockHarness({
    install_package: () => { throw { code: 'NEED_ELEVATION', message: 'Admin required' }; },
  });
  await first.installer.start();
  await first.installer.begin('quick');
  first.emit('download-done', { total: 100 });
  await first.installer.verify();
  await first.installer.elevate();
  assert.deepEqual(first.calls.find(c => c.name === 'restart_elevated_cmd')?.args, { action: 'install', expectedUpdate });

  const resumed = createMockHarness({ take_resume_action: () => 'install' }, { resume_update: expectedUpdate });
  await resumed.installer.start();
  await tick();
  resumed.installer.home();
  await resumed.installer.pickLocalPackage();
  await resumed.installer.install();
  assert.deepEqual(resumed.calls.filter(c => c.name === 'install_package').map(c => c.args), [
    { forceShutdown: false, expectedUpdate }, { forceShutdown: false },
  ]);
});

test('elevated install uses the actual verified result, even without a previous UI verification', async () => {
  const { installer, calls } = createMockHarness({
    take_resume_action: () => 'install',
    install_package: () => ({ version: '42.1.0.0', provisioned_only: true, already_current: false }),
  }, { cross_account_admin: true });
  await installer.start();
  await tick();
  const prompt = installer.getSnapshot().screen;
  assert.ok(prompt.step === 'install' && prompt.elevation === 'machine');
  assert.ok(!calls.some(c => c.name === 'install_package'));
  await installer.elevate();
  assert.deepEqual(calls.find(c => c.name === 'install_package')?.args, { forceShutdown: false, machineConfirmed: true });
  const screen = installer.getSnapshot().screen;
  assert.ok(screen.step === 'complete' && screen.provisionedOnly && screen.version === '42.1.0.0');
  await installer.launch();
  assert.ok(!calls.some(c => c.name === 'launch_app'));
});

test('launch timeout or installation warnings keep the helper open, concurrent requests are ignored', async () => {
  for (const variant of ['success', 'warning', 'timeout']) {
    const { installer, calls, emit } = createMockHarness({
      launch_app: async () => {
        await tick();
        if (variant === 'timeout') throw { code: 'LAUNCH_UNCONFIRMED', message: 'Not confirmed' };
      },
      install_package: () => {
        if (variant === 'warning') emit('install-warning', 'Provisioning skipped');
        return { version: '1.2.3.4', provisioned_only: false, already_current: false };
      },
    });
    await installer.start();
    await installer.pickLocalPackage();
    await installer.install();
    await Promise.all([installer.launch(), installer.launch()]);
    assert.equal(calls.filter(c => c.name === 'launch_app').length, 1);
    assert.equal(calls.some(c => c.name === 'exit_app'), variant === 'success');
    assert.equal(installer.getSnapshot().launchStatus, variant === 'timeout' ? 'failed' : 'confirmed');
  }
});

test('retry only clears when native writes resume, even with intermediate progress events', async () => {
  const { installer, emit, calls } = createMockHarness();
  await installer.start();
  await installer.begin('download');
  await tick();
  const progress = { downloaded: 60, total: 100, percent: 60 };
  emit('download-progress', progress);
  const retry = { phase: 'retrying', retry: 2, max_retries: 8, delay_ms: 3000, saved: 40 } as const;
  emit('download-status', retry);
  const atRetry = installer.getSnapshot().download;
  assert.equal(atRetry.speed, 0);
  assert.equal(atRetry.downloaded, 40);
  assert.equal(atRetry.percent, 40);
  assert.equal(atRetry.network?.retry, 2);
  emit('download-progress', { ...progress, downloaded: 40, percent: 40 });
  assert.equal(installer.getSnapshot().download.network?.phase, 'retrying');
  emit('download-status', { ...retry, phase: 'transferring', delay_ms: 0, saved: 41 });
  assert.equal(installer.getSnapshot().download.network, undefined);
  emit('download-status', { ...retry, phase: 'fallback', delay_ms: 0, saved: 30 });
  assert.equal(installer.getSnapshot().download.downloaded, 30);
  await installer.pauseDownload();
  emit('download-status', retry);
  assert.equal(installer.getSnapshot().download.status, 'paused');
  assert.equal(installer.getSnapshot().download.network, undefined);
  await installer.startDownload();
  emit('download-status', { ...retry, phase: 'restarting', saved: 0 });
  const reset = installer.getSnapshot().download;
  assert.equal(reset.total, 0);
  assert.equal(reset.percent, 0);
  assert.equal(reset.transferNote, 'restarting');
  emit('download-done', { total: 400 });
  emit('download-status', retry);
  assert.equal(installer.getSnapshot().download.network, undefined);
  assert.equal(installer.getSnapshot().download.status, 'complete');
  assert.ok(!calls.some(c => c.name === 'discard_package' || c.name === 'install_package'));
});

test('feedback summary omits raw errors, local paths and check details, and logs require explicit scope', async () => {
  const sensitive = 'C:\\Users\\user-name\\secret.msix';
  const { installer, calls } = createMockHarness({
    verify_package: () => { throw { code: 'BAD_ARCH', message: sensitive, hint: 'private-url' }; },
    get_last_log: ({ currentOnly }) => currentOnly ? 'current' : 'history',
  }, { os: 'Windows 11 24H2 (Build 26100)' });
  await installer.start();
  await installer.selectAndVerifyLocalPackage(sensitive);
  const text = feedbackSummary(installer.getSnapshot(), {
    checks: [{ id: 'net', title: 'private-label', status: 'warn', detail: 'private-url' }],
    ok: true, os: 'Windows 11 24H2 (Build 26100)', installer: '1.7.3', architecture: 'x64',
    suggestion: sensitive,
  });
  assert.match(text, /Windows 11 24H2 \(Build 26100\)/);
  assert.match(text, /BAD_ARCH/);
  assert.match(text, /net = warn/);
  assert.doesNotMatch(text, /user-name|secret|private|Users/);
  assert.ok(!calls.some(c => c.name === 'get_last_log'));
  assert.equal(await installer.readLog(), 'current');
  assert.equal(await installer.readLog(false), 'history');
});

test('portable rollback is explained without prompting for the same upgrade again', async () => {
  const { installer, calls } = createMockHarness({
    check_self_update: () => ({ enabled: true, current_version: '1.7.3', latest_version: '1.8.0', has_update: true }),
  }, { update_rolled_back: true });
  await installer.start();
  await tick();
  const state = installer.getSnapshot();
  assert.equal(state.screen.step, 'welcome');
  assert.equal(state.notice?.text, t('zh').notices.updateRestored);
  assert.ok(state.selfUpdateDismissed);
  assert.ok(!calls.some(c => ['update_installer', 'install_package'].includes(c.name)));
});

test('a changed target retires stale work and actively rechecks before any new deployment', async () => {
  for (const code of ['PACKAGE_VERSION_CHANGED', 'REGISTRATION_CHANGED']) {
    const { installer, calls } = createMockHarness({
      take_resume_action: () => 'install-force',
      install_package: () => { throw { code, message: 'changed' }; },
      check_update: ({ fresh }) => ({
        installed: true, installed_version: '1.0.0.0', latest_version: fresh ? '3.0.0.0' : '2.0.0.0',
        has_update: true, remote_confirmed: true, note: '',
      }),
    }, { resume_update: '2.0.0.0', skip_check: true,
      pending: { arch: 'x64', mode: 'guided', phase: 'install', directory: 'D:\\Cache', time: 1 } });
    await installer.start();
    await tick();
    const failure = installer.getSnapshot().screen;
    assert.ok(failure.step === 'error' && failure.source === 'install' && failure.recovery === 'recheck');
    await failure.retry();
    await tick();
    assert.equal(installer.getSnapshot().screen.step, 'welcome');
    assert.equal(homeAction(installer.getSnapshot()), 'update');
    assert.deepEqual(calls.filter(c => c.name === 'check_update').map(c => c.args), [{ fresh: true }]);
    assert.equal(calls.filter(c => c.name === 'install_package').length, 1);
    assert.ok(!calls.some(c => ['discard_package', 'start_download', 'tools_action'].includes(c.name)));
    await installer.pickLocalPackage();
    await installer.install();
    assert.deepEqual(calls.filter(c => c.name === 'install_package').at(-1)?.args, { forceShutdown: false });
  }
});

test('a different admin cannot silently resume, upgrade or provision a local file after cancellation', async () => {
  const { installer, calls } = createMockHarness({
    take_resume_action: () => 'install',
  }, { cross_account_admin: true, resume_update: '2.0.0.0',
    pending: { arch: 'x64', mode: 'quick', phase: 'install', directory: 'D:\\Cache', time: 1 } });
  await installer.start();
  await tick();
  installer.cancelElevation();
  await tick();
  const state = installer.getSnapshot();
  assert.equal(homeAction(state), 'guided');
  assert.equal(homeAction({ ...state, pending: null }), 'guided');
  await installer.begin('quick');
  assert.equal(installer.getSnapshot().screen.step, 'environment');
  installer.home();
  await installer.pickLocalPackage();
  await installer.install();
  installer.cancelElevation();
  assert.equal(installer.getSnapshot().screen.step, 'verify');
  assert.ok(!calls.some(c => c.name === 'install_package'));
  await installer.install();
  await installer.elevate();
  assert.deepEqual(calls.find(c => c.name === 'install_package')?.args, { forceShutdown: false, machineConfirmed: true });
});

test('elevation preserves first install intent and manual reinstall remains separate', async () => {
  const { installer, calls } = createMockHarness({
    take_resume_action: () => 'install',
    install_package: () => { throw { code: 'NEED_ELEVATION', message: 'Admin required' }; },
  }, { resume_first_install: true });
  await installer.start();
  await tick();
  await installer.elevate();
  assert.deepEqual(calls.find(c => c.name === 'install_package')?.args, { forceShutdown: false, firstInstall: true });
  assert.deepEqual(calls.find(c => c.name === 'restart_elevated_cmd')?.args, { action: 'install', firstInstall: true });
});

test('local picker and drop cannot overwrite each other while IPC is pending', async () => {
  let select!: (path: string) => void;
  const { installer, calls, drop } = createMockHarness({
    set_local_msix: () => new Promise<string>(resolve => { select = resolve; }),
  });
  await installer.start();
  const active = installer.selectAndVerifyLocalPackage('A.msix');
  await installer.selectAndVerifyLocalPackage('B.msix');
  drop({ type: 'drop', paths: ['C.msix'] });
  await installer.pickLocalPackage();
  await installer.begin('quick');
  assert.deepEqual(calls.filter(c => /^(set_local_msix|pick_local_msix|start_download)$/.test(c.name)),
    [{ name: 'set_local_msix', args: { path: 'A.msix' } }]);
  select('A.msix');
  await active;
  assert.equal(installer.getSnapshot().localPackage, 'A.msix');
  assert.equal(calls.filter(c => c.name === 'verify_package').length, 1);
  await installer.pickLocalPackage();
  assert.match(installer.getSnapshot().localPackage!, /ChatGPT-x64/);
});

test('abandoned picker and late local verification cannot revive a retired task', async () => {
  for (const phase of ['pick', 'pass', 'fail']) {
    let settle!: () => void;
    const { installer, calls } = createMockHarness(phase === 'pick' ? {
      pick_local_msix: () => new Promise<string>(resolve => { settle = () => resolve('A.msix'); }),
    } : {
      verify_package: () => new Promise((resolve, reject) => {
        settle = () => phase === 'fail' ? reject({ code: 'BAD_SIGNATURE' }) :
          resolve({ version: '1.2.3.4', identity: 'OpenAI.Codex', publisher: 'test', issuer: 'test', signature: 'Valid', size: 42 });
      }),
    });
    await installer.start();
    const attempt = installer.pickLocalPackage();
    await tick();
    installer.home();
    settle();
    await attempt;
    assert.equal(installer.getSnapshot().screen.step, 'welcome');
    assert.equal(installer.getSnapshot().verified, null);
    assert.equal(installer.getSnapshot().localPackage, null);
    assert.ok(calls.some(c => c.name === 'clear_local_msix'));
    assert.equal(calls.filter(c => c.name === 'verify_package').length, phase === 'pick' ? 0 : 1);
  }
});

test('same-account elevation waits for scope and forgets consent on cancel', async () => {
  const { installer, calls } = createMockHarness({
    take_resume_action: () => 'install',
  }, { admin: true });
  await installer.start();
  await tick();
  const prompt = installer.getSnapshot().screen;
  assert.ok(prompt.step === 'install' && prompt.elevation === 'scope');
  await installer.elevate();
  installer.cancelElevation();
  await installer.chooseScope('machine');
  assert.equal(installer.getSnapshot().screen.step, 'welcome');
  assert.ok(!calls.some(c => c.name === 'install_package'));
  await installer.pickLocalPackage();
  await installer.install();
  await installer.chooseScope('user');
  assert.deepEqual(calls.filter(c => c.name === 'install_package').map(c => c.args), [{ forceShutdown: false }]);
});

test('scope survives repair and process-close prompts and the result reflects native confirmation', async () => {
  for (const scope of ['user', 'machine'] as const) {
    let attempt = 0;
    const { installer, calls } = createMockHarness({
      install_package: () => {
        if (++attempt === 1) throw { code: 'REPAIR_REQUIRED', message: 'Confirm repair', hint: 'repair' };
        if (attempt === 2) throw { code: 'CHATGPT_RUNNING', message: 'Save your work', hint: '' };
        return { version: '2.0.0.0', already_current: true, provisioned_only: scope === 'machine' };
      },
    }, { admin: true });
    await installer.start();
    await installer.pickLocalPackage();
    await installer.install();
    await installer.chooseScope(scope);
    await installer.elevate();
    installer.confirmCloseAndInstall();
    await tick();
    const flag = scope === 'machine' ? { machineConfirmed: true } : {};
    assert.deepEqual(calls.filter(c => c.name === 'install_package').map(c => c.args), [
      { forceShutdown: false, ...flag },
      { forceShutdown: false, allowRepair: true, ...flag },
      { forceShutdown: true, allowRepair: true, ...flag },
    ]);
    const result = installer.getSnapshot().screen;
    assert.ok(result.step === 'complete' && result.alreadyCurrent && result.provisionedOnly === (scope === 'machine'));
    await installer.launch();
    assert.equal(calls.some(c => c.name === 'launch_app'), scope === 'user');
  }
});

test('only standard-privilege portable, setup or signed builds can request the checked in-place update', async () => {
  for (const kind of ['setup', 'portable', 'signed', 'scheduled', 'unknown'] as const) {
    for (const admin of [false, true]) {
      const { installer, calls } = createMockHarness({
        check_self_update: () => ({ enabled: true, current_version: '1.8.1', latest_version: '1.8.2',
          has_update: true, build_kind: kind }),
        update_installer: () => {},
      }, { admin });
      await installer.start();
      await tick();
      await installer.updateInstaller('1.8.3');
      await installer.updateInstaller('1.8.2');
      await installer.toggleSelfUpdateCheck(false);
      await installer.updateInstaller('1.8.2');
      const allowed = !admin && (kind === 'signed' || kind === 'portable' || kind === 'setup');
      assert.deepEqual(calls.filter(c => c.name === 'update_installer').map(c => c.args),
        allowed ? [{ version: '1.8.2' }] : []);
    }
  }
});

test('switching to machine scope after elevation asks for new close consent', async () => {
  for (const cross of [false, true]) {
    const { installer, calls } = createMockHarness({
      take_resume_action: () => 'install-force',
      install_package: ({ forceShutdown }) => {
        if (!forceShutdown) throw { code: 'CHATGPT_RUNNING', message: 'Running' };
        return { version: '2.0.0.0', provisioned_only: true, already_current: false };
      },
    }, { admin: true, cross_account_admin: cross, resume_update: '2.0.0.0' });
    await installer.start();
    if (cross) await installer.elevate();
    else await installer.chooseScope('machine');
    const prompt = installer.getSnapshot().screen;
    assert.ok(prompt.step === 'install' && prompt.confirmClose && prompt.scope === 'machine');
    installer.confirmCloseAndInstall();
    await tick();
    assert.deepEqual(calls.filter(c => c.name === 'install_package').map(c => c.args),
      [false, true].map(forceShutdown => ({ forceShutdown, machineConfirmed: true, expectedUpdate: '2.0.0.0' })));
  }
});

test('manual helper checks recover offline without enabling startup checks', async () => {
  let attempt = 0;
  const { installer, calls } = createMockHarness({
    check_self_update: ({ manual }) => {
      assert.equal(manual, true);
      if (++attempt === 1) throw new Error('timeout');
      return { enabled: false, current_version: '1.8.1', latest_version: attempt === 2 ? null : '1.8.2',
        has_update: attempt === 3, build_kind: 'scheduled', task_source: 'portable', signature_status: 'valid' };
    },
  }, { check_self_update: false });
  await installer.start();
  await installer.checkSelfUpdate();
  assert.equal(attempt, 0);
  for (const status of ['failed', 'failed', 'checked']) {
    const checking = installer.checkSelfUpdate(true);
    assert.equal(installer.getSnapshot().selfUpdate?.status, 'checking');
    await Promise.all([checking, installer.checkSelfUpdate(true)]);
    assert.equal(installer.getSnapshot().selfUpdate?.status, status);
    assert.ok(installer.getSnapshot().selfUpdate?.checkedAt);
  }
  assert.equal(installer.getSnapshot().selfUpdate?.enabled, false);
  await installer.updateInstaller('1.8.2');
  assert.ok(!calls.some(c => c.name === 'update_installer' || c.name === 'set_self_update_check'));
});

test('disabling alerts discards a late helper check', async () => {
  let finish!: () => void;
  const { installer } = createMockHarness({ check_self_update: () => new Promise(resolve => {
    finish = () => resolve({ enabled: true, current_version: '1.8.1', latest_version: '1.8.2', has_update: true });
  }) });
  await installer.start();
  await installer.toggleSelfUpdateCheck(false);
  finish();
  await tick();
  assert.equal(installer.getSnapshot().selfUpdate?.enabled, false);
  assert.equal(installer.getSnapshot().selfUpdate?.has_update, false);
});

test('feedback includes scope, account and signature but excludes untrusted history text', async () => {
  const { installer } = createMockHarness();
  await installer.start();
  const report = { ok: true, checks: [], suggestion: null, os: 'Windows 11', installer: '1.8.1',
    architecture: 'x64', installer_kind: 'scheduled', task_source: 'portable', signature_status: 'valid',
    account: 'cross_admin', provisioning: 'provisioned', provisioned_version: '2.0.0.0', installed_version: null,
    history: { last_scope: 'machine', last_failure: { stage: 'verify', code: 'BAD_SIGNATURE' } } } as const;
  const summary = feedbackSummary(installer.getSnapshot(), { ...report, checks: [] });
  for (const value of ['签名有效', '跨账户提权', '整机预置', '2.0.0.0', 'BAD_SIGNATURE']) assert.ok(summary.includes(value));
  assert.doesNotMatch(summary, /1\.2025\.301/);
  const bad = feedbackSummary(installer.getSnapshot(), { ...report, checks: [],
    history: { last_scope: null, last_failure: { stage: 'verify', code: 'private/path' } } });
  assert.doesNotMatch(bad, /private/);
});

test('dual-source Store download tracks active source and HASH_MISMATCH triggers redownload recovery', async () => {
  let verifyAttempts = 0;
  const { installer, emit, calls } = createMockHarness({
    check_update: () => ({
      installed: true,
      installed_version: '26.1215.2850.0',
      latest_version: '26.1215.5372.0',
      source: 'store',
      source_label: 'Microsoft Store',
      degraded_source: 'OpenAI CDN',
      degraded_reason: '连接超时',
      has_update: true,
      remote_confirmed: true,
      note: '发现新版本 v26.1215.5372.0（Microsoft Store，本机 v26.1215.2850.0）（仅核对 Microsoft Store；OpenAI CDN 连接超时）',
    }),
    start_download: () => ({
      url: 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix',
      dest: 'C:\\Pkg\\ChatGPT-x64.msix',
      source: 'store',
      source_label: 'Microsoft Store',
      resumed_from: 0,
      total: 855_617_695,
      complete: false,
    }),
    verify_package: () => {
      verifyAttempts += 1;
      if (verifyAttempts === 1) {
        throw { code: 'HASH_MISMATCH', message: '安装包 SHA-256 校验未通过', hint: '请重新下载' };
      }
      return {
        signature: 'Valid',
        publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
        issuer: 'Microsoft Marketplace CA G 024',
        identity: 'OpenAI.Codex',
        version: '26.1215.5372.0',
        size: 855_617_695,
      };
    },
  });
  await installer.start();
  const checked = installer.getSnapshot().update;
  assert.equal(checked.status, 'checked');
  if (checked.status === 'checked') {
    assert.equal(checked.result.source, 'store');
    assert.equal(checked.result.degraded_source, 'OpenAI CDN');
  }

  await installer.checkEnvironment();
  installer.enterDownload();
  await new Promise((r) => setTimeout(r, 15));
  assert.equal(installer.getSnapshot().download.source, 'store');
  emit('download-progress', { downloaded: 400_000_000, total: 855_617_695, percent: 46.7, source: 'store' });
  assert.equal(installer.getSnapshot().download.source, 'store');
  emit('download-done', { total: 855_617_695 });
  await installer.verify();

  const errScreen = installer.getSnapshot().screen;
  assert.equal(errScreen.step, 'error');
  if (errScreen.step === 'error' && errScreen.source !== 'uninstall') {
    assert.equal(errScreen.error.code, 'HASH_MISMATCH');
    assert.equal(errScreen.recovery, 'redownload');
    await errScreen.retry();
  }
  assert.ok(calls.some((c) => c.name === 'discard_package'));
});

test('in-app self-update download tracks progress, guards permissions and reveals verified file', async () => {
  let failOnce = true;
  let resumeDownload!: () => void;
  const { installer, emit, calls } = createMockHarness({
    check_self_update: () => ({
      enabled: true,
      current_version: '1.9.0',
      latest_version: '1.9.1',
      has_update: true,
      build_kind: 'scheduled',
      task_source: 'portable',
      signature_status: 'unsigned',
    }),
    download_self_update: async ({ version, kind }) => {
      if (failOnce) {
        failOnce = false;
        throw { code: 'HASH_MISMATCH', message: 'SHA-256 mismatch', hint: 'Retry' };
      }
      await new Promise<void>((resolve) => { resumeDownload = resolve; });
      return {
        version,
        kind,
        filename: `chatgpt-installer_v${version}.exe`,
        path: `C:\\Users\\demo\\Downloads\\chatgpt-installer_v${version}.exe`,
        sha256: 'b'.repeat(64),
        size: 7_055_872,
      };
    },
  });
  await installer.start();
  await tick();

  // Wrong version or wrong kind must be rejected before invoking IPC
  assert.equal(await installer.downloadSelfUpdate('1.9.2', 'portable'), null);
  assert.equal(await installer.downloadSelfUpdate('1.9.1', 'setup'), null);
  await installer.revealSelfUpdate();
  assert.ok(!calls.some((c) => c.name === 'download_self_update' || c.name === 'reveal_self_update'));

  // Failure clears selfDownload state so retry is allowed
  await assert.rejects(() => installer.downloadSelfUpdate('1.9.1', 'portable'));
  assert.equal(installer.getSnapshot().selfDownload, null);

  // Second attempt streams progress and completes into verified ready state
  const pending = installer.downloadSelfUpdate('1.9.1', 'portable');
  await tick();
  emit('self-update-progress', { downloaded: 3_527_936, total: 7_055_872, percent: 50 });
  const active = installer.getSnapshot().selfDownload;
  assert.ok(active?.status === 'downloading' && active.progress.percent === 50);
  // Concurrent duplicate call is ignored while downloading
  assert.equal(await installer.downloadSelfUpdate('1.9.1', 'portable'), null);
  resumeDownload();
  const downloaded = await pending;
  assert.equal(downloaded?.filename, 'chatgpt-installer_v1.9.1.exe');
  assert.equal(installer.getSnapshot().selfDownload?.status, 'ready');

  await installer.revealSelfUpdate();
  assert.equal(calls.filter((c) => c.name === 'reveal_self_update').length, 1);

  // Admin session never invokes manual download_self_update
  const adminHarness = createMockHarness({
    check_self_update: () => ({
      enabled: true,
      current_version: '1.9.0',
      latest_version: '1.9.1',
      has_update: true,
      build_kind: 'portable',
    }),
  }, { admin: true });
  await adminHarness.installer.start();
  await tick();
  assert.equal(await adminHarness.installer.downloadSelfUpdate('1.9.1', 'portable'), null);
  assert.ok(!adminHarness.calls.some((c) => c.name === 'download_self_update'));
});

test('update_aborted shows non-destructive cancellation notice and download-source carries newer_available', async () => {
  const { installer, emit } = createMockHarness({
    start_download: () => new Promise(() => {}),
  }, { update_aborted: true, effective_lang: 'zh' });
  await installer.start();
  await tick();
  assert.match(installer.getSnapshot().notice?.text ?? '', /当前版本未做任何改动/);

  await installer.checkEnvironment();
  installer.enterDownload();
  await tick();
  emit('download-source', {
    source: 'openai',
    version: '26.1218.14179.0',
    cached: false,
    newer_available: '26.1225.9999.0',
  });
  assert.equal(installer.getSnapshot().download.newer_available, '26.1225.9999.0');
  emit('download-source', {
    source: 'openai',
    version: '26.1225.9999.0',
    cached: false,
  });
  assert.equal(installer.getSnapshot().download.newer_available, undefined);
});
