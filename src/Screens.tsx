import {
  Badge, Button, MessageBar, MessageBarBody, ProgressBar, Skeleton, SkeletonItem, Spinner, useRestoreFocusTarget,
} from '@fluentui/react-components';
import {
  ArrowCircleUp24Regular, ArrowClockwise20Regular, ArrowDownload24Regular, ArrowSync24Regular, Box24Regular, CheckmarkCircle20Regular,
  CheckmarkCircle24Regular, ClipboardTaskListLtr24Regular, CloudArrowDown24Regular, Desktop20Regular,
  DesktopArrowDown24Regular, ErrorCircle24Regular, Info16Regular, Info24Regular, LockClosed24Regular, ShieldCheckmark24Regular,
  Warning20Regular, Warning24Regular,
} from '@fluentui/react-icons';
import type { ReactNode } from 'react';
import officialIcon from './assets/chatgpt-official.png';
import type { CheckStatus, EnvironmentCheck } from './backend';
import type { Installer, InstallerState, Step } from './installer';

const mib = 1024 ** 2;
const gib = 1024 ** 3;
const stages = ['为当前用户注册', '为所有用户预置', '安装完成'];

export const steps = [
  { id: 'welcome', label: '欢迎' },
  { id: 'environment', label: '环境检测' },
  { id: 'download', label: '下载' },
  { id: 'verify', label: '安全校验' },
  { id: 'install', label: '安装' },
  { id: 'complete', label: '完成' },
] as const satisfies readonly { id: Step; label: string }[];

export function architecture(arch?: string) {
  return arch === 'aarch64' ? 'ARM64' : arch === 'x86_64' ? 'x64' : 'x64 / ARM64';
}

function bytes(size: number) {
  return size >= gib ? `${(size / gib).toFixed(2)} GB` : `${(size / mib).toFixed(1)} MB`;
}

function eta(seconds: number) {
  if (seconds < 60) return `剩余约 ${Math.ceil(seconds)} 秒`;
  if (seconds < 3600) return `剩余约 ${Math.ceil(seconds / 60)} 分钟`;
  return `剩余约 ${(seconds / 3600).toFixed(1)} 小时`;
}

function Heading({ icon, title, description, tone = 'brand' }: {
  icon: ReactNode; title: string; description: string; tone?: 'brand' | 'success' | 'danger';
}) {
  return (
    <div className="screen-heading">
      <span className="screen-emblem" data-tone={tone}>{icon}</span>
      <div>
        <h1 data-screen-title tabIndex={-1}>{title}</h1>
        <p>{description}</p>
      </div>
    </div>
  );
}

function UpdateCard({ state, installer }: { state: InstallerState; installer: Installer }) {
  const { update, app } = state;
  const background = app?.auto_update_running;
  const checked = update.status === 'checked' ? update.result : null;
  const checking = update.status === 'checking' || background;
  const failed = update.status === 'failed';
  const title = background ? '正在后台更新' : checking ? '正在检查版本'
    : failed ? '暂时无法检查更新' : checked?.has_update ? '发现新版本'
    : !checked?.installed ? '尚未安装 ChatGPT'
    : checked.latest_version ? '已是最新版本' : '已安装 ChatGPT';
  return (
    <section className="version-section" aria-labelledby="version-label">
      <h2 id="version-label">版本状态</h2>
      <div className="surface version-card">
        <div className="version-content" role="status">
          <span className="item-icon" data-tone={failed ? 'warning' : 'brand'} aria-hidden="true">
            {checking ? <Spinner size="extra-tiny" />
              : failed ? <Warning20Regular />
              : checked?.installed && !checked.has_update && checked.latest_version
                ? <CheckmarkCircle20Regular /> : checked?.has_update ? <ArrowCircleUp24Regular /> : <ArrowSync24Regular />}
          </span>
          <div className="version-text">
            <h3>{title}</h3>
            <p title={checked?.note}>
              {background ? '计划任务完成后即可继续操作。'
                : checking ? '正在读取本机安装状态…'
                : update.status === 'failed' ? update.error.message
                : checked?.has_update && checked.latest_version ? (
                  <>
                    本机 <span className="digits">v{checked.installed_version}</span>
                    <span className="version-divider" aria-hidden="true" />
                    最新 <strong className="digits">v{checked.latest_version}</strong>
                  </>
                ) : checked?.installed ? checked.note : '可直接下载安装 Windows 版 ChatGPT。'}
            </p>
          </div>
        </div>
        <Button appearance="secondary" icon={<ArrowClockwise20Regular />} disabled={!!checking}
          onClick={() => void installer.checkUpdate()}>检查更新</Button>
      </div>
    </section>
  );
}

