import test from 'node:test';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { published, signing, policySigning, releaseHasArm64 } from '../scripts/published-release.mjs';
import { guides } from '../scripts/guide-content.mjs';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { GET as latest } from '../website/api/latest.mjs';
import { GET as download, HEAD } from '../website/api/download.mjs';
import worker from '../website/worker.mjs';
import { parseChecksums, stageRelease } from '../scripts/stage-website-dl.mjs';
import { generateEphemeralTestKeyPair, signChecksums } from '../scripts/sign-release.mjs';

const request = (path, init) => new Request(new URL(path, 'https://example.test'), init);

test('installer metadata does not wait for the MSIX provider and pins all assets', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, {
    status: 302, headers: { location: 'https://github.com/zktww/chatgpt-installer/releases/tag/v2.3.4' },
  }));
  const response = await latest(request('/api/latest?installer=1'));
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('cloudflare-cdn-cache-control'), null, 'Self-updates keep the existing edge policy');
  assert.equal(response.headers.get('cache-control'), 'public, max-age=300, s-maxage=900, stale-while-revalidate=86400');
  assert.equal(fetch.mock.callCount(), 1);
  const data = await response.json();
  assert.equal(data.version, '2.3.4');
  for (const name of ['portableUrl', 'arm64PortableUrl', 'setupUrl', 'arm64SetupUrl', 'checksumsUrl', 'signatureUrl']) {
    assert.equal(new URL(data[name], 'https://example.test').searchParams.get('version'), data.version);
  }
});

test('versioned proxies use the same release and preserve range headers', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, {
    status: 206, headers: { etag: '"tag"', 'content-range': 'bytes 1-2/3' },
  }));
  for (const [kind, name] of Object.entries({
    portable: 'chatgpt-installer.exe',
    'portable-arm64': 'chatgpt-installer-arm64.exe',
    setup: 'chatgpt-installer_2.3.4_x64-setup.exe',
    'setup-arm64': 'chatgpt-installer_2.3.4_arm64-setup.exe',
    checksums: 'SHA256SUMS.txt',
    signature: 'SHA256SUMS.sig',
  })) {
    const response = await download(request('/api/download?kind=' + kind + '&version=2.3.4', {
      headers: { Range: 'bytes=1-2', 'If-Range': '"tag"' },
    }));
    const [url, init] = fetch.mock.calls.at(-1).arguments;
    assert.equal(url, 'https://github.com/zktww/chatgpt-installer/releases/download/v2.3.4/' + name);
    assert.equal(init.headers.Range, 'bytes=1-2');
    assert.equal(init.headers['If-Range'], '"tag"');
    assert.equal(init.cf?.cacheEverything, true);
    assert.equal(init.cf?.cacheTtlByStatus?.['200-299'], 31536000);
    assert.equal(response.headers.get('content-range'), 'bytes 1-2/3');
    assert.equal(response.headers.get('cache-control'), 'no-store');
  }
  assert.equal(fetch.mock.callCount(), 6);
});

test('only a matching strong tag or exact HTTP date can resume a release', async t => {
  const modified = 'Mon, 05 Jan 2026 12:00:00 GMT';
  let partial;
  const fetch = t.mock.method(globalThis, 'fetch', async (_, init) => {
    if (init.headers.Range) return partial;
    assert.equal(init.headers['If-Range'], undefined);
    return new Response(init.method === 'HEAD' ? null : 'full', { headers: { etag: '"new"' } });
  });
  for (const [value, responseHeaders, status, valid] of [
    ['"old"', { etag: '"new"' }, 206, false],
    ['"old"', {}, 206, false],
    ['W/"new"', { etag: 'W/"new"' }, 206, false],
    [modified, { 'Last-Modified': modified }, 206, true],
    [modified, { 'Last-Modified': modified.replace('12:', '13:') }, 206, false],
    ['"old"', {}, 416, false], ['"new"', { etag: '"new"' }, 416, true],
    ['"old"', {}, 412, false],
  ]) {
    for (const [method, path] of [['GET', '?kind=portable'], ['HEAD', '?kind=checksums&version=1.8.0']]) {
      partial = new Response(method === 'GET' ? 'part' : null, { status, headers: responseHeaders });
      const before = fetch.mock.callCount();
      const result = await (method === 'HEAD' ? HEAD : download)(request('/api/download' + path, {
        method, headers: { range: 'bytes=1-', 'if-range': value },
      }));
      assert.equal(result.status, valid ? status : 200);
      assert.equal(fetch.mock.callCount() - before, valid ? 1 : 2);
      assert.equal(await result.text(), method === 'HEAD' || result.status === 416 ? '' : valid ? 'part' : 'full');
      if (!valid && method === 'GET') assert.equal(partial.bodyUsed, true);
    }
  }
});

test('failed full retries never redirect a stale range or return unverified bytes', async t => {
  t.mock.method(console, 'error', () => {});
  let retry;
  t.mock.method(globalThis, 'fetch', async (_, init) => {
    if (init.headers.Range) return new Response('unrelated', { status: 206 });
    if (!retry) throw new Error('offline');
    return new Response('unexpected', { status: retry });
  });
  for (retry of [206, 416, 503, null]) {
    const result = await download(request('/api/download', { headers: { Range: 'bytes=1-', 'If-Range': '"old"' } }));
    assert.equal(result.status, 502);
    assert.equal(result.headers.get('location'), null);
    assert.equal(result.headers.get('cache-control'), 'no-store');
  }
});

