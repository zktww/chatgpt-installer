import {
  Badge, Button, MessageBar, MessageBarBody, ProgressBar, Skeleton, SkeletonItem, Spinner, useRestoreFocusTarget,
} from '@fluentui/react-components';
import {
  ArrowCircleUp24Regular, ArrowDownload24Regular, ArrowSync24Regular, Box24Regular, CheckmarkCircle20Regular,
  CheckmarkCircle24Regular, ClipboardTaskListLtr24Regular, CloudArrowDown24Regular, Desktop20Regular,
  DesktopArrowDown24Regular, ErrorCircle24Regular, Info16Regular, Info24Regular, LockClosed24Regular,
  PeopleTeam24Regular, Person24Regular, ShieldCheckmark24Regular, Warning20Regular, Warning24Regular,
} from '@fluentui/react-icons';
import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';
import officialIcon from './assets/chatgpt-official.png';
import type { CheckStatus, EnvironmentCheck } from './backend';
import { t } from './i18n';
import type { Locale, Messages } from './i18n';
import { confirmedUpgrade, homeAction, needsVersionReview } from './installer';
import type { Installer, InstallerState, Step } from './installer';

const mib = 1024 ** 2;
const gib = 1024 ** 3;

export const stepIds = ['welcome', 'environment', 'download', 'verify', 'install', 'complete'] as const satisfies readonly Step[];

export function architecture(arch?: string) {
  return arch === 'aarch64' ? 'ARM64' : arch === 'x86_64' ? 'x64' : 'x64 / ARM64';
}

function bytes(size: number) {
  return size >= gib ? `${(size / gib).toFixed(2)} GB` : `${(size / mib).toFixed(1)} MB`;
}

function eta(seconds: number, msg: Messages['download']) {
  if (seconds < 60) return msg.etaSec(Math.ceil(seconds));
  if (seconds < 3600) return msg.etaMin(Math.ceil(seconds / 60));
  return msg.etaHour((seconds / 3600).toFixed(1));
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
  const { update, app, locale } = state;
  const msg = t(locale).welcome;
  const background = app?.auto_update_running;
  const checked = update.status === 'checked' ? update.result : null;
  const checking = update.status === 'checking' || background;
  const local = checked ? checked.installed_version : app?.registered_version;
  const unknown = !!checked && (!checked.remote_confirmed || (checked.has_update && !confirmedUpgrade(checked)));
  const failed = update.status === 'failed' || unknown;
  const canOpen = !!local && !app?.cross_account_admin && !background;
  const primary = homeAction(state);
  if (app?.cross_account_admin) {
    return <MessageBar intent="warning" layout="multiline">
      <MessageBarBody>{t(locale).install.machineDetails}</MessageBarBody>
    </MessageBar>;
  }
  const title = background ? msg.bgUpdating : checking ? local ? msg.installed : msg.checkingVersion
    : update.status === 'idle' ? msg.unchecked : update.status === 'failed' ? msg.checkFailed
    : unknown ? msg.unknown : checked?.has_update ? msg.newVersionFound
    : checked?.installed ? msg.upToDate : msg.notInstalled;
  return (
    <section className="version-section" aria-labelledby="version-label">
      <h2 id="version-label">{msg.versionSection}</h2>
      <div className="surface version-card">
        <div className="version-content" role="status">
          <span className="item-icon" data-tone={failed ? 'warning' : 'brand'} aria-hidden="true">
            {checking ? <Spinner size="extra-tiny" />
              : failed ? <Warning20Regular />
              : checked?.installed && !checked.has_update && checked.remote_confirmed
                ? <CheckmarkCircle20Regular /> : checked?.has_update ? <ArrowCircleUp24Regular /> : <ArrowSync24Regular />}
          </span>
          <div className="version-text">
            <h3>{title}</h3>
            <p title={checked?.note}>
              {background ? msg.bgUpdatingDesc
                : checking ? local ? <>{msg.localPrefix} v{local} · {msg.checkingRemote}</> : msg.readingLocalDesc
                : update.status === 'idle' && local ? <>{msg.localPrefix} v{local}</>
                : update.status === 'failed' ? update.error.message
                : unknown ? local ? checked?.note : msg.noRemote
                : checked?.has_update && checked.latest_version ? (
                  <>
                    <span className="version-pair">{msg.localPrefix} <span className="digits">v{checked.installed_version}</span></span>
                    <span className="version-divider" aria-hidden="true" />
                    <span className="version-pair">{msg.latestPrefix} <strong className="digits">v{checked.latest_version}</strong>{checked.source_label ? ` · ${checked.source_label}` : ''}</span>
                    {checked.degraded_source && (
                      <>
                        <span className="version-divider" aria-hidden="true" />
                        <span>{msg.singleSourceScope(checked.source_label ?? 'OpenAI CDN', checked.degraded_source, checked.degraded_reason)}</span>
                      </>
                    )}
                  </>
                ) : !checked?.installed && checked?.latest_version ? (
                  <>
                    <span className="version-pair">{msg.latestAvailablePrefix} <strong className="digits">v{checked.latest_version}</strong>{checked.source_label ? ` · ${checked.source_label}` : ''}</span>
                    <span className="version-divider" aria-hidden="true" />
                    <span>{checked.degraded_source
                      ? msg.singleSourceScope(checked.source_label ?? 'OpenAI CDN', checked.degraded_source, checked.degraded_reason)
                      : msg.notInstalledTail}</span>
                  </>
                ) : checked?.installed ? checked.note : msg.readyToInstallDesc}
            </p>
          </div>
        </div>
        <div className="version-actions">
          {canOpen && primary !== 'open' && (
            <Button appearance="subtle" size="small" className="card-open-btn" aria-label={msg.openAppAria}
              disabled={state.launchStatus === 'pending'} onClick={() => void installer.launch()}>{msg.openAppBtn}</Button>
          )}
          {canOpen && primary === 'open' && !checking && (
            <Button appearance="subtle" size="small" disabled={state.launchStatus === 'pending'}
              onClick={() => void installer.begin('guided')}>{t(locale).footer.reinstall}</Button>
          )}
          <Button appearance="secondary" size="small" className="card-action-btn" disabled={!!checking}
            onClick={() => void installer.checkUpdate()}>{msg.checkUpdateBtn}</Button>
        </div>
      </div>
    </section>
  );
}

