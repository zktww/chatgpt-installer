import { GET as handleLatest, fetchInstallerRelease } from './api/latest.mjs';
import { GET as handleDownloadGet, HEAD as handleDownloadHead } from './api/download.mjs';
import { GET as handleIndexNow } from './api/indexnow.mjs';

const REPO_RAW_ASSETS_BASE = 'https://raw.githubusercontent.com/zktww/chatgpt-installer/main/website';

const SECURITY_HEADERS = {
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'X-Frame-Options': 'SAMEORIGIN',
  'Permissions-Policy': 'camera=(), microphone=(), geolocation=()',
  'Strict-Transport-Security': 'max-age=63072000; includeSubDomains; preload',
};

const ROOT_DL_REDIRECTS = {
  '/chatgpt-installer.exe': '/dl/chatgpt-installer.exe',
  '/chatgpt-installer-arm64.exe': '/dl/chatgpt-installer-arm64.exe',
  '/chatgpt-installer-setup.exe': '/dl/chatgpt-installer-setup.exe',
  '/chatgpt-installer-arm64-setup.exe': '/dl/chatgpt-installer-arm64-setup.exe',
  '/SHA256SUMS.txt': '/dl/SHA256SUMS.txt',
  '/SHA256SUMS.sig': '/dl/SHA256SUMS.sig',
};

const DL_ROUTES = {
  '/dl/chatgpt-installer.exe': {
    kind: 'portable',
    contentType: 'application/octet-stream',
    assetName: () => 'chatgpt-installer.exe',
    disposition: () => 'attachment; filename="chatgpt-installer.exe"',
  },
  '/dl/chatgpt-installer-arm64.exe': {
    kind: 'portable-arm64',
    contentType: 'application/octet-stream',
    assetName: () => 'chatgpt-installer-arm64.exe',
    disposition: () => 'attachment; filename="chatgpt-installer-arm64.exe"',
  },
  '/dl/chatgpt-installer-setup.exe': {
    kind: 'setup',
    contentType: 'application/octet-stream',
    assetName: (ver) => `chatgpt-installer_${ver}_x64-setup.exe`,
    disposition: (ver) => `attachment; filename="chatgpt-installer_${ver}_x64-setup.exe"`,
  },
  '/dl/chatgpt-installer-arm64-setup.exe': {
    kind: 'setup-arm64',
    contentType: 'application/octet-stream',
    assetName: (ver) => `chatgpt-installer_${ver}_arm64-setup.exe`,
    disposition: (ver) => `attachment; filename="chatgpt-installer_${ver}_arm64-setup.exe"`,
  },
  '/dl/SHA256SUMS.txt': {
    kind: 'checksums',
    contentType: 'text/plain; charset=utf-8',
    assetName: () => 'SHA256SUMS.txt',
    disposition: () => 'inline; filename="SHA256SUMS.txt"',
  },
  '/dl/SHA256SUMS.sig': {
    kind: 'signature',
    contentType: 'text/plain; charset=utf-8',
    assetName: () => 'SHA256SUMS.sig',
    disposition: () => 'inline; filename="SHA256SUMS.sig"',
  },
};

const ASSET_CONTENT_TYPES = {
  '.png': 'image/png',
  '.webp': 'image/webp',
  '.ico': 'image/x-icon',
  '.svg': 'image/svg+xml',
};

const ROOT_STATIC_CONTENT_TYPES = {
  '/styles.css': 'text/css; charset=utf-8',
  '/guides.css': 'text/css; charset=utf-8',
  '/app.js': 'application/javascript; charset=utf-8',
  '/llms.txt': 'text/plain; charset=utf-8',
  '/robots.txt': 'text/plain; charset=utf-8',
  '/sitemap.txt': 'text/plain; charset=utf-8',
  '/sitemap.xml': 'application/xml; charset=utf-8',
};

