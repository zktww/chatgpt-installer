import {
  Badge, Button, createDarkTheme, createLightTheme, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface,
  DialogTitle, FluentProvider, MessageBar, MessageBarActions, MessageBarBody, useRestoreFocusTarget,
} from '@fluentui/react-components';
import type { BrandVariants } from '@fluentui/react-components';
import {
  ArrowClockwise20Regular, ArrowLeft20Regular, ArrowRight20Regular, Checkmark16Regular, Copy20Regular,
  Dismiss16Regular, LockClosed20Regular, Open20Regular, Pause20Regular, Play20Regular, Settings20Regular,
  Warning16Regular, Warning24Regular,
} from '@fluentui/react-icons';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { ReactNode } from 'react';
import appIcon from '../src-tauri/icons/icon.png';
import { ScreenContent, steps } from './Screens';
import { SettingsDialog } from './SettingsDialog';
import type { DialogEntry } from './SettingsDialog';
import { environmentPassed } from './installer';
import type { Installer, InstallerState } from './installer';

const emeraldBrand: BrandVariants = {
  10: '#041f18',
  20: '#062f24',
  30: '#084032',
  40: '#0a5240',
  50: '#0c654e',
  60: '#0d795e',
  70: '#0e8567',
  80: '#0f8f6e',
  90: '#1aa07e',
  100: '#2bb08e',
  110: '#46bf9f',
  120: '#65ceb1',
  130: '#87dcc4',
  140: '#aae8d6',
  150: '#cef3e8',
  160: '#ebfbf6',
};
const lightTheme = createLightTheme(emeraldBrand);
const darkTheme = createDarkTheme(emeraldBrand);

const colorScheme = window.matchMedia('(prefers-color-scheme: dark)');
const subscribeTheme = (change: () => void) => {
  colorScheme.addEventListener('change', change);
  return () => colorScheme.removeEventListener('change', change);
};

function Sidebar({ state, installer }: { state: InstallerState; installer: Installer }) {
  const { screen, app } = state;
  const current = screen.step === 'error' ? screen.source
    : screen.step === 'uninstall' || screen.step === 'uninstalled' ? 'welcome' : screen.step;
  const currentIndex = steps.findIndex((step) => step.id === current);
  return (
    <aside className="sidebar">
      <nav aria-labelledby="steps-label">
        <h2 id="steps-label">安装流程</h2>
        <ol className="step-list">
          {steps.map(({ id, label }, index) => {
            const active = id === current;
            const error = active && screen.step === 'error';
            const done = index < currentIndex || (active && screen.step === 'complete');
            return (
              <li key={id} aria-current={active ? 'step' : undefined}
                data-state={error ? 'error' : active ? 'current' : done ? 'done' : 'pending'}>
                <span className="step-marker" aria-hidden="true">
                  {error ? <Warning16Regular /> : done ? <Checkmark16Regular /> : index + 1}
                </span>
                <span className="step-label">{label}</span>
              </li>
            );
          })}
        </ol>
      </nav>
      <div className="app-meta">
        <span className="digits">{app?.version ? `v${app.version} · ` : ''}MIT 开源</span>
        <div className="app-meta-links">
          <button type="button" className="meta-text-link" onClick={() => void installer.openRepoUrl('repo')}>
            GitHub 仓库
          </button>
          <span aria-hidden="true">·</span>
          <button type="button" className="meta-text-link" onClick={() => void installer.openRepoUrl('issues')}>
            问题反馈
          </button>
        </div>
      </div>
    </aside>
  );
}

function CloseCountdown({ installer }: { installer: Installer }) {
  const [seconds, setSeconds] = useState(10);
  useEffect(() => {
    const timer = window.setInterval(() => setSeconds((value) => Math.max(0, value - 1)), 1_000);
    const stop = () => {
      clearInterval(timer);
      setSeconds(-1);
    };
    document.addEventListener('pointerdown', stop, true);
    document.addEventListener('keydown', stop, true);
    return () => {
      clearInterval(timer);
      document.removeEventListener('pointerdown', stop, true);
      document.removeEventListener('keydown', stop, true);
    };
  }, []);
  useEffect(() => {
    if (seconds === 0) void installer.exit();
  }, [installer, seconds]);
  return seconds > 0 ? <span className="digits">{seconds} 秒后自动关闭 · 交互可取消</span> : null;
}

