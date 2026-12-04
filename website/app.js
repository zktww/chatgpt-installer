(() => {
  let toastTimer = null;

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

  document.addEventListener('click', async (event) => {
    const trigger = event.target.closest('[data-copy]');
    if (!trigger) return;
    event.preventDefault();

    const value = trigger.getAttribute('data-copy');
    const toastMsg = trigger.getAttribute('data-toast') || 'Copied';
    const doneLabel = trigger.getAttribute('data-done');
    const originalText = trigger.dataset.origLabel || trigger.textContent;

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
