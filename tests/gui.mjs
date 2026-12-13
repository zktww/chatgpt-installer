// Exercise built assets with the demo backend. This test never installs or removes packages.
import { preview } from 'vite';
import { join } from 'node:path';
import { checkWebsite } from './website-gui.mjs';
import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';

const site = await preview({ preview: { port: 0, host: '127.0.0.1', open: false } });
const address = site.httpServer.address();
const url = 'http://127.0.0.1:' + address.port;
let browser;
try {
  browser = await chromium.launch({ channel: process.env.TEST_BROWSER || 'chrome', headless: true });
  const page = await browser.newPage({ viewport: { width: 940, height: 620 } });
  const errors = [];
  // A local clipboard stub exercises both the successful and denied paths.
  await page.addInitScript(() => {
    window.writes = [];
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async text => {
        if (window.denyCopy) throw new Error('Denied for test');
        window.writes.push(text);
      },
    } });
  });
  const capture = async name => {
    const dir = process.env.GUI_SNAPSHOT_DIR;
    if (dir) await page.screenshot({ path: join(dir, name + '.png'), animations: 'disabled' });
  };
  page.on('pageerror', e => errors.push(String(e)));
  page.setDefaultTimeout(12_000);
  const button = name => page.getByRole('button', { name, exact: true });
  const dialog = page.getByRole('dialog');
  const close = async () => {
    await dialog.getByRole('button', { name: '返回', exact: true }).click();
    await button('完成').click();
    await dialog.waitFor({ state: 'hidden' });
  };
  const settings = async name => {
    await button('设置').click();
    await dialog.getByRole('button', { name, exact: true }).click();
  };
  await checkWebsite(browser);
  await page.goto(url + '/?lang=zh&pending=1');
  await button('继续任务').waitFor();
  assert.ok(await page.locator('.footer-actions .primary-cta').evaluate(el => {
    const style = getComputedStyle(el);
    return !!style.getPropertyValue('--colorBrandBackground').trim() && style.borderRadius !== '0px';
  }), 'Fluent styles loaded on first screen');
  assert.equal(await page.locator('.recovery').evaluate(el => getComputedStyle(el).display), 'flex');
  await capture('recovery');
  await button('前往更新').click();
  await button('验证并升级').click();
  await dialog.getByText(/演示模式无法升级/).waitFor();
  await dialog.getByRole('button', { name: '取消', exact: true }).click();
  await button('继续任务').click();
  await button('暂停下载').click();
  await button('继续下载').click();
  await button('打开下载目录').waitFor();
  await page.keyboard.press('Enter');
  assert.equal(await button('安装').count(), 0);
  await button('返回首页').click();

  await settings('安装诊断');
  await dialog.getByText('无阻塞项', { exact: true }).waitFor();
  await button('预览反馈内容').click();
  const scope = dialog.locator('select');
  const draft = dialog.locator('textarea');
  await scope.selectOption('report');
  assert.equal(JSON.parse(await draft.inputValue()).ok, true);
  await button('返回').click();
  await dialog.getByText('无阻塞项', { exact: true }).waitFor();
  await close();
  await settings('更新历史');
  await dialog.getByText('上次检查').waitFor();
  await close();
  await settings('安装包与缓存');
  await dialog.locator('select').selectOption('5');
  await dialog.getByRole('button', { name: '重新验签' }).click();
  await dialog.getByText(/验签通过/).waitFor();
  await dialog.getByRole('button', { name: '导出离线套件' }).click();
  await dialog.getByText(/离线套件已导出/).waitFor();
  await button('删除缓存包').click();
  await button('确认删除').waitFor();
  await button('取消').click();
  assert.equal(await dialog.locator('select').inputValue(), '5');
  await close();
  await settings('安装包与缓存');
  await button('校验并安装').click();
  await dialog.waitFor({ state: 'hidden' });
  await button('安装').waitFor();
  await button('上一步').click();
  await settings('更改模式');
  await dialog.getByText('有新版时提醒我', { exact: true }).click();
  await dialog.getByText('每 7 天', { exact: true }).click();
  await button('保存').click();
  await dialog.getByRole('button', { name: '更改模式' }).click();
  assert.equal(await dialog.getByRole('radio', { name: '每 7 天' }).isChecked(), true);
  await close();
  await button('一键更新').click();
  await page.getByText('安装成功', { exact: true }).waitFor();

  await page.setViewportSize({ width: 720, height: 540 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.goto(url + '/?lang=en');
  await button('Update Now').waitFor();
  assert.ok(await page.locator('.footer-inner').evaluate(el => el.scrollWidth <= el.clientWidth));
  await button('Settings').click();
  await button('Packages & Cache').click();
  await dialog.locator('section').filter({ hasText: 'arm64' }).getByRole('button', { name: 'Download only' }).click();
  await page.getByText('ChatGPT-arm64.msix', { exact: true }).waitFor();
  await button('Open folder').waitFor();
  const scenario = async (name, lang = 'zh') => {
    await page.goto(url + '/?self_update=0&lang=' + lang + '&scenario=' + name);
  };
  const primary = page.locator('.footer-actions .primary-cta');
  await scenario('uninstall-uac');
  await settings('卸载…');
  const deleteData = dialog.getByRole('checkbox');
  await deleteData.check();
  await button('卸载').click();
  await button('继续').click();
  await page.getByText('UAC_CANCELLED', { exact: true }).waitFor();
  await button('重新确认卸载…').click();
  await dialog.getByText(/本机所有用户/).waitFor();
  assert.equal(await deleteData.isChecked(), false);
  await button('取消').click();
  await button('重新确认卸载…').click();
  await button('卸载').click();
  await page.getByText('已从本机移除 ChatGPT。', { exact: true }).waitFor();
  await scenario('slow');
  await button('打开 ChatGPT').waitFor();
  assert.equal(await page.getByText(/正在查询官方版本/).count(), 1);
  await button('打开 ChatGPT').click();
  await button('正在确认启动…').waitFor({ state: 'hidden' });
  await scenario('current');
  await page.getByText('已是最新版本').waitFor();
  assert.equal(await primary.textContent(), '打开 ChatGPT');
  await capture('current');
  await button('重新安装').click();
  await page.locator('.check-list .check-row').first().waitFor();
  await scenario('offline', 'en');
  await page.getByText('Latest version unconfirmed').waitFor();
  assert.equal(await primary.textContent(), 'Open ChatGPT');
  await capture('offline');
  await scenario('first');
  await button('一键安装').waitFor();
  await scenario('component');
  await button('安装本地包…').click();
  await button('重新校验').waitFor();
  await button('预览反馈内容').click();
  const summary = await draft.inputValue();
  assert.match(summary, /VERIFY_COMPONENT_ERROR/);
  assert.doesNotMatch(summary, /OfflinePackages|Microsoft.PowerShell|demo/);
  await scope.selectOption('session');
  await page.waitForFunction(() => document.querySelector('textarea')?.value.includes('Current session'));
  assert.doesNotMatch(await draft.inputValue(), /Previous session/);
  await scope.selectOption('history');
  await page.waitForFunction(() => document.querySelector('textarea')?.value.includes('Previous session'));
  await scope.selectOption('summary');
  assert.equal(await draft.inputValue(), summary);
  assert.deepEqual(await page.evaluate(() => window.writes), []);
  await capture('feedback');
  await draft.fill('Reviewed text');
  await button('复制预览内容').click();
  await dialog.getByText(/已复制，可粘贴/).waitFor();
  assert.deepEqual(await page.evaluate(() => window.writes), ['Reviewed text']);
  await page.evaluate(() => { window.denyCopy = true; });
  await button('复制预览内容').click();
  await dialog.getByText(/Ctrl\+C/).waitFor();
  assert.ok(await draft.evaluate(el => el.selectionEnd - el.selectionStart === el.value.length));
  await button('关闭').click();
  await button('安装诊断').click();
  await dialog.getByText('无阻塞项', { exact: true }).waitFor();
  await dialog.getByRole('button', { name: '取消', exact: true }).click();
  await button('重新校验').click();
  await button('安装').waitFor();
  await scenario('corrupt', 'en');
  await button('Download only').click();
  await button('Delete & redownload').waitFor();
  assert.ok(await page.locator('.footer-inner').evaluate(el => el.scrollWidth <= el.clientWidth), 'Error footer fits');
  await capture('verification');
  for (const [key, expected] of [
    ['provisioned', '已完成整机预置'], ['warning', '已为当前用户安装，请查看提示'], ['launch-failed', '安装成功'],
  ]) {
    await scenario(key);
    await button('安装本地包…').click();
    await button('安装').click();
    await page.getByRole('heading', { name: expected }).waitFor();
    if (key === 'provisioned') assert.equal(await button('启动 ChatGPT').count(), 0);
    if (key === 'launch-failed') {
      await button('启动 ChatGPT').click();
      await page.getByRole('heading', { name: '已安装，启动待确认' }).waitFor();
      await page.getByText(/暂未确认 ChatGPT 已启动/).waitFor();
      await button('安装诊断').waitFor();
    }
    assert.equal(await page.getByText(/秒后自动关闭/).count(), 0);
    await capture(key);
  }
  await scenario('retry');
  await button('仅下载').click();
  await page.getByText(/自动重连/).waitFor();
  await page.getByText(/秒后重试/).waitFor();
  assert.equal(await page.getByText(/MB\/s/).count(), 0);
  await capture('retry');
  await button('暂停下载').click();
  await button('继续下载').click();
  await button('打开下载目录').waitFor();
  assert.equal(await button('安装').count(), 0);

  await scenario('fallback', 'en');
  await button('Download only').click();
  await page.getByText('Switching to a single connection').waitFor();
  await button('Open folder').waitFor();
  await scenario('restart');
  await button('仅下载').click();
  await page.getByText(/旧进度无法复用/).waitFor();
  await page.getByText('可继续使用 0.0 MB', { exact: true }).waitFor();
  await button('打开下载目录').waitFor();
  await scenario('stall');
  await button('仅下载').click();
  await page.getByText(/正在等待服务器响应/).waitFor();
  assert.equal(await page.getByText(/MB\/s/).count(), 0);
  await button('打开下载目录').waitFor({ timeout: 15000 });
  assert.deepEqual(errors, []);
  console.log('Production UI passed: recovery, network interruptions, feedback preview, cache, updates and launch outcomes.');
} finally {
  await browser?.close();
  await site.close();
}
