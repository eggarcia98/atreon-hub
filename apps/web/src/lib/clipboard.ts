// Writing to this computer's clipboard.

/**
 * Copies to this computer's clipboard. Safari and the desktop app accept it
 * only during a key press or click, so a call outside one may fail.
 * `refocus` puts the focus back after the older path, which takes it.
 */
export async function writeClipboard(text: string, refocus: () => void): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    // Older path, also bound to a user action.
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand('copy');
    } catch {
      ok = false;
    }
    area.remove();
    refocus();
    return ok;
  }
}