export function WelcomeScreen({ state, installer }: { state: InstallerState; installer: Installer }) {
  const msg = t(state.locale).welcome;
  return (
    <div className="welcome-screen">
      <section className="hero">
        <div className="hero-copy">
          <p className="platform"><Desktop20Regular aria-hidden="true" /> {msg.platformTag}</p>
          <h1 data-screen-title tabIndex={-1}>{msg.heroTitle}</h1>
          <p className="hero-description">{msg.heroDesc}</p>
          <p className="platform-details">Windows 10 19041+ / 11 <span aria-hidden="true">·</span> {architecture(state.app?.arch)}</p>
        </div>
        <div className="hero-art" aria-label={msg.heroArtAria} role="img">
          <div className="art-glow" />
          <div className="art-panel art-panel-back" />
          <div className="art-panel art-panel-front"><span /><span /><span /></div>
          <div className="product-tile">
            <img src={officialIcon} alt="" width="90" height="90" />
          </div>
        </div>
      </section>
      {state.pending && !state.app?.auto_update_running && (
        <MessageBar intent="info" layout="multiline">
          <MessageBarBody>
            <div className="recovery">
              <span>{msg.pending} · {state.pending.arch} · {state.pending.mode === 'download'
                ? t(state.locale).footer.downloadOnly : t(state.locale).steps[state.pending.phase]}</span>
              <Button size="small" disabled={state.launchStatus === 'pending'} onClick={() => void installer.dismissTask()}>{msg.dismissTask}</Button>
            </div>
          </MessageBarBody>
        </MessageBar>
      )}
      <UpdateCard state={state} installer={installer} />
      <ul className="feature-grid">
        <li className="surface feature">
          <span className="item-icon" data-tone="brand"><CloudArrowDown24Regular aria-hidden="true" /></span>
          <div><h3>{msg.feat1Title}</h3><p>{msg.feat1Desc}</p></div>
        </li>
        <li className="surface feature">
          <span className="item-icon" data-tone="success"><ShieldCheckmark24Regular aria-hidden="true" /></span>
          <div><h3>{msg.feat2Title}</h3><p>{msg.feat2Desc}</p></div>
        </li>
        <li className="surface feature">
          <span className="item-icon" data-tone="violet"><ArrowSync24Regular aria-hidden="true" /></span>
          <div><h3>{msg.feat3Title}</h3><p>{msg.feat3Desc}</p></div>
        </li>
      </ul>
    </div>
  );
}