test('unsatisfiable ranges preserve 416 and the upstream length without a redirect or error log', async t => {
  const errors = t.mock.method(console, 'error', () => {});
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, {
    status: 416, headers: { 'Content-Range': 'bytes */123' },
  }));
  for (const kind of ['portable', 'setup', 'checksums']) {
    for (const method of ['GET', 'HEAD']) {
      const handler = method === 'HEAD' ? HEAD : download;
      const response = await handler(request('/api/download?kind=' + kind + '&version=2.3.4', {
        method, headers: { Range: 'bytes=123-' },
      }));
      const [, init] = fetch.mock.calls.at(-1).arguments;
      assert.equal(init.method, method);
      assert.equal(init.headers.Range, 'bytes=123-');
      assert.equal(response.status, 416);
      assert.equal(response.headers.get('content-range'), 'bytes */123');
      assert.equal(response.headers.get('location'), null);
      assert.equal(response.body, null);
    }
  }
  assert.equal(fetch.mock.callCount(), 6);
  assert.equal(errors.mock.callCount(), 0);
});

test('reject malformed versions before requesting a download', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', () => { throw new Error('unexpected fetch'); });
  const response = await HEAD(request('/api/download?version=1.2.3%2Fextra', { method: 'HEAD' }));
  assert.equal(response.status, 400);
  assert.equal(fetch.mock.callCount(), 0);
});

test('missing upstream release version returns 404 without logging runtime error while 5xx falls back cleanly', async t => {
  const errLog = t.mock.method(console, 'error', () => {});
  let upstreamStatus = 404;
  t.mock.method(globalThis, 'fetch', async () => new Response('Not Found', { status: upstreamStatus }));

  const notFound = await download(request('/api/download?kind=portable&version=9.9.9'));
  assert.equal(notFound.status, 404);
  assert.equal(await notFound.text(), 'Release asset not found');
  assert.equal(errLog.mock.callCount(), 0);

  const headNotFound = await HEAD(request('/api/download?kind=portable&version=9.9.9', { method: 'HEAD' }));
  assert.equal(headNotFound.status, 404);
  assert.equal(await headNotFound.text(), '');
  assert.equal(errLog.mock.callCount(), 0);

  upstreamStatus = 502;
  const fallback = await download(request('/api/download?kind=portable&version=1.8.0'));
  assert.equal(fallback.status, 302);
  assert.equal(fallback.headers.get('location'), 'https://github.com/zktww/chatgpt-installer/releases/download/v1.8.0/chatgpt-installer.exe');
  assert.equal(errLog.mock.callCount(), 1);
});

test('the x64 source can report its own metadata without an installer release', async t => {
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (!url.endsWith('/ChatGPT-x64.msix')) throw new Error('GitHub unavailable');
    assert.equal(init.method, 'HEAD');
    return new Response(null, { headers: {
      'x-ms-meta-package_version': '26.1.2.3',
      'last-modified': 'Mon, 05 Jan 2026 01:02:03 GMT',
      'content-length': String(700 * 1024 * 1024),
    } });
  });
  const data = await (await latest(request('/api/latest'))).json();
  assert.deepEqual(data.official, { version: '26.1.2.3', updatedAt: '2026-01-05', sizeMb: 700, source: 'OpenAI CDN' });
  assert.equal(data.tag, undefined);
  assert.equal(data.portableUrl, '/dl/chatgpt-installer.exe');
});

test('latest compares OpenAI CDN and Microsoft Store 4-part versions, preferring higher and OpenAI on ties', async t => {
  let oaVer = '26.1215.2850.0';
  let stVer = '26.1215.5372.0';
  t.mock.method(globalThis, 'fetch', async url => {
    if (url.includes('github.com')) {
      return new Response(null, { status: 302, headers: { location: '/releases/tag/v1.8.1' } });
    }
    if (url.endsWith('/ChatGPT-x64.msix')) {
      return new Response(null, {
        headers: {
          'x-ms-meta-package_version': oaVer,
          'last-modified': 'Mon, 15 Dec 2026 00:00:00 GMT',
          'content-length': String(745 * 1024 * 1024),
        },
      });
    }
    return Response.json({
      Product: {
        ProductId: '9PLM9XGG6VKS',
        DisplaySkuAvailabilities: [{
          Sku: {
            LastModifiedDate: '2026-12-19T10:05:04Z',
            Properties: {
              Packages: [
                {
                  PackageFullName: 'OpenAI.CodexBeta_99.0.0.0_x64__2p2nqsd0c76g0',
                  PackageFormat: 'Msix',
                  Architectures: ['x64'],
                  MaxDownloadSizeInBytes: 900 * 1024 * 1024,
                },
                {
                  PackageFullName: `OpenAI.Codex_${stVer}_x64__2p2nqsd0c76g0`,
                  PackageFormat: 'Msix',
                  Architectures: ['x64'],
                  PlatformDependencies: [{ PlatformName: 'Windows.Desktop' }],
                  MaxDownloadSizeInBytes: 816 * 1024 * 1024,
                },
              ],
            },
          },
        }],
      },
    });
  });

  // 1. Store newer -> reports Microsoft Store
  const complete = await latest(request('/api/latest'));
  // s-maxage or must-revalidate here would disable stale-while-revalidate at the edge.
  assert.equal(complete.headers.get('cloudflare-cdn-cache-control'), 'max-age=900, stale-while-revalidate=21600');
  const storeWins = await complete.json();
  assert.deepEqual(storeWins.official, {
    version: '26.1215.5372.0',
    updatedAt: '2026-12-19',
    sizeMb: 816,
    source: 'Microsoft Store',
  });

  // 2. Equal 4-part version -> prefers OpenAI CDN
  oaVer = '26.1215.5372.0';
  const tieWins = await (await latest(request('/api/latest'))).json();
  assert.deepEqual(tieWins.official, {
    version: '26.1215.5372.0',
    updatedAt: '2026-12-15',
    sizeMb: 745,
    source: 'OpenAI CDN',
  });
});

