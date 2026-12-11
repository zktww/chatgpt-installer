import type { AutoMode, CommandHandlers, FileDropPayload, InstallerBackend, InstallerEvents } from './backend';
import { detectBrowserLocale } from './i18n';
import type { LanguagePref, Locale } from './i18n';

const PACKAGE_SIZE = 727_711_744;
const LATEST_VERSION = '26.1201.5006.0';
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
  let installedVersion: string | null = '1.2025.301.0';
  let autoMode: AutoMode = 'off';
  let selfUpdateEnabled = true;
  let demoRunningOnce = params.get('running') === '1';

  const handlers: CommandHandlers = {
    app_info: () => ({
      version: import.meta.env.PACKAGE_VERSION,
      arch: 'x86_64',
      admin: false,
      cross_account_admin: false,
      auto_update_running: false,
      check_self_update: selfUpdateEnabled,
      keep_msix: keepMsix,
      language: languagePref,
      effective_lang: effectiveLang,
      local_msix: localMsix,
    }),
    show_window: () => {},
    set_language: ({ language }) => {
      languagePref = language;
      effectiveLang = resolveLocale(language);
      return effectiveLang;
    },
    take_resume_action: () => null,
    check_update: async () => {
      await wait(240);
      const en = effectiveLang === 'en';
      return {
        installed: installedVersion !== null,
        installed_version: installedVersion,
        latest_version: LATEST_VERSION,
        has_update: installedVersion !== null && installedVersion !== LATEST_VERSION,
        remote_confirmed: true,
        note: !installedVersion
          ? (en ? `Latest official release v${LATEST_VERSION} · Install online or drop a local .msix` : `官方最新可用版本 v${LATEST_VERSION} · 支持在线直装或拖入本地 .msix`)
          : installedVersion === LATEST_VERSION
            ? (en ? `Installed v${installedVersion} is up to date` : `本机 v${installedVersion} 已是最新`)
            : (en ? `Update available: v${LATEST_VERSION} (installed v${installedVersion})` : `发现新版本 v${LATEST_VERSION}（本机 v${installedVersion}）`),
      };
    },
    check_env: async () => {
      await wait(420);
      if (effectiveLang === 'en') {
        return [
          { id: 'os', title: 'Operating System', detail: 'Windows 11 24H2 (Build 26100), supported', status: 'ok' },
          { id: 'arch', title: 'CPU Architecture', detail: 'x64, matched package ChatGPT-x64.msix', status: 'ok' },
          { id: 'disk', title: 'Disk Space', detail: 'Drive C: 128.4 GB free (requires ≥ 4 GB)', status: 'ok' },
          { id: 'appx', title: 'Deployment Services', detail: 'AppXSvc, ClipSVC, and sideloading policy ready', status: 'ok' },
          { id: 'net', title: 'Network', detail: 'Official OpenAI CDN reachable (~86 ms)', status: 'ok' },
          { id: 'admin', title: 'Administrator Privileges', detail: 'Standard user mode; elevation will be requested once during install if needed', status: 'warn' },
        ];
      }
      return [
        { id: 'os', title: '操作系统', detail: 'Windows 11 24H2（Build 26100），满足要求', status: 'ok' },
        { id: 'arch', title: 'CPU 架构', detail: 'x64，已自动匹配安装包 ChatGPT-x64.msix', status: 'ok' },
        { id: 'disk', title: '磁盘空间', detail: 'C: 盘 可用 128.4 GB（需要 ≥ 4 GB）', status: 'ok' },
        { id: 'appx', title: '部署服务', detail: 'AppXSvc、ClipSVC 与应用旁加载策略正常', status: 'ok' },
        { id: 'net', title: '网络连通', detail: '官方 CDN 可达，延迟约 86ms', status: 'ok' },
        { id: 'admin', title: '管理员权限', detail: '当前为普通权限：通常可直接为当前用户安装，必要时会请求一次提权', status: 'warn' },
      ];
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
    start_download: () => {
      localMsix = null;
      const tick = () => {
        downloaded = Math.min(downloaded + 58_720_256, PACKAGE_SIZE);
        emit('download-progress', { downloaded, total: PACKAGE_SIZE, percent: downloaded / PACKAGE_SIZE * 100 });
        if (downloaded === PACKAGE_SIZE) emit('download-done', { total: PACKAGE_SIZE });
        else downloadTimer = setTimeout(tick, 170);
      };
      const complete = downloaded === PACKAGE_SIZE;
      if (!complete) downloadTimer = setTimeout(tick, 190);
      return {
        url: 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix',
        dest: `${directory}\\ChatGPT-x64.msix`,
        resumed_from: downloaded,
        total: complete ? PACKAGE_SIZE : 0,
        complete,
      };
    },
    pause_download: async () => {
      clearTimeout(downloadTimer);
      await wait(140);
      emit('download-paused', {});
    },
    discard_package: () => {
      localMsix = null;
      downloaded = 0;
    },
    verify_package: async () => {
      await wait(600);
      return {
        signature: 'Valid',
        publisher: '50BDFD77-8903-4850-9FFE-6E8522F64D5B',
        issuer: 'Microsoft Marketplace CA G 024',
        identity: 'OpenAI.Codex',
        version: LATEST_VERSION,
        size: PACKAGE_SIZE,
      };
    },
    install_package: async ({ forceShutdown }) => {
      const en = effectiveLang === 'en';
      if (demoRunningOnce) {
        if (!forceShutdown) {
          throw en
            ? { code: 'CHATGPT_RUNNING', message: 'ChatGPT is currently running', hint: 'Continuing will close the running ChatGPT app. Please save your work first.' }
            : { code: 'CHATGPT_RUNNING', message: 'ChatGPT 正在运行', hint: '继续安装将关闭正在运行的 ChatGPT，请先保存工作。' };
        }
        demoRunningOnce = false;
      }
      emit('install-progress', { stage: 1, text: en ? 'Registering app package for current user…' : '正在为当前用户注册应用包…', skipped: false });
      await wait(700);
      emit('install-progress', { stage: 2, text: en ? 'Skipped machine-wide provisioning (standard user)' : '普通权限下跳过整机预置（不影响使用）', skipped: true });
      await wait(320);
      emit('install-progress', { stage: 3, text: en ? 'Installation complete' : '安装完成', skipped: false });
      installedVersion = LATEST_VERSION;
      if (!keepMsix && !localMsix) downloaded = 0;
    },
    uninstall_package_cmd: async () => {
      const en = effectiveLang === 'en';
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
    get_auto_update: () => ({ mode: autoMode, task_ok: autoMode !== 'off' }),
    set_auto_update: ({ mode }) => {
      autoMode = mode;
      return { mode, task_ok: mode !== 'off' };
    },
    check_self_update: async () => {
      await wait(180);
      const current = import.meta.env.PACKAGE_VERSION;
      const [major = '1', minor = '0'] = current.split('.');
      const nextMinor = `${major}.${Number(minor) + 1}.0`;
      const demoLatest = params.get('self_update') === '0' ? current : nextMinor;
      return {
        enabled: selfUpdateEnabled,
        current_version: current,
        latest_version: selfUpdateEnabled ? demoLatest : null,
        has_update: selfUpdateEnabled && demoLatest !== current,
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
      window.open(urls[target], '_blank', 'noopener,noreferrer');
    },
    get_last_log: () => '[demo] ChatGPT Installer · Browser Preview Mode',
    launch_app: () => {},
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