function Footer({ state, installer, copyLog }: {
  state: InstallerState; installer: Installer; copyLog: () => void;
}) {
  const { screen, update, app, download } = state;
  const restoreFocus = useRestoreFocusTarget();
  let status: ReactNode;
  let actions: ReactNode;
  const back = (disabled = false) => (
    <Button appearance="subtle" disabled={disabled} icon={<ArrowLeft20Regular />} onClick={() => installer.back()}>上一步</Button>
  );
  const next = (label: string, onClick: () => void, disabled = false) => (
    <Button appearance="primary" icon={<ArrowRight20Regular />} iconPosition="after" disabled={disabled} onClick={onClick}>{label}</Button>
  );

  switch (screen.step) {
    case 'welcome': {
      const result = update.status === 'checked' ? update.result : null;
      const label = result?.has_update ? '开始更新' : result?.installed ? '重新安装' : '开始安装';
      status = app?.auto_update_running ? '计划任务正在运行' : '开始后先检测系统环境';
      actions = next(label, () => void installer.checkEnvironment(), !state.ready || !!app?.auto_update_running);
      break;
    }
    case 'environment':
      status = screen.checks ? environmentPassed(screen) ? '可以继续下载' : '请处理未通过的项目' : '';
      actions = <>
        {back()}
        <Button appearance="secondary" disabled={screen.checks === null && !screen.error} icon={<ArrowClockwise20Regular />}
          onClick={() => void installer.checkEnvironment()}>重新检测</Button>
        {next('下一步', () => installer.enterDownload(), !environmentPassed(screen))}
      </>;
      break;
    case 'download': {
      const paused = download.status === 'paused';
      const complete = download.status === 'complete';
      status = paused ? '已保留下载进度' : '';
      actions = <>
        {back(!paused && !complete)}
        {complete ? next('验证安装包', () => void installer.verify()) : paused ? (
          <Button appearance="primary" icon={<Play20Regular />} onClick={() => void installer.startDownload()}>继续下载</Button>
        ) : (
          <Button appearance="secondary" disabled={download.status !== 'running'} icon={<Pause20Regular />}
            onClick={() => void installer.pauseDownload()}>
            {download.status === 'pausing' ? '正在暂停…' : '暂停下载'}
          </Button>
        )}
      </>;
      break;
    }
    case 'verify':
      status = screen.checking ? '正在验证安装包…' : '四项安全校验均已通过';
      actions = <>{back(screen.checking)}{next('安装', () => void installer.install(), !state.verified)}</>;
      break;
    case 'install':
    case 'uninstall':
      status = screen.elevation ? '需要 Windows 管理员权限'
        : (screen.step === 'install' && screen.confirmClose) ? '请确认是否关闭正在运行的 ChatGPT'
        : '请保持此窗口打开';
      if (screen.elevation === 'needed') {
        actions = <>
          <Button onClick={() => installer.cancelElevation()}>取消</Button>
          <Button appearance="primary" icon={<LockClosed20Regular />} onClick={() => void installer.elevate()}>继续</Button>
        </>;
      }
      break;
    case 'complete':
      status = <CloseCountdown installer={installer} />;
      actions = <>
        <Button onClick={() => void installer.exit()}>关闭</Button>
        <Button appearance="primary" icon={<Open20Regular />} iconPosition="after"
          onClick={() => void installer.launch()}>启动 ChatGPT</Button>
      </>;
      break;
    case 'uninstalled':
      actions = <Button appearance="primary" onClick={() => installer.home()}>返回首页</Button>;
      break;
    case 'error':
      actions = <>
        <Button appearance="subtle" disabled={!state.ready} icon={<ArrowLeft20Regular />} onClick={() => installer.back()}>返回首页</Button>
        <Button {...restoreFocus} icon={<Copy20Regular />} onClick={copyLog}>复制诊断日志</Button>
        <Button appearance="primary" icon={<ArrowClockwise20Regular />} onClick={() => void screen.retry()}>重试</Button>
      </>;
      break;
  }

  return (
    <footer className="footer">
      <div className="footer-inner">
        <div className="footer-status">{status}</div>
        <div className="footer-actions">{actions}</div>
      </div>
    </footer>
  );
}