test('a missing package version stays unknown even when installer downloads are available', async t => {
  t.mock.method(globalThis, 'fetch', async url => url.includes('github.com')
    ? new Response(null, { status: 302, headers: { location: '/releases/tag/v2.3.4' } })
    : new Response(null, { headers: { 'x-ms-meta-package_version': 'not-a-version' } }));
  const res = await latest(request('/api/latest'));
  assert.equal(res.headers.get('cache-control'), 'public, max-age=30, s-maxage=30');
  assert.equal(res.headers.get('cloudflare-cdn-cache-control'), null);
  const data = await res.json();
  assert.equal(data.tag, 'v2.3.4');
  assert.equal(data.official, null);
  assert.equal(data.checksumsUrl, '/dl/SHA256SUMS.txt?version=2.3.4');
});

test('latest falls back across GitHub API and published-release.json when redirect lookup is throttled', async t => {
  let apiStatus = 200;
  let apiBody = { tag_name: 'v1.9.5', draft: false, prerelease: false };
  t.mock.method(globalThis, 'fetch', async url => {
    const target = String(url);
    if (target === 'https://github.com/zktww/chatgpt-installer/releases/latest') {
      return new Response('Too Many Requests', { status: 429 });
    }
    if (target === 'https://api.github.com/repos/zktww/chatgpt-installer/releases/latest') {
      return apiStatus === 200
        ? Response.json(apiBody)
        : new Response('rate limit', { status: apiStatus });
    }
    if (target === 'https://raw.githubusercontent.com/zktww/chatgpt-installer/main/scripts/published-release.json') {
      return Response.json({ version: '1.9.1', signature: 'unsigned' });
    }
    return new Response('unexpected', { status: 404 });
  });

  // 1. Redirect throttled (429) -> resolves from GitHub Releases API with full cache headers
  const fromApi = await latest(request('/api/latest?installer=1'));
  assert.equal(fromApi.status, 200);
  assert.equal(fromApi.headers.get('cache-control'), 'public, max-age=300, s-maxage=900, stale-while-revalidate=86400');
  assert.equal((await fromApi.json()).version, '1.9.5');

  // 2. Draft/prerelease or API 403 -> resolves verified published-release.json from Fastly raw CDN
  apiBody = { tag_name: 'v2.0.0-rc.1', draft: false, prerelease: true };
  const fromRawOnPrerelease = await latest(request('/api/latest?installer=1'));
  assert.equal((await fromRawOnPrerelease.json()).version, '1.9.1');

  apiStatus = 403;
  const fromRawOnLimit = await latest(request('/api/latest?installer=1'));
  const rawJson = await fromRawOnLimit.json();
  assert.equal(rawJson.version, '1.9.1');
  assert.equal(rawJson.portableUrl, '/dl/chatgpt-installer.exe?version=1.9.1');

  // 3. Redirect hanging/aborting on its per-step timeout still falls back cleanly
  t.mock.method(globalThis, 'fetch', async url => {
    const target = String(url);
    if (target === 'https://github.com/zktww/chatgpt-installer/releases/latest') {
      throw new DOMException('The operation was aborted due to timeout', 'TimeoutError');
    }
    if (target === 'https://api.github.com/repos/zktww/chatgpt-installer/releases/latest') {
      throw new DOMException('The operation was aborted due to timeout', 'TimeoutError');
    }
    return Response.json({ version: '1.9.1', signature: 'unsigned' });
  });
  const fromRawAfterTimeout = await latest(request('/api/latest?installer=1'));
  assert.equal(fromRawAfterTimeout.status, 200);
  assert.equal((await fromRawAfterTimeout.json()).version, '1.9.1');
});

test('both site translations keep release sync markers without claiming live data before a lookup', () => {
  const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
  const { version } = published;
  for (const path of ['website/index.html', 'website/en/index.html']) {
    const html = read(path);
    const metadata = JSON.parse(html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)[1]);
    const [app, faq] = metadata['@graph'];
    assert.equal(app.softwareVersion, version);
    const lang = path.includes('/en/') ? 'en' : 'zh';
    assert.equal(html.split(signing[lang]).length - 1, 2, 'Check visible FAQ and structured metadata');
    assert.ok(html.includes(policySigning[lang]), 'Keep footer code-signing policy version in sync');
    for (const article of ['install', 'smartscreen']) {
      assert.ok(read(path.replace('index.html', 'guides/' + article + '/index.html')).includes(signing[lang]));
    }
    assert.ok(read('website/llms.txt').includes('- Current Version: v' + version + '\n') ||
      read('website/llms.txt').includes('- Current Version: v' + version + '\r\n'));
    const pins = [...html.matchAll(/\/dl\/([\w.-]+)\?version=([\d.]+)/g)];
    const expectedPins = releaseHasArm64(version)
      ? new Set([
        'chatgpt-installer.exe',
        'chatgpt-installer-arm64.exe',
        'chatgpt-installer-setup.exe',
        'chatgpt-installer-arm64-setup.exe',
        'SHA256SUMS.txt',
      ])
      : new Set(['chatgpt-installer.exe', 'chatgpt-installer-setup.exe', 'SHA256SUMS.txt']);
    assert.deepEqual(new Set(pins.map(m => m[1])), expectedPins);
    assert.ok(pins.every(m => m[2] === version));
    assert.ok(html.includes('/releases/download/v' + version + '/chatgpt-installer.exe'));
    const labels = [...html.matchAll(/<span hidden data-release-tag>(v[\d.]+)<\/span>/g)];
    assert.deepEqual(labels.map(m => m[1]), ['v' + version, 'v' + version]);
    assert.doesNotMatch(html, /data-official-ver>v\d/);
    assert.match(html, /class="live-dot"[^>]* hidden>/);
    assert.doesNotMatch(html, /src="\/_vercel\/insights\/script\.js"/);
    assert.match(html, /Invoke-RestMethod 'https:\/\/installer\.zktww\.cn\/api\/latest\?installer=1'/);

    assert.match(faq.mainEntity[0].acceptedAnswer.text, /Google Analytics/);
    assert.doesNotMatch(faq.mainEntity[0].acceptedAnswer.text, /Vercel Web Analytics/);
    assert.match(html, /<p>[^<]*Google Analytics/);
    assert.doesNotMatch(html, /Vercel Web Analytics/);
  }
});

