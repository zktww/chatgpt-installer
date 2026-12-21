import {
  Button, DialogActions, DialogBody, DialogContent, DialogTitle, MessageBar, MessageBarBody, Skeleton, SkeletonItem, Spinner,
} from '@fluentui/react-components';
import {
  CheckmarkCircle20Regular, ChevronDown16Regular, ErrorCircle20Regular, ErrorCircle24Regular, ShieldCheckmark24Regular, Warning20Regular,
} from '@fluentui/react-icons';
import { useEffect, useState } from 'react';
import type { Ref } from 'react';
import { appError } from './backend';
import type { Diagnostics, EnvironmentCheck } from './backend';
import { t } from './i18n';
import type { Installer, InstallerState } from './installer';
import { diagnosticContext } from './feedback';
import './diagnostics.css';

type Props = {
  installer: Installer;
  state: InstallerState;
  initialReport?: Diagnostics;
  titleRef: Ref<HTMLHeadingElement>;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onPreview: (report: Diagnostics) => void;
  onBack: () => void;
  backLabel: string;
  onClose: () => void;
};

const statusIcons = { ok: CheckmarkCircle20Regular, warn: Warning20Regular, fail: ErrorCircle20Regular };

export function DiagnosticsPanel({
  installer, state, initialReport, titleRef, busy, setBusy, onPreview, onBack, backLabel, onClose,
}: Props) {
  const msg = t(state.locale);
  const copy = msg.diagnostics;
  const [report, setReport] = useState(initialReport);
  const [checking, setChecking] = useState(!initialReport);
  const [error, setError] = useState('');
  const [folderError, setFolderError] = useState('');

  // A read-only scan may finish after the user leaves the dialog. Only a
  // directory change needs to lock navigation while it is being saved.
  useEffect(() => {
    if (!checking) return;
    let active = true;
    void installer.tools({ action: 'diagnose' }).then(result => {
      if (!active) return;
      if ('checks' in result && result.checks.length) setReport(result);
      else setError(copy.empty);
    }).catch(problem => {
      const fault = appError(problem);
      if (active) setError([fault.message, fault.hint].filter(Boolean).join(' ') || copy.empty);
    }).finally(() => {
      if (active) setChecking(false);
    });
    return () => { active = false; };
  }, [checking, installer, copy.empty]);

  function recheck() {
    setReport(undefined);
    setError('');
    setFolderError('');
    setChecking(true);
  }

  async function changeFolder(path: string) {
    setBusy(true);
    setFolderError('');
    try {
      if (await installer.changeDirectory(path)) onClose();
    } catch (problem) {
      const fault = appError(problem);
      setFolderError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  // Keep the original report intact for the feedback preview.
  const checks = report?.checks ?? [];
  const failed = checks.filter(c => c.status === 'fail');
  const warnings = checks.filter(c => c.status === 'warn');
  const passed = checks.filter(c => c.status === 'ok');
  const blocked = !!error || report?.ok === false || failed.length > 0;
  const suggestion = state.screen.step === 'welcome' ? report?.suggestion : null;
  const SummaryIcon = blocked ? ErrorCircle24Regular : ShieldCheckmark24Regular;

  function row(item: EnvironmentCheck) {
    const Icon = statusIcons[item.status];
    return (
      <li key={item.id} data-status={item.status}>
        <span className="diagnostics-icon" role="img" aria-label={msg.checkStatus[item.status]}>
          <Icon aria-hidden="true" />
        </span>
        <strong>{item.title}</strong>
        <p>{item.detail}</p>
        {item.id === 'disk' && suggestion && <div className="diagnostics-folder">
          <span>{copy.folder} · {suggestion}</span>
          <Button size="small" disabled={busy} onClick={() => void changeFolder(suggestion)}>{copy.useFolder}</Button>
          {folderError && <MessageBar intent="error"><MessageBarBody>{folderError}</MessageBarBody></MessageBar>}
        </div>}
      </li>
    );
  }

  const passedList = <ul className="diagnostics-list selectable">{passed.map(row)}</ul>;
  return (
    <DialogBody className="diagnostics-body">
      <DialogTitle data-screen-title tabIndex={-1} ref={titleRef} action={
        <Button disabled={busy || checking} onClick={recheck}>{msg.footer.recheck}</Button>
      }>{msg.settings.titles.diagnose}</DialogTitle>
      <div className="diagnostics-summary" role="status" aria-atomic="true"
        data-tone={checking ? 'checking' : blocked ? 'danger' : 'success'}>
        {checking ? <Spinner size="tiny" label={copy.loading} /> : <>
          <SummaryIcon aria-hidden="true" />
          <strong>{error ? copy.unavailable : blocked ? copy.blocked : copy.clear}</strong>
          {report && <span className="diagnostics-counts digits">
            {failed.length > 0 && <span>{copy.failed(failed.length)}</span>}
            {warnings.length > 0 && <span>{copy.warnings(warnings.length)}</span>}
            <span>{copy.passed(passed.length)}</span>
          </span>}
        </>}
      </div>
      <DialogContent className="diagnostics-content" aria-label={copy.results} aria-busy={checking}
        key={checking ? 'loading' : 'result'}>
        {checking && <Skeleton aria-hidden="true">
          {Array.from({ length: 10 }, (_, i) => <SkeletonItem key={i} size={12} />)}
        </Skeleton>}
        {error && <p role="alert">{error}</p>}
        {failed.length + warnings.length > 0 && <ul className="diagnostics-list diagnostics-issues selectable">
          {failed.map(row)}
          {warnings.map(row)}
        </ul>}
        {passed.length > 0 && (blocked ? (
          <details className="diagnostics-passed">
            <summary>{copy.passedGroup(passed.length)}<ChevronDown16Regular aria-hidden="true" /></summary>
            {passedList}
          </details>
        ) : passedList)}
        {report?.installer_kind && <details className="diagnostics-passed">
          <summary>{state.locale === 'zh' ? '助手版本与部署记录' : 'Helper and deployment details'}<ChevronDown16Regular aria-hidden="true" /></summary>
          <div className="diagnostics-context selectable">
            <strong>ChatGPT Installer v{report.installer}</strong>
            {diagnosticContext(state.locale === 'zh', report).map(line => <div key={line}>{line}</div>)}
          </div>
        </details>}
      </DialogContent>
      <DialogActions className="diagnostics-actions" fluid>
        <Button disabled={busy || !report} onClick={() => report && onPreview(report)}>{msg.feedbackPreview.title}</Button>
        <Button appearance="primary" disabled={busy} onClick={onBack}>{backLabel}</Button>
      </DialogActions>
    </DialogBody>
  );
}
