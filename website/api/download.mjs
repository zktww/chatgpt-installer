import { fetchInstallerRelease } from './latest.mjs';

const REPO = 'zktww/chatgpt-installer';
const LATEST_RELEASE_URL = `https://github.com/${REPO}/releases/latest`;
const PORTABLE_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/chatgpt-installer.exe`;
const PORTABLE_ARM64_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/chatgpt-installer-arm64.exe`;
const CHECKSUMS_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/SHA256SUMS.txt`;
const SIGNATURE_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/SHA256SUMS.sig`;

function matchesIfRange(value, headers) {
  // Some asset hosts honor Range but ignore If-Range. Never join two releases.
  if (/^"[\x21\x23-\x7e\x80-\xff]*"$/.test(value)) return value === headers.get('etag');
  const modified = headers.get('last-modified');
  const timestamp = Date.parse(value);
  return value === modified && Number.isFinite(timestamp) && new Date(timestamp).toUTCString() === modified;
}

async function handle(request) {
  const url = new URL(request.url);
  const rawKind = url.searchParams.get('kind');
  const ALLOWED_KINDS = new Set([
    'portable',
    'portable-arm64',
    'setup',
    'setup-arm64',
    'checksums',
    'signature',
  ]);
  const kind = ALLOWED_KINDS.has(rawKind) ? rawKind : 'portable';

  const version = url.searchParams.get('version');
  if (version !== null && !/^\d+\.\d+\.\d+$/.test(version)) {
    return new Response('Invalid release version', { status: 400 });
  }
  let upstreamUrl = (kind === 'setup' || kind === 'setup-arm64')
    ? LATEST_RELEASE_URL
    : kind === 'portable-arm64'
    ? PORTABLE_ARM64_LATEST_URL
    : PORTABLE_LATEST_URL;
  let filename = kind === 'portable-arm64' ? 'chatgpt-installer-arm64.exe' : 'chatgpt-installer.exe';

  const range = request.headers.get('range');
  const ifRange = range && request.headers.get('if-range');
  // A redirect would replay the original range at a host that may ignore its validator.
  const fallback = () => ifRange
    ? new Response(null, { status: 502, headers: { 'Cache-Control': 'no-store' } })
    : Response.redirect(upstreamUrl, 302);

  try {
    if (kind === 'checksums') {
      upstreamUrl = CHECKSUMS_LATEST_URL;
      filename = 'SHA256SUMS.txt';
    } else if (kind === 'signature') {
      upstreamUrl = SIGNATURE_LATEST_URL;
      filename = 'SHA256SUMS.sig';
    } else if (kind === 'setup' || kind === 'setup-arm64') {
      const ver = version || (await fetchInstallerRelease(request.signal))?.version;
      if (!ver) {
        return fallback();
      }
      const archTag = kind === 'setup-arm64' ? 'arm64' : 'x64';
      filename = `chatgpt-installer_${ver}_${archTag}-setup.exe`;
      upstreamUrl = `https://github.com/${REPO}/releases/download/v${ver}/${filename}`;
    }

    if (version) {
      upstreamUrl = `https://github.com/${REPO}/releases/download/v${version}/${filename}`;
    }

    const fetchAsset = (partial) => fetch(upstreamUrl, {
      method: request.method === 'HEAD' ? 'HEAD' : 'GET',
      redirect: 'follow',
      headers: {
        'User-Agent': 'chatgpt-installer-site/1.0',
        ...(partial && range && { Range: range }),
        ...(partial && ifRange && { 'If-Range': ifRange }),
      },
      ...((version || !(partial && range)) && {
        cf: {
          cacheEverything: true,
          cacheTtlByStatus: { '200-299': version ? 31536000 : 300, '404': 60, '500-599': 0 },
        },
      }),
      signal: request.signal,
    });

    let upstream = await fetchAsset(true);
    if (ifRange && (upstream.status === 412 ||
        ([206, 416].includes(upstream.status) && !matchesIfRange(ifRange, upstream.headers)))) {
      await upstream.body?.cancel();
      upstream = await fetchAsset(false);
      if (upstream.status !== 200 && upstream.status !== 404) {
        await upstream.body?.cancel();
        return fallback();
      }
    }

    if (upstream.status === 404) {
      return new Response(request.method === 'HEAD' ? null : 'Release asset not found', {
        status: 404,
        headers: {
          'Content-Type': 'text/plain; charset=utf-8',
          'Cache-Control': 'public, max-age=60, s-maxage=60',
          'X-Content-Type-Options': 'nosniff',
        },
      });
    }

    if (upstream.status === 416) {
      const rangeHeaders = new Headers({ 'X-Content-Type-Options': 'nosniff' });
      const contentRange = upstream.headers.get('content-range');
      if (contentRange) rangeHeaders.set('Content-Range', contentRange);
      return new Response(null, { status: 416, headers: rangeHeaders });
    }

    if (!upstream.ok) {
      console.error(JSON.stringify({ service: 'download', message: 'upstream error', status: upstream.status, url: upstreamUrl }));
      return fallback();
    }

    const headers = new Headers();
    if (kind === 'checksums' || kind === 'signature') {
      headers.set('Content-Type', 'text/plain; charset=utf-8');
      headers.set('Content-Disposition', `inline; filename="${filename}"`);
    } else {
      headers.set('Content-Type', 'application/octet-stream');
      headers.set('Content-Disposition', `attachment; filename="${filename}"`);
    }
    headers.set('X-Content-Type-Options', 'nosniff');

    for (const key of ['content-length', 'content-range', 'accept-ranges', 'etag', 'last-modified']) {
      const val = upstream.headers.get(key);
      if (val) headers.set(key, val);
    }

    if (range) headers.set('Cache-Control', 'no-store');
    else if (upstream.status === 200) {
      headers.set('Cache-Control', version
        ? 'public, max-age=31536000, s-maxage=31536000, immutable'
        : 'public, max-age=0, s-maxage=60, must-revalidate');
    }

    return new Response(request.method === 'HEAD' ? null : upstream.body, {
      status: upstream.status,
      headers,
    });
  } catch (error) {
    console.error(JSON.stringify({ service: 'download', message: 'proxy error', error: error instanceof Error ? error.message : String(error) }));
    return fallback();
  }
}

export async function GET(request) {
  return handle(request);
}

export async function HEAD(request) {
  return handle(request);
}