export function WelcomeScreen({ state, installer }: { state: InstallerState; installer: Installer }) {
  return (
    <div className="welcome-screen">
      <section className="hero">
        <div className="hero-copy">
          <p className="platform"><Desktop20Regular aria-hidden="true" /> Windows 桌面应用</p>
          <h1 data-screen-title tabIndex={-1}>ChatGPT 桌面版</h1>
          <p className="hero-description">直接从 OpenAI 下载官方安装包，在 Windows 上安装或更新 ChatGPT。</p>
          <p className="platform-details">Windows 10 19041+ / 11 <span aria-hidden="true">·</span> {architecture(state.app?.arch)}</p>
        </div>
        <div className="hero-art" aria-label="ChatGPT 官方应用图标" role="img">
          <div className="art-glow" />
          <div className="art-panel art-panel-back" />
          <div className="art-panel art-panel-front"><span /><span /><span /></div>
          <div className="product-tile">
            <img src={officialIcon} alt="" width="90" height="90" />
          </div>
        </div>
      </section>
      <UpdateCard state={state} installer={installer} />
      <ul className="feature-grid">
        <li className="surface feature">
          <span className="item-icon" data-tone="brand"><CloudArrowDown24Regular aria-hidden="true" /></span>
          <div><h3>官方直连</h3><p>OpenAI 官方分发源</p></div>
        </li>
        <li className="surface feature">
          <span className="item-icon" data-tone="success"><ShieldCheckmark24Regular aria-hidden="true" /></span>
          <div><h3>安装前验签</h3><p>核验签名与发布者</p></div>
        </li>
        <li className="surface feature">
          <span className="item-icon" data-tone="violet"><ArrowSync24Regular aria-hidden="true" /></span>
          <div><h3>断点续传</h3><p>暂停后继续下载</p></div>
        </li>
      </ul>
    </div>
  );
}

const statusDetails = {
  ok: { icon: CheckmarkCircle20Regular, color: 'success', text: '通过' },
  warn: { icon: Warning20Regular, color: 'warning', text: '注意' },
  fail: { icon: ErrorCircle24Regular, color: 'danger', text: '未通过' },
  checking: { icon: null, color: 'brand', text: '校验中' },
  pending: { icon: Info24Regular, color: 'subtle', text: '待验证' },
} as const;

function CheckList({ items }: { items: (Omit<EnvironmentCheck, 'status'> & { status: CheckStatus | 'checking' | 'pending' })[] }) {
  return (
    <ul className="surface check-list">
      {items.map(({ id, title, detail, status }) => {
        const { icon: Icon, color, text } = statusDetails[status];
        return (
          <li className="check-row" key={id}>
            <span className="item-icon" data-tone={color}>
              {Icon ? <Icon aria-hidden="true" /> : <Spinner size="extra-tiny" />}
            </span>
            <div className="check-copy"><strong>{title}</strong><p>{detail}</p></div>
            <Badge appearance="tint" color={color === 'subtle' ? 'informative' : color}>{text}</Badge>
          </li>
        );
      })}
    </ul>
  );
}

function EnvironmentScreen({ screen }: { screen: Extract<InstallerState['screen'], { step: 'environment' }> }) {
  return (
    <>
      <Heading icon={<ClipboardTaskListLtr24Regular />} title="环境检测"
        description="确认系统版本、CPU 架构、可用空间和网络连接。" />
      {screen.error ? (
        <MessageBar intent="error"><MessageBarBody>{screen.error.message} {screen.error.hint}</MessageBarBody></MessageBar>
      ) : screen.checks ? <CheckList items={screen.checks} /> : (
        <Skeleton className="surface check-list" aria-label="正在检测系统环境">
          {['os', 'arch', 'disk', 'net', 'admin'].map((key) => (
            <div className="check-row" key={key}>
              <SkeletonItem shape="square" size={36} />
              <div className="check-copy skeleton-copy"><SkeletonItem size={16} /><SkeletonItem size={12} /></div>
              <SkeletonItem shape="rectangle" size={20} className="skeleton-badge" />
            </div>
          ))}
        </Skeleton>
      )}
    </>
  );
}

