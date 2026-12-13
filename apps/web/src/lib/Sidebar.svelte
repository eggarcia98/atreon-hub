<script lang="ts">
  // The app's left panel: instance, the four places (overview,
  // repositories, agents, files) and every room. A room opens its latest
  // agent session; its settings button opens the room window.
  import {
    AGENT_LABELS,
    api,
    errorMessage,
    type Activity,
    type Instance,
    type PullRequest,
    type Room,
  } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { data, ensureRun, isOpen } from './data.svelte';
  import Icon, { type IconName } from './Icon.svelte';
  import { go, newRoom, openSession, openRoom, ui } from './router.svelte';
  import PortsPanel from './PortsPanel.svelte';
  import { docsUrl, saveSettings, settings, showSessions as sessionsShown } from './settings.svelte';
  import StateBadge from './StateBadge.svelte';

  let { instance, ondisconnect }: { instance: Instance; ondisconnect: () => void } = $props();

  // A room with a running agent opens its session; any other opens the room
  // window, to resume a conversation or start one.
  function enterRoom(t: Room) {
    if (t.active_run) openSession(t.active_run);
    else openRoom(t.id);
  }

  let filter = $state('');
  let search: HTMLInputElement | undefined = $state();

  const shortcut = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘K' : 'Ctrl K';

  // Ctrl+K (Cmd+K on macOS) jumps to the room search, as in desktop apps.
  function onkey(event: KeyboardEvent) {
    if (event.key.toLowerCase() === 'k' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      search?.focus();
      search?.select();
    } else if (event.key === 'Escape' && document.activeElement === search) {
      filter = '';
      search?.blur();
    }
  }
  let showClosed = $state(false);

  // Sessions under each room can be hidden; the choice is a server setting.
  const showSessions = $derived(sessionsShown());
  async function toggleSessions() {
    try {
      await saveSettings({ show_sessions: !showSessions });
    } catch (e) {
      settings.error = errorMessage(e);
    }
  }

  const docs = $derived(docsUrl(instance.docs_url));

  const ACTIVITY: Record<Activity, { label: string; hint: string }> = {
    working: { label: 'Working', hint: 'Writing to its terminal now' },
    waiting: { label: 'Review', hint: 'Finished working and you have not looked at it since: open it to review' },
    idle: { label: 'Open', hint: 'Running, with nothing new since your last input' },
  };

  const PR_LABEL: Record<PullRequest['state'], string> = {
    open: 'Open',
    draft: 'Draft',
    merged: 'Merged',
    closed: 'Closed',
  };

  function pullsOf(t: Room): PullRequest[] {
    return data.pulls?.rooms[String(t.id)] ?? [];
  }

  /** Branch names of the room, without repeats (multi-repo rooms share one). */
  function branchesOf(t: Room): string[] {
    return [...new Set(t.members.flatMap((m) => (m.branch ? [m.branch] : [])))];
  }

  const places: { kind: 'home' | 'repositories' | 'files' | 'agents' | 'integrations' | 'updates'; label: string; icon: IconName; path: string }[] = [
    { kind: 'home', label: 'Overview', icon: 'home', path: '/' },
    { kind: 'repositories', label: 'Repositories', icon: 'repos', path: '/repositories' },
    { kind: 'files', label: 'Files', icon: 'files', path: '/files' },
    { kind: 'agents', label: 'Agents', icon: 'agents', path: '/agents' },
    { kind: 'integrations', label: 'Integrations', icon: 'plug', path: '/integrations' },
    { kind: 'updates', label: 'Updates', icon: 'download', path: '/updates' },
  ];

  const matches = $derived.by(() => {
    const q = filter.trim().toLowerCase().replace(/^#/, '');
    const all = [...data.rooms].sort((a, b) => b.id - a.id);
    return q ? all.filter((t) => t.title.toLowerCase().includes(q) || String(t.id) === q) : all;
  });
  // Pre-rooms are listed apart: they are never closed, only discarded.
  const preRooms = $derived(matches.filter((t) => t.pre_room));
  const open = $derived(matches.filter((t) => !t.pre_room && isOpen(t)));
  const closed = $derived(matches.filter((t) => !t.pre_room && !isOpen(t)));

  // The room in view: the one inspected, else the one whose session is shown.
  const current = $derived.by(() => {
    if (ui.inspect !== null) return ui.inspect;
    if (ui.view.kind === 'session') {
      const run = ui.view.run;
      return data.runs[run]?.room_id ?? data.rooms.find((t) => t.active_run === run || t.active_console === run)?.id;
    }
    return undefined;
  });

  const production = $derived(instance.name === 'prod');
</script>

{#snippet session(run: string)}
  {@const r = ensureRun(run)}
  {@const act = data.activity[run]}
  {@const name = AGENT_LABELS[r?.tool ?? ''] ?? 'Agent'}
  <button
    class="session"
    class:shown={ui.view.kind === 'session' && ui.view.run === run}
    onclick={() => openSession(run)}
    title={act ? `${name}: ${ACTIVITY[act].hint}` : name}
  >
    {#if r?.tool}<AgentIcon tool={r.tool} size={13} />{:else}<Icon name="terminal" size={13} />{/if}
    <span class="sname">{name}</span>
    {#if act}
      <span class="act {act}"><span class="adot" aria-hidden="true"></span>{ACTIVITY[act].label}</span>
    {/if}
  </button>
{/snippet}

{#snippet roomRow(t: Room)}
  {@const branches = branchesOf(t)}
  {@const pulls = pullsOf(t)}
  {@const live = isOpen(t) && !!t.active_run}
  <li class:current={t.id === current} class:dim={!isOpen(t)}>
    <button class="room" onclick={() => enterRoom(t)} title={t.active_run ? `Open the running session of room #${t.id}` : `Open room #${t.id}`}>
      <span class="line1">
        <StateBadge state={t.state} dot />
        <span class="title">{t.title}</span>
        {#if live && !showSessions}
          {@const act = t.active_run ? data.activity[t.active_run] : undefined}
          <span class="act {act ?? 'idle'}" title={act ? ACTIVITY[act].label : 'Session open'}>
            <span class="adot" aria-hidden="true"></span>
          </span>
        {/if}
        <span class="id">#{t.id}</span>
      </span>
      {#if t.pre_room && t.proposal?.rooms.length}
        <span class="line2 proposed">
          <Icon name="file-text" size={12} />
          {t.proposal.rooms.length} {t.proposal.rooms.length === 1 ? 'room' : 'rooms'} proposed
        </span>
      {:else if branches.length && isOpen(t)}
        <span class="line2">
          <Icon name="branch" size={12} />
          <span class="branch" title={branches.join(', ')}>{branches[0]}{branches.length > 1 ? ` +${branches.length - 1}` : ''}</span>
        </span>
      {/if}
    </button>
    <span class="side">
      <button
        class="settings"
        title="Room settings: agents, conversations, findings, handoff from the plan"
        aria-label="Settings of room #{t.id}"
        onclick={() => openRoom(t.id)}
      >
        <Icon name="settings" size={14} />
      </button>
    {#if pulls.length}
      <span class="pulls">
        {#each pulls as pr (pr.repo_id + pr.number)}
          <a
            class="pr {pr.state}"
            href={pr.url}
            target="_blank"
            rel="noopener noreferrer"
            title="{PR_LABEL[pr.state]} pull request #{pr.number}: {pr.title}"
          >
            <Icon name="pr-{pr.state}" size={13} />
            <span>{pr.number}</span>
          </a>
        {/each}
      </span>
    {/if}
    </span>
    {#if live && showSessions}
      <div class="sessions">
        {@render session(t.active_run!)}
      </div>
    {/if}
  </li>
{/snippet}

<svelte:window onkeydown={onkey} />

<aside>
  <header>
    <div class="brand">
      <span class="mark" class:production aria-hidden="true"></span>
      <div class="names">
        <strong>Atreon</strong>
        <span class="instance" title="Instance {instance.id}">{instance.name} · {instance.version}</span>
      </div>
    </div>
  </header>

  <nav aria-label="Places">
    {#each places as p (p.kind)}
      <button
        class="place"
        class:active={ui.view.kind === p.kind}
        aria-current={ui.view.kind === p.kind ? 'page' : undefined}
        onclick={() => go(p.path)}
      >
        <Icon name={p.icon} />
        {p.label}
      </button>
    {/each}
    {#if docs}
      <a
        class="place"
        href={docs}
        target="_blank"
        rel="noopener noreferrer"
        title="Every room's plan and progress, read-only ({docs})"
      >
        <Icon name="file-text" />
        Room docs
        <span class="ext"><Icon name="external" size={12} /></span>
      </a>
    {/if}
  </nav>

  <div class="section">
    <span>Rooms</span>
    <span class="tools">
      <button
        class="icon"
        class:off={!showSessions}
        title={showSessions ? 'Hide sessions under rooms' : 'Show sessions under rooms'}
        aria-label="Show sessions under rooms"
        aria-pressed={showSessions}
        onclick={toggleSessions}
      >
        <Icon name="list" />
      </button>
      <button class="icon" title="New room" aria-label="New room" onclick={() => newRoom()}>
        <Icon name="plus" />
      </button>
    </span>
  </div>
  <label class="search">
    <Icon name="search" size={14} />
    <input
      bind:this={search}
      bind:value={filter}
      placeholder="Find a room"
      aria-label="Find a room"
      title="Find a room ({shortcut})"
    />
    <kbd aria-hidden="true">{shortcut}</kbd>
  </label>

  <div class="list">
    {#if data.error}<p class="error small note">{data.error}</p>{/if}
    {#if data.pulls?.available && data.pulls.problem}<p class="note small" title={data.pulls.problem}>Pull requests unavailable: {data.pulls.problem}</p>{/if}
    <ul>
      {#each open as t (t.id)}
        {@render roomRow(t)}
      {:else}
        {#if data.loaded && closed.length === 0}
          <li class="note">
            {#if data.rooms.length}No room matches.{:else}No rooms yet.
              <button class="link" onclick={() => newRoom()}>Create one</button>{/if}
          </li>
        {/if}
      {/each}
    </ul>
    <div class="section sub">
      <span title="Short conversations to judge an idea before opening a room">Pre-rooms</span>
      <span class="tools">
        <button class="icon" title="New pre-room: talk an idea through before opening a room" aria-label="New pre-room" onclick={() => newRoom({ pre: true })}>
          <Icon name="plus" />
        </button>
      </span>
    </div>
    <ul>
      {#each preRooms as t (t.id)}
        {@render roomRow(t)}
      {:else}
        {#if data.loaded && !filter.trim()}
          <li class="note">
            <button class="link" onclick={() => newRoom({ pre: true })}>Try an idea</button> before opening a room.
          </li>
        {/if}
      {/each}
    </ul>
    {#if closed.length}
      <button class="group" onclick={() => (showClosed = !showClosed)} aria-expanded={showClosed}>
        <Icon name={showClosed ? 'chevron-down' : 'chevron-right'} size={14} />
        Closed
        <span class="count">{closed.length}</span>
      </button>
      {#if showClosed || filter.trim()}
        <ul>
          {#each closed as t (t.id)}{@render roomRow(t)}{/each}
        </ul>
      {/if}
    {/if}
  </div>

  <PortsPanel room={current} />

  <footer>
    <button class="ghost disconnect" onclick={ondisconnect} title="Forget this browser's token">
      <Icon name="log-out" size={15} />
      Disconnect
    </button>
    <button
      class="icon gear"
      class:active={ui.view.kind === 'settings'}
      aria-current={ui.view.kind === 'settings' ? 'page' : undefined}
      title="Settings"
      aria-label="Settings"
      onclick={() => go('/settings')}
    >
      <Icon name="settings" size={15} />
    </button>
  </footer>
</aside>

<style>
  aside {
    background: var(--chrome);
    border-right: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    min-height: 0;
    user-select: none;
  }

  header {
    padding: 14px 14px 10px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  /* The instance mark: production in the accent, any other instance in amber. */
  .mark {
    width: 22px;
    height: 22px;
    border-radius: var(--r-sm);
    background: var(--warn-dot);
    box-shadow: inset 0 0 0 1px oklch(0 0 0 / 8%);
    position: relative;
  }

  .mark::after {
    content: '';
    position: absolute;
    inset: 6px 6px 0;
    border-radius: 3px 3px 0 0;
    background: var(--chrome);
  }

  .mark.production {
    background: var(--accent);
  }

  .names {
    display: flex;
    flex-direction: column;
    line-height: 1.2;
  }

  .names strong {
    font-size: var(--fs-md);
    letter-spacing: -0.01em;
  }

  .instance {
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 4px 8px 8px;
  }

  .place {
    justify-content: flex-start;
    gap: 10px;
    height: 30px;
    padding: 0 8px;
    border-color: transparent;
    background: transparent;
    box-shadow: none;
    color: var(--ink-2);
  }

  a.place {
    display: flex;
    align-items: center;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    font-size: inherit;
    text-decoration: none;
  }

  .ext {
    display: flex;
    margin-left: auto;
    color: var(--ink-3);
  }

  .place:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .place.active {
    background: var(--surface);
    border-color: var(--line);
    box-shadow: var(--shadow-raise);
    color: var(--ink);
  }

  .place.active :global(.icon) {
    color: var(--accent);
  }

  .section {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 8px 4px 16px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--ink-2);
  }

  /* The pre-room heading inside the room list. */
  .section.sub {
    margin-top: 8px;
    padding-left: 8px;
  }

  .line2.proposed {
    color: var(--accent);
  }

  .search {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    margin: 4px 10px 6px;
    padding: 0 8px;
    height: 28px;
    border-radius: var(--r-sm);
    background: oklch(0.935 0.005 95);
    color: var(--ink-3);
  }

  .search:focus-within {
    background: var(--surface);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .search input {
    flex: 1;
    min-width: 0;
    height: 26px;
    padding: 0;
    border: none;
    background: transparent;
    box-shadow: none;
    font-size: var(--fs-base);
  }

  kbd {
    font-family: var(--font-ui);
    font-size: 10px;
    color: var(--ink-3);
    padding: 0 4px;
    border: 1px solid var(--line-strong);
    border-radius: 4px;
    line-height: 15px;
  }

  .search:focus-within kbd {
    display: none;
  }

  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 2px 8px 12px;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  li {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    border-radius: var(--r-sm);
    margin-bottom: 1px;
  }

  li:hover {
    background: var(--chrome-hover);
  }

  li.current {
    background: var(--accent-soft);
  }

  li.current .title {
    color: var(--ink);
    font-weight: 500;
  }

  li.dim .title {
    color: var(--ink-3);
  }

  .room {
    min-width: 0;
    flex-direction: column;
    align-items: stretch;
    gap: 1px;
    height: auto;
    padding: 6px 8px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-weight: 400;
  }

  .line1,
  .line2 {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .line2 {
    padding-left: 15px;
    gap: 5px;
    color: var(--ink-3);
  }

  .title {
    flex: 1;
    min-width: 0;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--ink-2);
  }

  .id {
    font-size: var(--fs-xs);
    color: var(--ink-3);
    font-variant-numeric: tabular-nums;
  }

  .branch {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-family: var(--font-mono);
    font-size: var(--fs-xs);
  }

  /* Pull request: GitHub's state colours. */
  .side {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    padding: 3px 4px 0 0;
  }

  .settings {
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    opacity: 0;
  }

  li:hover .settings,
  li.current .settings,
  .settings:focus-visible {
    opacity: 1;
  }

  .settings:hover {
    background: var(--chrome-hover);
    color: var(--ink);
  }

  .pulls {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 2px;
    padding: 0 4px 0 0;
  }

  .pr {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: var(--fs-xs);
    font-variant-numeric: tabular-nums;
    text-decoration: none;
    border-radius: 4px;
    padding: 0 3px;
  }

  .pr:hover {
    background: var(--surface);
  }

  .pr.open {
    color: oklch(0.55 0.14 150);
  }

  .pr.draft {
    color: var(--ink-3);
  }

  .pr.merged {
    color: oklch(0.52 0.18 300);
  }

  .pr.closed {
    color: var(--danger);
  }

  .sessions {
    grid-column: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 0 4px 5px 19px;
  }

  .session {
    justify-content: flex-start;
    gap: 7px;
    height: 24px;
    padding: 0 6px;
    border: none;
    background: transparent;
    box-shadow: none;
    font-weight: 400;
    font-size: var(--fs-sm);
    color: var(--ink-2);
  }

  .session:hover,
  .session.shown {
    background: var(--surface);
    color: var(--ink);
  }

  .sname {
    flex: 1;
    min-width: 0;
    text-align: left;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .act {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: var(--fs-xs);
    color: var(--ink-3);
  }

  .adot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--line-strong);
  }

  .act.working {
    color: var(--accent);
  }

  .act.working .adot {
    background: var(--accent);
    animation: breathe 1.6s ease-in-out infinite;
  }

  .act.waiting {
    color: var(--warn);
  }

  .act.waiting .adot {
    background: var(--warn-dot);
  }

  @keyframes breathe {
    50% {
      opacity: 0.35;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .act.working .adot {
      animation: none;
    }
  }

  .tools {
    display: flex;
    gap: 2px;
  }

  .icon.off {
    color: var(--ink-3);
  }

  .group {
    width: 100%;
    justify-content: flex-start;
    gap: 6px;
    height: 28px;
    margin-top: 8px;
    padding: 0 8px;
    border: none;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .group:hover {
    background: var(--chrome-hover);
    color: var(--ink-2);
  }

  .count {
    margin-left: auto;
    font-weight: 400;
  }

  .note {
    padding: 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  footer {
    border-top: 1px solid var(--line);
    padding: 8px;
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .gear.active {
    background: var(--surface);
    border-color: var(--line);
    color: var(--accent);
  }

  .disconnect {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    gap: 10px;
    padding: 0 8px;
  }
</style>
