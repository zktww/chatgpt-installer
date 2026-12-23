import {
  Badge, Button, Checkbox, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, Field,
  Input, MessageBar, MessageBarBody, Radio, RadioGroup, Spinner, Switch,
} from '@fluentui/react-components';
import {
  Alert24Regular, ArrowClockwise24Regular, Delete24Regular, FolderOpen24Regular, LocalLanguage24Regular,
} from '@fluentui/react-icons';
import { useEffect, useRef, useState } from 'react';
import { appError } from './backend';
import { DiagnosticsPanel } from './DiagnosticsPanel';
import { FeedbackPreview } from './FeedbackPreview';
import type { AutoMode, Diagnostics } from './backend';
import { t } from './i18n';
import type { LanguagePref } from './i18n';
import type { Installer, InstallerState } from './installer';

import { ToolsPane } from './ToolsPane';
import type { ToolPage } from './ToolsPane';

type SettingsPage = ToolPage | 'diagnose' | 'settings' | 'directory' | 'autoUpdate' | 'uninstall' | 'log';
export type DialogEntry = Extract<SettingsPage, 'settings' | 'directory' | 'log' | 'upgrade' | 'diagnose' | 'uninstall'>;

type EntryProps = {
  entry: DialogEntry; installer: Installer; state: InstallerState; onClose: () => void;
};

export function SettingsDialog({ open, ...props }: EntryProps & { open: boolean }) {
  const [busy, setBusy] = useState(false);
  return (
    <Dialog open={open} inertTrapFocus onOpenChange={(_, data) => {
      if (!data.open && !busy) props.onClose();
    }}>
      <DialogSurface className="settings-surface">
        <SettingsBody {...props} busy={busy} setBusy={setBusy} />
      </DialogSurface>
    </Dialog>
  );
}