// Links pasted through chat apps can pick up trailing punctuation, or arrive
// with the query encoded into the path. Only known files and a well-formed
// version prefix are repaired; anything else keeps its normal response.
const TRAILING_JUNK_RE = /[\s"'`\u2018\u2019\u201c\u201d\uff09)\]\u3011\u300b>\u3002\uff0c,.;\uff1b:\uff1a!\uff01?\uff1f]+$/u;
const VERSION_PREFIX_RE = /^\d+\.\d+\.\d+/;

function repairDownloadUrl(url) {
  if (!url.pathname.startsWith('/dl/')) return null;
  let raw;
  try {
    raw = decodeURIComponent(url.pathname);
  } catch {
    return null;
  }
  const cut = raw.indexOf('?');
  const path = (cut >= 0 ? raw.slice(0, cut) : raw).replace(TRAILING_JUNK_RE, '');
  if (!DL_ROUTES[path]) return null;
  const params = new URLSearchParams(cut >= 0 ? raw.slice(cut + 1) : url.search);
  const rawVersion = params.get('version');
  const version = rawVersion === null ? null : rawVersion.trim().match(VERSION_PREFIX_RE)?.[0] ?? null;
  if (rawVersion !== null && version === null) return null;
  if (path === url.pathname && rawVersion === version) return null;
  const target = new URL(path, url.origin);
  if (version) target.searchParams.set('version', version);
  return target.href;
}

const HTML_DIR_RE = /^(?:\/en)?(?:\/guides\/[a-z0-9-]+)?\/$/;
const HTML_NO_SLASH_RE = /^(?:\/en(?:\/guides\/[a-z0-9-]+)?|\/guides\/[a-z0-9-]+)$/;
const HTML_INDEX_RE = /^(?:\/en)?(?:\/guides\/[a-z0-9-]+)?\/index\.html$/;

function withSecurityHeaders(response, extraHeaders = null, varyScheme = true) {
  const headers = new Headers(response.headers);
  for (const [key, value] of Object.entries(SECURITY_HEADERS)) {
    if (!headers.has(key)) headers.set(key, value);
  }
  if (extraHeaders) {
    for (const [key, value] of Object.entries(extraHeaders)) {
      headers.set(key, value);
    }
  }
  if (varyScheme) {
    const existingVary = headers.get('Vary');
    if (!existingVary) {
      headers.set('Vary', 'X-Forwarded-Proto');
    } else if (existingVary !== '*' && !/\bx-forwarded-proto\b/i.test(existingVary)) {
      headers.set('Vary', `${existingVary}, X-Forwarded-Proto`);
    }
  }
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

function forwardRequest(request, targetUrl) {
  return new Request(targetUrl, {
    method: request.method,
    headers: request.headers,
    redirect: 'manual',
    signal: request.signal,
  });
}

const STATIC_CODE_PATHS = new Set(['/styles.css', '/guides.css', '/app.js']);

function resolveFallbackTarget(pathname) {
  // Cloudflare disables stale-while-revalidate when s-maxage is in Cache-Control;
  // Cloudflare-CDN-Cache-Control enables instant edge SWR without delaying IndexNow.
  if (pathname === '/' || HTML_DIR_RE.test(pathname)) {
    return {
      repoPath: `${pathname}index.html`,
      contentType: 'text/html; charset=utf-8',
      ttl: 60,
      cacheControl: 'public, max-age=60, stale-while-revalidate=3600',
      edgeCacheControl: 'max-age=60, stale-while-revalidate=86400',
    };
  }
  const rootType = ROOT_STATIC_CONTENT_TYPES[pathname];
  if (rootType) {
    const isStaticCode = STATIC_CODE_PATHS.has(pathname);
    return {
      repoPath: pathname,
      contentType: rootType,
      ttl: isStaticCode ? 300 : 60,
      cacheControl: isStaticCode
        ? 'public, max-age=300, stale-while-revalidate=86400'
        : 'public, max-age=60, stale-while-revalidate=3600',
      edgeCacheControl: isStaticCode
        ? 'max-age=300, stale-while-revalidate=604800'
        : 'max-age=60, stale-while-revalidate=86400',
    };
  }
  const assetPath = pathname === '/favicon.ico' ? '/assets/favicon.ico' : pathname;
  const dot = assetPath.lastIndexOf('.');
  const ext = dot >= 0 ? assetPath.slice(dot).toLowerCase() : '';
  const contentType = ASSET_CONTENT_TYPES[ext];
  if (contentType && /^\/assets\/[a-z0-9._-]+$/i.test(assetPath)) {
    return {
      repoPath: assetPath,
      contentType,
      ttl: 604800,
      cacheControl: 'public, max-age=604800, stale-while-revalidate=86400',
      edgeCacheControl: 'max-age=604800, stale-while-revalidate=2592000',
    };
  }
  return null;
}

async function serveFallbackStaticAsset(request, { pathname, searchParams }) {
  const target = resolveFallbackTarget(pathname);
  if (!target) return null;
  // Keep the release in the upstream cache key, or a new page can show an image cached for the previous one.
  const version = searchParams.get('v') ?? '';
  const query = /^\d+\.\d+\.\d+$/.test(version) ? `?v=${version}` : '';
  const upstream = await fetch(`${REPO_RAW_ASSETS_BASE}${target.repoPath}${query}`, {
    method: request.method === 'HEAD' ? 'HEAD' : 'GET',
    headers: { 'User-Agent': 'chatgpt-installer-cf-worker/1.0' },
    cf: {
      cacheEverything: true,
      cacheTtlByStatus: { '200-299': target.ttl, '404': 15, '500-599': 0 },
    },
    signal: request.signal,
  }).catch(() => null);
  if (upstream?.status === 404) return null;
  if (!upstream?.ok) {
    // A rate limit or an outage is temporary. A cacheable 404 would hide a page that exists.
    return withSecurityHeaders(new Response(request.method === 'HEAD' ? null : 'Service Unavailable', {
      status: 503,
      headers: {
        'Content-Type': 'text/plain; charset=utf-8',
        'Cache-Control': 'no-store',
        'Retry-After': '30',
      },
    }));
  }
  const headers = {
    'Content-Type': target.contentType,
    'Cache-Control': target.cacheControl,
    'Cloudflare-CDN-Cache-Control': target.edgeCacheControl,
  };
  const etag = upstream.headers.get('etag');
  if (etag) headers.ETag = etag;
  return withSecurityHeaders(
    new Response(request.method === 'HEAD' ? null : upstream.body, {
      status: 200,
      headers,
    }),
  );
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const { pathname } = url;

    // HSTS only protects browsers that have already visited over HTTPS.
    // Workers Caching keys by path+query without scheme, so HTTP->HTTPS 301 must never enter shared CDN cache.
    if (url.protocol === 'http:') {
      url.protocol = 'https:';
      return withSecurityHeaders(new Response(null, {
        status: 301,
        headers: {
          Location: url.href,
          'Cache-Control': 'private, max-age=86400',
          'Cloudflare-CDN-Cache-Control': 'no-store',
        },
      }), null, false);
    }

    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return withSecurityHeaders(new Response('Method Not Allowed', {
        status: 405,
        headers: { Allow: 'GET, HEAD', 'Cache-Control': 'no-store' },
      }));
    }

    try {
      // 1. Live release & dual-source ChatGPT version metadata API
      if (pathname === '/api/latest') {
        const res = await handleLatest(request);
        if (request.method === 'HEAD') {
          return withSecurityHeaders(new Response(null, { status: res.status, headers: res.headers }));
        }
        return withSecurityHeaders(res);
      }

      // 2. Root filename convenience redirects & /dl/* or /api/download endpoints
      const rootDlTarget = ROOT_DL_REDIRECTS[pathname];
      if (rootDlTarget) {
        return withSecurityHeaders(
          new Response(null, {
            status: 302,
            headers: {
              Location: `${url.origin}${rootDlTarget}${url.search}`,
              'Cache-Control': 'public, max-age=3600, s-maxage=86400',
            },
          }),
        );
      }

      const repaired = repairDownloadUrl(url);
      if (repaired) {
        return withSecurityHeaders(new Response(null, {
          status: 302,
          headers: { Location: repaired, 'Cache-Control': 'public, max-age=3600' },
        }));
      }

      const dlRoute = DL_ROUTES[pathname];
      if (dlRoute || pathname === '/api/download') {
        const requestedVersion = url.searchParams.get('version');
        let effectiveVersion = requestedVersion;
        if (dlRoute && effectiveVersion === null) {
          effectiveVersion = (await fetchInstallerRelease(request.signal))?.version ?? null;
        }
        const pinnedCacheControl = requestedVersion !== null
          ? 'public, max-age=31536000, immutable'
          : 'public, max-age=0, s-maxage=300, must-revalidate';

        if (dlRoute && effectiveVersion && /^\d+\.\d+\.\d+$/.test(effectiveVersion) && env?.ASSETS) {
          const stagedUrl = new URL(`/_dl/v${effectiveVersion}/${dlRoute.assetName(effectiveVersion)}`, url.origin);
          const stagedRes = await env.ASSETS.fetch(forwardRequest(request, stagedUrl));
          if (stagedRes.status !== 404) {
            return withSecurityHeaders(stagedRes, {
              'Content-Type': dlRoute.contentType,
              'Content-Disposition': dlRoute.disposition(effectiveVersion),
              'Cache-Control': pinnedCacheControl,
            });
          }
        }

        const apiUrl = new URL('/api/download', url.origin);
        if (dlRoute) {
          apiUrl.searchParams.set('kind', dlRoute.kind);
          if (effectiveVersion !== null) apiUrl.searchParams.set('version', effectiveVersion);
        } else {
          apiUrl.search = url.search;
        }
        const proxiedReq = forwardRequest(request, apiUrl);
        const res = request.method === 'HEAD'
          ? await handleDownloadHead(proxiedReq)
          : await handleDownloadGet(proxiedReq);
        const extraHeaders = dlRoute && requestedVersion === null && res.status === 200 && !request.headers.get('range')
          ? {
            'Cache-Control': 'public, max-age=0, s-maxage=300, must-revalidate',
            'Cloudflare-CDN-Cache-Control': 'max-age=300, stale-while-revalidate=3600',
          }
          : null;
        return withSecurityHeaders(res, extraHeaders);
      }

      // 3. IndexNow ownership verification (/:32hex.txt or /api/indexnow)
      const indexNowMatch = pathname.match(/^\/([a-f0-9]{32})\.txt$/);
      if (indexNowMatch || pathname === '/api/indexnow') {
        const verifyUrl = new URL('/api/indexnow', url.origin);
        if (indexNowMatch) {
          verifyUrl.searchParams.set('key', indexNowMatch[1]);
        } else {
          verifyUrl.search = url.search;
        }
        return withSecurityHeaders(handleIndexNow(forwardRequest(request, verifyUrl)));
      }

      // 4. Legacy Vercel Web Analytics script shim (prevents 404 console noise on Cloudflare)
      if (pathname === '/_vercel/insights/script.js') {
        return withSecurityHeaders(new Response(
          request.method === 'HEAD' ? null : '/* Cloudflare Workers Edge */\n',
          {
            status: 200,
            headers: {
              'Content-Type': 'application/javascript; charset=utf-8',
              'Cache-Control': 'public, max-age=86400',
            },
          },
        ));
      }

      // 5. Root /favicon.ico -> /assets/favicon.ico
      if (pathname === '/favicon.ico' && env?.ASSETS) {
        const iconRes = await env.ASSETS.fetch(forwardRequest(request, new URL('/assets/favicon.ico', url.origin)));
        if (iconRes.status !== 404) {
          return withSecurityHeaders(iconRes, {
            'Cache-Control': 'public, max-age=604800, stale-while-revalidate=86400',
          });
        }
      }

      // 6. Static Assets binding (HTML, CSS, JS, sitemaps, icons, staged downloads)
      if (env?.ASSETS) {
        const assetRes = await env.ASSETS.fetch(request);
        if (assetRes.status !== 404) {
          return withSecurityHeaders(assetRes);
        }
      }

      // 7. Canonical trailing-slash normalization & edge-cached GitHub main fallback
      if (HTML_NO_SLASH_RE.test(pathname)) {
        return withSecurityHeaders(Response.redirect(`${url.origin}${pathname}/${url.search}`, 308));
      }
      if (pathname === '/index.html' || HTML_INDEX_RE.test(pathname)) {
        return withSecurityHeaders(Response.redirect(`${url.origin}${pathname.slice(0, -10)}${url.search}`, 308));
      }
      const fallbackAsset = await serveFallbackStaticAsset(request, url);
      if (fallbackAsset) return fallbackAsset;

      return withSecurityHeaders(new Response('Not Found', {
        status: 404,
        headers: {
          'Content-Type': 'text/plain; charset=utf-8',
          'Cache-Control': 'public, max-age=60',
        },
      }));
    } catch (error) {
      console.error(JSON.stringify({
        message: 'unhandled worker error',
        method: request.method,
        path: pathname,
        error: error instanceof Error ? error.message : String(error),
      }));
      return withSecurityHeaders(new Response('Internal Server Error', {
        status: 500,
        headers: {
          'Content-Type': 'text/plain; charset=utf-8',
          'Cache-Control': 'no-store',
        },
      }));
    }
  },
};
