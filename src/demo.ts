import type { Architecture, AutoMode, CommandHandlers, Overview, EnvironmentCheck, FileDropPayload, InstallerBackend, InstallerEvents } from './backend';
import { detectBrowserLocale } from './i18n';
import type { LanguagePref, Locale } from './i18n';

const PACKAGE_SIZE = 773_849_088;
const LATEST_VERSION = '26.1209.2770.0';
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export function createDemoBackend(): InstallerBackend {
  const events = new EventTarget();
  const emit = <K extends keyof InstallerEvents>(name: K, detail: InstallerEvents[K]) => {
    events.dispatchEvent(new CustomEvent(name, { detail }));
  };
  const params = new URLSearchParams(window.location.search);
  const urlLang = params.get('lang');
  let languagePref: LanguagePref = urlLang === 'en' || urlLang === 'zh' ? urlLang : 'auto';
  const resolveLocale = (pref: LanguagePref): Locale =>
    pref === 'en' ? 'en' : pref === 'zh' ? 'zh' : detectBrowserLocale();
  let effectiveLang: Locale = resolveLocale(languagePref);

  let downloaded = 0;
  let downloadTimer: ReturnType<typeof setTimeout>;
  let directory = 'C:\\Users\\demo\\AppData\\Local\\com.github.chatgpt-installer';
  let keepMsix = false;
  let localMsix: string | null = null;
  const scenario = params.get('scenario');
  let installedVersion: string | null = scenario === 'first' ? null
    : scenario === 'current' || scenario === 'offline' ? LATEST_VERSION : '1.2025.301.0';
  let verifyFailure = scenario === 'component' || scenario === 'corrupt';
  let diagnosisError = scenario === 'diagnosis-error';
  let uninstallNeedsAdmin = scenario === 'uninstall-uac';
  let autoMode: AutoMode = 'off';
  let selfUpdateEnabled = true;
  let updateOffline = scenario === 'helper-offline';
  let simulateRecovery = ['retry', 'fallback', 'restart', 'stall'].includes(scenario ?? '');
  let demoRunningOnce = params.get('running') === '1';

  let days = 1;
  let limit = 0;
  let target: Architecture = 'x64';
  const saved: Record<Architecture, number> = { x64: 0, arm64: 0 };
  let pending: Overview['pending'] = params.has('pending') ? {
    arch: 'x64', mode: 'download', phase: 'download', time: Date.now() / 1000, directory,
  } : null;
  function overview(): Overview {
    return { directory, pending, suggestion: 'D:\\ChatGPT-Downloads', limit, history: [], last_check: null, last_install: null,
      entries: (['x64', 'arm64'] as const).map(arch => ({
        arch, file: 'ChatGPT-' + arch + '.msix', stale: false, version: saved[arch] === PACKAGE_SIZE ? LATEST_VERSION : null,
        bytes: saved[arch] === PACKAGE_SIZE ? PACKAGE_SIZE : 0,
        partial: saved[arch] < PACKAGE_SIZE ? saved[arch] : 0, saved: saved[arch],
      })) };
  }
  async function diagnose() {
    const checks = await handlers.check_env({ downloadOnly: false });
    const tr = (zh: string, en: string) => effectiveLang === 'zh' ? zh : en;
    if (diagnosisError) {
      diagnosisError = false;
      throw {
        code: 'DIAGNOSIS_FAILED',
        message: tr('无法读取系统信息', 'Could not read system information'),
        hint: tr('请稍后重新检测。', 'Try running diagnostics again in a moment.'),
      };
    }
    const blocked = scenario === 'diagnosis-fail';
    const lowSpace = blocked && !directory.toLowerCase().startsWith('d:');
    for (const check of checks) {
      if (check.id === 'admin' && scenario === 'diagnosis-ok') {
        check.status = 'ok';
        check.detail = tr('当前已具备管理员权限', 'Running with administrator privileges');
      }
      if (check.id === 'disk' && blocked) {
        check.status = lowSpace ? 'fail' : 'ok';
        check.detail = lowSpace
          ? tr('C: 盘可用 3.2 GB（需要 ≥ 4 GB）', 'Drive C: 3.2 GB free (requires ≥ 4 GB)')
          : tr('下载盘 D: 可用 128.4 GB，系统盘 C: 可用 3.2 GB', 'Download drive D: 128.4 GB free. System drive C: 3.2 GB free.');
      }
      if (check.id === 'net' && blocked) {
        check.status = 'fail';
        check.detail = tr(
          '无法连接双官方源（OpenAI CDN 与 Microsoft Store 均不可达）。请检查网络和代理设置后重新检测。',
          'Could not reach either official source (OpenAI CDN or Microsoft Store). Check your network and proxy settings, then run diagnostics again.',
        );
      }
    }
    checks.push(
      { id: 'dns', title: 'DNS', detail: 'persistent.oaistatic.com · displaycatalog.mp.microsoft.com · 4 ms', status: 'ok' },
      { id: 'proxy', title: tr('系统与环境代理', 'System and environment proxy'),
        detail: blocked
          ? tr('检测到代理配置，请确认代理可用并允许访问 OpenAI CDN 或 Microsoft Store。', 'Check the configured proxy and its access to OpenAI CDN or Microsoft Store.')
          : tr('未发现显式代理配置。', 'No explicit proxy configuration detected.'),
        status: blocked ? 'warn' : 'ok' },
      { id: 'components', title: 'PowerShell / Authenticode',
        detail: tr('签名与应用部署组件可用', 'Signature and deployment commands available'), status: 'ok' },
      { id: 'installed', title: tr('当前用户注册版本', 'Current user registration'),
        detail: installedVersion ?? tr('未检测到已注册版本', 'No registration detected'), status: 'ok' },
    );
    return {
      installer_kind: 'portable' as const, signature_status: 'unsigned' as const,
      account: scenario === 'diagnosis-ok' ? 'admin' as const : 'user' as const,
      provisioning: scenario === 'diagnosis-ok' ? 'absent' as const : 'not_checked' as const,
      installed_version: installedVersion, history: { last_scope: null, last_failure: null },
      ok: !checks.some(check => check.status === 'fail'), checks,
      suggestion: lowSpace ? overview().suggestion : null,
      os: 'Windows 11 24H2 (Build 26100)', architecture: 'x64', installer: import.meta.env.PACKAGE_VERSION,
    };
  }
  const handlers: CommandHandlers = {
    update_installer: () => { throw new Error(effectiveLang === 'zh' ? '演示模式无法升级' : 'Updates disabled in demo mode'); },
    download_self_update: async ({ version, kind }) => {
      const size = kind === 'setup' ? 2_465_638 : 7_055_872;
      const filename = kind === 'setup'
        ? `chatgpt-installer_${version}_x64-setup.exe`
        : `chatgpt-installer_v${version}.exe`;
      for (const pct of [0.35, 0.75, 1]) {
        await wait(70);
        emit('self-update-progress', { downloaded: Math.round(size * pct), total: size, percent: pct * 100 });
      }
      return {
        version,
        kind,
        filename,
        path: `C:\\Users\\demo\\Downloads\\${filename}`,
        sha256: '94e5f7d6494aa54e59e8bf69ab6b18f5456e251d6880fa1fe6529c0723f0dc96',
        size,
      };
    },
    reveal_self_update: () => {},
    tools_action: async ({ action, arch = 'x64', value }) => {
      if (action === 'diagnose') return diagnose();
      if (action === 'limit') limit = value ?? 0;
      if (action === 'dismiss') pending = null;
      if (action === 'clean-file' || action === 'clean-part') saved[arch] = 0;
      if (action === 'verify') return handlers.verify_package({ arch });
      if (action === 'export') return { path: directory + '\\ChatGPT-offline-' + arch, verified: await handlers.verify_package({ arch }) };
      return overview();
    },
    app_info: () => ({
      version: import.meta.env.PACKAGE_VERSION,
      os: 'Windows 11 24H2 (Build 26100)',
      arch: 'x86_64',
      admin: scenario === 'cross-account' || scenario === 'admin',
      cross_account_admin: scenario === 'cross-account',
      auto_update_running: false,
      check_self_update: selfUpdateEnabled,
      keep_msix: keepMsix,
      language: languagePref,
      effective_lang: effectiveLang,
      local_msix: localMsix, pending, registered_version: installedVersion,
    }),
    show_window: ({ styled }) => { document.documentElement.dataset.uiReady = String(styled); },
    set_language: ({ language }) => {
      languagePref = language;
      effectiveLang = resolveLocale(language);
      return effectiveLang;
    },
    take_resume_action: () => scenario === 'cross-account' ? 'install' : null,
    check_update: async () => {
      await wait(scenario === 'slow' ? 5000 : 240);
      const en = effectiveLang === 'en';
      return {
        installed: installedVersion !== null,
        installed_version: installedVersion,
        latest_version: scenario === 'offline' ? null : LATEST_VERSION,
        source: scenario === 'offline' ? null : 'store',
        source_label: scenario === 'offline' ? null : 'Microsoft Store',
        has_update: installedVersion !== null && installedVersion !== LATEST_VERSION,
        remote_confirmed: scenario !== 'offline',
        note: scenario === 'offline' ? (en ? 'Offline. Installed v' : '无法连接更新源。本机 v') + installedVersion
          : !installedVersion
          ? (en ? `Latest official release v${LATEST_VERSION} (Microsoft Store) · Install online or drop a local .msix` : `官方最新可用版本 v${LATEST_VERSION}（Microsoft Store） · 支持在线直装或拖入本地 .msix`)
          : installedVersion === LATEST_VERSION
            ? (en ? `Installed v${installedVersion} is up to date` : `本机 v${installedVersion} 已是最新`)
            : (en ? `Update available: v${LATEST_VERSION} via Microsoft Store (installed v${installedVersion})` : `发现新版本 v${LATEST_VERSION}（Microsoft Store，本机 v${installedVersion}）`),
      };
    },
    check_env: async ({ downloadOnly, arch = 'x64' }) => {
      await wait(420);
      const label = arch === 'arm64' ? 'ARM64' : 'x64';
      const checks: EnvironmentCheck[] = effectiveLang === 'en' ? [
        { id: 'os', title: 'Operating System', detail: 'Windows 11 24H2 (Build 26100), supported', status: 'ok' },
        { id: 'arch', title: 'CPU Architecture', detail: `${label}, matched package ChatGPT-${arch}.msix`, status: 'ok' },
        { id: 'disk', title: 'Disk Space', detail: downloadOnly ? 'Drive C: 128.4 GB free' : 'Drive C: 128.4 GB free (requires ≥ 4 GB)', status: 'ok' },
        { id: 'appx', title: 'Deployment Services', detail: 'AppXSvc, ClipSVC, and sideloading policy ready', status: 'ok' },
        { id: 'net', title: 'Network', detail: 'Both official sources reachable (OpenAI CDN ~86 ms · Microsoft Store ~94 ms)', status: 'ok' },
        { id: 'admin', title: 'Administrator Privileges', detail: 'Standard user mode; elevation will be requested once during install if needed', status: 'warn' },
      ] : [
        { id: 'os', title: '操作系统', detail: 'Windows 11 24H2（Build 26100），满足要求', status: 'ok' },
        { id: 'arch', title: 'CPU 架构', detail: `${label}，已匹配安装包 ChatGPT-${arch}.msix`, status: 'ok' },
        { id: 'disk', title: '磁盘空间', detail: downloadOnly ? 'C: 盘可用 128.4 GB' : 'C: 盘可用 128.4 GB（需要 ≥ 4 GB）', status: 'ok' },
        { id: 'appx', title: '部署服务', detail: 'AppXSvc、ClipSVC 与应用旁加载策略正常', status: 'ok' },
        { id: 'net', title: '网络连通', detail: '双官方源均可达（OpenAI CDN ~86ms · Microsoft Store ~94ms）', status: 'ok' },
        { id: 'admin', title: '管理员权限', detail: '当前为普通权限：通常可直接为当前用户安装，必要时会请求一次提权', status: 'warn' },
      ];
      return downloadOnly ? checks.filter(c => c.id !== 'appx' && c.id !== 'admin') : checks;
    },
    get_pkg_dir: () => directory,
    open_pkg_dir: () => {},
    pick_pkg_dir: () => null,
    set_pkg_dir: ({ path }) => {
      const next = path.trim();
      if (!/^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+)/i.test(next)) {
        throw effectiveLang === 'en'
          ? { code: 'BAD_DIR', message: 'Please enter an absolute path', hint: 'For example: D:\\Downloads' }
          : { code: 'BAD_DIR', message: '请填写绝对路径', hint: '例如 D:\\Downloads' };
      }
      if (directory !== next) downloaded = 0;
      directory = next;
      return directory;
    },
    set_keep_msix: ({ enabled }) => { keepMsix = enabled; },
    pick_local_msix: async () => {
      await wait(160);
      localMsix = 'D:\\OfflinePackages\\ChatGPT-x64.msix';
      return localMsix;
    },
    set_local_msix: ({ path }) => {
      if (!path.toLowerCase().endsWith('.msix')) {
        throw effectiveLang === 'en'
          ? { code: 'BAD_PACKAGE', message: 'Please select an official .msix package file', hint: path }
          : { code: 'BAD_PACKAGE', message: '请选择 .msix 格式的官方安装包', hint: path };
      }
      localMsix = path;
      return path;
    },
    clear_local_msix: () => { localMsix = null; },
    start_download: ({ arch, mode }) => {
      target = arch ?? 'x64';
      downloaded = saved[target];
      pending = { arch: target, mode: mode ?? 'guided', phase: 'download', time: Date.now() / 1000, directory };
      localMsix = null;
      const tick = () => {
        downloaded = Math.min(downloaded + 58_720_256, PACKAGE_SIZE);
        saved[target] = downloaded;
        emit('download-progress', { downloaded, total: PACKAGE_SIZE, percent: downloaded / PACKAGE_SIZE * 100 });
        if (simulateRecovery && downloaded >= 3 * 58_720_256) {
          simulateRecovery = false;
          const phase = scenario === 'restart' ? 'restarting' : scenario === 'fallback' ? 'fallback' : 'retrying';
          if (phase === 'restarting') saved[target] = downloaded = 0;
          const status = { retry: 1, max_retries: 8, saved: downloaded, delay_ms: phase === 'fallback' ? 0 : 3000 };
          if (scenario !== 'stall') emit('download-status', { phase, ...status });
          downloadTimer = setTimeout(() => {
            if (scenario !== 'stall') emit('download-status', { ...status, phase: 'transferring', delay_ms: 0 });
            tick();
          }, scenario === 'stall' ? 8000 : status.delay_ms || 1500);
        } else if (downloaded === PACKAGE_SIZE) emit('download-done', { total: PACKAGE_SIZE });
        else downloadTimer = setTimeout(tick, 170);
      };
      const complete = downloaded === PACKAGE_SIZE;
      if (!complete) downloadTimer = setTimeout(tick, 190);
      return {
        url: 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-' + target + '.msix',
        dest: `${directory}\\ChatGPT-${target}.msix`,
        source: 'store',
        source_label: 'Microsoft Store',
        resumed_from: downloaded,
        total: complete ? PACKAGE_SIZE : 0,
        complete,
      };
    },
    pause_download: async () => {
      clearTimeout(downloadTimer);
      if (scenario === 'pause-at-end') {
        saved[target] = downloaded = PACKAGE_SIZE;
        emit('download-done', { total: PACKAGE_SIZE });
        return;
      }
      await wait(140);
      emit('download-paused', {});
    },
    discard_package: () => {
      localMsix = null;
      saved[target] = downloaded = 0;
    },
    verify_package: async ({ mode }) => {
      await wait(600);
      if (verifyFailure) {
        verifyFailure = false;
        if (scenario === 'component') throw { code: 'VERIFY_COMPONENT_ERROR', message: 'PowerShell', hint: 'Microsoft.PowerShell.Security' };
        throw { code: 'BAD_SIGNATURE', message: 'Authenticode', hint: 'HashMismatch' };
      }
      if (mode === 'download') pending = null;
      return {
        signature: 'Valid',
        publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
        issuer: 'Microsoft Marketplace CA G 024',
        identity: 'OpenAI.Codex',
        version: scenario === 'same-version' && installedVersion ? installedVersion : LATEST_VERSION,
        size: PACKAGE_SIZE,
      };
    },
    install_package: async ({ forceShutdown, machineConfirmed }) => {
      if (scenario === 'changed') {
        pending = null;
        installedVersion = LATEST_VERSION;
        throw { code: 'REGISTRATION_CHANGED', message: '安装状态已变化', hint: '请重新检查更新。' };
      }
      const en = effectiveLang === 'en';
      if (demoRunningOnce) {
        if (!forceShutdown) {
          throw en
            ? { code: 'CHATGPT_RUNNING', message: 'ChatGPT is currently running', hint: 'Continuing will close the running ChatGPT app. Please save your work first.' }
            : { code: 'CHATGPT_RUNNING', message: 'ChatGPT 正在运行', hint: '继续安装将关闭正在运行的 ChatGPT，请先保存工作。' };
        }
        demoRunningOnce = false;
      }
      const machine = !!machineConfirmed || scenario === 'provisioned';
      if (machine) {
        emit('install-progress', { stage: 1, text: '—', skipped: true });
        emit('install-progress', { stage: 2, text: en ? 'Provisioning for all users…' : '正在为所有用户预置…', skipped: false });
        await wait(600);
        return { version: LATEST_VERSION, provisioned_only: true, already_current: false };
      }
      emit('install-progress', { stage: 1, text: en ? 'Registering app package for current user…' : '正在为当前用户注册应用包…', skipped: false });
      await wait(700);
      emit('install-progress', { stage: 2, text: en ? 'Skipped machine-wide provisioning (standard user)' : '普通权限下跳过整机预置（不影响使用）', skipped: true });
      await wait(320);
      emit('install-progress', { stage: 3, text: en ? 'Installation complete' : '安装完成', skipped: false });
      installedVersion = LATEST_VERSION;
      if (!keepMsix && !localMsix) saved[target] = downloaded = 0;
      pending = null;
      if (scenario === 'warning') emit('install-warning', en ? 'Provisioning skipped' : '已跳过整机预置');
      return { version: LATEST_VERSION, provisioned_only: false, already_current: scenario === 'concurrent' };
    },
    uninstall_package_cmd: async () => {
      const en = effectiveLang === 'en';
      if (uninstallNeedsAdmin) {
        uninstallNeedsAdmin = false;
        throw { code: 'NEED_ELEVATION', message: 'Administrator permission required', hint: '' };
      }
      emit('uninstall-progress', { text: en ? 'Removing app package for all users…' : '正在移除 ChatGPT 应用包…' });
      await wait(500);
      installedVersion = null;
      return [];
    },
    restart_elevated_cmd: () => {
      throw effectiveLang === 'en'
        ? { code: 'UAC_CANCELLED', message: 'Administrator permission was not granted', hint: 'Browser demo mode cannot trigger Windows UAC.' }
        : { code: 'UAC_CANCELLED', message: '未获得管理员权限', hint: '浏览器无法请求 Windows 管理员权限。' };
    },
    get_auto_update: () => ({ mode: autoMode, days, task_ok: autoMode !== 'off' }),
    set_auto_update: ({ mode, days: interval }) => {
      days = interval;
      autoMode = mode;
      return { mode, days, task_ok: mode !== 'off' };
    },
    check_self_update: async ({ manual }) => {
      if (updateOffline) { updateOffline = false; throw new Error('Offline'); }
      await wait(180);
      const current = import.meta.env.PACKAGE_VERSION;
      const [major = '1', minor = '0'] = current.split('.');
      const nextMinor = `${major}.${Number(minor) + 1}.0`;
      const demoLatest = params.get('self_update') === '0' ? current : nextMinor;
      return {
        signature_status: scenario === 'signed' ? 'valid' : 'unsigned',
        task_source: scenario === 'scheduled' ? 'portable' : null,
        build_kind: scenario === 'scheduled' ? 'scheduled' : scenario === 'setup' ? 'setup' : scenario === 'signed' ? 'signed' : 'portable',
        enabled: selfUpdateEnabled,
        current_version: current,
        latest_version: selfUpdateEnabled || manual ? demoLatest : null,
        has_update: (selfUpdateEnabled || manual) && demoLatest !== current,
      };
    },
    set_self_update_check: ({ enabled }) => {
      selfUpdateEnabled = enabled;
    },
    open_repo_url: ({ target }) => {
      const urls = {
        website: effectiveLang === 'en' ? 'https://installer.zktww.cn/en/' : 'https://installer.zktww.cn',
        repo: 'https://github.com/zktww/chatgpt-installer',
        releases: 'https://github.com/zktww/chatgpt-installer/releases/latest',
        issues: 'https://github.com/zktww/chatgpt-installer/issues',
      } as const;
      if (!(target in urls)) return;
      window.open(urls[target as keyof typeof urls], '_blank', 'noopener,noreferrer');
    },
    get_last_log: ({ currentOnly }) => (currentOnly ? '' : '[demo] Previous session\n') +
      '[demo] Current session\n[verify] %USERPROFILE%\\Downloads\\ChatGPT-x64.msix',
    launch_app: async () => {
      await wait(150);
      if (scenario === 'launch-failed') throw { code: 'LAUNCH_UNCONFIRMED',
        message: effectiveLang === 'zh' ? '暂未确认 ChatGPT 已启动。请从开始菜单打开。' : 'Launch unconfirmed. Try the Start menu.', hint: '' };
    },
    exit_app: () => {},
  };

  return {
    demo: true,
    invoke: async (name, ...args) => handlers[name](...args),
    listen: async (name, receive) => {
      const listener = (event: Event) => receive((event as CustomEvent).detail);
      events.addEventListener(name, listener);
      return () => events.removeEventListener(name, listener);
    },
    onFileDrop: async (receive: (payload: FileDropPayload) => void) => {
      const onOver = (e: DragEvent) => {
        e.preventDefault();
        receive({ type: 'over' });
      };
      const onLeave = (e: DragEvent) => {
        if (e.relatedTarget === null) receive({ type: 'leave' });
      };
      const onDrop = (e: DragEvent) => {
        e.preventDefault();
        const names = Array.from(e.dataTransfer?.files ?? []).map((f) => `D:\\Downloads\\${f.name}`);
        receive({ type: 'drop', paths: names });
      };
      window.addEventListener('dragover', onOver);
      window.addEventListener('dragleave', onLeave);
      window.addEventListener('drop', onDrop);
      return () => {
        window.removeEventListener('dragover', onOver);
        window.removeEventListener('dragleave', onLeave);
        window.removeEventListener('drop', onDrop);
      };
    },
  };
}
