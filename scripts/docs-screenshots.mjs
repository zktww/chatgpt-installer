// Capture the built app with the same local demo backend used by tests/gui.mjs.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { chromium } from 'playwright-core';
import { preview } from 'vite';

const { version } = JSON.parse(readFileSync('package.json', 'utf8'));
const shots = new Map();
const pngUrl = bytes => 'data:image/png;base64,' + bytes.toString('base64');
const logo = pngUrl(readFileSync('website/assets/icon-64.png'));

async function resizedWebp(page, png, width) {
  const data = await page.evaluate(async ([src, width]) => {
    const image = new Image();
    image.src = src;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = Math.round(image.height * width / image.width);
    const context = canvas.getContext('2d');
    context.imageSmoothingQuality = 'high';
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL('image/webp', 0.88).split(',')[1];
  }, [pngUrl(png), width]);
  return Buffer.from(data, 'base64');
}

async function socialCard(browser, zh, home) {
  const page = await browser.newPage({ viewport: { width: 1200, height: 630 } });
  await page.setContent(`<!doctype html><html lang="${zh ? 'zh-CN' : 'en'}"><meta charset="utf-8">
    <style>
      body { margin:0; height:630px; display:flex; align-items:center; justify-content:space-between;
        background:radial-gradient(ellipse at 91% 34%,#abead6 0,transparent 55%),linear-gradient(125deg,#f9fcfa 20%,#daf4ea);
        color:#0d3029; font-family:system-ui,"Microsoft YaHei",sans-serif }
      main { margin-left:54px }
      header { display:flex; align-items:center; gap:13px; font-size:24px; font-weight:650 }
      h1 { font-size:${zh ? 60 : 54}px; line-height:1.17; letter-spacing:-2px; margin:46px 0 24px }
      strong, footer { color:#00785c }
      p { color:#385e54; font-size:23px; line-height:1.65; margin:0 }
      footer { font-size:22px; font-weight:650; margin-top:48px }
      .app { width:588px; margin-right:42px; border:1px solid #bfdbd1; border-radius:14px;
        box-shadow:0 24px 64px #12524236,0 3px 8px #12524212 }
    </style>
    <main>
      <header><img width="42" height="42" src="${logo}">${zh ? 'ChatGPT 安装助手' : 'ChatGPT Installer'}</header>
      <h1>${zh ? '不用微软商店<br><strong>安装 ChatGPT</strong>' : 'Install ChatGPT<br><strong>without the Store</strong>'}</h1>
      <p>${zh ? '双官方源直连，本机四重验签<br>一键安装或只保存安装包' : 'Dual official sources, verified locally.<br>Install now or save the package for later.'}</p>
      <footer>installer.zktww.cn</footer>
    </main>
    <img class="app" src="${pngUrl(home)}"></html>`);
  await page.evaluate(() => Promise.all([...document.images].map(img => img.decode())));
  const image = await page.screenshot();
  await page.close();
  return image;
}

const site = await preview({ preview: { host: '127.0.0.1', port: 0, open: false } });
let browser;
try {
  browser = await chromium.launch({ channel: process.env.TEST_BROWSER || 'chrome' });
  for (const lang of ['zh', 'en']) {
    const zh = lang === 'zh';
    const suffix = zh ? '' : '-en';
    const page = await browser.newPage({
      viewport: { width: 940, height: 620 }, deviceScaleFactor: 2,
      colorScheme: 'light', reducedMotion: 'reduce', locale: zh ? 'zh-CN' : 'en-US',
    });
    page.setDefaultTimeout(10000);
    const open = async scenario => {
      await page.goto(`http://127.0.0.1:${site.httpServer.address().port}/?lang=${lang}&self_update=0&scenario=${scenario}`);
      await page.getByText(`v${version} · `, { exact: false }).waitFor();
    };
    const button = name => page.getByRole('button', { name, exact: true });
    await open('first');
    await button(zh ? '一键安装' : 'Install Now').waitFor();
    await button(zh ? '仅下载' : 'Download only').waitFor();
    await page.evaluate(() => Promise.all([document.fonts.ready, ...[...document.images].map(img => img.decode())]));
    const home = await page.screenshot({ animations: 'disabled' });
    const session = await page.context().newCDPSession(page);
    const webp = await session.send('Page.captureScreenshot', {
      format: 'webp', quality: 94, captureBeyondViewport: true,
      clip: { x: 0, y: 0, ...page.viewportSize(), scale: 2 },
    });
    shots.set(`website/assets/screenshot-home${suffix}.png`, home);
    shots.set(`website/assets/screenshot-home${suffix}.webp`, Buffer.from(webp.data, 'base64'));
    shots.set(`website/assets/og-card${suffix}.png`, await socialCard(browser, zh, home));
    for (const width of [720, 1120]) {
      shots.set(`website/assets/screenshot-home${suffix}-${width}.webp`, await resizedWebp(page, home, width));
    }
    if (zh) shots.set('docs/screenshot-home.png', home); // Preserve existing external links.

    await page.setViewportSize({ width: 940, height: 800 });
    await open('diagnosis-fail');
    await button(zh ? '设置' : 'Settings').click();
    await button(zh ? '安装诊断' : 'Diagnostics').click();
    const dialog = page.getByRole('dialog');
    await dialog.locator('.diagnostics-summary[data-tone="danger"]').waitFor();
    const list = dialog.locator('.diagnostics-content');
    assert.ok(await list.evaluate(el => el.scrollHeight <= el.clientHeight), 'Diagnostic results are clipped');
    shots.set(`docs/diagnostics-${lang}.png`, await dialog.screenshot({ animations: 'disabled' }));
    await page.close();
  }
} finally {
  await browser?.close();
  await site.close();
}

// Refresh cached image URLs only after capturing both languages successfully.
for (const [file, bytes] of shots) writeFileSync(file, bytes);
for (const file of ['website/index.html', 'website/en/index.html']) {
  const html = readFileSync(file, 'utf8');
  const updated = html.replace(/(\/assets\/(?:screenshot-home|og-card)(?:-en)?(?:-720|-1120)?\.(?:png|webp))(?:\?v=[\d.]+)?/g, `$1?v=${version}`);
  if (html !== updated) writeFileSync(file, updated);
}
console.log(`Saved ${shots.size} documentation images for v${version}.`);
