import {
  Button, Checkbox, Dialog, DialogActions, DialogBody, DialogContent, DialogSurface, DialogTitle, Field,
  Input, MessageBar, MessageBarBody, Radio, RadioGroup, Spinner, Textarea,
} from '@fluentui/react-components';
import { ArrowClockwise24Regular, Delete24Regular, FolderOpen24Regular } from '@fluentui/react-icons';
import { useEffect, useState } from 'react';
import { appError } from './backend';
import type { AutoMode } from './backend';
import type { Installer, InstallerState } from './installer';

type SettingsPage = 'settings' | 'directory' | 'autoUpdate' | 'uninstall' | 'log';
export type DialogEntry = Extract<SettingsPage, 'settings' | 'directory' | 'log'>;

const titles: Record<SettingsPage, string> = {
  settings: '设置', directory: '更改下载目录', autoUpdate: '定时自动更新', uninstall: '卸载 ChatGPT 桌面版', log: '诊断日志',
};

const modes = [
  { value: 'off', name: '关闭', description: '打开安装助手时检查更新。' },
  { value: 'notify', name: '有新版时提醒我', description: '发现新版后打开安装助手，由你决定是否更新。' },
  { value: 'auto', name: '自动下载并安装', description: '在后台为当前用户更新。应用运行中或需要管理员权限时会改为提醒。' },
] as const;

type EntryProps = {
  entry: DialogEntry; installer: Installer; state: InstallerState; log: string; onClose: () => void;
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

function SettingsBody({ entry, installer, state, log, onClose, busy, setBusy }: EntryProps & {
  busy: boolean; setBusy: (busy: boolean) => void;
}) {
  const [page, setPage] = useState<SettingsPage>(entry);
  const [path, setPath] = useState(state.directory ?? '');
  const [mode, setMode] = useState<AutoMode>('off');
  const [removeData, setRemoveData] = useState(false);
  const [error, setError] = useState('');
  const [loadingAuto, setLoadingAuto] = useState(entry === 'settings' && state.autoUpdate === null);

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
    if (next === 'directory') setPath(state.directory ?? '');
    if (next === 'autoUpdate') setMode(state.autoUpdate?.mode ?? 'off');
    if (next === 'uninstall') setRemoveData(false);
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

  async function saveAutoUpdate() {
    setError('');
    setBusy(true);
    try {
      await installer.saveAutoUpdate(mode);
      navigate('settings');
    } catch (problem) {
      const fault = appError(problem);
      setError([fault.message, fault.hint].filter(Boolean).join(' '));
    } finally {
      setBusy(false);
    }
  }

  const autoLabel = state.autoUpdate && modes.find((option) => option.value === state.autoUpdate?.mode)?.name;
  const brokenTask = state.autoUpdate && state.autoUpdate.mode !== 'off' && !state.autoUpdate.task_ok;

  return (
    <DialogBody>
      <DialogTitle>{titles[page]}</DialogTitle>
      <DialogContent className="settings-content" key={page}>
        {page === 'settings' && (
          <div className="settings-list">
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><FolderOpen24Regular aria-hidden="true" /></span>
              <div><h3>下载目录</h3><p title={state.directory ?? undefined}>{state.directory ?? '暂无目录信息'}</p></div>
              <Button size="small" onClick={() => navigate('directory')}>更改目录</Button>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="brand"><ArrowClockwise24Regular aria-hidden="true" /></span>
              <div><h3>自动更新</h3><p>{loadingAuto ? '正在读取…' : (autoLabel ?? '设置计划任务')}{brokenTask ? ' · 计划任务缺失' : ''}</p></div>
              <Button size="small" disabled={loadingAuto} onClick={() => navigate('autoUpdate')}>更改模式</Button>
            </div>
            <div className="setting-row">
              <span className="item-icon" data-tone="danger"><Delete24Regular aria-hidden="true" /></span>
              <div><h3>卸载 ChatGPT</h3><p>可选择是否清理本地数据。</p></div>
              <Button size="small" disabled={state.screen.step !== 'welcome'} onClick={() => navigate('uninstall')}>卸载…</Button>
            </div>
          </div>
        )}
        {page === 'directory' && (
          <>
            <p>已有下载分片保存在原目录。请输入绝对路径或选择现有文件夹。</p>
            <form id="directory-form" onSubmit={(event) => {
              event.preventDefault();
              if (path.trim() && !busy) void saveDirectory(path);
            }}>
              <Field label="保存位置">
                <Input value={path} placeholder={'D:\\Downloads'} autoFocus disabled={busy}
                  onChange={(_, data) => setPath(data.value)} />
              </Field>
            </form>
            {!installer.demo && <Button icon={<FolderOpen24Regular />} disabled={busy} onClick={() => void saveDirectory()}>浏览…</Button>}
          </>
        )}
        {page === 'autoUpdate' && (
          <>
            <p>每天中午检查 OpenAI 官方版本。错过时由 Windows 任务计划程序补查。</p>
            <RadioGroup value={mode} aria-label="自动更新模式" disabled={busy}
              onChange={(_, data) => setMode(data.value as AutoMode)}>
              {modes.map((option) => (
                <Radio key={option.value} value={option.value} label={
                  <span className="mode-label"><strong>{option.name}</strong><span>{option.description}</span></span>
                } />
              ))}
            </RadioGroup>
          </>
        )}
        {page === 'uninstall' && (
          <>
            <p>将为本机所有用户移除 ChatGPT 应用包及整机预置。Windows 可能会请求管理员权限。</p>
            <Checkbox checked={removeData} onChange={(_, data) => setRemoveData(data.checked === true)}
              label="同时清除登录状态与本地数据（无法恢复）" />
          </>
        )}
        {page === 'log' && (
          <Field label="选择文本并复制">
            <Textarea readOnly resize="vertical" value={log} rows={8} onFocus={(event) => event.target.select()} />
          </Field>
        )}
        {error && <MessageBar intent="error"><MessageBarBody>{error}</MessageBarBody></MessageBar>}
      </DialogContent>
      <DialogActions>
        {busy && <Spinner size="extra-tiny" aria-label="正在保存" />}
        {(page === 'settings' || page === 'log') ? (
          <Button appearance="primary" onClick={onClose}>完成</Button>
        ) : (
          <>
            <Button appearance="secondary" disabled={busy} onClick={back}>{entry === 'settings' ? '返回' : '取消'}</Button>
            {page === 'directory' && (
              <Button appearance="primary" type="submit" form="directory-form" disabled={busy || !path.trim()}>保存</Button>
            )}
            {page === 'autoUpdate' && (
              <Button appearance="primary" disabled={busy || (mode === state.autoUpdate?.mode && !brokenTask)}
                onClick={() => void saveAutoUpdate()}>保存</Button>
            )}
            {page === 'uninstall' && (
              <Button appearance="primary" className="danger-button" onClick={() => {
                onClose();
                void installer.uninstall(removeData);
              }}>卸载</Button>
            )}
          </>
        )}
      </DialogActions>
    </DialogBody>
  );
}