const statusMeta = {
  ok: { icon: CheckmarkCircle20Regular, color: 'success' },
  warn: { icon: Warning20Regular, color: 'warning' },
  fail: { icon: ErrorCircle24Regular, color: 'danger' },
  checking: { icon: null, color: 'brand' },
  pending: { icon: Info24Regular, color: 'subtle' },
} as const;

function CheckList({ items, locale }: {
  items: (Omit<EnvironmentCheck, 'status'> & { status: CheckStatus | 'checking' | 'pending' })[];
  locale: Locale;
}) {
  const labels = t(locale).checkStatus;
  return (
    <ul className="surface check-list">
      {items.map(({ id, title, detail, status }) => {
        const { icon: Icon, color } = statusMeta[status];
        const text = labels[status];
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

function EnvironmentScreen({ screen, locale, downloadOnly, installer }: {
  installer: Installer;
  downloadOnly: boolean;
  screen: Extract<InstallerState['screen'], { step: 'environment' }>;
  locale: Locale;
}) {
  const msg = t(locale).env;
  return (
    <>
      <Heading icon={<ClipboardTaskListLtr24Regular />} title={msg.title} description={downloadOnly ? msg.downloadDesc : msg.desc} />
      {screen.error ? (
        <MessageBar intent="error"><MessageBarBody>{screen.error.message} {screen.error.hint}</MessageBarBody></MessageBar>
      ) : screen.checks ? <CheckList items={screen.checks} locale={locale} /> : (
        <Skeleton className="surface check-list" aria-label={msg.skeletonAria}>
          {(downloadOnly ? ['os', 'arch', 'disk', 'net'] : ['os', 'arch', 'disk', 'appx', 'net', 'admin']).map((key) => (
            <div className="check-row" key={key}>
              <SkeletonItem shape="square" size={36} />
              <div className="check-copy skeleton-copy"><SkeletonItem size={16} /><SkeletonItem size={12} /></div>
              <SkeletonItem shape="rectangle" size={20} className="skeleton-badge" />
            </div>
          ))}
        </Skeleton>
      )}
      {screen.suggestion && (
        <Button onClick={() => void installer.changeDirectory(screen.suggestion).catch(e => installer.reportError(e))}>
          {locale === 'zh' ? '切换下载目录并复查' : 'Switch download folder and recheck'} · {screen.suggestion}
        </Button>
      )}
    </>
  );
}

function RetryDelay({ retryAt, msg }: { retryAt: number; msg: Messages['download'] }) {
  const [now, setNow] = useState(() => performance.now());
  const seconds = Math.max(0, Math.ceil((retryAt - now) / 1000));
  useEffect(() => {
    if (!seconds) return;
    const timeout = window.setTimeout(() => setNow(performance.now()), 250);
    return () => clearTimeout(timeout);
  }, [now, seconds]);
  return <span>{seconds ? msg.delay(seconds) : msg.reconnecting}</span>;
}

function DownloadScreen({ state, editDirectory }: { state: InstallerState; editDirectory: () => void }) {
  const { download: data, app, directory, locale } = state;
  const msg = t(locale).download;
  const restoreFocus = useRestoreFocusTarget();
  const filename = data.filename ?? `ChatGPT-${state.targetArch ?? (app?.arch === 'aarch64' ? 'arm64' : 'x64')}.msix`;
  const percent = data.total ? `${Math.min(100, data.percent).toFixed(1)}%` : '';
  const paused = data.status === 'paused';
  const complete = data.status === 'complete';
  // The native timeout is longer than the useful lifetime of a speed estimate.
  const [stalledAt, setStalledAt] = useState<typeof data>();
  const network = data.status === 'running' ? data.network : undefined;
  useEffect(() => {
    if (data.status !== 'running' || data.network) return;
    const timeout = window.setTimeout(() => setStalledAt(data), 5000);
    return () => clearTimeout(timeout);
  }, [data]);
  const stalled = stalledAt === data;
  const note = network?.phase === 'retrying' ? msg.retryNote : paused ? msg.footnote
    : data.transferNote === 'fallback' ? msg.fallbackNote
    : data.transferNote === 'restarting' ? msg.restartNote
    : data.newer_available && data.version ? msg.preservingNote(data.version, data.newer_available)
    : msg.footnote;
  const connecting = data.status === 'connecting';
  const title = complete ? data.cached ? msg.pkgReady : msg.complete
    : paused ? msg.paused : data.status === 'pausing' ? msg.pausing : connecting ? msg.connecting
    : network?.phase === 'restarting' ? msg.restarting : network?.phase === 'fallback' ? msg.fallback
    : network ? msg.retrying(network.retry, network.max_retries) : stalled ? msg.waiting
    : data.resumedFrom && !data.speed ? msg.resumingFrom(bytes(data.resumedFrom)) : msg.running;
  const activeSource = data.source ?? (state.update.status === 'checked' ? state.update.result.source : undefined);
  const sourceHost = activeSource === 'store'
    ? 'Microsoft Store · dl.delivery.mp.microsoft.com'
    : 'OpenAI CDN · persistent.oaistatic.com';
  return (
    <>
      <Heading icon={<ArrowDownload24Regular />} title={msg.title}
        description={data.completedWhilePausing ? msg.completedWhilePausing : msg.desc} />
      <div className="surface download-card">
        <div className="file-heading">
          <span className="screen-emblem"><Box24Regular aria-hidden="true" /></span>
          <div><h2>{filename}</h2><p>{sourceHost}{data.version && <span className="digits"> · v{data.version}</span>}</p></div>
          {paused && <Badge appearance="tint" color="warning">{msg.pausedBadge}</Badge>}
        </div>
        <div className="progress-heading"><strong role="status">{title}</strong><strong className="digits">{percent}</strong></div>
        <ProgressBar thickness="large" shape="rounded" value={data.total || paused ? data.percent / 100 : undefined}
          color={complete ? 'success' : 'brand'} aria-label={msg.progressAria} />
        <div className="download-stats digits">
          {network ? <>
            <span>{msg.saved(bytes(network.saved))}</span>
            {!!network.delay_ms && <RetryDelay key={network.retryAt} retryAt={network.retryAt} msg={msg} />}
          </> : <span>{bytes(data.downloaded)}{data.total ? ` / ${bytes(data.total)}` : ''}</span>}
          {data.speed > 0 && !stalled && !network && !paused && !complete && (
            <span>{(data.speed / mib).toFixed(1)} MB/s{data.total > data.downloaded ? ` · ${eta((data.total - data.downloaded) / data.speed, msg)}` : ''}</span>
          )}
        </div>
        <div className="file-directory">
          <div><strong>{msg.saveLocation}</strong><p title={directory ?? undefined}>{directory ?? msg.noDir}</p></div>
          <Button {...restoreFocus} size="small" appearance="subtle" disabled={!paused} onClick={editDirectory}>{msg.changeDir}</Button>
        </div>
      </div>
      <p className="download-footnote">
        <Info16Regular aria-hidden="true" />
        <span>{note}</span>
      </p>
    </>
  );
}

function VerifyScreen({ state, installer, checking }: { state: InstallerState; installer: Installer; checking: boolean }) {
  const info = state.verified;
  const saved = state.mode === 'download' && !!info;
  const msg = t(state.locale).verify;
  const status = info ? 'ok' : checking ? 'checking' : 'pending';
  const localName = state.localPackage ? (state.localPackage.split(/[\\/]/).pop() || state.localPackage) : null;
  return (
    <>
      <Heading icon={<ShieldCheckmark24Regular />} title={saved ? msg.saved : msg.title}
        description={saved ? msg.savedTo(state.directory ?? '') : msg.desc} tone={saved ? 'success' : 'brand'} />
      {info && needsVersionReview(state) && (
        <MessageBar intent="warning">
          <MessageBarBody>{msg.reviewVersion(state.app?.registered_version ?? '—', info.version)}</MessageBarBody>
        </MessageBar>
      )}
      {state.localPackage && (
        <div className="surface local-pkg-banner">
          <span className="item-icon" data-tone="brand"><Box24Regular aria-hidden="true" /></span>
          <div className="local-pkg-copy">
            <div className="local-pkg-title">
              <strong>{localName}</strong>
              <Badge appearance="tint" color="brand" size="small">{msg.localBadge}</Badge>
            </div>
            <p title={state.localPackage}>{state.localPackage}</p>
          </div>
          <Button size="small" appearance="secondary" className="card-action-btn" disabled={checking}
            aria-label={msg.changeLocalAria}
            onClick={() => void installer.pickLocalPackage()}>
            {msg.changeLocalBtn}
          </Button>
        </div>
      )}
      <CheckList locale={state.locale} items={[
        { id: 'signature', title: msg.sigTitle, detail: info ? msg.sigValid(info.signature) : msg.sigPending, status },
        { id: 'publisher', title: msg.pubTitle, detail: info ? `CN=${info.publisher}` : msg.pubPending, status },
        { id: 'issuer', title: msg.issuerTitle, detail: info?.issuer || msg.issuerPending, status },
        { id: 'identity', title: msg.manifestTitle, detail: info ? `${info.identity} · v${info.version} · ${bytes(info.size)}` : msg.manifestPending, status },
      ]} />
    </>
  );
}

function InstallScreen({ screen, locale }: {
  screen: Extract<InstallerState['screen'], { step: 'install' }>;
  locale: Locale;
}) {
  const { progress, elevation, confirmClose, skippedUser, skippedProvision } = screen;
  const msg = t(locale).install;
  const stages = msg.stages;
  if (elevation === 'scope' || elevation === 'machine') {
    const cross = elevation === 'machine';
    return <>
      <Heading icon={<DesktopArrowDown24Regular />} title={cross ? msg.machineHeading : msg.scopeHeading}
        description={cross ? msg.machineDetails : msg.scopeDetails} />
      <ul className="surface check-list scope-options">
        {!cross && <li className="check-row">
          <span className="item-icon" data-tone="brand"><Person24Regular /></span>
          <div className="check-copy"><strong>{msg.personalHeading}</strong><p>{msg.personalDetails}</p></div>
          <Badge appearance="tint" color="brand">{msg.recommended}</Badge>
        </li>}
        <li className="check-row">
          <span className="item-icon" data-tone="warning"><PeopleTeam24Regular /></span>
          <div className="check-copy"><strong>{msg.stages[1]}</strong><p>{msg.provisionDetails}</p></div>
        </li>
      </ul>
    </>;
  }
  const waitingUser = !!elevation || confirmClose;
  return (
    <>
      <Heading icon={<DesktopArrowDown24Regular />} title={msg.title} description={msg.desc} />
      {elevation && (
        <MessageBar intent="warning" layout="multiline">
          <MessageBarBody>
            {elevation === 'repair' ? progress.text : elevation === 'requesting' ? msg.confirmUacPrompt : msg.deviceNeedsAdmin}
          </MessageBarBody>
        </MessageBar>
      )}
      <div className="surface install-card">
        <div className="progress-heading" role="status">
          <strong>{elevation === 'repair' ? msg.repairHeading : elevation ? msg.waitingAdminHeading : confirmClose ? msg.waitingCloseHeading : progress.text}</strong>
        </div>
        <ProgressBar thickness="large" shape="rounded"
          value={progress.stage ? progress.stage / stages.length : waitingUser ? 0 : undefined}
          aria-label={msg.progressAria} />
        <ol className="install-stages">
          {stages.map((label, index) => {
            const stage = index + 1;
            const skipped = (stage === 1 && skippedUser) || (stage === 2 && skippedProvision);
            const done = stage < progress.stage || progress.stage === stages.length;
            return (
              <li key={label} data-state={skipped ? 'skipped' : done ? 'done' : stage === progress.stage ? 'active' : 'pending'}>
                <span className="stage-dot" aria-hidden="true">{done && !skipped ? <CheckmarkCircle20Regular /> : stage}</span>
                <span>{label}{skipped && <small>{msg.skipped}</small>}</span>
              </li>
            );
          })}
        </ol>
      </div>
    </>
  );
}

function ResultScreen({ version, warnings, removed, provisionedOnly, crossAccount, alreadyCurrent, launchIssue, locale }: {
  launchIssue?: boolean;
  version?: string | null;
  warnings: string[];
  removed?: boolean;
  provisionedOnly?: boolean;
  alreadyCurrent?: boolean;
  crossAccount?: boolean;
  locale: Locale;
}) {
  const msg = t(locale).result;
  const description = removed
    ? !warnings.length ? msg.removedWithData : msg.removedOnly
    : provisionedOnly ? (crossAccount ? msg.crossAccountDesc : msg.machineDesc) : launchIssue ? msg.launchIssueDesc : msg.readyDesc;
  const title = removed ? warnings.length ? msg.uninstallPartial : msg.uninstallDone
    : alreadyCurrent && !launchIssue ? msg.current : provisionedOnly ? msg.provisioned : launchIssue ? msg.launchIssue : warnings.length ? msg.installWarning : msg.installDone;
  return (
    <>
      <Heading icon={launchIssue || warnings.length ? <Warning24Regular /> : <CheckmarkCircle24Regular />} title={title}
        description={description} tone={launchIssue || warnings.length || provisionedOnly ? 'brand' : 'success'} />
      {!removed && (
        <div className="surface complete-package">
          <img src={officialIcon} alt="" width="52" height="52" />
          <div><strong>ChatGPT</strong><p>{version ? msg.versionLabel(version) : msg.desktopEdition}</p></div>
          <Badge color={provisionedOnly ? 'informative' : 'success'} appearance="tint">{provisionedOnly ? msg.signIn : msg.personal}</Badge>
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
  const { screen, locale } = state;
  const msg = t(locale);
  switch (screen.step) {
    case 'welcome': return <WelcomeScreen state={state} installer={installer} />;
    case 'environment': return <EnvironmentScreen installer={installer} screen={screen} locale={locale} downloadOnly={state.mode === 'download'} />;
    case 'download': return <DownloadScreen state={state} editDirectory={editDirectory} />;
    case 'verify': return <VerifyScreen state={state} installer={installer} checking={screen.checking} />;
    case 'install': return <InstallScreen screen={screen} locale={locale} />;
    case 'complete':
      return (
        <ResultScreen
          version={screen.version}
          warnings={screen.warnings}
          crossAccount={state.app?.cross_account_admin}
          provisionedOnly={screen.provisionedOnly}
          alreadyCurrent={screen.alreadyCurrent}
          launchIssue={state.launchStatus === 'failed'}
          locale={locale}
        />
      );
    case 'uninstalled': return <ResultScreen removed warnings={screen.warnings} locale={locale} />;
    case 'uninstall':
      return (
        <>
          <Heading icon={<LockClosed24Regular />} title={msg.uninstallScreen.title} description={msg.uninstallScreen.desc} />
          <div className="surface activity-card" role="status">
            {screen.elevation === 'needed' ? <Warning24Regular /> : <Spinner size="tiny" />}
            <span>{screen.elevation === 'needed' ? msg.uninstallScreen.needsAdmin
              : screen.elevation === 'requesting' ? msg.uninstallScreen.confirmUac : screen.text}</span>
          </div>
        </>
      );
    case 'error': {
      const stepLabel = screen.source === 'uninstall' ? msg.uninstallScreen.title : msg.steps[screen.source];
      return (
        <>
          <Heading icon={<ErrorCircle24Regular />}
            title={screen.source === 'welcome' ? msg.errorScreen.welcomeFailed : msg.errorScreen.stepFailed(stepLabel)}
            description={screen.recovery === 'retry' ? msg.errorScreen.desc : msg.errorScreen[screen.recovery]} tone="danger" />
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