test('generated guides and both sitemaps stay in sync with the source', () => {
  execFileSync(process.execPath, [fileURLToPath(new URL('../scripts/build-guides.mjs', import.meta.url)), '--check']);
});

test('every article is linked, has reciprocal language metadata, and points to real sections', () => {
  const read = file => readFileSync(new URL('../website/' + file, import.meta.url), 'utf8');
  const home = 'https://installer.zktww.cn/';
  const roots = [home, home + 'en/'];
  const pages = [...roots, ...guides.flatMap(({ slug }) => roots.map(root => root + 'guides/' + slug + '/'))];
  assert.equal(new Set(pages).size, pages.length);
  assert.ok(guides.some(g => g.slug === 'smartscreen'));
  const xml = read('sitemap.xml');
  assert.deepEqual(read('sitemap.txt').trim().split(/\r?\n/), pages);
  assert.deepEqual(Array.from(xml.matchAll(/<loc>(.*?)<\/loc>/g), m => m[1]), pages);
  const page = url => read(new URL(url).pathname.slice(1) + 'index.html');
  const titles = new Set();
  for (const url of pages) {
    const html = page(url);
    const graph = JSON.parse(html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)[1])['@graph'];
    const en = url.startsWith(roots[1]);
    const relative = url.slice(roots[Number(en)].length);
    const zhUrl = home + relative;
    const block = xml.split('<loc>' + url + '</loc>')[1].split('</url>')[0];
    assert.ok(html.includes('<link rel="canonical" href="' + url + '">'));
    assert.ok(html.includes('property="og:url" content="' + url + '"'));
    for (const [lang, href] of [['zh-CN', zhUrl], ['en', roots[1] + relative], ['x-default', zhUrl]]) {
      const link = 'hreflang="' + lang + '" href="' + href + '"';
      assert.ok(html.includes(link) && block.includes(link), url + ' ' + link);
    }
    titles.add(html.match(/<title>(.*?)<\/title>/)[1]);
    if (relative) {
      const article = graph.find(item => item['@type'] === 'TechArticle');
      assert.equal(article.url, url);
      assert.ok(html.includes('<h1>' + article.headline + '</h1>'));
      assert.equal(article.inLanguage, en ? 'en' : 'zh-CN');
      const crumbs = graph.find(item => item['@type'] === 'BreadcrumbList').itemListElement;
      assert.equal(crumbs.at(-1).item, url);
      assert.ok(page(roots[Number(en)]).includes('href="' + new URL(url).pathname + '"'));
      assert.ok(read('llms.txt').includes(url));
      for (const [, href] of html.matchAll(/<a [^>]*href="([/#][^"]+)"/g)) {
        const target = new URL(href, url);
        assert.ok(pages.includes(target.origin + target.pathname), href);
        if (target.hash) assert.ok(page(target).includes('id="' + target.hash.slice(1) + '"'), href);
      }
      continue;
    }
    assert.equal(graph.find(item => item['@type'] === 'SoftwareApplication').url, url);
    const questions = graph.find(item => item['@type'] === 'FAQPage').mainEntity;
    const architecture = questions.find(q => q.name.includes('ARM64'));
    assert.ok(html.includes('<p>' + architecture.acceptedAnswer.text + '</p>'));
    assert.doesNotMatch(html, /data-copy="winget install /, 'Do not offer an unapproved WinGet command');
  }
  assert.equal(titles.size, pages.length);
});

