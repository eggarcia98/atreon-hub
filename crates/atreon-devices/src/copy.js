// The selected text, for the clipboard of whoever asked: that of the focused
// field, never a password, or else the page's selection. Frames of the same
// origin are followed.
(() => {
  let doc = document;
  let el = doc.activeElement;
  for (;;) {
    while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
    if (!el?.contentDocument) break;
    doc = el.contentDocument;
    el = doc.activeElement;
  }
  let text;
  if (el?.tagName === 'INPUT' && el.type === 'password') text = '';
  else if ((el?.tagName === 'INPUT' || el?.tagName === 'TEXTAREA') && typeof el.selectionStart === 'number')
    text = el.value.slice(el.selectionStart, el.selectionEnd);
  else text = String(doc.getSelection() ?? '');
  // No more than can be sent, and never half a character.
  return text.slice(0, 1 << 20).toWellFormed();
})()
