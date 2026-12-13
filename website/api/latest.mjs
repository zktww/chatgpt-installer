const LATEST_RELEASE_URL = 'https://github.com/zktww/chatgpt-installer/releases/latest';
const OFFICIAL_MSIX_URL = 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix';

async function fetchInstallerRelease(signal) {
  const res = await fetch(LATEST_RELEASE_URL, {
    method: 'HEAD',
    redirect: 'manual',
    headers: { 'User-Agent': 'chatgpt-installer-site/1.0' },
    signal,
  });
  const loc = res.headers.get('location') || '';
  const match = loc.match(/\/releases\/tag\/(v?([0-9]+\.[0-9]+\.[0-9]+))(?:[/?#]|$)/i);
  if (!match) return null;
  const rawTag = match[1];
  const version = match[2];
  const tag = rawTag.startsWith('v') || rawTag.startsWith('V') ? `v${version}` : rawTag;
  return {
    version,
    tag,
    releaseUrl: `https://github.com/zktww/chatgpt-installer/releases/tag/${tag}`,
  };
}

async function headOfficialMsix(userAgent, signal) {
  return fetch(OFFICIAL_MSIX_URL, {
    method: 'HEAD',
    redirect: 'follow',
    headers: { 'User-Agent': userAgent, Accept: '*/*' },
    signal,
  });
}

async function fetchOfficialChatGpt(signal) {
  let res = await headOfficialMsix(
    'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
    signal
  );
  if (!res.ok) {
    res = await headOfficialMsix('curl/8.7.1', signal);
  }
  if (!res.ok) return null;

  const rawVer = (res.headers.get('x-ms-meta-package_version') || '').trim();
  if (!/^\d+(?:\.\d+){1,4}$/.test(rawVer)) return null;

  let updatedAt = null;
  const lm = res.headers.get('last-modified');
  if (lm) {
    const dt = new Date(lm);
    if (!Number.isNaN(dt.getTime())) {
      updatedAt = dt.toISOString().slice(0, 10);
    }
  }

  let sizeMb = null;
  const len = Number.parseInt(res.headers.get('content-length') || '', 10);
  if (Number.isFinite(len) && len > 50 * 1024 * 1024) {
    sizeMb = Math.round(len / (1024 * 1024));
  }

  return { version: rawVer, updatedAt, sizeMb };
}

export async function GET(request) {
  const installerOnly = new URL(request.url).searchParams.get('installer') === '1';
  const timeoutSignal = AbortSignal.timeout(installerOnly ? 3000 : 5500);
  const signal = request.signal
    ? AbortSignal.any([request.signal, timeoutSignal])
    : timeoutSignal;

  try {
    const [instRes, offRes] = await Promise.allSettled([
      fetchInstallerRelease(signal),
      installerOnly ? null : fetchOfficialChatGpt(signal),
    ]);

    const installer = instRes.status === 'fulfilled' ? instRes.value : null;
    const official = offRes.status === 'fulfilled' ? offRes.value : null;

    if (!installer && !official) {
      return Response.json({ error: 'Unable to resolve upstream metadata' }, { status: 502 });
    }

    const suffix = installer ? `?version=${installer.version}` : '';
    return Response.json(
      {
        ...(installer || {}),
        portableUrl: '/dl/chatgpt-installer.exe' + suffix,
        setupUrl: '/dl/chatgpt-installer-setup.exe' + suffix,
        checksumsUrl: '/dl/SHA256SUMS.txt' + suffix,
        official,
      },
      {
        headers: {
          'Cache-Control': 'public, max-age=300, s-maxage=900, stale-while-revalidate=86400',
        },
      }
    );
  } catch (error) {
    console.error('[latest] lookup error:', error);
    return Response.json({ error: 'Upstream unavailable' }, { status: 502 });
  }
}