function DownloadScreen({ state, editDirectory }: { state: InstallerState; editDirectory: () => void }) {
  const { download: data, app, directory } = state;
  const restoreFocus = useRestoreFocusTarget();
  const filename = data.filename ?? `ChatGPT-${app?.arch === 'aarch64' ? 'arm64' : 'x64'}.msix`;
  const percent = data.total ? `${Math.min(100, data.percent).toFixed(1)}%` : '';
  const paused = data.status === 'paused';
  const complete = data.status === 'complete';
  const connecting = data.status === 'connecting';
  const title = complete ? data.cached ? '安装包已就绪' : '下载完成'
    : paused ? '下载已暂停' : data.status === 'pausing' ? '正在暂停…' : connecting ? '正在连接官方分发源…'
    : data.resumedFrom && !data.speed ? `从 ${bytes(data.resumedFrom)} 处继续下载` : '正在下载';
  return (
    <>
      <Heading icon={<ArrowDownload24Regular />} title="下载安装包"
        description="下载完成后，安装助手会自动验证此安装包。" />
      <div className="surface download-card">
        <div className="file-heading">
          <span className="screen-emblem"><Box24Regular aria-hidden="true" /></span>
          <div><h2>{filename}</h2><p>persistent.oaistatic.com</p></div>
          {paused && <Badge appearance="tint" color="warning">已暂停</Badge>}
        </div>
        <div className="progress-heading"><strong>{title}</strong><strong className="digits">{percent}</strong></div>
        <ProgressBar thickness="large" shape="rounded" value={data.total || paused ? data.percent / 100 : undefined}
          color={complete ? 'success' : 'brand'} aria-label="安装包下载进度" />
        <div className="download-stats digits">
          <span>{bytes(data.downloaded)}{data.total ? ` / ${bytes(data.total)}` : ''}</span>
          {data.speed > 0 && !paused && !complete && (
            <span>{(data.speed / mib).toFixed(1)} MB/s{data.total > data.downloaded ? ` · ${eta((data.total - data.downloaded) / data.speed)}` : ''}</span>
          )}
        </div>
        <div className="file-directory">
          <div><strong>保存位置</strong><p title={directory ?? undefined}>{directory ?? '暂无目录信息'}</p></div>
          <Button {...restoreFocus} size="small" appearance="subtle" disabled={!paused} onClick={editDirectory}>更改目录</Button>
        </div>
      </div>
      <p className="download-footnote">
        <Info16Regular aria-hidden="true" />
        <span>暂停或关闭窗口后会自动保留下载进度，下次打开可继续下载。</span>
      </p>
    </>
  );
}

function VerifyScreen({ state, checking }: { state: InstallerState; checking: boolean }) {
  const info = state.verified;
  const status = info ? 'ok' : checking ? 'checking' : 'pending';
  return (
    <>
      <Heading icon={<ShieldCheckmark24Regular />} title="安全校验"
        description="Windows 将验证安装包签名，安装助手会比对证书和包清单。" />
      <CheckList items={[
        { id: 'signature', title: '数字签名', detail: info ? `${info.signature} · Authenticode 签名有效` : 'Authenticode 签名完整性', status },
        { id: 'publisher', title: '发布者', detail: info ? `CN=${info.publisher}` : 'OpenAI 的发布者证书', status },
        { id: 'issuer', title: '证书颁发者', detail: info?.issuer || 'Microsoft Marketplace 代码签名证书', status },
        { id: 'identity', title: '包清单', detail: info ? `${info.identity} · v${info.version} · ${bytes(info.size)}` : '包标识、发布者和目标 CPU 架构', status },
      ]} />
    </>
  );
}

