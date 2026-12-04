// Terminal colour themes. Dark is the default, since agent TUIs pick their
// colours for a dark background; light has ANSI colours dark enough to read
// on it. OpenCode is always dark: its full-screen theme does not work on a
// light terminal. The choice is remembered in this browser only.
import type { ITheme } from '@xterm/xterm';

export type TerminalTheme = 'light' | 'dark';

export const TERMINAL_THEMES: Record<TerminalTheme, ITheme> = {
  light: {
    background: '#fdfdfb',
    foreground: '#262a31',
    cursor: '#1f6f74',
    cursorAccent: '#fdfdfb',
    selectionBackground: '#cde5e4',
    black: '#262a31',
    red: '#b3362b',
    green: '#2d7a4c',
    yellow: '#8f6200',
    blue: '#2e5cab',
    magenta: '#8443a8',
    cyan: '#1b737a',
    white: '#80858e',
    brightBlack: '#666b74',
    brightRed: '#cc4338',
    brightGreen: '#37905b',
    brightYellow: '#a87600',
    brightBlue: '#3b6dc4',
    brightMagenta: '#9853bd',
    brightCyan: '#22868e',
    brightWhite: '#9da2aa',
  },
  dark: {
    background: '#1f2227',
    foreground: '#dfe2e7',
    cursor: '#7cc4c6',
    cursorAccent: '#1f2227',
    selectionBackground: '#2f4f52',
    black: '#2b2f36',
    red: '#ec7b70',
    green: '#86c59a',
    yellow: '#e1bd6f',
    blue: '#86a9ec',
    magenta: '#c79ae6',
    cyan: '#7cc4c6',
    white: '#c9cdd4',
    brightBlack: '#69707b',
    brightRed: '#f3988f',
    brightGreen: '#a1d6b2',
    brightYellow: '#ecd08f',
    brightBlue: '#a3bff2',
    brightMagenta: '#d6b3ee',
    brightCyan: '#9ad5d6',
    brightWhite: '#f2f3f5',
  },
};

// A new key, so a light choice saved while light was the default is not kept.
const KEY = 'atreon.terminalColours';

export function readTerminalTheme(): TerminalTheme {
  try {
    return localStorage.getItem(KEY) === 'light' ? 'light' : 'dark';
  } catch {
    return 'dark';
  }
}

/** Whether the operator may switch this tool's terminal to light. */
export function canBeLight(tool: string | null | undefined): boolean {
  return tool !== 'opencode';
}

export function saveTerminalTheme(theme: TerminalTheme): void {
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // The choice lasts until reload.
  }
}
