import type { AutoMode, CommandHandlers, InstallerBackend, InstallerEvents } from './backend';

const PACKAGE_SIZE = 735_827_743;
const LATEST_VERSION = '26.1123.13983.0';
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

export function createDemoBackend(): InstallerBackend {
  const events = new EventTarget();
  const emit = <K extends keyof InstallerEvents>(name: K, detail: InstallerEvents[K]) => {
    events.dispatchEvent(new CustomEvent(name, { detail }));
  };
  let downloaded = 0;
  let downloadTimer: ReturnType<typeof setTimeout>;
  let directory = 'C:\\Users\\demo\\AppData\\Local\\com.github.chatgpt-installer';
  let installedVersion: string | null = '1.2025.301.0';
  let autoMode: AutoMode = 'off';
  let selfUpdateEnabled = true;
  let demoRunningOnce = new URLSearchParams(window.location.search).get('running') === '1';

  const handlers: CommandHandlers = {
    app_info: () => ({
      version: import.meta.env.PACKAGE_VERSION,
      arch: 'x86_64',
      admin: false,
      auto_update_running: false,
      check_self_update: selfUpdateEnabled,
    }),
    take_resume_action: () => null,
    check_update: async () => {
      await wait(300);
      return {
        installed: installedVersion !== null,
        installed_version: installedVersion,
        latest_version: installedVersion ? LATEST_VERSION : null,
        has_update: installedVersion !== null && installedVersion !== LATEST_VERSION,
        note: !installedVersion ? '本机尚未安装 ChatGPT' : installedVersion === LATEST_VERSION
          ? `本机 v${installedVersion} 已是最新`
          : `发现新版本 v${LATEST_VERSION}（本机 v${installedVersion}）`,
      };
    },
    check_env: async () => {
      await wait(500);
      return [
        { id: 'os', title: '操作系统', detail: 'Windows 11 24H2 (Build 26100)', status: 'ok' },
        { id: 'arch', title: 'CPU 架构', detail: 'x64 · ChatGPT-x64.msix', status: 'ok' },
        { id: 'disk', title: '磁盘空间', detail: '可用 128.4 GB，需要至少 4 GB', status: 'ok' },
        { id: 'net', title: '网络连通', detail: '官方 CDN 可达，延迟约 86 ms', status: 'ok' },
        { id: 'admin', title: '管理员权限', detail: '当前为普通权限，必要时将请求管理员权限', status: 'warn' },
      ];
    },
    get_pkg_dir: () => directory,
    pick_pkg_dir: () => null,
    set_pkg_dir: ({ path }) => {
      const next = path.trim();
      if (!/^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+)/i.test(next)) {
        throw { code: 'BAD_DIR', message: '请填写绝对路径', hint: '例如 D:\\Downloads' };
      }
      if (directory !== next) downloaded = 0;
      directory = next;
      return directory;
    },
    start_download: () => {
      const tick = () => {
        downloaded = Math.min(downloaded + 52_428_800, PACKAGE_SIZE);
        emit('download-progress', { downloaded, total: PACKAGE_SIZE, percent: downloaded / PACKAGE_SIZE * 100 });
        if (downloaded === PACKAGE_SIZE) emit('download-done', { total: PACKAGE_SIZE });
        else downloadTimer = setTimeout(tick, 190);
      };
      const complete = downloaded === PACKAGE_SIZE;
      if (!complete) downloadTimer = setTimeout(tick, 210);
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
    discard_package: () => { downloaded = 0; },
    verify_package: async () => {
      await wait(650);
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
      if (demoRunningOnce) {
        if (!forceShutdown) {
          throw { code: 'CHATGPT_RUNNING', message: 'ChatGPT 正在运行', hint: '继续安装将关闭正在运行的 ChatGPT，请先保存工作。' };
        }
        demoRunningOnce = false;
      }
      emit('install-progress', { stage: 1, text: '正在为当前用户注册应用包…', skipped: false });
      await wait(750);
      emit('install-progress', { stage: 2, text: '普通权限下跳过整机预置', skipped: true });
      await wait(350);
      emit('install-progress', { stage: 3, text: '安装完成', skipped: false });
      installedVersion = LATEST_VERSION;
      downloaded = 0;
    },
    uninstall_package_cmd: async () => {
      emit('uninstall-progress', { text: '正在移除 ChatGPT 应用包…' });
      await wait(500);
      installedVersion = null;
      return [];
    },
    restart_elevated_cmd: () => {
      throw { code: 'UAC_CANCELLED', message: '未获得管理员权限', hint: '浏览器无法请求 Windows 管理员权限。' };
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
      const demoLatest = new URLSearchParams(window.location.search).get('self_update') === '0' ? current : nextMinor;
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
        repo: 'https://github.com/zktww/chatgpt-installer',
        releases: 'https://github.com/zktww/chatgpt-installer/releases/latest',
        issues: 'https://github.com/zktww/chatgpt-installer/issues',
      } as const;
      window.open(urls[target], '_blank', 'noopener,noreferrer');
    },
    get_last_log: () => '[demo] ChatGPT 安装助手 · 浏览器演示模式',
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
  };
}
