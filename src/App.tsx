import {
  Badge, Button, createDarkTheme, createLightTheme, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface,
  DialogTitle, FluentProvider, MessageBar, MessageBarActions, MessageBarBody, useRestoreFocusTarget,
} from '@fluentui/react-components';
import type { BrandVariants } from '@fluentui/react-components';
import {
  Box24Regular, Checkmark16Regular, Dismiss16Regular, Warning16Regular, Warning24Regular,
} from '@fluentui/react-icons';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { ReactNode } from 'react';
import appIcon from './assets/app-icon.png';
import { t } from './i18n';
import type { Locale } from './i18n';
import { ScreenContent, stepIds } from './Screens';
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
const lightTheme = {
  ...createLightTheme(emeraldBrand),
  borderRadiusSmall: '6px',
  borderRadiusMedium: '7px',
  borderRadiusLarge: '10px',
  borderRadiusXLarge: '12px',
  colorNeutralStroke1: '#cfded9',
  colorNeutralStroke1Hover: '#b5cbc4',
  colorNeutralStroke1Pressed: '#9fbab1',
  colorNeutralBackground1Hover: '#f2f7f5',
  colorNeutralBackground1Pressed: '#e8f1ee',
  colorSubtleBackgroundHover: '#eaf3ef',
  colorSubtleBackgroundPressed: '#dfece7',
};
const darkTheme = {
  ...createDarkTheme(emeraldBrand),
  borderRadiusSmall: '6px',
  borderRadiusMedium: '7px',
  borderRadiusLarge: '10px',
  borderRadiusXLarge: '12px',
  colorNeutralStroke1: '#334440',
  colorNeutralStroke1Hover: '#435954',
  colorNeutralStroke1Pressed: '#4f6862',
  colorNeutralBackground1Hover: '#212b29',
  colorNeutralBackground1Pressed: '#273330',
  colorSubtleBackgroundHover: '#212d2a',
  colorSubtleBackgroundPressed: '#283633',
};

const colorScheme = window.matchMedia('(prefers-color-scheme: dark)');
const subscribeTheme = (change: () => void) => {
  colorScheme.addEventListener('change', change);
  return () => colorScheme.removeEventListener('change', change);
};

function Sidebar({ state, installer }: { state: InstallerState; installer: Installer }) {
  const { screen, app, locale, localPackage } = state;
  const msg = t(locale);
  const current = screen.step === 'error' ? screen.source
    : screen.step === 'uninstall' || screen.step === 'uninstalled' ? 'welcome' : screen.step;
  const currentIndex = stepIds.indexOf(current);
  return (
    <aside className="sidebar">
      <nav aria-labelledby="steps-label">
        <h2 id="steps-label">{msg.workflowTitle}</h2>
        <ol className="step-list">
          {stepIds.map((id, index) => {
            const active = id === current;
            const error = active && screen.step === 'error';
            const skippedLocal = localPackage !== null && (id === 'environment' || id === 'download');
            const done = !skippedLocal && (index < currentIndex || (active && screen.step === 'complete'));
            return (
              <li key={id} aria-current={active ? 'step' : undefined}
                data-state={error ? 'error' : active ? 'current' : done ? 'done' : 'pending'}>
                <span className="step-marker" aria-hidden="true">
                  {error ? <Warning16Regular /> : done ? <Checkmark16Regular /> : index + 1}
                </span>
                <span className="step-label">{msg.steps[id]}</span>
              </li>
            );
          })}
        </ol>
      </nav>
      <div className="app-meta">
        <span className="digits">{app?.version ? `v${app.version} · ` : ''}{msg.mitOpenSource}</span>
        <div className="app-meta-links">
          <button type="button" className="meta-text-link" onClick={() => void installer.openRepoUrl('website')}>
            {msg.websiteLink}
          </button>
          <span aria-hidden="true">·</span>
          <button type="button" className="meta-text-link" onClick={() => void installer.openRepoUrl('repo')}>
            {msg.githubRepo}
          </button>
          <span aria-hidden="true">·</span>
          <button type="button" className="meta-text-link" onClick={() => void installer.openRepoUrl('issues')}>
            {msg.feedback}
          </button>
        </div>
      </div>
    </aside>
  );
}

function CloseCountdown({ installer, locale }: { installer: Installer; locale: Locale }) {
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
  return seconds > 0 ? <span className="digits">{t(locale).footer.autoClose(seconds)}</span> : null;
}