test('README links and website images match the release and language', () => {
  const bytes = path => readFileSync(new URL('../' + path, import.meta.url));
  const { version } = JSON.parse(bytes('package.json'));
  const notes = `docs/release-notes-v${version}.md`;
  const parts = bytes(notes).toString().split(/^## English\s*$/m);
  assert.equal(parts.length, 2, 'Missing bilingual release notes');
  const expectedNotesFiles = releaseHasArm64(version)
    ? [
      'chatgpt-installer.exe',
      'chatgpt-installer-arm64.exe',
      'chatgpt-installer_' + version + '_x64-setup.exe',
      'chatgpt-installer_' + version + '_arm64-setup.exe',
      'SHA256SUMS.txt',
      'SHA256SUMS.sig',
    ]
    : ['chatgpt-installer.exe', 'chatgpt-installer_' + version + '_x64-setup.exe', 'SHA256SUMS.txt'];
  for (const part of parts) {
    for (const file of expectedNotesFiles) {
      assert.ok(part.includes('/releases/download/v' + version + '/' + file + ')'), 'Check release link for ' + file);
    }
  }
  const lock = JSON.parse(bytes('package-lock.json'));
  for (const value of [lock.version, lock.packages[''].version, JSON.parse(bytes('src-tauri/tauri.conf.json')).version,
    bytes('src-tauri/Cargo.toml').toString().match(/^version\s*=\s*"([^"]+)"/m)?.[1],
    bytes('src-tauri/Cargo.lock').toString().match(/name = "chatgpt-installer"\r?\nversion = "([^"]+)"/)?.[1]]) {
    assert.equal(value, version, 'Sync package, lockfile, Tauri and Cargo versions');
  }
  for (const lang of ['zh', 'en']) {
    const zh = lang === 'zh';
    const suffix = zh ? '' : '-en';
    const readme = bytes(zh ? 'README.md' : 'README_EN.md').toString();
    const html = bytes(zh ? 'website/index.html' : 'website/en/index.html').toString();
    const home = `screenshot-home${suffix}`;
    const card = `og-card${suffix}.png`;
    const diag = `docs/diagnostics-${lang}.png`;
    assert.ok(readme.includes(`/badge/release-v${version}-`));
    assert.ok(readme.includes('https://installer.zktww.cn/dl/chatgpt-installer.exe'));
    assert.ok(readme.includes('https://installer.zktww.cn/dl/chatgpt-installer-setup.exe'));
    assert.ok(readme.includes('https://installer.zktww.cn/api/latest?installer=1'));
    assert.ok(readme.includes(`](${notes}${zh ? '' : '#english'})`), 'Review the release summary in both READMEs');
    assert.ok(readme.includes(`](website/assets/${home}.png)`));
    assert.ok(readme.includes(`](${diag})`) && bytes(diag).length > 0);
    const policyBlock = readme.split('## Code Signing Policy')[1]?.split(/^---$/m)[0] ?? '';
    assert.ok(policyBlock.includes('SignPath Foundation'), 'Missing SignPath Foundation policy block');
    assert.doesNotMatch(policyBlock, /\bv\d+\.\d+\.\d+\b/, 'Keep README Code Signing Policy version-agnostic');
    for (const file of [home + '.png', card]) {
      assert.ok(bytes('website/assets/' + file).length > 0);
      assert.ok(html.includes(`/assets/${file}?v=${version}"`), 'Refresh ' + file + ' with npm run docs:screenshots');
    }
    const webp = [720, 1120, 1880].map(width => {
      const name = home + (width === 1880 ? '' : '-' + width) + '.webp';
      const image = bytes('website/assets/' + name);
      assert.ok(image.length > 0);
      if (width === 1120) assert.ok(image.length < 50000, 'Mobile screenshot must stay under 50 KB');
      return '/assets/' + name + '?v=' + version + ' ' + width + 'w';
    });
    assert.ok(html.includes('srcset="' + webp.join(', ') + '"'));
    assert.ok(html.includes('sizes="(max-width: 960px) calc(100vw - 38px), 560px"'));
    for (const meta of ['og:image', 'twitter:image']) {
      assert.ok(html.includes(`"${meta}" content="https://installer.zktww.cn/assets/${card}?v=${version}"`));
    }
  }
  assert.deepEqual(bytes('docs/screenshot-home.png'), bytes('website/assets/screenshot-home.png'));
});

test('both MSIX FAQs distinguish prerequisites, licensing, policy and resources in use', () => {
  for (const path of ['website/index.html', 'website/en/index.html']) {
    const html = readFileSync(new URL('../' + path, import.meta.url), 'utf8');
    const metadata = JSON.parse(html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)[1]);
    const faq = metadata['@graph'].find(entry => entry['@type'] === 'FAQPage');
    const answer = faq.mainEntity.find(entry => entry.acceptedAnswer.text.includes('0x80073CFD'));
    const visible = html.match(/<details\b[^>]*>[\s\S]*?<\/details>/g)
      .find(block => block.includes('<code>0x80073CFD</code>'));
    assert.ok(visible && answer, 'Missing MSIX troubleshooting FAQ in ' + path);
    assert.ok(visible.includes(answer.name));
    assert.ok(visible.includes('https://learn.microsoft.com/en-us/windows/win32/appxpkg/troubleshooting'));
    const advice = new Map([...visible.matchAll(/<code>(0x[0-9A-F]+)<\/code> ([^<]+)<\/p>/g)]
      .map(([, code, text]) => [code, text]));
    assert.match(advice.get('0x80073CFD'), /前置条件|prerequisite/i);
    assert.match(advice.get('0x80073CFF'), /旁加载.*许可|sideloading.*licensing/i);
    assert.match(advice.get('0x80073D01'), /策略.*管理员|policy.*administrator/i);
    assert.match(advice.get('0x80073D02'), /资源.*占用|resources.*in use/i);
    assert.equal(answer.acceptedAnswer.text, [...advice].map(pair => pair.join(' ')).join(' '));
  }
});

