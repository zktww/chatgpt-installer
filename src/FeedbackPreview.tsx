import {
  Button, DialogActions, DialogBody, DialogContent, DialogTitle, Field, MessageBar, MessageBarBody, Select, Textarea,
} from '@fluentui/react-components';
import { useRef, useState } from 'react';
import type { Diagnostics } from './backend';
import { feedbackSummary } from './feedback';
import { t } from './i18n';
import type { Installer, InstallerState } from './installer';

type Scope = 'summary' | 'session' | 'history' | 'report';
type Props = {
  installer: Installer; state: InstallerState; report?: Diagnostics;
  busy: boolean; setBusy: (busy: boolean) => void; onBack: () => void;
};

export function FeedbackPreview({ installer, state, report, busy, setBusy, onBack }: Props) {
  const msg = t(state.locale);
  const labels = msg.feedbackPreview;
  const field = useRef<HTMLTextAreaElement>(null);
  const [scope, setScope] = useState<Scope>('summary');
  const [drafts, setDrafts] = useState<Partial<Record<Scope, string>>>(() => ({
    summary: feedbackSummary(state, report),
  }));
  const [status, setStatus] = useState<'copied' | 'manual' | 'unavailable'>();
  const text = drafts[scope] ?? '';

  async function select(next: Scope) {
    if (busy) return;
    setStatus(undefined);
    if (drafts[next] !== undefined) return setScope(next);
    if (next === 'report' && report) {
      setDrafts({ ...drafts, report: JSON.stringify(report, null, 2) });
      return setScope(next);
    }
    if (next !== 'session' && next !== 'history') return;
    setBusy(true);
    try {
      const log = await installer.readLog(next === 'session');
      if (!log.trim()) return setStatus('unavailable');
      setDrafts({ ...drafts, [next]: drafts.summary + '\n\n' + log.replace(/\r\n?/g, '\n') });
      setScope(next);
    } catch {
      setStatus('unavailable');
    } finally { setBusy(false); }
  }

  async function copy() {
    setBusy(true);
    try {
      await navigator.clipboard.writeText(text);
      setStatus('copied');
    } catch {
      setStatus('manual');
      field.current?.focus();
      field.current?.select();
    } finally { setBusy(false); }
  }

  return (
    <DialogBody>
      <DialogTitle>{labels.title}</DialogTitle>
      <DialogContent className="settings-content feedback-preview">
        <p>{labels.privacy}</p>
        <Field label={labels.scope}>
          <Select value={scope} disabled={busy} onChange={(_, data) => void select(data.value as Scope)}>
            <option value="summary">{labels.summary}</option>
            <option value="session">{labels.session}</option>
            <option value="history">{labels.history}</option>
            {report && <option value="report">{labels.report}</option>}
          </Select>
        </Field>
        <Field label={labels.edit}>
          <Textarea textarea={{ ref: field, spellCheck: false }} resize="vertical" value={text} readOnly={busy}
            rows={8} onChange={(_, data) => {
              setDrafts({ ...drafts, [scope]: data.value });
              setStatus(undefined);
            }} />
        </Field>
        {status && <MessageBar intent={status === 'copied' ? 'success' : 'warning'}>
          <MessageBarBody>{labels[status]}</MessageBarBody>
        </MessageBar>}
      </DialogContent>
      <DialogActions>
        <Button disabled={busy} onClick={onBack}>{report ? msg.settings.back : msg.footer.close}</Button>
        <Button appearance="primary" disabled={busy || !text.trim()} onClick={() => void copy()}>{labels.copy}</Button>
      </DialogActions>
    </DialogBody>
  );
}