function SettingsBody({ entry, installer, state, onClose, busy, setBusy }: EntryProps & {
  busy: boolean; setBusy: (busy: boolean) => void;
}) {
  const msg = t(state.locale);
  const s = msg.settings;
  const [page, setPage] = useState<SettingsPage>(entry);
  const [lastReport, setLastReport] = useState<Diagnostics>();
  const [path, setPath] = useState(state.directory ?? '');
  const [days, setDays] = useState(1);
  const [mode, setMode] = useState<AutoMode>('off');
  const [uninstallConfirmed, setUninstallConfirmed] = useState(false);
  const [error, setError] = useState('');
  const [loadingAuto, setLoadingAuto] = useState(entry === 'settings' && state.autoUpdate === null);
  const titleRef = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    setPage(entry);
    setError('');
  }, [entry]);

  useEffect(() => {
    if (!path && state.directory) setPath(state.directory);
  }, [path, state.directory]);

  useEffect(() => {
    if (page === 'directory' || page === 'log') return;
    const frame = requestAnimationFrame(() => {
      titleRef.current?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [page]);

  useEffect(() => {
    if (entry !== 'settings') return;
    let active = true;
    void installer.loadAutoUpdate().catch((problem: unknown) => {
      if (active) setError(appError(problem).message);
    }).finally(() => {
      if (active) setLoadingAuto(false);
    });
    return () => { active = false; };
  }, [entry, installer]);

  function navigate(next: SettingsPage) {
    setError('');
    if (next === 'settings') setLastReport(undefined);
    if (next === 'directory') setPath(state.directory ?? '');
    if (next === 'autoUpdate') {
      setMode(state.autoUpdate?.mode ?? 'off');
      setDays(state.autoUpdate?.days ?? 1);
    }
    if (next === 'uninstall') setUninstallConfirmed(false);
    setPage(next);
  }

  function back() {
    if (entry === 'settings' && page !== 'settings') navigate('settings');
    else onClose();
  }

  async function saveDirectory(value?: string) {
    setError('');
    setBusy(true);
    try {
      if (await installer.changeDirectory(value)) {
        if (entry === 'settings' && state.screen.step === 'welcome') navigate('settings');
        else onClose();
      }
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  async function toggleKeepMsix(enabled: boolean) {
    setError('');
    setBusy(true);
    try {
      await installer.toggleKeepMsix(enabled);
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  async function saveAutoUpdate() {
    setError('');
    setBusy(true);
    try {
      await installer.saveAutoUpdate(mode, days);
      navigate('settings');
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  async function toggleSelfUpdate(enabled: boolean) {
    setError('');
    setBusy(true);
    try {
      await installer.toggleSelfUpdateCheck(enabled);
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  async function changeLanguage(pref: LanguagePref) {
    if (pref === state.languagePref) return;
    setError('');
    setBusy(true);
    try {
      await installer.setLanguage(pref);
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  if (page === 'log') {
    return <FeedbackPreview {...{ installer, state, busy, setBusy }} report={lastReport}
      onBack={lastReport ? () => navigate('diagnose') : onClose} />;
  }

  if (page === 'diagnose') {
    return <DiagnosticsPanel {...{ installer, state, busy, setBusy, titleRef }}
      initialReport={lastReport}
      onPreview={report => { setLastReport(report); navigate('log'); }}
      onBack={back} backLabel={entry === 'settings' ? s.back : msg.footer.close} onClose={onClose} />;
  }

  const modeOptions: { value: AutoMode; name: string; desc: string }[] = [
    { value: 'off', ...s.modes.off },
    { value: 'notify', ...s.modes.notify },
    { value: 'auto', ...s.modes.auto },
  ];
  const autoLabel = state.autoUpdate && modeOptions.find((option) => option.value === state.autoUpdate?.mode)?.name;
  const brokenTask = state.autoUpdate && state.autoUpdate.mode !== 'off' && !state.autoUpdate.task_ok;
  const selfEnabled = state.selfUpdate?.enabled ?? state.app?.check_self_update ?? true;
  const selfHasUpdate = selfEnabled && !!state.selfUpdate?.has_update && !!state.selfUpdate.latest_version;
  const selfLatest = state.selfUpdate?.latest_version;

  return (
    <DialogBody>
      <DialogTitle data-screen-title tabIndex={-1} ref={titleRef}>{s.titles[page]}</DialogTitle>
      <DialogContent className="settings-content" key={page}>
        {page === 'settings' && (
          <div className="settings-list">
            <div className="tool-nav">
              {(['diagnose', 'cache', 'history'] as const).map(id => (
                <Button size="small" key={id} disabled={busy} onClick={() => navigate(id)}>{s.titles[id]}</Button>
              ))}
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><FolderOpen24Regular aria-hidden="true" /></span>
              <div>
                <h3>{s.dirRowTitle}</h3>
                <p title={state.directory ?? undefined}>
                  {state.directory ?? msg.download.noDir}{state.keepMsix ? s.keepSuffix : ''}
                </p>
              </div>
              <Button size="small" onClick={() => navigate('directory')}>{s.changeDirBtn}</Button>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><ArrowClockwise24Regular aria-hidden="true" /></span>
              <div>
                <h3>{s.autoRowTitle}</h3>
                <p>{loadingAuto ? s.reading : (autoLabel ?? s.configureTask)}{brokenTask ? s.taskMissing : ''}</p>
              </div>
              <Button size="small" disabled={loadingAuto || !!state.app?.cross_account_admin} onClick={() => navigate('autoUpdate')}>{s.changeModeBtn}</Button>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><Alert24Regular aria-hidden="true" /></span>
              <div>
                <div className="setting-title-inline">
                  <h3>{s.selfRowTitle}</h3>
                  {state.selfUpdate?.status === 'failed' && <Badge appearance="tint" color="warning" size="small">{s.checkFailed}</Badge>}
                  {selfEnabled && selfLatest && selfLatest === state.selfUpdate?.current_version &&
                    <Badge appearance="tint" color="success" size="small">{s.selfCurrent}</Badge>}
                  {selfHasUpdate && selfLatest && (
                    <Badge appearance="tint" color="brand" size="small" className="digits">{s.availableSuffix(selfLatest)}</Badge>
                  )}
                </div>
                <p className="digits">
                  {selfEnabled ? s.selfOnDesc(state.app?.version) : s.selfOffDesc}
                </p>
              </div>
              <div className="setting-inline-actions">
                <Button size="small" disabled={busy} onClick={() => navigate('upgrade')}>
                  {selfHasUpdate ? s.getUpdateBtn : s.checkHelper}
                </Button>
                <Switch
                  aria-label={s.selfRowTitle}
                  checked={selfEnabled}
                  disabled={busy}
                  onChange={(_, data) => void toggleSelfUpdate(data.checked)}
                />
              </div>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><LocalLanguage24Regular aria-hidden="true" /></span>
              <div>
                <h3>{s.langRowTitle}</h3>
                <p>{s.langRowDesc}</p>
              </div>
              <div className="lang-segmented" role="group" aria-label={s.langRowTitle}>
                {([
                  ['auto', s.langAuto],
                  ['zh', s.langZh],
                  ['en', s.langEn],
                ] as const).map(([val, label]) => (
                  <button
                    key={val}
                    type="button"
                    className="lang-seg-btn"
                    data-active={state.languagePref === val || undefined}
                    disabled={busy}
                    onClick={() => void changeLanguage(val)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="danger"><Delete24Regular aria-hidden="true" /></span>
              <div><h3>{s.uninstallRowTitle}</h3><p>{s.uninstallRowDesc}</p></div>
              <Button size="small" disabled={state.screen.step !== 'welcome' && state.screen.step !== 'error'}
                onClick={() => navigate('uninstall')}>
                {s.uninstallEntryBtn}
              </Button>
            </div>
          </div>
        )}
        {(page === 'history' || page === 'cache' || page === 'upgrade') && (
          <ToolsPane {...{ page, installer, state, busy, setBusy, onClose }} />
        )}
        {page === 'directory' && (
          <>
            <p>{s.dirPageDesc}</p>
            <form id="directory-form" onSubmit={(event) => {
              event.preventDefault();
              if (path.trim() && !busy) void saveDirectory(path);
            }}>
              <Field label={s.saveLocationLabel}>
                <Input value={path} placeholder={'D:\\Downloads'} autoFocus disabled={busy}
                  onChange={(_, data) => setPath(data.value)} />
              </Field>
            </form>
            {!installer.demo && (
              <div className="dir-action-row">
                <Button appearance="secondary" disabled={busy} onClick={() => void saveDirectory()}>
                  {s.browseBtn}
                </Button>
                <Button appearance="subtle" disabled={busy} onClick={() => void installer.openDirectory()}>
                  {s.openFolderBtn}
                </Button>
              </div>
            )}
            <div className="surface keep-msix-card">
              <div>
                <strong>{s.keepMsixTitle}</strong>
                <p>{s.keepMsixDesc}</p>
              </div>
              <Switch
                aria-label={s.keepMsixTitle}
                checked={state.keepMsix}
                disabled={busy}
                onChange={(_, data) => void toggleKeepMsix(data.checked)}
              />
            </div>
          </>
        )}
        {page === 'autoUpdate' && (
          <>
            <p>{s.autoPageDesc}</p>
            <RadioGroup value={mode} aria-label={s.autoGroupAria} disabled={busy}
              onChange={(_, data) => setMode(data.value as AutoMode)}>
              {modeOptions.map((option) => (
                <Radio key={option.value} value={option.value} label={
                  <span className="mode-label"><strong>{option.name}</strong><span>{option.desc}</span></span>
                } />
              ))}
            </RadioGroup>
            {mode !== 'off' && <RadioGroup layout="horizontal" value={String(days)} disabled={busy}
              aria-label={state.locale === 'zh' ? '检查周期' : 'Check interval'}
              onChange={(_, data) => setDays(Number(data.value))}>
              {[1, 3, 7].map(d => <Radio key={d} value={String(d)} label={state.locale === 'zh'
                ? (d === 1 ? '每天' : '每 ' + d + ' 天') : (d === 1 ? 'Daily' : 'Every ' + d + ' days')} />)}
            </RadioGroup>}
          </>
        )}
        {page === 'uninstall' && (
          <>
            <p>{s.uninstallPageDesc}</p>
            <Checkbox checked={uninstallConfirmed} onChange={(_, data) => setUninstallConfirmed(data.checked === true)}
              label={s.uninstallConfirmedLabel} />
          </>
        )}
        {error && <MessageBar intent="error"><MessageBarBody>{error}</MessageBarBody></MessageBar>}
      </DialogContent>
      {page === 'settings' ? (
        <div className="settings-custom-footer">
          <div className="settings-footer-links">
            {state.app?.version && (
              <>
                <span className="digits">v{state.app.version}</span>
                <span aria-hidden="true">·</span>
              </>
            )}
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
          <div className="settings-custom-footer-right">
            {busy && <Spinner size="extra-tiny" aria-label={s.savingAria} />}
            <Button appearance="primary" onClick={onClose}>{s.done}</Button>
          </div>
        </div>
      ) : (
        <DialogActions>
          {busy && <Spinner size="extra-tiny" aria-label={s.savingAria} />}
          <Button appearance="secondary" disabled={busy} onClick={back}>
            {entry === 'settings' ? s.back : s.cancel}
          </Button>
          {page === 'directory' && (
            <Button appearance="primary" type="submit" form="directory-form" disabled={busy || !path.trim()}>
              {s.save}
            </Button>
          )}
          {page === 'autoUpdate' && (
            <Button appearance="primary" disabled={busy || (mode === state.autoUpdate?.mode && days === (state.autoUpdate.days ?? 1) && !brokenTask)}
              onClick={() => void saveAutoUpdate()}>{s.save}</Button>
          )}
          {page === 'uninstall' && (
            <Button appearance="primary" className="danger-button" disabled={!uninstallConfirmed} onClick={() => {
              onClose();
              void installer.uninstall(uninstallConfirmed);
            }}>{s.confirmUninstall}</Button>
          )}
        </DialogActions>
      )}
    </DialogBody>
  );
}