function InstallScreen({ screen }: { screen: Extract<InstallerState['screen'], { step: 'install' }> }) {
  const { progress, elevation, confirmClose, skippedProvision } = screen;
  const waitingUser = !!elevation || confirmClose;
  return (
    <>
      <Heading icon={<DesktopArrowDown24Regular />} title="安装 ChatGPT"
        description="安装通常需要 1–3 分钟。请在完成前保持窗口打开。" />
      {elevation && (
        <MessageBar intent="warning">
          <MessageBarBody>
            {elevation === 'requesting' ? '请在 Windows 系统提示中确认管理员权限。' : '此设备需要管理员权限才能继续安装。'}
          </MessageBarBody>
        </MessageBar>
      )}
      <div className="surface install-card">
        <div className="progress-heading" role="status">
          <strong>{elevation ? '等待管理员权限' : confirmClose ? '等待确认关闭 ChatGPT' : progress.text}</strong>
        </div>
        <ProgressBar thickness="large" shape="rounded"
          value={progress.stage ? progress.stage / stages.length : waitingUser ? 0 : undefined}
          aria-label="安装进度" />
        <ol className="install-stages">
          {stages.map((label, index) => {
            const stage = index + 1;
            const skipped = stage === 2 && skippedProvision;
            const done = stage < progress.stage || progress.stage === stages.length;
            return (
              <li key={label} data-state={skipped ? 'skipped' : done ? 'done' : stage === progress.stage ? 'active' : 'pending'}>
                <span className="stage-dot" aria-hidden="true">{done && !skipped ? <CheckmarkCircle20Regular /> : stage}</span>
                <span>{label}{skipped && <small>已跳过</small>}</span>
              </li>
            );
          })}
        </ol>
      </div>
    </>
  );
}

function ResultScreen({ version, warnings, removed, removeData }: {
  version?: string | null; warnings: string[]; removed?: boolean; removeData?: boolean;
}) {
  const description = removed
    ? removeData && !warnings.length ? '已移除 ChatGPT 和本地数据。' : '已从本机移除 ChatGPT。'
    : 'ChatGPT 已就绪。你可以从这里或 Windows 开始菜单打开它。';
  return (
    <>
      <Heading icon={<CheckmarkCircle24Regular />} title={removed ? '卸载完成' : '安装成功'} description={description} tone="success" />
      {!removed && (
        <div className="surface complete-package">
          <img src={officialIcon} alt="" width="52" height="52" />
          <div><strong>ChatGPT</strong><p>{version ? `版本 v${version}` : 'Windows 桌面版'}</p></div>
          <Badge color="success" appearance="tint">已安装</Badge>
        </div>
      )}
      {warnings.map((warning, index) => (
        <MessageBar intent="warning" key={`${index}-${warning}`}><MessageBarBody>{warning}</MessageBarBody></MessageBar>
      ))}
    </>
  );
}

export function ScreenContent({ state, installer, editDirectory }: {
  state: InstallerState; installer: Installer; editDirectory: () => void;
}) {
  const { screen } = state;
  switch (screen.step) {
    case 'welcome': return <WelcomeScreen state={state} installer={installer} />;
    case 'environment': return <EnvironmentScreen screen={screen} />;
    case 'download': return <DownloadScreen state={state} editDirectory={editDirectory} />;
    case 'verify': return <VerifyScreen state={state} checking={screen.checking} />;
    case 'install': return <InstallScreen screen={screen} />;
    case 'complete': return <ResultScreen version={screen.version} warnings={screen.warnings} />;
    case 'uninstalled': return <ResultScreen removed removeData={screen.removeData} warnings={screen.warnings} />;
    case 'uninstall':
      return (
        <>
          <Heading icon={<LockClosed24Regular />} title="卸载 ChatGPT" description="移除应用包和适用于所有用户的预置。" />
          <div className="surface activity-card" role="status">
            {screen.elevation === 'needed' ? <Warning24Regular /> : <Spinner size="tiny" />}
            <span>{screen.elevation === 'needed' ? '卸载需要 Windows 管理员权限。'
              : screen.elevation === 'requesting' ? '请在 Windows 系统提示中确认管理员权限。' : screen.text}</span>
          </div>
        </>
      );
    case 'error': {
      const step = steps.find((item) => item.id === screen.source);
      return (
        <>
          <Heading icon={<ErrorCircle24Regular />} title={screen.source === 'welcome' ? '操作未完成' : `${step?.label}遇到问题`}
            description="可根据提示处理后重试，或复制诊断日志用于排查。" tone="danger" />
          <div className="surface error-card">
            <Badge color="danger" appearance="tint" className="digits">{screen.error.code}</Badge>
            <h2>{screen.error.message}</h2>
            {screen.error.hint && <p>{screen.error.hint}</p>}
          </div>
        </>
      );
    }
  }
}
