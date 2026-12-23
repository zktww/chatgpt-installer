import {
  Badge, Button, createDarkTheme, createLightTheme, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface,
  DialogTitle, FluentProvider, MessageBar, MessageBarActions, MessageBarBody, useRestoreFocusTarget,
} from '@fluentui/react-components';
import type { BrandVariants } from '@fluentui/react-components';
import {
  Box24Regular, Checkmark16Regular, Dismiss16Regular, Warning16Regular, Warning24Regular,
} from '@fluentui/react-icons';
import { lazy, Suspense, useEffect, useRef, useState, useSyncExternalStore } from 'react';
import type { ReactNode } from 'react';
import appIcon from './assets/app-icon.png';
import { t } from './i18n';
import type { Locale } from './i18n';
import { ScreenContent, stepIds } from './Screens';
import type { DialogEntry } from './SettingsDialog';
import { environmentPassed, homeAction, needsVersionReview } from './installer';
import type { Installer, InstallerState } from './installer';

const SettingsDialog = lazy(async () => ({ default: (await import('./SettingsDialog')).SettingsDialog }));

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
  const steps = state.mode === 'download' ? stepIds.filter(id => id !== 'install' && id !== 'complete') : stepIds;
  const currentIndex = steps.findIndex(id => id === current);
  return (
    <aside className="sidebar">
      <nav aria-labelledby="steps-label">
        <h2 id="steps-label">{msg.workflowTitle}</h2>
        <ol className="step-list">
          {steps.map((id, index) => {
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

function Footer({ state, installer, openDialog }: {
  state: InstallerState; installer: Installer; openDialog: (entry: DialogEntry) => void;
}) {
  const { screen, app, download, locale, launchStatus } = state;
  const msg = t(locale).footer;
  const diagnose = () => openDialog('diagnose');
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
      const primary = homeAction(state);
      const label = {
        resume: t(locale).welcome.resumeTask, open: msg.openChatGPT, update: msg.startUpdate,
        guided: msg.guided, install: msg.startInstall,
      }[primary];
      const run = () => {
        if (primary === 'resume') return installer.resumeTask();
        if (primary === 'open') return installer.launch();
        return installer.begin(primary === 'guided' ? 'guided' : 'quick');
      };
      const locked = !state.ready || !!app?.auto_update_running || launchStatus === 'pending';
      if (app?.auto_update_running) status = msg.scheduledRunning;
      else if (launchStatus === 'failed' || primary === 'open' || primary === 'guided') {
        status = <Button appearance="subtle" size="small" disabled={locked}
          onClick={diagnose}>{t(locale).settings.titles.diagnose}</Button>;
      } else if (primary !== 'resume') {
        status = <Button appearance="subtle" size="small" disabled={locked} title={msg.welcomeHint}
          onClick={() => void installer.begin('guided')}>{msg.guided}</Button>;
      }
      actions = <>
        <Button appearance="secondary" disabled={locked}
          onClick={() => void installer.pickLocalPackage()}>
          {msg.installLocal}
        </Button>
        <Button appearance="secondary" disabled={locked}
          onClick={() => void installer.begin('download')}>{msg.downloadOnly}</Button>
        {next(launchStatus === 'pending' ? msg.launching : label, () => void run(), locked)}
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
      if (state.mode === 'download' && state.verified) {
        status = msg.allChecksPassed;
        actions = <><Button appearance="subtle" onClick={() => installer.home()}>{msg.backHome}</Button>
          {next(msg.openFolder, () => void installer.openDirectory())}</>;
        break;
      }
      status = screen.checking ? msg.verifying : msg.allChecksPassed;
      actions = <>{back(screen.checking)}{next(needsVersionReview(state) ? msg.installAnyway : msg.install,
        () => void installer.install(), !state.verified)}</>;
      break;
    case 'install':
    case 'uninstall':
      if (screen.step === 'install' && screen.elevation === 'scope') {
        actions = <>
          <Button appearance="subtle" onClick={() => installer.cancelElevation()}>{msg.cancel}</Button>
          <Button onClick={() => void installer.chooseScope('machine')}>{msg.provision}</Button>
          <Button appearance="primary" className="primary-cta" onClick={() => void installer.chooseScope('user')}>{msg.personal}</Button>
        </>;
        break;
      }
      status = screen.elevation === 'machine' ? msg.machineScope : screen.elevation === 'repair' ? msg.repair : screen.elevation ? msg.needAdmin
        : (screen.step === 'install' && screen.confirmClose) ? msg.confirmCloseStatus
        : msg.keepWindowOpen;
      if (screen.elevation === 'needed' || screen.elevation === 'repair' || screen.elevation === 'machine') {
        actions = <>
          <Button appearance="secondary" onClick={() => installer.cancelElevation()}>{msg.cancel}</Button>
          <Button appearance="primary" className="primary-cta" onClick={() => void installer.elevate()}>
            {screen.elevation === 'machine' ? msg.provision : msg.continueBtn}
          </Button>
        </>;
      }
      break;
    case 'complete':
      if (screen.provisionedOnly || app?.cross_account_admin) {
        actions = <Button appearance="primary" className="primary-cta" onClick={() => void installer.exit()}>{msg.close}</Button>;
      } else {
        if (launchStatus === 'failed' || screen.warnings.length) {
          status = <Button size="small" disabled={launchStatus === 'pending'} onClick={diagnose}>{t(locale).settings.titles.diagnose}</Button>;
        } else if (launchStatus === 'idle') status = <CloseCountdown installer={installer} locale={locale} />;
        actions = <>
          <Button appearance="secondary" onClick={() => void installer.exit()}>{msg.close}</Button>
          {next(launchStatus === 'pending' ? msg.launching : msg.launchChatGPT, () => void installer.launch(), launchStatus === 'pending')}
        </>;
      }
      break;
    case 'uninstalled':
      actions = <Button appearance="primary" className="primary-cta" onClick={() => installer.home()}>{msg.backHome}</Button>;
      break;
    case 'error': {
      if (screen.source === 'uninstall') {
        actions = <>
          <Button appearance="subtle" onClick={() => installer.home()}>{msg.backHome}</Button>
          {next(msg.reviewUninstall, () => openDialog('uninstall'))}
        </>;
        break;
      }
      const label = { recheck: msg.checkAgain, retry: msg.retry, reverify: msg.reverify, redownload: msg.redownload, repick: msg.changeLocal }[screen.recovery];
      actions = <>
        <Button appearance="subtle" disabled={!state.ready} onClick={() => installer.back()}>
          {msg.backHome}
        </Button>
        {screen.recovery === 'reverify' && state.localPackage && (
          <Button onClick={() => void installer.pickLocalPackage()}>{msg.changeLocal}</Button>
        )}
        {next(label, () => void screen.retry())}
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
  const restoreFocus = useRestoreFocusTarget();
  const scroll = useRef<HTMLDivElement>(null);
  const previousStep = useRef(state.screen.step);

  // A fast native startup can finish before createRoot commits the first footer.
  useEffect(() => { void installer.start(); }, [installer]);
  const canOpenSettings = state.ready && state.launchStatus !== 'pending' && !state.app?.auto_update_running && (
    state.screen.step === 'welcome' || (state.screen.step === 'environment' && (state.screen.checks !== null || !!state.screen.error)) ||
    state.screen.step === 'error' || state.screen.step === 'uninstalled' ||
    (state.screen.step === 'download' && state.download.status === 'paused') ||
    (state.screen.step === 'verify' && !state.screen.checking)
  );
  const openDialog = (entry: DialogEntry) => setDialog({ entry, open: true });
  const reviewUninstall = state.screen.step === 'welcome' && state.screen.reviewUninstall;
  useEffect(() => {
    if (reviewUninstall) setDialog({ entry: 'uninstall', open: true });
  }, [reviewUninstall]);
  const needsHelp = state.screen.step === 'error' || (state.screen.step === 'environment'
    && (state.screen.error || state.screen.checks?.some(check => check.status === 'fail')));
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
      if (event.key !== 'Enter' || event.defaultPrevented || event.isComposing || event.repeat) return;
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
      } else if (screen.step === 'verify' && !screen.checking && verified && state.mode !== 'download' && !needsVersionReview(state)) {
        event.preventDefault();
        void installer.install();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [dialog.open, installer, state]);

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
              <button type="button" className="update-pill-cta" disabled={!canOpenSettings}
                onClick={() => openDialog('upgrade')}>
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
            onClick={() => openDialog('settings')}>{msg.settingsBtn}</Button>
        </div>
      </header>
      <div className="app-layout">
        <Sidebar state={state} installer={installer} />
        <main className="workspace">
          <div className="workspace-scroll" ref={scroll}>
            <div className="workspace-content">
              <ScreenContent state={state} installer={installer} editDirectory={() => openDialog('directory')} />
              {needsHelp && (
                <div className="support-actions">
                  {state.ready && <Button size="small" onClick={() => openDialog('diagnose')}>{msg.settings.titles.diagnose}</Button>}
                  <Button size="small" onClick={() => openDialog('log')}>{msg.feedbackPreview.title}</Button>
                </div>
              )}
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
          <Footer state={state} installer={installer} openDialog={openDialog} />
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
      {dialog.open && (
        <Suspense fallback={null}>
          <SettingsDialog open entry={dialog.entry} installer={installer} state={state}
            onClose={() => setDialog((current) => ({ ...current, open: false }))} />
        </Suspense>
      )}
      <ConfirmCloseDialog machine={state.screen.step === 'install' && state.screen.scope === 'machine'} open={state.screen.step === 'install' && state.screen.confirmClose}
        installer={installer} locale={state.locale} />
    </FluentProvider>
  );
}

function ConfirmCloseDialog({ open, machine, installer, locale }: { open: boolean; machine: boolean; installer: Installer; locale: Locale }) {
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
            <p>{machine ? msg.machineBody : msg.body}</p>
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
