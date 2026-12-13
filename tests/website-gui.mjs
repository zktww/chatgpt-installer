import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const origin = 'https://installer.test';
const releases = 'https://github.com/zktww/chatgpt-installer/releases';
const assets = ['/styles.css', '/app.js', '/assets/icon-64.png', '/assets/favicon.ico',
  '/assets/apple-touch-icon.png', '/assets/screenshot-home.webp', '/assets/screenshot-home.png',
  '/assets/screenshot-home-en.webp', '/assets/screenshot-home-en.png'];
const files = new Map([['/', '/index.html'], ['/en/', '/en/index.html'], ...assets.map(p => [p, p])]);

export async function checkWebsite(browser) {
  const page = await browser.newPage({ locale: 'zh-CN', serviceWorkers: 'block' });
  const errors = [];
  const tag = 'v99.2.3';
  const official = { version: '26.5.1.0', updatedAt: '2026-05-01', sizeMb: 723 };
  let response;
  try {
    page.setDefaultTimeout(5000);
    page.on('pageerror', e => errors.push(String(e)));
    // Never send requests outside the fixture or write to the system clipboard.
    await page.route('**/*', route => {
      const url = new URL(route.request().url());
      if (url.origin !== origin) return route.abort();
      if (url.pathname === '/api/latest') return response ? route.fulfill({ json: response }) : route.abort();
      const file = files.get(url.pathname);
      if (!file) return route.abort();
      return route.fulfill({ path: fileURLToPath(new URL('../website' + file, import.meta.url)) });
    });
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'clipboard', { value: {
        writeText: async text => { window.copied = text; },
      } });
    });
    for (const [lang, width, payload] of [
      ['zh', 1280, { tag, official }],
      ['en', 390, { tag, official }],
      ['zh', 390, { tag, official: null }],
      ['en', 1280, { tag: 'v0.0.1', official }],
      ['zh', 1280, null],
    ]) {
      response = payload;
      await page.setViewportSize({ width, height: 850 });
      await page.goto(origin + (lang === 'zh' ? '/?lang=zh' : '/en/'));
      const known = !!payload?.official;
      const expected = known ? 'v' + official.version : lang === 'zh' ? '版本暂无法确认' : 'Unavailable';
      await page.locator('[data-official-ver]').filter({ hasText: expected }).waitFor();
      assert.equal(await page.locator('.live-dot').isVisible(), known);
      const meta = page.locator('[data-official-meta]');
      assert.equal(await meta.isVisible(), known);
      if (known) assert.equal(await meta.textContent(),
        (lang === 'zh' ? '文件更新于 ' : 'File updated ') + '2026-05-01 · 723 MiB');

      const pinned = payload?.tag === tag;
      const labels = page.locator('[data-release-tag]');
      assert.equal(await labels.first().isVisible(), pinned);
      if (pinned) assert.deepEqual(await labels.allTextContents(), [tag, tag]);
      assert.equal(await page.locator('.pill').getAttribute('href'), releases + (pinned ? '/tag/' + tag : '/latest'));
      const downloads = await page.locator('a').evaluateAll(links =>
        links.filter(link => link.pathname.startsWith('/dl/')).map(link => link.href));
      const query = pinned ? '?version=' + tag.slice(1) : '';
      for (const name of ['chatgpt-installer.exe', 'chatgpt-installer-setup.exe', 'SHA256SUMS.txt']) {
        assert.ok(downloads.includes(origin + '/dl/' + name + query));
      }
      assert.ok(downloads.every(href => new URL(href).search === query));
      assert.equal(await page.locator('[data-github-portable]').getAttribute('href'),
        releases + (pinned ? '/download/' + tag : '/latest/download') + '/chatgpt-installer.exe');
      if (width === 390) {
        await page.locator('[data-copy-portable]').click();
        assert.equal(await page.evaluate(() => window.copied), 'https://installer.zktww.cn/dl/chatgpt-installer.exe' + query);
      }
      assert.equal(await page.locator('.matrix tbody tr').count(), 4);
      assert.ok(await page.locator('.matrix').evaluate(el => el.scrollWidth <= el.clientWidth + 1));
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
        lang + ' page overflow at ' + width + 'px');
    }
    assert.deepEqual(errors, []);
    console.log('Website passed: bilingual release links, offline fallback, mobile copy and layout.');
  } finally {
    await page.close();
  }
}
