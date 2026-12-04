// The terminal colours. Agents and consoles always open dark for now: agent
// TUIs pick their colours for a dark background.
import type { ITheme } from '@xterm/xterm';

export const TERMINAL_THEME: ITheme = {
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
};
