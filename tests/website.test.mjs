import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { GET as latest } from '../website/api/latest.mjs';
import { GET as download, HEAD } from '../website/api/download.mjs';

const request = (path, init) => new Request(new URL(path, 'https://example.test'), init);

test('installer metadata does not wait for the MSIX provider and pins all assets', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, {
    status: 302, headers: { location: 'https://github.com/zktww/chatgpt-installer/releases/tag/v2.3.4' },
  }));
  const response = await latest(request('/api/latest?installer=1'));
  assert.equal(response.status, 200);
  assert.equal(fetch.mock.callCount(), 1);
  const data = await response.json();
  assert.equal(data.version, '2.3.4');
  for (const name of ['portableUrl', 'setupUrl', 'checksumsUrl']) {
    assert.equal(new URL(data[name], 'https://example.test').searchParams.get('version'), data.version);
  }
});

test('versioned proxies use the same release and preserve range headers', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, {
    status: 206, headers: { 'content-range': 'bytes 1-2/3' },
  }));
  for (const [kind, name] of Object.entries({
    portable: 'chatgpt-installer.exe', setup: 'chatgpt-installer_2.3.4_x64-setup.exe', checksums: 'SHA256SUMS.txt',
  })) {
    const response = await download(request('/api/download?kind=' + kind + '&version=2.3.4', {
      headers: { Range: 'bytes=1-2', 'If-Range': '"tag"' },
    }));
    const [url, init] = fetch.mock.calls.at(-1).arguments;
    assert.equal(url, 'https://github.com/zktww/chatgpt-installer/releases/download/v2.3.4/' + name);
    assert.equal(init.headers.Range, 'bytes=1-2');
    assert.equal(init.headers['If-Range'], '"tag"');
    assert.equal(response.headers.get('content-range'), 'bytes 1-2/3');
    assert.equal(response.headers.get('cache-control'), null);
  }
  assert.equal(fetch.mock.callCount(), 3);
});

test('reject malformed versions before requesting a download', async t => {
  const fetch = t.mock.method(globalThis, 'fetch', () => { throw new Error('unexpected fetch'); });
  const response = await HEAD(request('/api/download?version=1.2.3%2Fextra', { method: 'HEAD' }));
  assert.equal(response.status, 400);
  assert.equal(fetch.mock.callCount(), 0);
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
  assert.deepEqual(data.official, { version: '26.1.2.3', updatedAt: '2026-01-05', sizeMb: 700 });
  assert.equal(data.tag, undefined);
  assert.equal(data.portableUrl, '/dl/chatgpt-installer.exe');
});

test('a missing package version stays unknown even when installer downloads are available', async t => {
  t.mock.method(globalThis, 'fetch', async url => url.includes('github.com')
    ? new Response(null, { status: 302, headers: { location: '/releases/tag/v2.3.4' } })
    : new Response(null, { headers: { 'x-ms-meta-package_version': 'not-a-version' } }));
  const data = await (await latest(request('/api/latest'))).json();
  assert.equal(data.tag, 'v2.3.4');
  assert.equal(data.official, null);
  assert.equal(data.checksumsUrl, '/dl/SHA256SUMS.txt?version=2.3.4');
});

test('both site translations keep release sync markers without claiming live data before a lookup', () => {
  const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
  const { version } = JSON.parse(read('package.json'));
  for (const path of ['website/index.html', 'website/en/index.html']) {
    const html = read(path);
    const metadata = JSON.parse(html.match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)[1]);
    const [app, faq] = metadata['@graph'];
    assert.equal(app.softwareVersion, version);
    const labels = [...html.matchAll(/<span hidden data-release-tag>(v[\d.]+)<\/span>/g)];
    assert.deepEqual(labels.map(m => m[1]), ['v' + version, 'v' + version]);
    assert.doesNotMatch(html, /data-official-ver>v\d/);
    assert.match(html, /class="live-dot"[^>]* hidden>/);
    assert.match(faq.mainEntity[0].acceptedAnswer.text, /Google Analytics/);
    assert.match(html, /<p>[^<]*Google Analytics/);
  }
});