export function App({ installer }: { installer: Installer }) {
  const state = useSyncExternalStore(installer.subscribe, installer.getSnapshot);
  const dark = useSyncExternalStore(subscribeTheme, () => colorScheme.matches);
  const [dialog, setDialog] = useState<{ entry: DialogEntry; open: boolean }>({ entry: 'settings', open: false });
  const [log, setLog] = useState('');
  const restoreFocus = useRestoreFocusTarget();
  const scroll = useRef<HTMLDivElement>(null);
  const previousStep = useRef(state.screen.step);
  const canOpenSettings = state.ready && !state.app?.auto_update_running && (
    state.screen.step === 'welcome' || state.screen.step === 'environment' ||
    (state.screen.step === 'download' && state.download.status === 'paused')
  );
  const showSelfUpdate = !!state.selfUpdate?.enabled && state.selfUpdate.has_update &&
    !!state.selfUpdate.latest_version && !state.selfUpdateDismissed && !state.app?.auto_update_running;

  useEffect(() => {
    if (previousStep.current === state.screen.step) return;
    previousStep.current = state.screen.step;
    if (scroll.current) scroll.current.scrollTop = 0;
    scroll.current?.querySelector<HTMLElement>('[data-screen-title]')?.focus({ preventScroll: true });
  }, [state.screen.step]);

  async function copyLog() {
    try {
      const text = await installer.readLog() || '暂无诊断日志';
      try {
        await navigator.clipboard.writeText(text);
        installer.notify('success', '诊断日志已复制');
      } catch {
        setLog(text);
        setDialog({ entry: 'log', open: true });
      }
    } catch (error) {
      installer.reportError(error);
    }
  }

  useEffect(() => {
    if (installer.demo) return;
    const onContextMenu = (event: MouseEvent) => {
      const target = event.target;
      if (target instanceof Element && target.closest('input, textarea, .selectable, .error-card, .file-directory p, .check-copy p')) {
        return;
      }
      event.preventDefault();
    };
    document.addEventListener('contextmenu', onContextMenu);
    return () => document.removeEventListener('contextmenu', onContextMenu);
  }, [installer.demo]);

  return (
    <FluentProvider theme={dark ? darkTheme : lightTheme} className="installer" data-theme={dark ? 'dark' : 'light'}>
      <header className="app-bar">
        <div className="brand">
          <img src={appIcon} width="32" height="32" alt="" />
          <div className="brand-lockup">
            <strong>ChatGPT</strong>
            <span>Installer · 安装助手</span>
          </div>
        </div>
        <div className="app-bar-actions">
          {showSelfUpdate && state.selfUpdate?.latest_version && (
            <div className="appbar-update-pill" role="status">
              <span className="update-pill-dot" aria-hidden="true" />
              <span className="update-pill-text">
                助手有新版 <strong className="digits">v{state.selfUpdate.latest_version}</strong>
              </span>
              <button type="button" className="update-pill-cta" onClick={() => void installer.openRepoUrl('releases')}>
                前往下载
              </button>
              <button type="button" className="update-pill-close" aria-label="本次关闭新版提醒"
                onClick={() => installer.dismissSelfUpdate()}>
                <Dismiss16Regular />
              </button>
            </div>
          )}
          {installer.demo && <Badge appearance="tint" color="informative">演示模式</Badge>}
          <Button {...restoreFocus} appearance="subtle" icon={<Settings20Regular />} disabled={!canOpenSettings}
            onClick={() => setDialog({ entry: 'settings', open: true })}>设置</Button>
        </div>
      </header>
      <div className="app-layout">
        <Sidebar state={state} installer={installer} />
        <main className="workspace">
          <div className="workspace-scroll" ref={scroll}>
            <div className="workspace-content">
              <ScreenContent state={state} installer={installer} editDirectory={() => setDialog({ entry: 'directory', open: true })} />
              {state.notice && (
                <MessageBar intent={state.notice.intent} className="notice">
                  <MessageBarBody>{state.notice.text}</MessageBarBody>
                  <MessageBarActions containerAction={
                    <Button appearance="transparent" icon={<Dismiss16Regular />} aria-label="关闭提示"
                      onClick={() => installer.dismissNotice()} />
                  } />
                </MessageBar>
              )}
            </div>
          </div>
          <Footer state={state} installer={installer} copyLog={() => void copyLog()} />
        </main>
      </div>
      <SettingsDialog open={dialog.open} entry={dialog.entry} installer={installer} state={state}
        log={log} onClose={() => setDialog((current) => ({ ...current, open: false }))} />
      <ConfirmCloseDialog open={state.screen.step === 'install' && state.screen.confirmClose} installer={installer} />
    </FluentProvider>
  );
}

function ConfirmCloseDialog({ open, installer }: { open: boolean; installer: Installer }) {
  return (
    <Dialog open={open} modalType="alert" onOpenChange={(_, data) => {
      if (!data.open) installer.cancelCloseConfirm();
    }}>
      <DialogSurface className="confirm-surface">
        <DialogBody>
          <DialogTitle>
            <span className="confirm-title-row">
              <span className="item-icon" data-tone="warning" aria-hidden="true">
                <Warning24Regular />
              </span>
              <span>ChatGPT 正在运行</span>
            </span>
          </DialogTitle>
          <DialogContent className="confirm-content">
            <p>继续安装将自动关闭正在运行的 ChatGPT 客户端。请先确认未完成的对话或工作已妥善保存。</p>
          </DialogContent>
          <DialogActions>
            <Button appearance="secondary" onClick={() => installer.cancelCloseConfirm()}>取消</Button>
            <Button appearance="primary" onClick={() => installer.confirmCloseAndInstall()}>关闭并安装</Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
