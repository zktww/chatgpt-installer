(() => {
  let toastTimer = null;

  function track(eventName, params) {
    if (typeof window.gtag === 'function') {
      window.gtag('event', eventName, params);
    }
  }

  function showToast(message) {
    let el = document.getElementById('site-toast');
    if (!el) {
      el = document.createElement('div');
      el.id = 'site-toast';
      el.className = 'toast';
      el.setAttribute('role', 'status');
      el.setAttribute('aria-live', 'polite');
      document.body.appendChild(el);
    }
    el.textContent = message;
    el.classList.add('is-visible');
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      el.classList.remove('is-visible');
    }, 2600);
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
    document.body.appendChild(ta);
    ta.focus();
    ta.select();
    ta.setSelectionRange(0, text.length);
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    if (!ok) throw new Error('copy failed');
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

  async function syncLatestVersion() {
    try {
      const res = await fetch('/api/latest', { credentials: 'omit' });
      if (!res.ok) return;
      const data = await res.json();
      if (data && typeof data.tag === 'string' && /^v\d+\.\d+\.\d+$/.test(data.tag)) {
        document.querySelectorAll('[data-release-tag]').forEach((el) => {
          if (compareVersion(data.tag, el.textContent) > 0) {
            el.textContent = data.tag;
          }
        });
      }
      const off = data && data.official;
      if (off && typeof off.version === 'string' && /^\d+(?:\.\d+){1,4}$/.test(off.version)) {
        const nextTag = `v${off.version}`;
        let allowMetaUpdate = true;
        document.querySelectorAll('[data-official-ver]').forEach((el) => {
          const cmp = compareVersion(nextTag, el.textContent);
          if (cmp >= 0) {
            el.textContent = nextTag;
          } else {
            allowMetaUpdate = false;
          }
        });
        if (allowMetaUpdate && (off.updatedAt || off.sizeMb)) {
          const isEn = (document.documentElement.lang || '').toLowerCase().startsWith('en');
          const parts = [];
          if (off.updatedAt) {
            parts.push(isEn ? `Released ${off.updatedAt}` : `${off.updatedAt} 发布`);
          }
          if (off.sizeMb) {
            parts.push(`${off.sizeMb} MB`);
          }
          if (parts.length > 0) {
            const metaText = parts.join(' · ');
            document.querySelectorAll('[data-official-meta]').forEach((el) => {
              el.textContent = metaText;
            });
          }
        }
      }
    } catch {
      // Ignore network errors and keep static HTML version
    }
  }

  window.addEventListener('load', () => {
    void syncLatestVersion();
  }, { once: true });

  document.addEventListener('click', async (event) => {
    const langLink = event.target.closest('.lang-switch[href]');
    if (langLink) {
      const targetHref = langLink.getAttribute('href') || '';
      const nextLang = targetHref.includes('/en') ? 'en' : 'zh';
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
      if (href.endsWith('.exe')) {
        const isSetup = href.includes('setup.exe');
        const channel = href.startsWith('/dl/') || href.includes('installer.zktww.cn/dl/')
          ? 'edge_direct'
          : 'github_release';
        track('download_installer', {
          file_name: isSetup ? 'chatgpt-installer-setup.exe' : 'chatgpt-installer.exe',
          channel,
          page_path: window.location.pathname,
        });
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
    const toastMsg = trigger.getAttribute('data-toast') || 'Copied';
    const doneLabel = trigger.getAttribute('data-done');
    const originalText = trigger.dataset.origLabel || trigger.textContent;

    const actionType = value.startsWith('winget ')
      ? 'winget'
      : (value.startsWith('curl.exe ') || value.includes('Start-Process '))
        ? 'powershell'
        : value.endsWith('.exe')
          ? 'exe_direct_url'
          : 'site_url';

    track('copy_action', {
      action_type: actionType,
      page_path: window.location.pathname,
    });

    try {
      await copyText(value);
      showToast(toastMsg);
      if (doneLabel) {
        trigger.dataset.origLabel = originalText;
        trigger.textContent = doneLabel;
        trigger.classList.add('is-copied');
        setTimeout(() => {
          trigger.textContent = originalText;
          trigger.classList.remove('is-copied');
        }, 2000);
      }
    } catch {
      showToast(value);
    }
  });
})();