test('versioned 200 downloads are immutable and stage-website-dl verifies SHA-256 checksums', async t => {
  t.mock.method(globalThis, 'fetch', async () => new Response('exe-bytes', {
    status: 200,
    headers: { etag: '"v1"', 'content-length': '9' },
  }));
  const pinnedRes = await download(request('/api/download?kind=portable&version=1.9.1'));
  assert.equal(pinnedRes.headers.get('cache-control'), 'public, max-age=31536000, s-maxage=31536000, immutable');
  const latestRes = await download(request('/api/download?kind=portable'));
  assert.equal(latestRes.headers.get('cache-control'), 'public, max-age=0, s-maxage=60, must-revalidate');

  const vercel = JSON.parse(readFileSync(new URL('../website/vercel.json', import.meta.url), 'utf8'));
  assert.equal(vercel.buildCommand, 'node ../scripts/stage-website-dl.mjs');
  assert.equal(vercel.outputDirectory, '.');
  for (const dest of [
    `/_dl/v${published.version}/chatgpt-installer.exe`,
    `/_dl/v${published.version}/chatgpt-installer_${published.version}_x64-setup.exe`,
    `/_dl/v${published.version}/SHA256SUMS.txt`,
  ]) {
    assert.ok(vercel.rewrites.some(r => r.destination === dest && r.has?.[0]?.value === published.version), dest);
  }

  const work = mkdtempSync(join(tmpdir(), 'stage-dl-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const portableBuf = Buffer.from('verified-portable-exe');
  const setupBuf = Buffer.from('verified-setup-exe');
  const sha = buf => createHash('sha256').update(buf).digest('hex');
  const sums = `${sha(setupBuf)}  chatgpt-installer_1.10.2_x64-setup.exe\n${sha(portableBuf)}  chatgpt-installer.exe\n`;

  let transient = true;
  const mockFetch = async url => {
    if (url.endsWith('/SHA256SUMS.txt')) return new Response(sums, { status: 200 });
    if (url.endsWith('/chatgpt-installer.exe') && transient) {
      transient = false;
      return new Response('Gateway Error', { status: 502 });
    }
    if (url.endsWith('/chatgpt-installer.exe')) return new Response(portableBuf, { status: 200 });
    return new Response(setupBuf, { status: 200 });
  };
  const staged = await stageRelease({ version: '1.10.2', baseDir: work, fetchImpl: mockFetch, retryDelayMs: 0 });
  assert.deepEqual(readFileSync(join(staged.targetDir, 'chatgpt-installer.exe')), portableBuf);
  assert.deepEqual(readFileSync(join(staged.targetDir, 'chatgpt-installer_1.10.2_x64-setup.exe')), setupBuf);

  await assert.rejects(
    () => stageRelease({
      version: '2.4.0',
      baseDir: work,
      retryDelayMs: 0,
      fetchImpl: async () => new Response(sums, { status: 200 }),
    }),
    /Missing chatgpt-installer-arm64\.exe/,
  );

  const arm64PortableBuf = Buffer.from('verified-arm64-portable-exe');
  const arm64SetupBuf = Buffer.from('verified-arm64-setup-exe');
  const sums4 = [
    `${sha(arm64PortableBuf)}  chatgpt-installer-arm64.exe`,
    `${sha(portableBuf)}  chatgpt-installer.exe`,
    `${sha(arm64SetupBuf)}  chatgpt-installer_2.5.0_arm64-setup.exe`,
    `${sha(setupBuf)}  chatgpt-installer_2.5.0_x64-setup.exe`,
  ].join('\n') + '\n';
  const testKeys = generateEphemeralTestKeyPair();
  const sig4 = signChecksums({ tag: 'v2.5.0', sumsText: sums4, privateKeyPem: testKeys.privateKeyPem });
  const staged4 = await stageRelease({
    version: '2.5.0',
    baseDir: work,
    retryDelayMs: 0,
    publicKeyHex: testKeys.publicKeyHex,
    fetchImpl: async url => {
      if (url.endsWith('/SHA256SUMS.txt')) return new Response(sums4, { status: 200 });
      if (url.endsWith('/SHA256SUMS.sig')) return new Response(sig4, { status: 200 });
      if (url.endsWith('/chatgpt-installer-arm64.exe')) return new Response(arm64PortableBuf, { status: 200 });
      if (url.endsWith('/chatgpt-installer_2.5.0_arm64-setup.exe')) return new Response(arm64SetupBuf, { status: 200 });
      if (url.endsWith('/chatgpt-installer.exe')) return new Response(portableBuf, { status: 200 });
      return new Response(setupBuf, { status: 200 });
    },
  });
  assert.deepEqual(readFileSync(join(staged4.targetDir, 'chatgpt-installer-arm64.exe')), arm64PortableBuf);
  assert.deepEqual(readFileSync(join(staged4.targetDir, 'chatgpt-installer_2.5.0_arm64-setup.exe')), arm64SetupBuf);
  assert.equal(readFileSync(join(staged4.targetDir, 'SHA256SUMS.sig'), 'utf8'), sig4);

  await assert.rejects(
    () => stageRelease({
      version: '1.10.2',
      baseDir: work,
      retryDelayMs: 0,
      fetchImpl: async url => url.endsWith('/SHA256SUMS.txt')
        ? new Response(sums, { status: 200 })
        : new Response('tampered', { status: 200 }),
    }),
    /SHA-256 mismatch/,
  );
  assert.throws(() => parseChecksums('bad line', ['chatgpt-installer.exe']), /Malformed/);
});

test('the GitHub fallback keeps the image release and never turns an upstream outage into a cacheable 404', async t => {
  let status = 200;
  const urls = [];
  t.mock.method(globalThis, 'fetch', async url => {
    urls.push(String(url));
    if (status === 0) throw new Error('upstream offline');
    return new Response('body', { status });
  });
  const image = '/assets/screenshot-home.webp';
  for (const query of ['?v=1.10.1', '?v=../secret', '']) {
    assert.equal((await worker.fetch(request(image + query), {})).status, 200);
  }
  assert.deepEqual(urls.map(url => url.split('/website')[1]), [image + '?v=1.10.1', image, image]);
  for (status of [0, 429, 500, 503]) {
    const res = await worker.fetch(request('/'), {});
    assert.equal(res.status, 503);
    assert.equal(res.headers.get('cache-control'), 'no-store');
  }
  status = 404;
  assert.equal((await worker.fetch(request('/'), {})).status, 404);
});

test('latest rechecks soon after one official source is missing and does not wait for a spare release lookup', async t => {
  let blocked = 'displaycatalog';
  t.mock.method(globalThis, 'fetch', async (url, { signal } = {}) => {
    const target = String(url);
    if (target.includes(blocked)) return new Response(null, { status: 503 });
    if (target.includes('api.github.com')) return Response.json({ tag_name: 'v2.3.4' });
    if (target.includes('raw.githubusercontent.com')) {
      return new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason), { once: true }));
    }
    if (target.includes('github.com')) return new Response(null, { status: 302, headers: { location: '/releases/tag/v2.3.4' } });
    return new Response(null, { headers: { 'x-ms-meta-package_version': '26.1.2.3' } });
  });
  const partial = await latest(request('/api/latest'));
  assert.equal(partial.headers.get('cache-control'), 'public, max-age=30, s-maxage=30');
  assert.equal(partial.headers.get('cloudflare-cdn-cache-control'), null);
  assert.equal((await partial.json()).official.source, 'OpenAI CDN');

  blocked = 'github.com/zktww/chatgpt-installer/releases/latest';
  const start = performance.now();
  assert.equal((await (await latest(request('/api/latest?installer=1'))).json()).version, '2.3.4');
  assert.ok(performance.now() - start < 1000, 'The release API answer must not wait for the raw file');
});

