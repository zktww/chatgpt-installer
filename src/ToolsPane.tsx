import { Badge, Button, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components';
import { useEffect, useState } from 'react';
import { appError } from './backend';
import type { Architecture, Diagnostics, Overview, ToolRequest } from './backend';
import type { Installer, InstallerState } from './installer';
import { t } from './i18n';
import './tools.css';

export type ToolPage = 'cache' | 'diagnose' | 'history' | 'upgrade';
type Props = {
  page: ToolPage; installer: Installer; state: InstallerState; busy: boolean;
  setBusy: (busy: boolean) => void; onClose: () => void;
  initialReport?: Diagnostics; onPreview: (report: Diagnostics) => void;
};

export function ToolsPane({ page, installer, state, busy, setBusy, onClose, initialReport, onPreview }: Props) {
  const [data, setData] = useState<Overview>();
  const [report, setReport] = useState<Diagnostics | undefined>(initialReport);
  const [message, setMessage] = useState<{ text: string; intent: 'success' | 'error' }>();
  const [confirm, setConfirm] = useState<ToolRequest>();
  const zh = state.locale === 'zh';
  const tr = (cn: string, en: string) => zh ? cn : en;
  const native = state.app?.arch === 'aarch64' || state.app?.arch === 'arm64' ? 'arm64' : 'x64';
  const canStart = state.screen.step === 'welcome';
  const date = (seconds?: number | null) => seconds
    ? new Date(seconds * 1000).toLocaleString(zh ? 'zh-CN' : 'en-US') : '—';
  const mb = (bytes: number) => (bytes / 1048576).toFixed(1) + ' MB';
  const success = (text: string) => setMessage({ intent: 'success', text });
  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    setMessage(undefined);
    setConfirm(undefined);
    try { await fn(); }
    catch (err) {
      const { message: reason, hint } = appError(err);
      setMessage({ intent: 'error', text: [reason, hint].filter(Boolean).join(' ') });
    } finally { setBusy(false); }
  };

  const request = (action: ToolRequest) => run(async () => {
    const result = await installer.tools(action);
    if ('entries' in result) setData(result);
    else if ('checks' in result) setReport(result);
    else if ('path' in result) success(tr('离线套件已导出至 ', 'Offline bundle saved to ') + result.path);
    else success(tr('验签通过', 'Verified') + ' · ' + result.identity + ' v' + result.version);
  });
  useEffect(() => {
    if (page === 'diagnose' && initialReport) return;
    if (page !== 'upgrade') void request({ action: page === 'diagnose' ? 'diagnose' : 'overview' });
  }, [page]);

  function start(arch: Architecture, cachedPath?: string) {
    onClose();
    if (cachedPath) void installer.selectAndVerifyLocalPackage(cachedPath);
    else void installer.begin('download', arch, true);
  }

  const suggestion = report?.suggestion ?? data?.suggestion;
  const labels: Record<string, string> = {
    unknown: tr('版本未确认', 'Unconfirmed'), absent: tr('未安装', 'Not installed'),
    current: tr('已是最新', 'Current'), available: tr('有可用更新', 'Update available'),
    deferred: tr('已推迟', 'Deferred'), failed: tr('失败', 'Failed'), installed: tr('安装成功', 'Installed'),
    check: tr('查版', 'Check'), scheduled: tr('计划任务', 'Schedule'), install: tr('安装', 'Install'),
    provisioned: tr('整机已预置', 'Provisioned'), gui: tr('手动安装', 'Manual install'), cli: tr('命令行', 'CLI'),
  };
  return (
    <div className="tool-pane">
      {busy && <Spinner size="tiny" label={tr('正在处理…', 'Working…')} />}
      {message && <MessageBar intent={message.intent} layout="multiline"><MessageBarBody>{message.text}</MessageBarBody></MessageBar>}
      {page === 'diagnose' && report && <>
        <div className="tool-actions">
          <Badge color={report.ok ? 'success' : 'warning'}>{report.ok ? tr('无阻塞项', 'No blockers') : tr('需要处理', 'Action required')}</Badge>
          <Button size="small" disabled={busy} onClick={() => void request({ action: 'diagnose' })}>{t(state.locale).footer.recheck}</Button>
          <Button size="small" disabled={busy} onClick={() => onPreview(report)}>{t(state.locale).feedbackPreview.title}</Button>
        </div>
        {report.checks.map(item => <div className="tool-line" key={item.id}>
          <div><strong>{item.title}</strong><p>{item.detail}</p></div>
          <Badge color={item.status === 'fail' ? 'danger' : item.status === 'warn' ? 'warning' : 'success'}>
            {t(state.locale).checkStatus[item.status]}
          </Badge>
        </div>)}
      </>}
      {page === 'cache' && data && <>
        <div className="tool-line">
          <div><strong>{tr('缓存占用', 'Cache usage')} · {mb(data.entries.reduce((n, e) => n + e.bytes + e.partial, 0))}</strong>
            <p>{data.directory}</p></div>
          <Button size="small" onClick={() => void installer.openDirectory()}>{t(state.locale).footer.openFolder}</Button>
        </div>
        <label className="tool-line">{tr('下载限速（所有连接合计）', 'Download limit across all connections')}
          <Select size="small" disabled={busy} value={String(data.limit)}
            onChange={(_, d) => void request({ action: 'limit', value: Number(d.value) })}>
            {[0, 1, 2, 5, 10, 20, 50, 100].map(n => <option key={n} value={n}>{n ? n + ' MiB/s' : tr('不限速', 'Unlimited')}</option>)}
          </Select>
        </label>
        {data.entries.map(e => <section key={e.arch} className="tool-package">
          <strong>{e.file}</strong> {e.arch === native && <Badge color="brand" appearance="tint">{tr('本机', 'Native')}</Badge>}
          {e.bytes > 0 && <p>{e.version ? 'v' + e.version : tr('清单异常', 'Invalid manifest')} · {mb(e.bytes)}
            {e.stale && ' · ' + tr('有新版本', 'Outdated')}</p>}
          {e.partial > 0 && <p>{tr('已下载 ', 'Downloaded ')}{mb(e.saved)} · {tr('预留 ', 'Reserved ')}{mb(e.partial)}</p>}
          <div className="tool-actions">
            <Button size="small" disabled={!canStart || busy} onClick={() => start(e.arch)}>
              {e.partial ? tr('继续下载', 'Resume') : e.bytes ? tr('检查并下载', 'Refresh') : tr('仅下载', 'Download only')}
            </Button>
            {e.bytes > 0 && <>
              {e.arch === native && <Button size="small" disabled={!canStart || busy} onClick={() => start(e.arch, data.directory.replace(/[\\/]+$/, '') + '\\' + e.file)}>{tr('校验并安装', 'Verify & install')}</Button>}
              <Button size="small" disabled={busy} onClick={() => void request({ action: 'verify', arch: e.arch })}>{tr('重新验签', 'Verify')}</Button>
              <Button size="small" disabled={busy} onClick={() => void request({ action: 'export', arch: e.arch })}>{tr('导出离线套件', 'Export offline')}</Button>
              <Button size="small" appearance="subtle" disabled={!canStart || busy || !!state.localPackage} onClick={() => setConfirm({ action: 'clean-file', arch: e.arch })}>{tr('删除缓存包', 'Delete package')}</Button>
            </>}
            {e.partial > 0 && <Button size="small" disabled={!canStart || busy} onClick={() => setConfirm({ action: 'clean-part', arch: e.arch })}>{tr('清理分片', 'Clear partial')}</Button>}
          </div>
          {confirm?.arch === e.arch && <div className="tool-actions" role="alert">
            <span>{confirm.action === 'clean-part' ? tr('放弃此架构的下载进度？', 'Discard download progress?') : tr('永久删除上述安装包和版本记录？', 'Delete this file and its ETag?')}</span>
            <Button size="small" onClick={() => setConfirm(undefined)}>{t(state.locale).footer.cancel}</Button>
            <Button size="small" appearance="primary" onClick={() => void request(confirm)}>{tr('确认删除', 'Confirm deletion')}</Button>
          </div>}
        </section>)}
        <p>{tr('离线套件包含已验签的 MSIX、联网获取的授权文件及 SHA-256 清单。跨架构包仅供下载和导出。', 'Export includes a verified MSIX, a license fetched online and checksums. Only native packages can be installed.')}</p>
      </>}
      {suggestion && page !== 'history' && canStart && <div className="tool-line">
        <div><strong>{tr('可用备用目录', 'Suggested folder')}</strong><p>{suggestion}</p></div>
        <Button size="small" disabled={busy} onClick={() => void run(async () => {
          await installer.changeDirectory(suggestion);
          onClose();
        })}>{tr('使用此目录', 'Use folder')}</Button>
      </div>}
      {page === 'history' && data && <>
        <div className="tool-line"><strong>{tr('上次检查', 'Last check')}</strong>{date(data.last_check)}</div>
        <div className="tool-line"><strong>{tr('上次成功安装', 'Last installation')}</strong>{date(data.last_install)}</div>
        {!data.history.length && <p>{tr('暂无记录', 'No activity yet')}</p>}
        {data.history.map((e, i) => <div key={i} className="tool-line">
          <div><strong>{labels[e.source] ?? e.source} · {labels[e.status] ?? e.status}</strong>
            <p>{date(e.time)} {e.code}</p></div>
          {e.version && <span>v{e.version}</span>}
        </div>)}
      </>}
      {page === 'upgrade' && <>
        <strong>{state.selfUpdate?.current_version} → {state.selfUpdate?.latest_version}</strong>
        <p>{tr('仅支持以普通权限运行的已签名便携版。校验文件、证书和版本后重启。新版在界面就绪前退出时，助手会核对备份并尝试恢复旧版。若窗口无响应，请保留原目录下的备份并查看发布页。', 'For signed portable builds running without elevation. After verification and restart, an early exit triggers recovery from the verified backup. If the window stops responding, keep the backup in the original folder and check Releases.')}</p>
        <div className="tool-actions">
          <Button disabled={busy} onClick={() => void installer.openRepoUrl('releases')}>{tr('发布页', 'Releases')}</Button>
          <Button appearance="primary" disabled={busy || !canStart || !state.selfUpdate?.latest_version || state.app?.admin}
            onClick={() => void run(() => installer.updateInstaller(state.selfUpdate!.latest_version!))}>{tr('验证并升级', 'Verify and update')}</Button>
        </div>
      </>}
    </div>
  );
}
