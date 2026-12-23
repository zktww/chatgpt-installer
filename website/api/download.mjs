const REPO = 'zktww/chatgpt-installer';
const LATEST_RELEASE_URL = `https://github.com/${REPO}/releases/latest`;
const PORTABLE_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/chatgpt-installer.exe`;
const CHECKSUMS_LATEST_URL = `https://github.com/${REPO}/releases/latest/download/SHA256SUMS.txt`;

function parseVersionFromLocation(location) {
  if (!location) return null;
  const match = location.match(/\/releases\/tag\/v?([0-9]+\.[0-9]+\.[0-9]+)(?:[/?#]|$)/i);
  return match ? match[1] : null;
}

async function resolveLatestVersion(signal) {
  const res = await fetch(LATEST_RELEASE_URL, {
    method: 'HEAD',
    redirect: 'manual',
    headers: { 'User-Agent': 'chatgpt-installer-site/1.0' },
    signal,
  });
  return parseVersionFromLocation(res.headers.get('location'));
}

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
  const kind = rawKind === 'setup' ? 'setup' : rawKind === 'checksums' ? 'checksums' : 'portable';

  const version = url.searchParams.get('version');
  if (version !== null && !/^\d+\.\d+\.\d+$/.test(version)) {
    return new Response('Invalid release version', { status: 400 });
  }
  let upstreamUrl = kind === 'setup' ? LATEST_RELEASE_URL : PORTABLE_LATEST_URL;
  let filename = 'chatgpt-installer.exe';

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
    } else if (kind === 'setup') {
      const ver = version || await resolveLatestVersion(request.signal);
      if (!ver) {
        return fallback();
      }
      filename = `chatgpt-installer_${ver}_x64-setup.exe`;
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
      ...(version && !(partial && range) && {
        cf: {
          cacheEverything: true,
          cacheTtlByStatus: { '200-299': 31536000, '404': 60, '500-599': 0 },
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
    if (kind === 'checksums') {
      headers.set('Content-Type', 'text/plain; charset=utf-8');
      headers.set('Content-Disposition', 'inline; filename="SHA256SUMS.txt"');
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
