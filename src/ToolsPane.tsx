import { Badge, Button, MessageBar, MessageBarBody, ProgressBar, Select, Spinner } from '@fluentui/react-components';
import { useEffect, useState } from 'react';
import { appError } from './backend';
import type { Architecture, Overview, ToolRequest } from './backend';
import type { Installer, InstallerState } from './installer';
import { t } from './i18n';
import { helperLabel } from './feedback';
import './tools.css';

export type ToolPage = 'cache' | 'history' | 'upgrade';
type Props = {
  page: ToolPage; installer: Installer; state: InstallerState; busy: boolean;
  setBusy: (busy: boolean) => void; onClose: () => void;
};

export function ToolsPane({ page, installer, state, busy, setBusy, onClose }: Props) {
  const [data, setData] = useState<Overview>();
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
    else if ('path' in result) success(tr('离线套件已导出至 ', 'Offline bundle saved to ') + result.path);
    else if ('identity' in result) success(tr('验签通过', 'Verified') + ' · ' + result.identity + ' v' + result.version);
  });
  useEffect(() => {
    if (page !== 'upgrade') void request({ action: 'overview' });
  }, [page]);

  function start(arch: Architecture, cachedPath?: string) {
    onClose();
    if (cachedPath) void installer.selectAndVerifyLocalPackage(cachedPath);
    else void installer.begin('download', arch, true);
  }

  const update = state.selfUpdate;
  const kind = update?.build_kind;
  const elevated = state.app?.admin || state.app?.cross_account_admin;
  const asset = kind === 'scheduled' ? update?.task_source : kind;
  const manual = asset === 'setup' || asset === 'portable';
  const version = update?.has_update ? update.latest_version : null;
  const tag = update?.latest_version;
  const checking = update?.status === 'checking';
  const selfDl = state.selfDownload;
  const dlActive = selfDl?.status === 'downloading' ? selfDl : null;
  const dlReady = selfDl?.status === 'ready' && selfDl.result.version === version && selfDl.result.kind === asset
    ? selfDl.result : null;
  const suggestion = data?.suggestion;
  const labels: Record<string, string> = {
    unknown: tr('版本未确认', 'Unconfirmed'), absent: tr('未安装', 'Not installed'),
    current: tr('已是最新', 'Current'), available: tr('有可用更新', 'Update available'),
    deferred: tr('已推迟', 'Deferred'), failed: tr('失败', 'Failed'), installed: tr('安装成功', 'Installed'),
    check: tr('查版', 'Check'), scheduled: tr('计划任务', 'Schedule'), install: tr('安装', 'Install'),
    download: tr('下载', 'Download'), verify: tr('验签', 'Verification'), uninstall: tr('卸载', 'Uninstall'),
    provisioned: tr('整机已预置', 'Provisioned'), gui: tr('手动安装', 'Manual install'), cli: tr('命令行', 'CLI'),
  };
  return (
    <div className="tool-pane">
      {busy && !dlActive && <Spinner size="tiny" label={tr('正在处理…', 'Working…')} />}
      {message && <MessageBar intent={message.intent} layout="multiline"><MessageBarBody>{message.text}</MessageBarBody></MessageBar>}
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
        <div className="tool-line"><strong>{tr('上次个人安装', 'Last user installation')}</strong>{date(data.last_install)}</div>
        <div className="tool-line"><strong>{tr('上次整机预置', 'Last machine provisioning')}</strong>{date(data.last_provision)}</div>
        {!data.history.length && <p>{tr('暂无记录', 'No activity yet')}</p>}
        {data.history.map((e, i) => <div key={i} className="tool-line">
          <div><strong>{labels[e.source] ?? e.source} · {labels[e.status] ?? e.status}</strong>
            <p>{date(e.time)} {e.code}</p></div>
          {e.version && <span>v{e.version}</span>}
        </div>)}
      </>}
      {page === 'upgrade' && <>
        <div className="tool-line">
          <div>
            <strong>v{update?.current_version ?? state.app?.version}{version && ' → v' + version}</strong>
            {kind && <p>{helperLabel(zh, kind, update?.signature_status, update?.task_source)}</p>}
          </div>
          <Button size="small" disabled={busy || checking} onClick={() => void installer.checkSelfUpdate(true)}>
            {checking ? tr('正在检查…', 'Checking…') : tr('检查更新', 'Check for updates')}
          </Button>
        </div>
        <div role="status">
          {update?.status === 'failed' ? <MessageBar intent="warning"><MessageBarBody>
            {tr('暂时无法确认新版。请检查网络后重试。', 'Could not check for updates. Check your connection and retry.')}
          </MessageBarBody></MessageBar> : checking ? null : version
            ? <Badge appearance="tint" color="brand">{tr('有可用更新', 'Update available')}</Badge>
            : tag === update?.current_version && tag ? <Badge appearance="tint" color="success">{t(state.locale).settings.selfCurrent}</Badge>
            : tag ? tr('最新正式版', 'Latest release') + ' v' + tag : tr('尚未检查', 'Not checked yet')}
          {update?.checkedAt && <p>{tr('上次检查', 'Last check')} · {date(update.checkedAt / 1000)}</p>}
        </div>
        {version && <p>{elevated
          ? tr('请退出管理员模式，用普通权限重新打开助手，或在发布页查看手动升级步骤。', 'Reopen the helper without elevation, or see Releases for manual upgrade instructions.')
          : kind === 'scheduled'
          ? tr('这是计划任务副本。请更新原助手并打开一次，任务副本将随之刷新。不要手动替换任务文件。', 'Update and reopen the original helper to refresh this scheduled copy. Leave the task file in place.')
          : kind === 'signed'
          ? tr('升级前将核对摘要、版本和签名证书。新版启动失败时，助手会尝试从已验证的备份恢复。', 'The helper checks the checksum, version and signing certificate. If startup fails, it tries to restore the verified backup.')
          : kind === 'setup'
          ? tr('内置多连接加速下载并自动核验 SHA-256。完成后退出当前助手并运行新版安装向导，无需卸载 ChatGPT。', 'Downloads in-app with multi-connection acceleration and automatic SHA-256 verification. Close this helper and run the new setup wizard without uninstalling ChatGPT.')
          : kind === 'portable'
          ? tr('未确认便携版的有效签名。将在助手内多连接加速下载并自动核验 SHA-256，完成后退出旧助手手动替换 EXE。', 'A valid portable signature could not be confirmed. Downloads in-app with multi-connection acceleration and automatic SHA-256 verification; close this helper and replace the EXE manually.')
          : tr('无法确认安装方式，请从发布页选择合适的文件。', 'Check Releases to choose the correct file for your installation.')}</p>}
        {dlActive && (
          <section className="tool-package self-dl-card" role="status">
            <div className="self-dl-head">
              <strong>{tr('正在多连接加速下载并校验 SHA-256…', 'Accelerating download & verifying SHA-256…')}</strong>
              {dlActive.progress.total > 0 && <span className="digits">{dlActive.progress.percent.toFixed(0)}%</span>}
            </div>
            <ProgressBar thickness="medium" shape="rounded"
              value={dlActive.progress.total > 0 ? dlActive.progress.percent / 100 : undefined} />
            <p className="digits">
              {dlActive.progress.total > 0
                ? `${mb(dlActive.progress.downloaded)} / ${mb(dlActive.progress.total)}`
                : tr('正在连接官网边缘加速节点…', 'Connecting to official edge mirror…')}
            </p>
          </section>
        )}
        {dlReady && (
          <MessageBar intent="success" layout="multiline">
            <MessageBarBody>
              {tr(`已下载并通过 SHA-256 校验：${dlReady.filename}（${mb(dlReady.size)}）。`, `Downloaded and SHA-256 verified: ${dlReady.filename} (${mb(dlReady.size)}). `)}
              {kind === 'scheduled'
                ? tr('请退出后更新原助手并打开一次以刷新计划任务副本。', 'Close this window, update the original helper and reopen it once.')
                : asset === 'setup'
                ? tr('请退出当前助手后运行新版安装向导。', 'Close this helper and run the new setup wizard.')
                : tr('请退出当前助手后替换旧版 EXE。', 'Close this helper and replace the old EXE.')}
            </MessageBarBody>
          </MessageBar>
        )}
        <div className="tool-actions">
          <Button appearance={version && !elevated && (manual || kind === 'signed') ? 'secondary' : 'primary'}
            disabled={busy} onClick={() => void installer.openRepoUrl(tag ? `download:release:${tag}` : 'releases')}>
            {elevated ? tr('查看升级方式', 'View upgrade instructions') : tr('发布页', 'Releases')}
          </Button>
          {tag && <Button disabled={busy} onClick={() => void installer.openRepoUrl(`download:checksums:${tag}`)}>
            {tr('校验清单', 'Checksums')}
          </Button>}
          {version && !elevated && manual && (
            <>
              <Button appearance={dlReady ? 'secondary' : 'primary'} disabled={busy}
                onClick={() => void run(async () => { await installer.downloadSelfUpdate(version, asset); })}>
                {asset === 'setup' ? tr('下载新版安装程序', 'Download setup wizard') : tr('下载新版便携版', 'Download portable EXE')}
              </Button>
              {dlReady ? (
                <Button appearance="primary" disabled={busy} onClick={() => void run(() => installer.revealSelfUpdate())}>
                  {tr('打开所在文件夹', 'Show in folder')}
                </Button>
              ) : (
                <Button appearance="subtle" disabled={busy} onClick={() => void installer.openRepoUrl(`download:${asset}:${version}`)}>
                  {tr('浏览器下载', 'Browser download')}
                </Button>
              )}
            </>
          )}
          {version && !elevated && kind === 'signed' &&
            <Button appearance="primary" disabled={busy || !canStart}
              onClick={() => void run(() => installer.updateInstaller(version))}>{tr('验证并升级', 'Verify and update')}</Button>}
        </div>
      </>}
    </div>
  );
}