function Footer({ state, installer, copyLog }: {
  state: InstallerState; installer: Installer; copyLog: () => void;
}) {
  const { screen, update, app, download, locale } = state;
  const msg = t(locale).footer;
  const restoreFocus = useRestoreFocusTarget();
  let status: ReactNode;
  let actions: ReactNode;
  const back = (disabled = false) => (
    <Button appearance="subtle" disabled={disabled} onClick={() => installer.back()}>
      {msg.back}
    </Button>
  );
  const next = (label: string, onClick: () => void, disabled = false) => (
    <Button appearance="primary" className="primary-cta" disabled={disabled} onClick={onClick}>
      {label}
    </Button>
  );

  switch (screen.step) {
    case 'welcome': {
      const result = update.status === 'checked' ? update.result : null;
      const label = result?.has_update ? msg.startUpdate : result?.installed ? msg.reinstall : msg.startInstall;
      const locked = !state.ready || !!app?.auto_update_running;
      status = app?.auto_update_running ? msg.scheduledRunning : msg.welcomeHint;
      actions = <>
        <Button appearance="secondary" disabled={locked}
          onClick={() => void installer.pickLocalPackage()}>
          {msg.installLocal}
        </Button>
        {next(label, () => void installer.checkEnvironment(), locked)}
      </>;
      break;
    }
    case 'environment':
      status = screen.checks ? environmentPassed(screen) ? msg.canContinueDownload : msg.fixFailedChecks : '';
      actions = <>
        {back()}
        <Button appearance="secondary" disabled={screen.checks === null && !screen.error}
          onClick={() => void installer.checkEnvironment()}>{msg.recheck}</Button>
        {next(msg.next, () => installer.enterDownload(), !environmentPassed(screen))}
      </>;
      break;
    case 'download': {
      const paused = download.status === 'paused';
      const complete = download.status === 'complete';
      status = paused ? msg.progressSaved : '';
      actions = <>
        {back(!paused && !complete)}
        {complete ? next(msg.verifyPackage, () => void installer.verify()) : paused ? (
          <Button appearance="primary" className="primary-cta" onClick={() => void installer.startDownload()}>
            {msg.resumeDownload}
          </Button>
        ) : (
          <Button appearance="secondary" disabled={download.status !== 'running'}
            onClick={() => void installer.pauseDownload()}>
            {download.status === 'pausing' ? msg.pausing : msg.pauseDownload}
          </Button>
        )}
      </>;
      break;
    }
    case 'verify':
      status = screen.checking ? msg.verifying : msg.allChecksPassed;
      actions = <>{back(screen.checking)}{next(msg.install, () => void installer.install(), !state.verified)}</>;
      break;
    case 'install':
    case 'uninstall':
      status = screen.elevation ? msg.needAdmin
        : (screen.step === 'install' && screen.confirmClose) ? msg.confirmCloseStatus
        : msg.keepWindowOpen;
      if (screen.elevation === 'needed') {
        actions = <>
          <Button appearance="secondary" onClick={() => installer.cancelElevation()}>{msg.cancel}</Button>
          <Button appearance="primary" className="primary-cta" onClick={() => void installer.elevate()}>
            {msg.continueBtn}
          </Button>
        </>;
      }
      break;
    case 'complete':
      if (app?.cross_account_admin) {
        actions = <Button appearance="primary" className="primary-cta" onClick={() => void installer.exit()}>{msg.close}</Button>;
      } else {
        status = <CloseCountdown installer={installer} locale={locale} />;
        actions = <>
          <Button appearance="secondary" onClick={() => void installer.exit()}>{msg.close}</Button>
          <Button appearance="primary" className="primary-cta"
            onClick={() => void installer.launch()}>{msg.launchChatGPT}</Button>
        </>;
      }
      break;
    case 'uninstalled':
      actions = <Button appearance="primary" className="primary-cta" onClick={() => installer.home()}>{msg.backHome}</Button>;
      break;
    case 'error': {
      const repickLocal = screen.source === 'verify' && state.localPackage !== null;
      actions = <>
        <Button appearance="subtle" disabled={!state.ready} onClick={() => installer.back()}>
          {msg.backHome}
        </Button>
        <Button {...restoreFocus} appearance="secondary" onClick={copyLog}>{msg.copyLog}</Button>
        {repickLocal ? (
          <Button appearance="primary" className="primary-cta" onClick={() => void installer.pickLocalPackage()}>
            {msg.changeLocal}
          </Button>
        ) : (
          <Button appearance="primary" className="primary-cta" onClick={() => void screen.retry()}>
            {msg.retry}
          </Button>
        )}
      </>;
      break;
    }
  }

  return (
    <footer className="footer">
      <div className="footer-inner">
        <div className="footer-status" aria-live="polite">{status}</div>
        <div className="footer-actions">{actions}</div>
      </div>
    </footer>
  );
}

