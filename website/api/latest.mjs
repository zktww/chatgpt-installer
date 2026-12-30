const LATEST_RELEASE_URL = 'https://github.com/zktww/chatgpt-installer/releases/latest';
const LATEST_RELEASE_API_URL = 'https://api.github.com/repos/zktww/chatgpt-installer/releases/latest';
const PUBLISHED_RELEASE_RAW_URL = 'https://raw.githubusercontent.com/zktww/chatgpt-installer/main/scripts/published-release.json';
const OFFICIAL_MSIX_URL = 'https://persistent.oaistatic.com/codex-app-prod/ChatGPT-x64.msix';
const STORE_PRODUCT_ID = '9PLM9XGG6VKS';
const STORE_CATALOG_URL = `https://displaycatalog.mp.microsoft.com/v7.0/products/${STORE_PRODUCT_ID}?market=US&languages=en-US`;

const FULL_CACHE_CONTROL = 'public, max-age=300, s-maxage=900, stale-while-revalidate=86400';
const DEGRADED_CACHE_CONTROL = 'public, max-age=30, s-maxage=30';
// Cloudflare disables stale-while-revalidate when s-maxage is present. This header
// overrides Cache-Control at its edge only and is never sent to browsers.
const EDGE_CACHE_CONTROL = 'max-age=900, stale-while-revalidate=21600';

// The OpenAI CDN alone can take 2 s when healthy.
const OFFICIAL_SOURCE_TIMEOUT_MS = 3500;

function withStepTimeout(parentSignal, ms) {
  const step = AbortSignal.timeout(ms);
  return parentSignal ? AbortSignal.any([parentSignal, step]) : step;
}

function parseFourPartVersion(raw) {
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  if (!/^\d{1,5}(?:\.\d{1,5}){3}$/.test(trimmed)) return null;
  const parts = trimmed.split('.').map((n) => Number.parseInt(n, 10));
  if (parts.some((n) => !Number.isInteger(n) || n < 0 || n > 65535)) return null;
  return parts;
}

function compareFourPart(a, b) {
  for (let i = 0; i < 4; i += 1) {
    if (a[i] !== b[i]) return a[i] > b[i] ? 1 : -1;
  }
  return 0;
}

function formatInstallerRelease(rawTag, version) {
  const tag = rawTag.startsWith('v') || rawTag.startsWith('V') ? `v${version}` : rawTag;
  return {
    version,
    tag,
    releaseUrl: `https://github.com/zktww/chatgpt-installer/releases/tag/${tag}`,
  };
}

