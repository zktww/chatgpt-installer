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
  // Simulate late Fluent style injection for the initial readiness probe.
  await page.addInitScript(() => {
    if (!location.search.includes('pending=1')) return;
    const query = document.querySelector.bind(document);
    document.querySelector = selector => {
      if (selector === '.footer-actions .primary-cta') {
        document.querySelector = query;
        window.deferredFirstProbe = true;
        return null;
      }
      return query(selector);
    };
  });
  await page.goto(url + '/?lang=zh&pending=1&scenario=signed');
  await button('继续任务').waitFor();
  await page.waitForFunction(() => window.deferredFirstProbe && document.documentElement.dataset.uiReady === 'true');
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
  const summaryBar = dialog.locator('.diagnostics-summary');
  const results = dialog.locator('.diagnostics-content');
  assert.deepEqual(await summaryBar.locator('.diagnostics-counts span').allTextContents(), ['1 项提醒', '9 项通过']);
  assert.equal(await results.locator('li').count(), 10);
  assert.equal(await results.locator('li strong').first().textContent(), '管理员权限');
  await capture('diagnostics');
  await dialog.getByText('助手版本与部署记录').click();
  await dialog.getByText('便携版 · 未签名').waitFor();
  await button('预览反馈内容').click();
  const scope = dialog.locator('select');
  const draft = dialog.locator('textarea');
  await scope.selectOption('report');
  const rawReport = JSON.parse(await draft.inputValue());
  assert.equal(rawReport.ok, true);
  assert.equal(rawReport.checks[0].id, 'os', 'Visual sorting preserves the original report');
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
  await scenario('diagnosis-fail', 'en');
  await button('Settings').click();
  await dialog.getByRole('button', { name: 'Diagnostics' }).click();
  await summaryBar.getByText('Action required').waitFor();
  assert.deepEqual(await summaryBar.locator('.diagnostics-counts span').allTextContents(), ['2 failed', '2 notes', '6 passed']);
  assert.deepEqual(await results.locator('.diagnostics-issues li').evaluateAll(rows => rows.map(row => row.dataset.status)),
    ['fail', 'fail', 'warn', 'warn']);
  await capture('diagnostics-blocked');
  const disclosure = results.locator('summary').filter({ hasText: 'Passed checks' });
  const passedChecks = results.locator('details ul');
  assert.ok(!await passedChecks.isVisible());
  await disclosure.focus();
  await page.keyboard.press('Enter');
  await passedChecks.waitFor();
  assert.equal(await passedChecks.locator('li').count(), 6);
  const layout = await dialog.evaluate(el => {
    const list = el.querySelector('.diagnostics-content');
    const footer = el.querySelector('.diagnostics-actions');
    const original = footer.getBoundingClientRect().top;
    list.scrollTop = list.scrollHeight;
    return {
      listScrolls: list.scrollTop > 0,
      textFits: list.scrollWidth <= list.clientWidth,
      fixed: footer.getBoundingClientRect().top === original,
      bottomSpace: el.getBoundingClientRect().bottom - footer.getBoundingClientRect().bottom,
    };
  });
  assert.ok(layout.listScrolls && layout.textFits && layout.fixed && layout.bottomSpace >= 12, JSON.stringify(layout));
  await button('Re-check').click();
  await summaryBar.getByText('Action required').waitFor();
  assert.equal(await results.evaluate(el => el.scrollTop), 0);
  await button('Use folder').click();
  await dialog.waitFor({ state: 'hidden' });
  await button('Settings').click();
  await dialog.getByRole('button', { name: 'Diagnostics' }).click();
  await summaryBar.getByText('1 failed', { exact: true }).waitFor();
  assert.equal(await button('Use folder').count(), 0);

  await scenario('diagnosis-error');
  await settings('安装诊断');
  await dialog.getByText(/无法读取系统信息/).waitFor();
  assert.ok(await button('预览反馈内容').isDisabled());
  await button('重新检测').click();
  await summaryBar.getByText('无阻塞项').waitFor();
  await close();
  await scenario('diagnosis-ok');
  await settings('安装诊断');
  await summaryBar.getByText('10 项通过').waitFor();
  assert.equal(await results.locator('.diagnostics-issues').count(), 0);
  await close();
  const primary = page.locator('.footer-actions .primary-cta');
  await scenario('uninstall-uac');
  await settings('卸载…');
  const deleteData = dialog.getByRole('checkbox');
  assert.equal(await button('卸载').isDisabled(), true);
  await deleteData.check();
  await button('卸载').click();
  await button('继续').click();
  await page.getByText('UAC_CANCELLED', { exact: true }).waitFor();
  await button('重新确认卸载…').click();
  await dialog.getByText(/本机所有用户/).waitFor();
  assert.equal(await deleteData.isChecked(), false);
  await button('取消').click();
  await button('重新确认卸载…').click();
  assert.equal(await button('卸载').isDisabled(), true);
  await deleteData.check();
  await button('卸载').click();
  await page.getByText('已从本机移除 ChatGPT 及其本地数据。', { exact: true }).waitFor();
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
  await scenario('cross-account', 'en');
  await button('Provision for all users').waitFor();
  await page.getByText(/different administrator account/).waitFor();
  assert.ok(await page.locator('.footer-inner').evaluate(el => el.scrollWidth <= el.clientWidth));
  await button('Cancel').click();
  await button('Step by step').waitFor();
  assert.equal(await button('Update Now').count(), 0);
  for (const [profile, label] of [
    ['first', 'Download portable EXE'], ['setup', 'Download setup wizard'],
    ['signed', 'Verify and update'], ['admin', 'View upgrade instructions'],
  ]) {
    await page.goto(url + '/?lang=en&scenario=' + profile);
    await page.locator('.update-pill-cta').click();
    await dialog.getByRole('button', { name: label, exact: true }).waitFor();
    assert.equal(await button('Verify and update').count(), Number(profile === 'signed'));
    assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth), profile);
    if (profile === 'setup') await capture('setup-update');
  }
  await scenario('helper-offline');
  await button('设置').click();
  await dialog.getByText('检查失败', { exact: true }).waitFor();
  await button('助手更新').click();
  await dialog.getByText(/暂时无法确认新版/).waitFor();
  await button('检查更新').click();
  await dialog.getByText('已是最新版', { exact: true }).waitFor();
  await button('校验清单').waitFor();
  await capture('helper-current');
  await page.goto(url + '/?lang=zh&scenario=scheduled');
  await page.locator('.update-pill-cta').click();
  await dialog.getByText(/这是计划任务副本/).waitFor();
  await button('下载新版便携版').waitFor();
  assert.equal(await button('验证并升级').count(), 0);
  await button('下载新版便携版').click();
  await dialog.getByText(/已下载并通过 SHA-256 校验/).waitFor();
  await button('打开所在文件夹').click();
  assert.ok(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth));
  await page.goto(url + '/?lang=zh&scenario=admin&running=1');
  await button('安装本地包…').click();
  await button('安装').click();
  await button('确认整机预置').click();
  await page.getByText(/各登录账户/).waitFor();
  await capture('machine-close');
  await button('取消').click();
  await button('安装').waitFor();
  await scenario('admin', 'en');
  await button('Update Now').click();
  await button('Current user only').waitFor();
  assert.ok(await page.locator('.footer-inner').evaluate(el => el.scrollWidth <= el.clientWidth));
  assert.ok(await page.locator('.scope-options').evaluate(el =>
    el.scrollWidth <= el.clientWidth && el.getBoundingClientRect().right <= innerWidth));
  await capture('scope-en');
  await button('Current user only').click();
  await page.getByText('Current user', { exact: true }).waitFor();
  await button('Launch ChatGPT').waitFor();
  await scenario('admin');
  await button('安装本地包…').click();
  await button('安装').click();
  await button('仅当前用户').waitFor();
  assert.ok(await page.locator('.scope-options').evaluate(el =>
    el.scrollWidth <= el.clientWidth && el.getBoundingClientRect().right <= innerWidth));
  await capture('scope-zh');
  await button('确认整机预置').click();
  await page.getByRole('heading', { name: '已完成整机预置' }).waitFor();
  assert.equal(await button('启动 ChatGPT').count(), 0);
  await capture('scope-done');
  await scenario('changed');
  await button('一键更新').click();
  await button('重新检查更新').click();
  await button('打开 ChatGPT').waitFor();
  assert.equal(await button('继续任务').count(), 0);
  await scenario('pause-at-end');
  await button('一键更新').click();
  await button('暂停下载').click();
  await page.getByText(/暂停时文件已下载完成/).waitFor();
  await button('验证安装包').click();
  await button('安装').waitFor();
  await page.getByText(/Authenticode 签名有效/).waitFor();
  await scenario('same-version');
  await button('一键更新').click();
  await page.getByText(/已停止自动安装/).waitFor();
  await page.keyboard.press('Enter');
  await button('仍要安装').waitFor();
  await capture('review-version');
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
  await dialog.getByRole('button', { name: '关闭', exact: true }).click();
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
  assert.equal(await page.locator('.download-card .fui-ProgressBar__bar').evaluate(
    bar => getComputedStyle(bar).transitionDuration), '0s');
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
