import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { pathToFileURL } from 'node:url';

const origin = 'https://installer.zktww.cn';
const endpoint = 'https://www.bing.com/indexnow';
const read = path => readFileSync(path, 'utf8').replaceAll('\r\n', '\n');

function urls(text) {
  const list = new Set(text.trim().split(/\r?\n/));
  for (const url of list) {
    if (!/^https:\/\/installer\.zktww\.cn\/(?:[a-z0-9-]+\/)*$/.test(url)) {
      throw new Error('Invalid canonical URL in sitemap.txt');
    }
  }
  return list;
}

export function plan(sitemap, previous = null, changed = new Set()) {
  const current = urls(sitemap);
  const old = previous === null ? new Set() : urls(previous);
  const pages = [];
  for (const url of current) {
    const file = 'website' + new URL(url).pathname + 'index.html';
    if (old.has(url) && !changed.has(file)) continue;
    const html = read(file);
    if (!html.includes(`<link rel="canonical" href="${url}">`)) {
      throw new Error(`Missing canonical link in ${file}`);
    }
    pages.push({ url, html });
  }
  for (const url of old) {
    if (!current.has(url)) pages.push({ url, html: null });
  }
  return pages;
}

function changes(before) {
  const sitemap = read('website/sitemap.txt');
  if (!before || /^0{40}$/.test(before)) return plan(sitemap);
  if (!/^[0-9a-f]{40}$/.test(before)) throw new Error('Invalid base commit');
  const git = (...args) => execFileSync('git', args, { encoding: 'utf8' });
  const previous = git('show', before + ':website/sitemap.txt');
  const paths = git('diff', '--name-only', '--no-renames', '-z', before, 'HEAD', '--', 'website');
  return plan(sitemap, previous, new Set(paths.split('\0')));
}

export async function notify(pages, key, request = fetch, attempts = 20) {
  if (!pages.length) return;
  if (!Number.isInteger(attempts) || attempts < 1) throw new Error('Invalid attempt limit');
  if (!/^[a-f0-9]{32}$/.test(key)) throw new Error('Missing or invalid INDEXNOW_KEY');
  const keyLocation = origin + '/' + key + '.txt';
  const get = url => request(url, { redirect: 'error', signal: AbortSignal.timeout(10000) });

  // Retry only the read-only checks while production catches up to main.
  for (let attempt = 1; attempt <= attempts; attempt++) {
    let pending = 'verification file';
    try {
      const proof = await get(keyLocation);
      if (proof.status !== 200 || await proof.text() !== key) throw new Error();
      pending = 'sitemap.xml';
      const map = await get(origin + '/sitemap.xml');
      if (map.status !== 200 || await map.text() !== read('website/sitemap.xml')) throw new Error();
      pending = 'published pages';
      const live = await Promise.all(pages.map(async ({ url, html }) => {
        const response = await get(url);
        if (html === null) return [404, 410].includes(response.status);
        return response.status === 200 && await response.text() === html;
      }));
      const mismatch = live.indexOf(false);
      if (mismatch !== -1) {
        pending = pages[mismatch].url;
        throw new Error();
      }
      break;
    } catch {
      if (attempt === attempts) throw new Error('Production mismatch for ' + pending);
      console.log('Waiting for production ' + pending);
      await sleep(10000);
    }
  }

  const urlList = pages.map(page => page.url);
  const response = await request(endpoint, {
    method: 'POST', redirect: 'error', signal: AbortSignal.timeout(20000),
    headers: { 'Content-Type': 'application/json; charset=utf-8' },
    body: JSON.stringify({ host: new URL(origin).host, key, keyLocation, urlList }),
  });
  if (![200, 202].includes(response.status)) throw new Error('IndexNow HTTP ' + response.status);
  console.log(`IndexNow HTTP ${response.status}, ${pages.length} URLs received` +
    (response.status === 202 ? ' (key validation pending)' : ''));
  return response.status;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const pages = changes(process.env.BEFORE_SHA);
  console.log('IndexNow candidates:', pages.map(page => page.url));
  if (process.argv[2] === '--submit') await notify(pages, process.env.INDEXNOW_KEY);
}
