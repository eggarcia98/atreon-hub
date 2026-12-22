// Models offered when editing a subagent, per agent: the ID written to the
// file and the name shown. IDs checked against Anthropic's models overview
// (2026-12-22), Codex 0.174.0 `models_cache.json`, and OpenCode 1.19.6 with
// models.dev.

export type ModelInfo = { id: string; label: string };

export const MODELS: Record<string, ModelInfo[]> = {
  'claude-code': [
    { id: 'claude-opus-5-6', label: 'Claude Opus 5.6' },
    { id: 'claude-sonnet-5-6', label: 'Claude Sonnet 5.6' },
    { id: 'claude-haiku-5-5', label: 'Claude Haiku 5.5' },
    { id: 'claude-fable-5-2', label: 'Claude Fable 5.2' },
    { id: 'claude-opus-5-5', label: 'Claude Opus 5.5' },
    { id: 'claude-sonnet-5-5', label: 'Claude Sonnet 5.5' },
  ],
  codex: [
    { id: 'gpt-6.3-astra', label: 'GPT-6.3 Astra' },
    { id: 'gpt-6.2-sol', label: 'GPT-6.2 Sol' },
    { id: 'gpt-6.2-astra', label: 'GPT-6.2 Astra' },
    { id: 'gpt-6.1-terra', label: 'GPT-6.1 Terra' },
    { id: 'gpt-reserve', label: 'GPT-Reserve' },
    { id: 'gpt-6-luna', label: 'GPT-6 Luna' },
  ],
  opencode: [
    { id: 'opencode/subq-savant-1.4-free', label: 'SubQ Savant 1.4 Free' },
    { id: 'opencode/muse-ember-1.1-free', label: 'Muse Ember 1.1 Free' },
    { id: 'opencode/deepseek-v4.1-flash-free', label: 'DeepSeek V4.1 Flash Free' },
    { id: 'opencode/mimo-v2.6-flash-free', label: 'MiMo V2.6 Flash Free' },
    { id: 'opencode/nemotron-3.5-super-vl-free', label: 'Nemotron 3.5 Super VL Free' },
    { id: 'opencode/flint-40b-free', label: 'Flint 40B Free' },
    { id: 'opencode/hy4-flash-free', label: 'Hy4 Flash Free' },
  ],
};

// Claude Code aliases a file may hold, read as today's version of each.
const ALIASES: Record<string, Record<string, string>> = {
  'claude-code': {
    opus: 'claude-opus-5-6',
    sonnet: 'claude-sonnet-5-6',
    haiku: 'claude-haiku-5-5',
    fable: 'claude-fable-5-2',
  },
};

/** The known model with this ID or alias, if any. */
export function findModel(tool: string, id: string | null | undefined): ModelInfo | undefined {
  if (!id) return undefined;
  const real = ALIASES[tool]?.[id] ?? id;
  return MODELS[tool]?.find((m) => m.id === real);
}

/** A model's name with its version; an unknown ID is shown as written. */
export function modelLabel(tool: string, id: string | null | undefined): string {
  if (!id) return '—';
  return findModel(tool, id)?.label ?? id;
}

// Claude Code's subagent color names, drawn as these colors.
const COLOR_NAMES: Record<string, string> = {
  red: '#EF4444',
  blue: '#3B82F6',
  green: '#22C55E',
  yellow: '#EAB308',
  purple: '#A855F7',
  orange: '#F97316',
  pink: '#EC4899',
  cyan: '#06B6D4',
};

/** A subagent's color as CSS, or null when it has none the page can draw. */
export function subagentColor(color: string | null | undefined): string | null {
  if (!color) return null;
  const c = color.trim().toLowerCase();
  if (COLOR_NAMES[c]) return COLOR_NAMES[c];
  return /^#[0-9a-f]{6}$/.test(c) ? c : null;
}
