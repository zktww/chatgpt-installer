import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { guides } from '../scripts/guide-content.mjs';

const origin = 'https://installer.test';
const releases = 'https://github.com/zktww/chatgpt-installer/releases';
const assets = ['/styles.css', '/guides.css', '/app.js', '/assets/icon-64.png', '/assets/favicon.ico',
  '/assets/apple-touch-icon.png', '/assets/screenshot-home.webp', '/assets/screenshot-home.png',
  '/assets/screenshot-home-en.webp', '/assets/screenshot-home-en.png',
  ...['', '-en'].flatMap(lang => [720, 1120].map(w => '/assets/screenshot-home' + lang + '-' + w + '.webp'))];
const files = new Map([['/', '/index.html'], ['/en/', '/en/index.html'], ...assets.map(p => [p, p])]);

for (const { slug } of guides) {
  for (const prefix of ['/', '/en/']) {
    const path = prefix + 'guides/' + slug + '/';
    files.set(path, path + 'index.html');
  }
}

export async function checkWebsite(browser) {
  const page = await browser.newPage({ locale: 'en-US', serviceWorkers: 'block' });
  const errors = [];
  const tag = 'v99.2.3';
  const official = { version: '26.5.1.0', updatedAt: '2026-05-01', sizeMb: 723 };
  const pausedScripts = [];
  let delayAnalytics = false;
  let response;
  let holdLatest;
  try {
    page.setDefaultTimeout(5000);
    page.on('pageerror', e => errors.push(String(e)));
    // Never send requests outside the fixture or write to the system clipboard.
    const serveFixture = route => {
      const url = new URL(route.request().url());
      if (delayAnalytics && url.hostname === 'www.googletagmanager.com') {
        pausedScripts.push(route);
        return;
      }
      if (url.origin !== origin) return route.abort();
      if (url.pathname === '/api/latest' && holdLatest) return holdLatest(route);
      if (url.pathname === '/api/latest') return response ? route.fulfill({ json: response }) : route.abort();
      const file = files.get(url.pathname);
      if (!file) return route.abort();
      return route.fulfill({ path: fileURLToPath(new URL('../website' + file, import.meta.url)) });
    };
    await page.route('**/*', serveFixture);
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
    // A click while /api/latest is pending freezes the checksum and all mirrors.
    const held = new Promise(resolve => { holdLatest = resolve; });
    await page.goto(origin + '/en/', { waitUntil: 'domcontentloaded' });
    const lookup = await held;
    holdLatest = undefined;
    const early = page.locator('.cta-row a.btn-primary.pc-only');
    const fallback = new URL(await early.evaluate(link => link.href)).searchParams.get('version');
    assert.match(fallback, /^\d+\.\d+\.\d+$/);
    await early.evaluate(link => link.addEventListener('click', e => e.preventDefault(), { once: true }));
    await early.click();
    await lookup.fulfill({ json: { tag, official } });
    await page.locator('[data-official-ver]').filter({ hasText: official.version }).waitFor();
    assert.ok(await page.locator('a[href*="/dl/"]').evaluateAll((links, version) =>
      links.length > 0 && links.every(link => new URL(link.href).searchParams.get('version') === version), fallback));

    const mobile = await browser.newPage({
      viewport: { width: 390, height: 850 }, deviceScaleFactor: 3, isMobile: true, serviceWorkers: 'block',
    });
    try {
      await mobile.route('**/*', serveFixture);
      for (const [path, suffix] of [['/?lang=zh', ''], ['/en/', '-en']]) {
        await mobile.goto(origin + path);
        const selected = await mobile.locator('.hero picture img').evaluate(async img => {
          await img.decode();
          return [new URL(img.currentSrc).pathname, (await createImageBitmap(img)).width];
        });
        assert.deepEqual(selected, ['/assets/screenshot-home' + suffix + '-1120.webp', 1120]);
      }
    } finally {
      await mobile.close();
    }
    for (const [lang, width, payload] of [
      ['zh', 1280, { tag, official }],
      ['en', 390, { tag, official }],
      ['zh', 390, { tag, official: null }],
      ['en', 1280, { tag: 'v0.0.1', official }],
      ['zh', 1280, null],
    ]) {
      response = payload;
      delayAnalytics = width === 390;
      await page.setViewportSize({ width, height: 850 });
      await page.goto(origin + (lang === 'zh' ? '/?lang=zh' : '/en/'), { waitUntil: 'domcontentloaded' });
      const known = !!payload?.official;
      const expected = known ? 'v' + official.version : lang === 'zh' ? '版本暂无法确认' : 'Unavailable';
      await page.locator('[data-official-ver]').filter({ hasText: expected }).waitFor();
      const home = page.locator('.hero picture img');
      const image = await home.evaluate(async img => {
        await img.decode();
        const bitmap = await createImageBitmap(img);
        return [new URL(img.currentSrc).pathname, bitmap.width, bitmap.height];
      });
      const pixels = 720;
      const stem = lang === 'zh' ? 'screenshot-home' : 'screenshot-home-en';
      assert.deepEqual(image, ['/assets/' + stem + '-' + pixels + '.webp', pixels, Math.round(1240 * pixels / 1880)]);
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
      const query = '?version=' + (pinned ? tag.slice(1) : fallback);
      for (const name of ['chatgpt-installer.exe', 'chatgpt-installer-arm64.exe',
        'chatgpt-installer-setup.exe', 'chatgpt-installer-arm64-setup.exe', 'SHA256SUMS.txt']) {
        assert.ok(downloads.includes(origin + '/dl/' + name + query));
      }
      assert.ok(downloads.every(href => new URL(href).search === query));
      assert.equal(await page.locator('[data-github-portable]').getAttribute('href'),
        releases + '/download/' + (pinned ? tag : 'v' + fallback) + '/chatgpt-installer.exe');
      if (width === 390) {
        // The two providers are still loading. Version lookup, downloads and copying must work now.
        const direct = page.locator('.alt-dl.h5-only a[href*="/dl/chatgpt-installer.exe"]');
        const directArm64 = page.locator('.alt-dl.h5-only a[href*="/dl/chatgpt-installer-arm64.exe"]');
        assert.ok(await page.locator('.alt-dl.h5-only a[href*="SHA256SUMS"]').isVisible());
        assert.ok(await direct.isVisible());
        assert.ok(await directArm64.isVisible());
        assert.equal(await direct.evaluate(link => link.href), origin + '/dl/chatgpt-installer.exe' + query);
        assert.equal(await directArm64.evaluate(link => link.href), origin + '/dl/chatgpt-installer-arm64.exe' + query);
        await direct.evaluate(link => link.addEventListener('click', e => e.preventDefault(), { once: true }));
        await direct.click();
        await page.locator('[data-copy-portable]').click();
        assert.equal(await page.evaluate(() => window.copied), 'https://installer.zktww.cn/dl/chatgpt-installer.exe' + query);
        assert.equal(await page.locator('[data-copy-portable].is-copied').count(), 1);
        await page.evaluate(() => { window.denyCopy = true; });
        await page.locator('[data-copy-portable]').click();
        const dialog = page.getByRole('dialog');
        await dialog.waitFor();
        assert.equal(await page.locator('.is-copied, #site-toast.is-visible').count(), 0);
        assert.ok(await dialog.getByRole('textbox').evaluate(field =>
          field.readOnly && field.value === window.copied && field.selectionStart === 0 &&
          field.selectionEnd === field.value.length));
        assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth + 1));
        await dialog.getByRole('button').click();
        await dialog.waitFor({ state: 'hidden' });
        const page_path = lang === 'zh' ? '/' : '/en/';
        const copy = { action_type: 'exe_direct_url', page_path };
        const events = [
          ['download_installer', { file_name: 'chatgpt-installer.exe', channel: 'edge_direct', page_path }],
          ['copy_action', copy], ['copy_success', copy],
          ['copy_action', copy], ['copy_manual_fallback', copy],
        ];
        assert.deepEqual(await page.evaluate(() => window.dataLayer.filter(e => e[0] === 'event')
          .map(e => [e[1], e[2]])), events);
        assert.equal(pausedScripts.length, 1);
        await Promise.all(pausedScripts.splice(0).map(route => route.abort()));
        await page.waitForLoadState('load');

        await page.evaluate(() => {
          window.denyCopy = false;
          window.gtag = () => { throw new Error('Blocked analytics'); };
        });
        await page.locator('.cta-row [data-copy]').click();
        const copied = await page.evaluate(() => window.copied);
        const path = lang === 'zh' ? '/?lang=zh&' : '/en/?';
        assert.equal(copied, 'https://installer.zktww.cn' + path + 'utm_source=mobile&utm_medium=copy');
        delayAnalytics = false;
        await page.evaluate(() => localStorage.clear());
        await page.goto(copied.replace('https://installer.zktww.cn', origin));
        assert.equal(new URL(page.url()).pathname, page_path);
        for (const size of [320, 390, 768, 1280]) {
          await page.setViewportSize({ width: size, height: 850 });
          const code = page.locator('.cmd-row code').first();
          const selected = await code.evaluate(el => {
            const selection = getSelection();
            selection.selectAllChildren(el);
            const value = selection.toString();
            selection.removeAllRanges();
            return value;
          });
          assert.match(selected, /Hash\)  chatgpt-installer.exe/);
          assert.equal(selected, await page.locator('.cmd-row button').first().getAttribute('data-copy'));
          assert.ok(await code.evaluate(el => el.scrollWidth <= el.clientWidth + 1 && el.scrollHeight <= el.clientHeight + 1));
        }
        await page.setViewportSize({ width, height: 850 });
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

    // Keep the campaign and current section across language changes, even in private mode.
    await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {
      get() { throw new Error('Storage disabled'); },
    }));
    const campaign = 'utm_source=test&utm_campaign=dec';
    await page.goto(origin + '/?lang=en&' + campaign + '#cli');
    await page.waitForURL(origin + '/en/?' + campaign + '#cli');
    await page.locator('.lang-switch').click();
    await page.waitForURL(origin + '/?' + campaign + '&lang=zh#cli');
    await page.evaluate(() => { location.hash = 'faq'; });
    await page.locator('footer a[hreflang="en"]').click();
    await page.waitForURL(origin + '/en/?' + campaign + '#faq');
    // Simulate the OS share sheet without opening or sending to a real application.
    await page.addInitScript(() => {
      Object.defineProperty(navigator, 'canShare', { value: () => !location.search.includes('unsupported') });
      Object.defineProperty(navigator, 'share', { value: async payload => {
        window.shared = payload;
        if (window.shareError) throw new DOMException('Sharing stopped', window.shareError);
      } });
    });
    response = { tag, official };
    for (const lang of ['zh', 'en']) {
      const base = lang === 'zh' ? '/?lang=zh&' : '/en/?';
      await page.setViewportSize({ width: 320, height: 720 });
      await page.goto(origin + base + 'unsupported=1');
      assert.ok(!await page.locator('[data-share]').isVisible());
      assert.ok(await page.locator('[data-message]').isVisible());
      await page.goto(origin + base + 'private=never-forward');
      const share = page.locator('[data-share]');
      const message = page.locator('[data-message]');
      assert.ok(await page.locator('.nav .wrap').evaluate(el => el.scrollHeight <= el.clientHeight));
      assert.ok(await share.isVisible());
      await share.click();
      const shared = await page.evaluate(() => window.shared);
      assert.equal(shared.url, 'https://installer.zktww.cn' + base + 'utm_source=mobile&utm_medium=share');
      await message.click();
      const copied = await page.evaluate(() => window.copied);
      assert.equal(copied, shared.text + '\n' + shared.url.replace('medium=share', 'medium=message'));
      await page.evaluate(() => { window.shareError = 'AbortError'; window.copied = null; });
      await share.click();
      assert.equal(await page.evaluate(() => window.copied), null);
      assert.ok(!await page.getByRole('dialog').isVisible());
      await page.evaluate(() => { window.shareError = 'NotAllowedError'; });
      await share.click();
      assert.equal(await page.getByRole('dialog').getByRole('textbox').inputValue(), copied);
      await page.keyboard.press('Escape');
      const events = await page.evaluate(() => window.dataLayer.filter(e => e[0] === 'event'));
      assert.deepEqual(events.map(e => e[1]), ['share_action', 'share', 'copy_action', 'copy_success',
        'share_action', 'share_cancel', 'share_action', 'share_manual_fallback']);
      assert.equal(events[2][2].action_type, 'share_message');
      assert.ok(!JSON.stringify(events).includes(shared.text));
      assert.ok(!JSON.stringify(events).includes('never-forward'));

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(shared.url.replace('https://installer.zktww.cn', origin));
      const link = page.locator('.cta-row a.pc-only[href*=".exe"]');
      await link.evaluate(el => el.addEventListener('click', e => e.preventDefault(), { once: true }));
      await link.click();
      assert.deepEqual(await page.evaluate(() => window.dataLayer.filter(e => e[0] === 'event').map(e => e[1])),
        ['mobile_link_open', 'download_installer', 'mobile_link_download']);
      await page.locator('.guide-links a').first().click();
      await page.locator('article h1').waitFor();
      await page.locator('.contents a[href="#step-2"]').click();
      await page.locator('.lang-switch').click();
      assert.equal(new URL(page.url()).pathname, (lang === 'zh' ? '/en/' : '/') + 'guides/install/');
      assert.equal(new URL(page.url()).hash, '#step-2');
      await page.locator('.nav-cta a.btn').click();
      assert.equal(new URL(page.url()).pathname, lang === 'zh' ? '/en/' : '/');
      assert.equal(new URL(page.url()).hash, '#download');
    }

    for (const path of files.keys()) {
      if (!path.includes('/guides/')) continue;
      await page.goto(origin + path);
      for (const width of [320, 390, 768, 1024, 1280]) {
        await page.setViewportSize({ width, height: 780 });
        assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
          [...document.querySelectorAll('article, pre, .nav .wrap')].every(el => el.scrollWidth <= el.clientWidth + 1)),
          path + ' overflow at ' + width);
      }
    }
    assert.deepEqual(errors, []);
    console.log('Website passed: downloads, copy and share fallbacks, analytics, bilingual guides and responsive layouts.');
  } finally {
    await page.close();
  }
}
