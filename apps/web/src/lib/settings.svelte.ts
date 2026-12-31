// Instance settings changed from the UI. They are kept on the server, so
// every browser and the desktop app see the same values.

import { api, errorMessage, type Settings } from './api';

export const settings = $state({
  /** `null` until loaded from the server. */
  value: null as Settings | null,
  error: '',
});

const SESSION_SOUND_KEY = 'atreon.session-sound';

function readSessionSound(): boolean {
  try {
    return localStorage.getItem(SESSION_SOUND_KEY) !== 'off';
  } catch {
    return true;
  }
}

export const sessionSound = $state({ enabled: readSessionSound() });

export function setSessionSound(enabled: boolean) {
  sessionSound.enabled = enabled;
  try {
    localStorage.setItem(SESSION_SOUND_KEY, enabled ? 'on' : 'off');
  } catch {
    // The setting still applies until this page closes.
  }
}

/** The address the Room docs link opens: the saved one, else the config's. */
export function docsUrl(fallback: string | null): string | null {
  const s = settings.value;
  return s ? (s.docs_url ?? s.docs_default_url) : fallback;
}

/** Sessions under rooms in the sidebar; shown until settings load. */
export function showSessions(): boolean {
  return settings.value?.show_sessions ?? true;
}

export async function loadSettings(): Promise<void> {
  try {
    settings.value = await api.settings();
    settings.error = '';
  } catch (e) {
    settings.error = errorMessage(e);
  }
}

export async function saveInstructions(field: 'agent_instructions' | 'plan_skill', text: string): Promise<void> {
  settings.value = await api.saveInstructions(field, text);
  settings.error = '';
}

/** Saves a change; on failure the shown value goes back and the error is thrown. */
export async function saveSettings(change: Partial<Pick<Settings, 'docs_url' | 'show_sessions'>>): Promise<void> {
  const before = settings.value ?? (await api.settings());
  const next = { ...before, ...change };
  settings.value = next;
  try {
    settings.value = await api.saveSettings(next.docs_url, next.show_sessions);
    settings.error = '';
  } catch (e) {
    settings.value = before;
    throw e;
  }
}