async function fetchInstallerReleaseFromRedirect(signal) {
  const res = await fetch(LATEST_RELEASE_URL, {
    method: 'HEAD',
    redirect: 'manual',
    headers: { 'User-Agent': 'chatgpt-installer-site/1.0' },
    cf: {
      cacheEverything: true,
      cacheTtlByStatus: { '301-308': 60, '200-299': 60, '404': 15, '500-599': 0 },
    },
    signal,
  });
  const loc = res.headers.get('location') || '';
  const match = loc.match(/\/releases\/tag\/(v?([0-9]+\.[0-9]+\.[0-9]+))(?:[/?#]|$)/i);
  return match ? formatInstallerRelease(match[1], match[2]) : null;
}

async function fetchInstallerReleaseFromApi(signal) {
  const res = await fetch(LATEST_RELEASE_API_URL, {
    method: 'GET',
    headers: {
      'User-Agent': 'chatgpt-installer-site/1.0',
      Accept: 'application/vnd.github+json',
    },
    cf: {
      cacheEverything: true,
      cacheTtlByStatus: { '200-299': 60, '404': 15, '500-599': 0 },
    },
    signal,
  });
  if (!res.ok) return null;
  const body = await res.json();
  if (body?.draft === true || body?.prerelease === true || typeof body?.tag_name !== 'string') {
    return null;
  }
  const match = body.tag_name.trim().match(/^(v?([0-9]+\.[0-9]+\.[0-9]+))$/i);
  return match ? formatInstallerRelease(match[1], match[2]) : null;
}

async function fetchInstallerReleaseFromPublishedJson(signal) {
  const res = await fetch(PUBLISHED_RELEASE_RAW_URL, {
    method: 'GET',
    headers: { 'User-Agent': 'chatgpt-installer-site/1.0', Accept: 'application/json' },
    cf: {
      cacheEverything: true,
      cacheTtlByStatus: { '200-299': 60, '404': 15, '500-599': 0 },
    },
    signal,
  });
  if (!res.ok) return null;
  const body = await res.json();
  const ver = typeof body?.version === 'string' ? body.version.trim() : '';
  return /^[0-9]+\.[0-9]+\.[0-9]+$/.test(ver) ? formatInstallerRelease(`v${ver}`, ver) : null;
}

export async function fetchInstallerRelease(signal) {
  try {
    const primary = await fetchInstallerReleaseFromRedirect(withStepTimeout(signal, 1600));
    if (primary) return primary;
  } catch {
    if (signal?.aborted) return null;
  }

  // Start both, but do not wait for the file once the API has answered.
  const published = fetchInstallerReleaseFromPublishedJson(withStepTimeout(signal, 2200)).catch(() => null);
  const fromApi = await fetchInstallerReleaseFromApi(withStepTimeout(signal, 1400)).catch(() => null);
  return fromApi ?? published;
}

async function headOfficialMsix(userAgent, signal) {
  return fetch(OFFICIAL_MSIX_URL, {
    method: 'HEAD',
    redirect: 'follow',
    headers: { 'User-Agent': userAgent, Accept: '*/*' },
    signal,
  });
}

async function fetchOpenAiCdnChatGpt(signal) {
  let res = await headOfficialMsix(
    'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36',
    signal
  );
  if (!res.ok) {
    res = await headOfficialMsix('curl/8.7.1', signal);
  }
  if (!res.ok) return null;

  const rawVer = (res.headers.get('x-ms-meta-package_version') || '').trim();
  const parsed = parseFourPartVersion(rawVer);
  if (!parsed) return null;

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

  return { version: rawVer, parsed, updatedAt, sizeMb, source: 'OpenAI CDN' };
}

async function fetchMicrosoftStoreChatGpt(signal) {
  const res = await fetch(STORE_CATALOG_URL, {
    method: 'GET',
    headers: { 'User-Agent': 'chatgpt-installer-site/1.0', Accept: 'application/json' },
    signal,
  });
  if (!res.ok) return null;
  const body = await res.json();
  const product = body?.Product;
  if (!product) return null;
  if (typeof product.ProductId === 'string' && product.ProductId.trim() &&
      product.ProductId.trim().toUpperCase() !== STORE_PRODUCT_ID) {
    return null;
  }

  const seen = new Set();
  let best = null;
  for (const avail of product.DisplaySkuAvailabilities || []) {
    const sku = avail?.Sku;
    const skuMod = typeof sku?.LastModifiedDate === 'string' ? new Date(sku.LastModifiedDate) : null;
    const skuDate = skuMod && !Number.isNaN(skuMod.getTime()) ? skuMod.toISOString().slice(0, 10) : null;
    for (const pkg of sku?.Properties?.Packages || []) {
      const fullName = typeof pkg?.PackageFullName === 'string' ? pkg.PackageFullName.trim() : '';
      if (!fullName) continue;
      const key = fullName.toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);

      if (pkg.IsResourcePackage === true) continue;
      if (typeof pkg.ResourceId === 'string' && pkg.ResourceId.trim() !== '') continue;
      if (typeof pkg.PackageFormat === 'string' && pkg.PackageFormat.trim() &&
          pkg.PackageFormat.trim().toLowerCase() !== 'msix') {
        continue;
      }
      const segs = fullName.split('_');
      if (segs.length !== 5) continue;
      if (segs[0].toLowerCase() !== 'openai.codex' ||
          segs[2].toLowerCase() !== 'x64' ||
          segs[3] !== '' ||
          segs[4].toLowerCase() !== '2p2nqsd0c76g0') {
        continue;
      }
      const parsed = parseFourPartVersion(segs[1]);
      if (!parsed) continue;
      if (Array.isArray(pkg.Architectures) && pkg.Architectures.length > 0 &&
          !pkg.Architectures.some((a) => String(a).trim().toLowerCase() === 'x64')) {
        continue;
      }
      if (Array.isArray(pkg.PlatformDependencies) && pkg.PlatformDependencies.length > 0 &&
          !pkg.PlatformDependencies.some((d) => {
            const p = String(d?.PlatformName || '').trim().toLowerCase();
            return p === 'windows.desktop' || p === 'windows.universal';
          })) {
        continue;
      }

      const bytes = Number(pkg.MaxDownloadSizeInBytes || 0);
      const sizeMb = Number.isFinite(bytes) && bytes > 50 * 1024 * 1024
        ? Math.round(bytes / (1024 * 1024))
        : null;
      const candidate = {
        version: segs[1].trim(),
        parsed,
        updatedAt: skuDate,
        sizeMb,
        source: 'Microsoft Store',
      };
      if (!best || compareFourPart(candidate.parsed, best.parsed) > 0) {
        best = candidate;
      }
    }
  }
  return best;
}

async function fetchOfficialChatGpt(signal) {
  const [oaRes, stRes] = await Promise.allSettled([
    fetchOpenAiCdnChatGpt(withStepTimeout(signal, OFFICIAL_SOURCE_TIMEOUT_MS)),
    fetchMicrosoftStoreChatGpt(withStepTimeout(signal, OFFICIAL_SOURCE_TIMEOUT_MS)),
  ]);
  const openai = oaRes.status === 'fulfilled' ? oaRes.value : null;
  const store = stRes.status === 'fulfilled' ? stRes.value : null;
  const strip = (entry) => entry ? {
    version: entry.version,
    updatedAt: entry.updatedAt,
    sizeMb: entry.sizeMb,
    source: entry.source,
  } : null;

  const newest = openai && store
    ? (compareFourPart(store.parsed, openai.parsed) > 0 ? store : openai)
    : openai || store;
  return { official: strip(newest), confirmed: Boolean(openai && store) };
}

export async function GET(request) {
  const installerOnly = new URL(request.url).searchParams.get('installer') === '1';
  const signal = withStepTimeout(request.signal, installerOnly ? 5000 : 6500);

  try {
    const [instRes, offRes] = await Promise.allSettled([
      fetchInstallerRelease(signal),
      installerOnly ? null : fetchOfficialChatGpt(signal),
    ]);

    const installer = instRes.status === 'fulfilled' ? instRes.value : null;
    const { official = null, confirmed = false } = (offRes.status === 'fulfilled' && offRes.value) || {};

    if (!installer && !official) {
      return Response.json({ error: 'Unable to resolve upstream metadata' }, { status: 502 });
    }

    const suffix = installer ? `?version=${installer.version}` : '';
    // One missing source may hide a newer version, so check again soon.
    const complete = Boolean(installer && (installerOnly || confirmed));
    return Response.json(
      {
        ...(installer || {}),
        portableUrl: '/dl/chatgpt-installer.exe' + suffix,
        arm64PortableUrl: '/dl/chatgpt-installer-arm64.exe' + suffix,
        setupUrl: '/dl/chatgpt-installer-setup.exe' + suffix,
        arm64SetupUrl: '/dl/chatgpt-installer-arm64-setup.exe' + suffix,
        checksumsUrl: '/dl/SHA256SUMS.txt' + suffix,
        signatureUrl: '/dl/SHA256SUMS.sig' + suffix,
        official,
      },
      {
        headers: {
          'Cache-Control': complete ? FULL_CACHE_CONTROL : DEGRADED_CACHE_CONTROL,
          // Keep the existing self-update cache policy. Only the website gets the Cloudflare override.
          ...(complete && !installerOnly && { 'Cloudflare-CDN-Cache-Control': EDGE_CACHE_CONTROL }),
        },
      }
    );
  } catch (error) {
    console.error(JSON.stringify({ service: 'latest', message: 'lookup error', error: error instanceof Error ? error.message : String(error) }));
    return Response.json({ error: 'Upstream unavailable' }, { status: 502 });
  }
}
