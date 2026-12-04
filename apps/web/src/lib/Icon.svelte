<script lang="ts" module>
  // One consistent icon set: 16px grid, 1.5px round strokes, drawn here so
  // the UI needs no icon dependency. Dots are zero-length strokes.
  const ICONS = {
    home: ['M2.5 7.2 8 2.8l5.5 4.4V13a.5.5 0 0 1-.5.5H9.6V10H6.4v3.5H3a.5.5 0 0 1-.5-.5Z'],
    repos: [
      'M6 3.5a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M6 12.5a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M13 4.5a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M4.5 5v6',
      'M11.5 6c0 3-7 2.2-7 5',
    ],
    agents: [
      'M7 2.5c.45 2.75 1.75 4.05 4.5 4.5-2.75.45-4.05 1.75-4.5 4.5-.45-2.75-1.75-4.05-4.5-4.5 2.75-.45 4.05-1.75 4.5-4.5Z',
      'M12.5 10v3.5M10.75 11.75h3.5',
    ],
    terminal: [
      'M3.5 3h9a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z',
      'M5 6.5 7 8 5 9.5',
      'M8.5 10H11',
    ],
    plus: ['M8 3.5v9M3.5 8h9'],
    x: ['M4.5 4.5l7 7M11.5 4.5l-7 7'],
    search: ['M11 7a4 4 0 1 1-8 0a4 4 0 1 1 8 0Z', 'M10 10l3.5 3.5'],
    stop: ['M5 4.5h6a.5.5 0 0 1 .5.5v6a.5.5 0 0 1-.5.5H5a.5.5 0 0 1-.5-.5V5a.5.5 0 0 1 .5-.5Z'],
    play: ['M5.5 3.8v8.4a.4.4 0 0 0 .6.35l6.6-4.2a.4.4 0 0 0 0-.7L6.1 3.45a.4.4 0 0 0-.6.35Z'],
    'chevron-down': ['M4.5 6.5 8 10l3.5-3.5'],
    'chevron-right': ['M6.5 4.5 10 8l-3.5 3.5'],
    more: ['M3.75 8h.01M8 8h.01M12.25 8h.01'],
    'panel-bottom': [
      'M3.5 3h9a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z',
      'M2.5 9.5h11',
    ],
    'panel-left': [
      'M3.5 3h9a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z',
      'M6.5 3v10',
    ],
    refresh: ['M13 8a5 5 0 1 1-1.46-3.54', 'M13 2.75V5.5h-2.75'],
    resume: ['M3 8a5 5 0 1 0 1.46-3.54', 'M3 2.75V5.5h2.75', 'M8 5.75V8l1.75 1.25'],
    check: ['M3.5 8.5l3 3 6-7'],
    'check-circle': ['M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0Z', 'M5.6 8.2l1.7 1.7 3.1-3.5'],
    'alert-circle': ['M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0Z', 'M8 5.2v3.3', 'M8 10.8h.01'],
    alert: ['M7.13 2.98a1 1 0 0 1 1.74 0l5.2 9.03a1 1 0 0 1-.87 1.49H2.8a1 1 0 0 1-.87-1.49Z', 'M8 6.3v2.9', 'M8 11.2h.01'],
    info: ['M13.5 8a5.5 5.5 0 1 1-11 0a5.5 5.5 0 1 1 11 0Z', 'M8 7.4v3.4', 'M8 5.3h.01'],
    eye: [
      'M1.75 8S4 3.75 8 3.75 14.25 8 14.25 8 12 12.25 8 12.25 1.75 8 1.75 8Z',
      'M10 8a2 2 0 1 1-4 0a2 2 0 1 1 4 0Z',
    ],
    keyboard: [
      'M3 4.5h10a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1Z',
      'M4.75 7h.01M7 7h.01M9.25 7h.01M11.5 7h.01M5.5 9.25h5',
    ],
    'log-out': ['M6.5 2.75H4a1 1 0 0 0-1 1v8.5a1 1 0 0 0 1 1h2.5', 'M10 5l3 3-3 3', 'M13 8H6.75'],
    trash: ['M3 4.5h10', 'M6.5 4.5V3h3v1.5', 'M4.5 4.5l.7 8.5h5.6l.7-8.5', 'M6.8 7v3.8M9.2 7v3.8'],
    pencil: ['M10.5 2.75l2.75 2.75L6 12.75H3.25V10Z', 'M9 4.25 11.75 7'],
    sun: [
      'M10.5 8a2.5 2.5 0 1 1-5 0a2.5 2.5 0 1 1 5 0Z',
      'M8 1.75v1.5M8 12.75v1.5M1.75 8h1.5M12.75 8h1.5M3.6 3.6l1.05 1.05M11.35 11.35l1.05 1.05M3.6 12.4l1.05-1.05M11.35 4.65l1.05-1.05',
    ],
    moon: ['M13 9.75A5.25 5.25 0 1 1 6.25 3a4.25 4.25 0 0 0 6.75 6.75Z'],
    download: ['M8 2.5v8', 'M4.75 7.25 8 10.5l3.25-3.25', 'M3 13.25h10'],
    list: ['M6 4.5h7.5M6 8h7.5M6 11.5h7.5', 'M2.75 4.5h.01M2.75 8h.01M2.75 11.5h.01'],
    flag: ['M3.5 14V2.75', 'M3.5 3h8.25l-1.75 2.75 1.75 2.75H3.5'],
    handoff: ['M2.5 8h8', 'M7.5 4.75 10.75 8 7.5 11.25', 'M13.5 3v10'],
    branch: [
      'M6 3.75a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M6 12.25a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M13 6.25a1.5 1.5 0 1 1-3 0a1.5 1.5 0 1 1 3 0Z',
      'M4.5 5.25v5.5',
      'M11.5 7.75c0 2.25-4.5 1.75-6.4 3.4',
    ],
    folder: [
      'M2.5 4.5a1 1 0 0 1 1-1h2.9l1.4 1.5h4.7a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1Z',
    ],
    external: [
      'M9.25 2.75h4v4',
      'M13.25 2.75 7.5 8.5',
      'M11.75 9.5v2.75a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1H6.5',
    ],
    lock: [
      'M4.5 7h7a1 1 0 0 1 1 1v4.5a1 1 0 0 1-1 1h-7a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1Z',
      'M5.5 7V5a2.5 2.5 0 0 1 5 0v2',
    ],
    key: [
      'M7 9a3 3 0 1 1 .88-2.12',
      'M7.9 6.9 13.5 6.9M11.5 6.9v2M13.25 6.9v1.6',
    ],
  } as const;

  export type IconName = keyof typeof ICONS;
</script>

<script lang="ts">
  let {
    name,
    size = 16,
    label,
  }: { name: IconName; size?: number; label?: string } = $props();

  const dots = $derived(name === 'more');
</script>

<svg
  class="icon"
  viewBox="0 0 16 16"
  width={size}
  height={size}
  fill="none"
  stroke="currentColor"
  stroke-width={dots ? 2.25 : 1.5}
  stroke-linecap="round"
  stroke-linejoin="round"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
>
  {#if label}<title>{label}</title>{/if}
  {#each ICONS[name] as d, i (i)}<path {d} />{/each}
</svg>

<style>
  .icon {
    flex-shrink: 0;
    display: block;
  }
</style>
