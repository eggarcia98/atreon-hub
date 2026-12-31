// Chrome draws the menu of a `<select>` in a window of its own, which the
// video never shows. While a menu opened by the mouse is up, its select is
// drawn by the page instead, and then gets its style back.
(() => {
  const sheet = new CSSStyleSheet();
  sheet.replaceSync('select[data-atreon-open], select[data-atreon-open]::picker(select) { appearance: base-select !important }');
  addEventListener('mousedown', (event) => {
    const el = event.composedPath()[0]?.closest?.('select');
    if (!el || event.button || el.disabled || el.multiple || el.size > 1 || el.hasAttribute('data-atreon-open')) return;
    const root = el.getRootNode();
    if (!root.adoptedStyleSheets.includes(sheet)) root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet];
    const { width, height } = el.getBoundingClientRect();
    const kept = el.getAttribute('style');
    el.style.setProperty('box-sizing', 'border-box', 'important');
    el.style.setProperty('width', `${width}px`, 'important');
    el.style.setProperty('height', `${height}px`, 'important');
    el.setAttribute('data-atreon-open', '');
    const timer = setInterval(() => {
      if (el.matches(':open')) return;
      clearInterval(timer);
      el.removeAttribute('data-atreon-open');
      if (kept === null) el.removeAttribute('style');
      else el.setAttribute('style', kept);
    }, 150);
  }, true);
})();
