(() => {
  let hideCopySuccess;

  function track(eventName, params) {
    // Custom events go to Google Analytics only. Keep the action usable when blocked.
    try { window.gtag?.('event', eventName, params); } catch {}
  }

  function syncLanguageLinks() {
    for (const link of document.querySelectorAll('a[hreflang]')) {
      if (link.origin !== location.origin) continue;
      const destination = new URL(location.href);
      destination.pathname = link.pathname;
      if (link.pathname !== '/') destination.searchParams.delete('lang');
      else destination.searchParams.set('lang', 'zh');
      link.href = destination.href;
    }
  }

  function showCopySuccess(trigger) {
    hideCopySuccess?.();
    let el = document.getElementById('site-toast');
    if (!el) {
      el = document.createElement('div');
      el.id = 'site-toast';
      el.className = 'toast';
      el.setAttribute('role', 'status');
      el.setAttribute('aria-live', 'polite');
      document.body.appendChild(el);
    }
    el.textContent = trigger.dataset.toast || 'Copied';
    el.classList.add('is-visible');
    const original = trigger.textContent;
    if (trigger.dataset.done) {
      trigger.textContent = trigger.dataset.done;
      trigger.classList.add('is-copied');
    }
    hideCopySuccess = () => {
      clearTimeout(timer);
      el.classList.remove('is-visible');
      if (trigger.dataset.done) {
        trigger.textContent = original;
        trigger.classList.remove('is-copied');
      }
      hideCopySuccess = undefined;
    };
    const timer = setTimeout(hideCopySuccess, 2600);
  }

  async function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) {
      try {
        await navigator.clipboard.writeText(text);
        return;
      } catch {
        // Fall through to execCommand fallback (e.g. WeChat / mobile webviews)
      }
    }
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.position = 'fixed';
    ta.style.top = '0';
    ta.style.opacity = '0';
    const previous = document.activeElement;
    document.body.appendChild(ta);
    try {
      ta.focus({ preventScroll: true });
      ta.select();
      ta.setSelectionRange(0, text.length);
      if (!document.execCommand('copy')) throw new Error('copy failed');
    } finally {
      ta.remove();
      previous?.focus({ preventScroll: true });
    }
  }

  function showManualCopy(text) {
    const dialog = document.getElementById('manual-copy');
    if (typeof dialog?.showModal !== 'function') {
      window.prompt(document.getElementById('copy-label')?.textContent || 'Copy', text);
      return;
    }
    const field = dialog.querySelector('textarea');
    field.value = text;
    field.rows = text.length > 100 ? 7 : 3;
    dialog.showModal();
    field.focus();
    field.select();
    field.setSelectionRange(0, text.length);
  }

  function compareVersion(remoteTag, currentTag) {
    const parse = (s) => String(s || '').trim().replace(/^v/i, '').split('.').map((n) => Number.parseInt(n, 10) || 0);
    const a = parse(remoteTag);
    const b = parse(currentTag);
    const len = Math.max(a.length, b.length, 3);
    for (let i = 0; i < len; i += 1) {
      if ((a[i] || 0) !== (b[i] || 0)) return (a[i] || 0) > (b[i] || 0) ? 1 : -1;
    }
    return 0;
  }

  function pinInstallerRelease(tag) {
    const labels = document.querySelectorAll('[data-release-tag]');
    // Keep the last published fallback for the entire page once a file has been selected.
    if (document.documentElement.hasAttribute('data-release-locked')) return;
    if (typeof tag !== 'string' || !/^v\d+\.\d+\.\d+$/.test(tag) ||
        [...labels].some(el => compareVersion(tag, el.textContent) < 0)) return;
    const releases = 'https://github.com/zktww/chatgpt-installer/releases';
    const pin = href => {
      const url = new URL(href);
      url.searchParams.set('version', tag.slice(1));
      return url.href;
    };
    document.querySelectorAll('a[href^="/dl/"]').forEach(link => { link.href = pin(link.href); });
    document.querySelectorAll('[data-copy-portable]').forEach(button => {
      button.dataset.copy = pin(button.dataset.copy);
    });
    document.querySelectorAll('[data-github-portable]').forEach(link => {
      link.href = releases + '/download/' + tag + '/chatgpt-installer.exe';
    });
    labels.forEach(el => {
      el.closest('a').href = releases + '/tag/' + tag;
      el.textContent = tag;
      el.hidden = false;
    });
  }

  async function syncLatestVersion() {
    const isEn = document.documentElement.lang.startsWith('en');
    const version = document.querySelector('[data-official-ver]');
    version.textContent = isEn ? 'Checking…' : '查询中…';
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 8000);
    let data;
    try {
      const res = await fetch('/api/latest', { credentials: 'omit', signal: controller.signal });
      if (res.ok) data = await res.json();
    } catch {
      // Downloads still work when the metadata service is unavailable.
    } finally {
      clearTimeout(timer);
    }
    pinInstallerRelease(data?.tag);
    const pkg = data?.official;
    if (typeof pkg?.version !== 'string' || !/^\d+(?:\.\d+){1,4}$/.test(pkg.version)) {
      version.textContent = isEn ? 'Unavailable' : '版本暂无法确认';
      return;
    }
    version.textContent = 'v' + pkg.version;
    document.querySelector('.live-dot').hidden = false;
    const parts = [];
    if (/^\d{4}-\d{2}-\d{2}$/.test(pkg.updatedAt)) {
      parts.push((isEn ? 'File updated ' : '文件更新于 ') + pkg.updatedAt);
    }
    if (Number.isSafeInteger(pkg.sizeMb) && pkg.sizeMb > 0) parts.push(pkg.sizeMb + ' MiB');
    if (typeof pkg.source === 'string' && pkg.source) parts.push(pkg.source);
    if (parts.length) {
      const meta = document.querySelector('[data-official-meta]');
      meta.textContent = parts.join(' · ');
      meta.hidden = false;
      document.querySelector('.live-sep').hidden = false;
    }
  }

  // Carry only these fixed campaign labels into analytics, never an arbitrary URL.
  const query = new URLSearchParams(location.search);
  const medium = query.get('utm_medium');
  const handoff = query.get('utm_source') === 'mobile' && ['copy', 'message', 'share'].includes(medium);
  const share = document.querySelector('[data-share]');
  const message = document.querySelector('[data-message]');
  if (message && share) {
    // Build from the public link in the page, not from a visitor's query string.
    const url = new URL(document.querySelector('.cta-row [data-copy]').dataset.copy);
    url.searchParams.set('utm_medium', 'message');
    message.dataset.copy = message.dataset.message + '\n' + url.href;
    url.searchParams.set('utm_medium', 'share');
    const payload = { title: document.title, text: message.dataset.message, url: url.href };
    if (window.isSecureContext && typeof navigator.share === 'function') {
      try { share.hidden = !!navigator.canShare && !navigator.canShare(payload); } catch {}
    }
    share.addEventListener('click', async () => {
      const params = { method: 'native', page_path: location.pathname };
      try {
        // Start inside the tap gesture, before analytics can consume activation.
        const result = navigator.share(payload);
        track('share_action', params);
        await result;
        track('share', params);
      } catch (error) {
        if (error?.name === 'AbortError') {
          track('share_cancel', params);
          return;
        }
        hideCopySuccess?.();
        showManualCopy(message.dataset.copy);
        track('share_manual_fallback', params);
      }
    });
  }
  if (document.querySelector('[data-official-ver]')) {
    void syncLatestVersion();
    if (handoff) track('mobile_link_open', { method: medium, page_path: location.pathname });
  }
  syncLanguageLinks();
  window.addEventListener('hashchange', syncLanguageLinks);

  document.addEventListener('click', async (event) => {
    const langLink = event.target.closest('a[hreflang]');
    if (langLink) {
      const nextLang = langLink.hreflang === 'en' ? 'en' : 'zh';
      try {
        localStorage.setItem('installer_lang', nextLang);
      } catch {
        // Ignore storage errors in private mode
      }
      track('switch_language', {
        target_lang: nextLang,
        page_path: window.location.pathname,
      });
    }

    const dlLink = event.target.closest('a[href]');
    if (dlLink) {
      const href = dlLink.getAttribute('href') || '';
      if (dlLink.origin === location.origin && dlLink.pathname.includes('/guides/') && !langLink && !href.startsWith('#')) {
        track('guide_click', { guide: dlLink.pathname.split('/').at(-2), page_path: location.pathname });
      } else if (dlLink.pathname.endsWith('.exe')) {
        const isArm64 = dlLink.pathname.includes('-arm64');
        const isSetup = dlLink.pathname.endsWith('setup.exe');
        const fileName = isSetup
          ? (isArm64 ? 'chatgpt-installer-arm64-setup.exe' : 'chatgpt-installer-setup.exe')
          : (isArm64 ? 'chatgpt-installer-arm64.exe' : 'chatgpt-installer.exe');
        const channel = dlLink.origin === location.origin && dlLink.pathname.startsWith('/dl/')
          ? 'edge_direct'
          : 'github_release';
        track('download_installer', {
          file_name: fileName,
          channel,
          page_path: window.location.pathname,
        });
        if (handoff) track('mobile_link_download', { method: medium, channel, page_path: location.pathname });
      } else if (href.includes('github.com/zktww/chatgpt-installer')) {
        track('click_github', {
          link_url: href,
          page_path: window.location.pathname,
        });
      }
    }

    const trigger = event.target.closest('[data-copy]');
    if (!trigger) return;
    event.preventDefault();

    const value = trigger.getAttribute('data-copy');
    const actionType = trigger === message ? 'share_message' : value.startsWith('winget ')
      ? 'winget'
      : (value.startsWith('curl.exe ') || value.includes('Start-Process '))
        ? 'powershell'
        : trigger.hasAttribute('data-copy-portable')
          ? 'exe_direct_url'
          : 'site_url';

    // Start the clipboard write within the user gesture, before calling analytics.
    const write = copyText(value);
    const params = { action_type: actionType, page_path: location.pathname };
    track('copy_action', params);
    try {
      await write;
    } catch {
      hideCopySuccess?.();
      showManualCopy(value);
      track('copy_manual_fallback', params);
      return;
    }
    showCopySuccess(trigger);
    track('copy_success', params);
  });
})();
