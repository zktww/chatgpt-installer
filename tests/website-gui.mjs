import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

const origin = 'https://installer.test';
const releases = 'https://github.com/zktww/chatgpt-installer/releases';
const assets = ['/styles.css', '/app.js', '/assets/icon-64.png', '/assets/favicon.ico',
  '/assets/apple-touch-icon.png', '/assets/screenshot-home.webp', '/assets/screenshot-home.png',
  '/assets/screenshot-home-en.webp', '/assets/screenshot-home-en.png'];
const files = new Map([['/', '/index.html'], ['/en/', '/en/index.html'], ...assets.map(p => [p, p])]);

export async function checkWebsite(browser) {
  const page = await browser.newPage({ locale: 'en-US', serviceWorkers: 'block' });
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
        writeText: async text => {
          if (window.denyCopy) throw new Error('Clipboard disabled');
          window.copied = text;
        },
      } });
      document.execCommand = () => {
        if (window.denyCopy === 'throw') throw new Error('Legacy copying disabled');
        return false;
      };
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
      const home = page.locator('.hero picture img');
      const image = await home.evaluate(async img => {
        await img.decode();
        return [new URL(img.currentSrc).pathname, img.naturalWidth, img.naturalHeight];
      });
      assert.deepEqual(image, [`/assets/screenshot-home${lang === 'zh' ? '' : '-en'}.webp`, 1880, 1240]);
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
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
        const direct = page.locator('.alt-dl.h5-only a');
        assert.ok(await direct.isVisible());
        assert.equal(await direct.evaluate(link => link.href), origin + '/dl/chatgpt-installer.exe' + query);
        await page.locator('[data-copy-portable]').click();
        assert.equal(await page.evaluate(() => window.copied), 'https://installer.zktww.cn/dl/chatgpt-installer.exe' + query);
        await page.evaluate(() => { window.denyCopy = true; });
        await page.locator('[data-copy-portable]').click();
        const dialog = page.getByRole('dialog');
        await dialog.waitFor();
        assert.ok(await dialog.getByRole('textbox').evaluate(field =>
          field.readOnly && field.value === window.copied && field.selectionStart === 0 &&
          field.selectionEnd === field.value.length));
        assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth + 1));
        await dialog.getByRole('button').click();
        await dialog.waitFor({ state: 'hidden' });
      }
      assert.equal(await page.locator('.matrix tbody tr').count(), 4);
      assert.ok(await page.locator('.matrix').evaluate(el => el.scrollWidth <= el.clientWidth + 1));
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
        lang + ' page overflow at ' + width + 'px');
    }
    await page.evaluate(() => { window.denyCopy = 'throw'; });
    await page.locator('.cmd-row button').first().click();
    const command = await page.locator('.cmd-row code').first().textContent();
    assert.equal(await page.getByRole('dialog').getByRole('textbox').inputValue(), command);
    assert.equal(await page.locator('body > textarea').count(), 0);
    await page.keyboard.press('Escape');
    await page.getByRole('dialog').waitFor({ state: 'hidden' });

    // Explicit language choices must override the browser locale and persist on later visits.
    await page.locator('footer a[hreflang="en"]').click();
    await page.waitForURL(origin + '/en/');
    assert.equal(await page.evaluate(() => localStorage.getItem('installer_lang')), 'en');
    await page.locator('footer a[hreflang="zh-CN"]').click();
    await page.waitForURL(origin + '/?lang=zh');
    await page.goto(origin + '/');
    assert.equal(await page.locator('html').getAttribute('lang'), 'zh-CN');
    await page.locator('.lang-switch').click();
    await page.waitForURL(origin + '/en/');
    await page.locator('.lang-switch').click();
    await page.waitForURL(origin + '/?lang=zh');
    assert.equal(await page.evaluate(() => localStorage.getItem('installer_lang')), 'zh');
    assert.deepEqual(errors, []);
    console.log('Website passed: release links, offline fallback, mobile downloads, manual copy and language switching.');
  } finally {
    await page.close();
  }
}