export function App({ installer }: { installer: Installer }) {
  const state = useSyncExternalStore(installer.subscribe, installer.getSnapshot);
  const dark = useSyncExternalStore(subscribeTheme, () => colorScheme.matches);
  const msg = t(state.locale);
  const [dialog, setDialog] = useState<{ entry: DialogEntry; open: boolean }>({ entry: 'settings', open: false });
  const [log, setLog] = useState('');
  const restoreFocus = useRestoreFocusTarget();
  const scroll = useRef<HTMLDivElement>(null);
  const previousStep = useRef(state.screen.step);
  const canOpenSettings = state.ready && !state.app?.auto_update_running && (
    state.screen.step === 'welcome' || state.screen.step === 'environment' ||
    state.screen.step === 'error' || state.screen.step === 'uninstalled' ||
    (state.screen.step === 'download' && state.download.status === 'paused') ||
    (state.screen.step === 'verify' && !state.screen.checking)
  );
  const showSelfUpdate = !!state.selfUpdate?.enabled && state.selfUpdate.has_update &&
    !!state.selfUpdate.latest_version && !state.selfUpdateDismissed && !state.app?.auto_update_running;

  useEffect(() => {
    if (previousStep.current === state.screen.step) return;
    previousStep.current = state.screen.step;
    if (scroll.current) scroll.current.scrollTop = 0;
    scroll.current?.querySelector<HTMLElement>('[data-screen-title]')?.focus({ preventScroll: true });
  }, [state.screen.step]);

  useEffect(() => {
    if (dialog.open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Enter' || event.defaultPrevented || event.isComposing) return;
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      const target = event.target;
      if (target instanceof Element && target.closest(
        'button, a, input, textarea, select, summary, [role="button"], [role="switch"], [role="radio"], [role="checkbox"]',
      )) {
        return;
      }
      const { screen, download, verified } = state;
      if (screen.step === 'environment' && environmentPassed(screen)) {
        event.preventDefault();
        installer.enterDownload();
      } else if (screen.step === 'download' && download.status === 'complete') {
        event.preventDefault();
        void installer.verify();
      } else if (screen.step === 'verify' && !screen.checking && verified) {
        event.preventDefault();
        void installer.install();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [dialog.open, installer, state]);

  async function copyLog() {
    try {
      const text = await installer.readLog() || msg.notices.noLog;
      try {
        await navigator.clipboard.writeText(text);
        installer.notify('success', msg.notices.logCopied);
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
      if (target instanceof Element && target.closest('input, textarea, .selectable, .error-card, .file-directory p, .check-copy p, .local-pkg-banner p')) {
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
            <span>{msg.brandSubtitle}</span>
          </div>
        </div>
        <div className="app-bar-actions">
          {showSelfUpdate && state.selfUpdate?.latest_version && (
            <div className="appbar-update-pill" role="status">
              <span className="update-pill-dot" aria-hidden="true" />
              <span className="update-pill-text">
                {msg.updatePillLabel} <strong className="digits">v{state.selfUpdate.latest_version}</strong>
              </span>
              <button type="button" className="update-pill-cta" onClick={() => void installer.openRepoUrl('website')}>
                {msg.updatePillCta}
              </button>
              <button type="button" className="update-pill-close" aria-label={msg.updatePillCloseAria}
                onClick={() => installer.dismissSelfUpdate()}>
                <Dismiss16Regular />
              </button>
            </div>
          )}
          {installer.demo && <Badge appearance="tint" color="informative">{msg.demoBadge}</Badge>}
          <Button appearance="subtle" size="small" className="topbar-btn lang-quick-btn"
            aria-label={msg.langQuickSwitchAria} disabled={!canOpenSettings}
            onClick={() => void installer.quickToggleLanguage()}>
            {msg.langQuickSwitch}
          </Button>
          <Button {...restoreFocus} appearance="subtle" size="small" className="topbar-btn"
            disabled={!canOpenSettings}
            onClick={() => setDialog({ entry: 'settings', open: true })}>{msg.settingsBtn}</Button>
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
                    <Button appearance="transparent" icon={<Dismiss16Regular />} aria-label={msg.closeNoticeAria}
                      onClick={() => installer.dismissNotice()} />
                  } />
                </MessageBar>
              )}
            </div>
          </div>
          <Footer state={state} installer={installer} copyLog={() => void copyLog()} />
        </main>
      </div>
      {state.draggingFile && (
        <div className="drop-overlay" role="status">
          <div className="drop-overlay-card">
            <span className="screen-emblem" aria-hidden="true"><Box24Regular /></span>
            <strong>{msg.drop.title}</strong>
            <p>{msg.drop.subtitle}</p>
          </div>
        </div>
      )}
      <SettingsDialog open={dialog.open} entry={dialog.entry} installer={installer} state={state}
        log={log} onClose={() => setDialog((current) => ({ ...current, open: false }))} />
      <ConfirmCloseDialog open={state.screen.step === 'install' && state.screen.confirmClose}
        installer={installer} locale={state.locale} />
    </FluentProvider>
  );
}

function ConfirmCloseDialog({ open, installer, locale }: { open: boolean; installer: Installer; locale: Locale }) {
  const msg = t(locale).confirmClose;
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
              <span>{msg.title}</span>
            </span>
          </DialogTitle>
          <DialogContent className="confirm-content">
            <p>{msg.body}</p>
          </DialogContent>
          <DialogActions>
            <Button appearance="secondary" onClick={() => installer.cancelCloseConfirm()}>{msg.cancel}</Button>
            <Button appearance="primary" onClick={() => installer.confirmCloseAndInstall()}>{msg.confirm}</Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
