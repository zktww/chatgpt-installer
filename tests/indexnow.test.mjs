import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { notify, plan } from '../scripts/indexnow.mjs';
import { GET } from '../website/api/indexnow.mjs';

const root = 'https://installer.zktww.cn/';
const guide = root + 'guides/install/';
const removed = root + 'old/';
const key = 'a'.repeat(32);
const proof = root + key + '.txt';
const xml = readFileSync('website/sitemap.xml', 'utf8').replaceAll('\r\n', '\n');
const pages = plan(guide, removed);

test('only new, changed and removed canonical URLs are selected once', () => {
  const current = [root, guide, guide].join('\n');
  assert.deepEqual(plan(current).map(p => p.url), [root, guide]);
  assert.deepEqual(plan(current, current, new Set(['website/app.js'])), []);
  assert.deepEqual(plan(current, current, new Set(['website/index.html'])).map(p => p.url), [root]);
  assert.deepEqual(plan(current, [root, removed].join('\r\n')), pages);
  assert.deepEqual(pages[1], { url: removed, html: null });
  for (const bad of ['https://example.org/', root + '../', root + '?p=1', root + 'dl/example.exe']) {
    assert.throws(() => plan(bad), /Invalid canonical/);
    assert.throws(() => plan(root, bad), /Invalid canonical/);
  }
});

test('verification route rejects missing, duplicate and unrelated keys', () => {
  for (const query of ['', '?key=bad', '?key=' + key, '?key=' + key + '&key=' + key]) {
    assert.equal(GET(new Request(root + 'api/indexnow' + query)).status, 404);
  }
});

function mockSite(status, override = {}) {
  const posts = [];
  const request = async (url, options) => {
    assert.equal(options.redirect, 'error');
    if (options.method === 'POST') {
      assert.equal(url, 'https://www.bing.com/indexnow');
      posts.push(JSON.parse(options.body));
      return new Response(null, { status });
    }
    if (url in override) return override[url]();
    if (url === proof) return new Response(key);
    if (url === root + 'sitemap.xml') return new Response(xml);
    if (url === guide) return new Response(pages[0].html);
    if (url === removed) return new Response(null, { status: 410 });
    throw new Error('unexpected URL');
  };
  return { posts, request };
}

test('one batch is sent after successful production checks', async () => {
  for (const status of [200, 202]) {
    const { posts, request } = mockSite(status);
    assert.equal(await notify(pages, key, request, 1), status);
    assert.deepEqual(posts, [{
      host: 'installer.zktww.cn', key, keyLocation: proof, urlList: [guide, removed],
    }]);
  }
});

test('stale content, unverified ownership and incomplete removals prevent notification', async () => {
  for (const url of [guide, removed, root + 'sitemap.xml', proof]) {
    const { posts, request } = mockSite(200, { [url]: () => new Response('old') });
    await assert.rejects(notify(pages, key, request, 1), /Production mismatch/);
    assert.equal(posts.length, 0);
  }
  const offline = () => assert.fail('unexpected request');
  await notify([], undefined, offline);
  await assert.rejects(notify(pages, 'invalid', offline), /INDEXNOW_KEY/);
});

test('rejected submissions fail without retrying the POST', async () => {
  for (const status of [403, 422, 429, 500]) {
    const { posts, request } = mockSite(status);
    await assert.rejects(notify(pages, key, request), new RegExp('HTTP ' + status));
    assert.equal(posts.length, 1);
  }
});
