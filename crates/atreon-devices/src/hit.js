// Is a text field under the finger? Lets a phone open its keyboard.
((x, y) => {
  let e = document.elementFromPoint(x, y);
  while (e?.shadowRoot) { const i = e.shadowRoot.elementFromPoint(x, y); if (!i || i === e) break; e = i; }
  e = e?.closest?.('label')?.control ?? e;
  return !!e && (e.isContentEditable || e.matches('textarea, input:not([type=button],[type=submit],[type=checkbox],[type=radio],[type=range],[type=file],[type=color],[type=reset],[type=image])')) && !e.disabled && !e.readOnly;
})