test('Cloudflare Worker serves APIs, staged and dynamic downloads, IndexNow, redirects, and static fallbacks', async t => {
  const errLog = t.mock.method(console, 'error', () => {});

  // 1. Non-GET/HEAD rejected with 405 + security headers
  const postRes = await worker.fetch(request('/api/latest', { method: 'POST' }), {});
  assert.equal(postRes.status, 405);
  assert.equal(postRes.headers.get('allow'), 'GET, HEAD');
  assert.equal(postRes.headers.get('x-content-type-options'), 'nosniff');

  // Plain HTTP always upgrades before any route runs, keeping path and query, without poisoning shared Worker cache.
  for (const method of ['GET', 'HEAD', 'POST']) {
    const insecure = await worker.fetch(new Request('http://example.test/dl/chatgpt-installer.exe?version=1.9.1', { method }), {});
    assert.equal(insecure.status, 301);
    assert.equal(insecure.headers.get('location'), 'https://example.test/dl/chatgpt-installer.exe?version=1.9.1');
    assert.equal(insecure.headers.get('strict-transport-security'), 'max-age=63072000; includeSubDomains; preload');
    assert.equal(insecure.headers.get('cloudflare-cdn-cache-control'), 'no-store');
    assert.match(insecure.headers.get('cache-control') || '', /^private\b/);
  }

  // 2. Analytics script shim (GET & HEAD)
  const shimGet = await worker.fetch(request('/_vercel/insights/script.js'), {});
  assert.equal(shimGet.status, 200);
  assert.match(shimGet.headers.get('content-type') || '', /javascript/);
  assert.match(await shimGet.text(), /Cloudflare Workers Edge/);
  const shimHead = await worker.fetch(request('/_vercel/insights/script.js', { method: 'HEAD' }), {});
  assert.equal(shimHead.status, 200);
  assert.equal(await shimHead.text(), '');

  // 3. Staged ASSETS fast-path for /dl/* + /favicon.ico + regular static HTML
  const envWithAssets = {
    ASSETS: {
      async fetch(req) {
        const u = new URL(req.url);
        if (u.pathname === '/_dl/v1.9.1/chatgpt-installer_1.9.1_x64-setup.exe') {
          return new Response('staged-setup', { status: 200, headers: { etag: '"s1"' } });
        }
        if (u.pathname === '/assets/favicon.ico') {
          return new Response('ico-bytes', { status: 200, headers: { 'content-type': 'image/x-icon' } });
        }
        if (u.pathname === '/') {
          return new Response('<html>ok</html>', { status: 200, headers: { 'content-type': 'text/html; charset=utf-8' } });
        }
        return new Response('Not Found', { status: 404 });
      },
    },
  };
  const stagedDl = await worker.fetch(request('/dl/chatgpt-installer-setup.exe?version=1.9.1'), envWithAssets);
  assert.equal(stagedDl.status, 200);
  assert.equal(await stagedDl.text(), 'staged-setup');
  assert.equal(stagedDl.headers.get('content-disposition'), 'attachment; filename="chatgpt-installer_1.9.1_x64-setup.exe"');
  assert.equal(stagedDl.headers.get('cache-control'), 'public, max-age=31536000, immutable');

  const favRes = await worker.fetch(request('/favicon.ico'), envWithAssets);
  assert.equal(favRes.status, 200);
  assert.equal(await favRes.text(), 'ico-bytes');

  const homeAsset = await worker.fetch(request('/'), envWithAssets);
  assert.equal(homeAsset.status, 200);
  assert.equal(await homeAsset.text(), '<html>ok</html>');

  // 4. Canonical redirects, root download redirects & GitHub raw fallback when ASSETS is absent
  for (const [from, to] of [
    ['/chatgpt-installer.exe?src=root', 'https://example.test/dl/chatgpt-installer.exe?src=root'],
    ['/chatgpt-installer-arm64.exe', 'https://example.test/dl/chatgpt-installer-arm64.exe'],
    ['/chatgpt-installer-setup.exe', 'https://example.test/dl/chatgpt-installer-setup.exe'],
    ['/chatgpt-installer-arm64-setup.exe', 'https://example.test/dl/chatgpt-installer-arm64-setup.exe'],
    ['/SHA256SUMS.txt', 'https://example.test/dl/SHA256SUMS.txt'],
    ['/SHA256SUMS.sig', 'https://example.test/dl/SHA256SUMS.sig'],
  ]) {
    const redir = await worker.fetch(request(from), {});
    assert.equal(redir.status, 302);
    assert.equal(redir.headers.get('location'), to);
  }

  // Links copied from chat apps keep working despite punctuation or an encoded query.
  for (const [from, to] of [
    ['/dl/chatgpt-installer.exe%E2%80%99', 'https://example.test/dl/chatgpt-installer.exe'],
    ['/dl/chatgpt-installer-setup.exe%3Fversion%3D1.10.2', 'https://example.test/dl/chatgpt-installer-setup.exe?version=1.10.2'],
    ['/dl/SHA256SUMS.txt?version=1.11.0%E3%80%82', 'https://example.test/dl/SHA256SUMS.txt?version=1.11.0'],
    ['/dl/chatgpt-installer-arm64.exe%EF%BC%89', 'https://example.test/dl/chatgpt-installer-arm64.exe'],
  ]) {
    const repaired = await worker.fetch(request(from), {});
    assert.equal(repaired.status, 302, from);
    assert.equal(repaired.headers.get('location'), to);
  }
  for (const unknown of ['/dl/chatgpt-installer.ex', '/dl/chatgpt-installer.exe%3Fversion%3Dlatest', '/dl/%E0%A4%A']) {
    assert.equal((await worker.fetch(request(unknown), {})).status, 404, unknown);
  }

  const noSlash = await worker.fetch(request('/en?lang=en'), {});
  assert.equal(noSlash.status, 308);
  assert.equal(noSlash.headers.get('location'), 'https://example.test/en/?lang=en');

  const indexRedirect = await worker.fetch(request('/guides/install/index.html'), {});
  assert.equal(indexRedirect.status, 308);
  assert.equal(indexRedirect.headers.get('location'), 'https://example.test/guides/install/');

  t.mock.method(globalThis, 'fetch', async url => {
    const target = String(url);
    if (target.endsWith('/website/index.html')) {
      return new Response('<!doctype html><title>zh</title>', { status: 200, headers: { etag: '"raw1"' } });
    }
    if (target.endsWith('/website/styles.css')) {
      return new Response('body{}', { status: 200 });
    }
    if (target.endsWith('/website/assets/screenshot-home.webp')) {
      return new Response('webp', { status: 200 });
    }
    if (target.includes('github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer.exe')) {
      return new Response('portable-exe', { status: 200, headers: { 'content-length': '12' } });
    }
    if (target.includes('github.com/zktww/chatgpt-installer/releases/latest')) {
      return new Response(null, { status: 302, headers: { location: '/releases/tag/v1.9.1' } });
    }
    return new Response('missing', { status: 404 });
  });

  const rawHome = await worker.fetch(request('/'), {});
  assert.equal(rawHome.status, 200);
  assert.equal(rawHome.headers.get('content-type'), 'text/html; charset=utf-8');
  assert.equal(rawHome.headers.get('cache-control'), 'public, max-age=60, stale-while-revalidate=3600');
  assert.equal(rawHome.headers.get('cloudflare-cdn-cache-control'), 'max-age=60, stale-while-revalidate=86400');
  assert.equal(rawHome.headers.get('etag'), '"raw1"');
  assert.match(await rawHome.text(), /<title>zh<\/title>/);

  const rawCss = await worker.fetch(request('/styles.css'), {});
  assert.equal(rawCss.status, 200);
  assert.equal(rawCss.headers.get('content-type'), 'text/css; charset=utf-8');
  assert.equal(rawCss.headers.get('cache-control'), 'public, max-age=300, stale-while-revalidate=86400');
  assert.equal(rawCss.headers.get('cloudflare-cdn-cache-control'), 'max-age=300, stale-while-revalidate=604800');

  const rawImgHead = await worker.fetch(request('/assets/screenshot-home.webp', { method: 'HEAD' }), {});
  assert.equal(rawImgHead.status, 200);
  assert.equal(rawImgHead.headers.get('content-type'), 'image/webp');
  assert.equal(rawImgHead.headers.get('cache-control'), 'public, max-age=604800, stale-while-revalidate=86400');
  assert.equal(rawImgHead.headers.get('cloudflare-cdn-cache-control'), 'max-age=604800, stale-while-revalidate=2592000');
  assert.equal(await rawImgHead.text(), '');

  const dynamicDl = await worker.fetch(request('/dl/chatgpt-installer.exe?version=1.9.1'), {});
  assert.equal(dynamicDl.status, 200);
  assert.equal(dynamicDl.headers.get('cache-control'), 'public, max-age=31536000, s-maxage=31536000, immutable');
  assert.equal(await dynamicDl.text(), 'portable-exe');

  // Unversioned /dl/* resolves latest release and reuses the immutable versioned asset URL
  const unversionedDl = await worker.fetch(request('/dl/chatgpt-installer.exe'), {});
  assert.equal(unversionedDl.status, 200);
  assert.equal(unversionedDl.headers.get('cache-control'), 'public, max-age=0, s-maxage=300, must-revalidate');
  assert.equal(unversionedDl.headers.get('cloudflare-cdn-cache-control'), 'max-age=300, stale-while-revalidate=3600');
  assert.equal(await unversionedDl.text(), 'portable-exe');

  const wranglerCfg = JSON.parse(readFileSync(new URL('../website/wrangler.jsonc', import.meta.url), 'utf8'));
  assert.equal(wranglerCfg.assets, undefined, 'Keep wrangler.jsonc script-only so main HTML pushes auto-sync');

  // Unversioned setup download falls back to published-release.json when redirect lookup is throttled
  t.mock.method(globalThis, 'fetch', async url => {
    const target = String(url);
    if (target === 'https://github.com/zktww/chatgpt-installer/releases/latest') {
      return new Response('throttled', { status: 429 });
    }
    if (target === 'https://api.github.com/repos/zktww/chatgpt-installer/releases/latest') {
      return new Response('rate limit', { status: 403 });
    }
    if (target === 'https://raw.githubusercontent.com/zktww/chatgpt-installer/main/scripts/published-release.json') {
      return Response.json({ version: '1.9.1', signature: 'unsigned' });
    }
    if (target === 'https://github.com/zktww/chatgpt-installer/releases/download/v1.9.1/chatgpt-installer_1.9.1_x64-setup.exe') {
      return new Response('setup-exe-191', { status: 200, headers: { 'content-length': '13' } });
    }
    return new Response('missing', { status: 404 });
  });
  const fallbackSetupRes = await download(request('/api/download?kind=setup'));
  assert.equal(fallbackSetupRes.status, 200);
  assert.equal(await fallbackSetupRes.text(), 'setup-exe-191');

  const apiLatestHead = await worker.fetch(request('/api/latest?installer=1', { method: 'HEAD' }), {});
  assert.equal(apiLatestHead.status, 200);
  assert.equal(await apiLatestHead.text(), '');

  // 5. IndexNow route rejects unknown keys and blocks internal config files
  const badKey = await worker.fetch(request('/' + '0'.repeat(32) + '.txt'), {});
  assert.equal(badKey.status, 404);
  const internalCfg = await worker.fetch(request('/wrangler.jsonc'), {});
  assert.equal(internalCfg.status, 404);
  assert.equal(errLog.mock.callCount(), 0);
});
