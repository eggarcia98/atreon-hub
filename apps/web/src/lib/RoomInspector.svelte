<script lang="ts">
  // The room window: start or open its agent, its worktrees, findings,
  // handoff from the plan and lifecycle. Opened from the sidebar or the overview.
  // On a phone it fills the screen, and its close button is a Back button:
  // hiding the room never stops or closes anything.
  import { onMount } from 'svelte';
  import {
    AGENT_LABELS,
    api,
    errorMessage,
    newIdempotencyKey,
    type Findings,
    type LaunchOptions,
    type ReleasePlan,
    type Session,
    type SessionScope,
    type Room,
    type Tool,
  } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { ago, data, ensureRun, refreshRooms } from './data.svelte';
  import DeleteRoomModal from './DeleteRoomModal.svelte';
  import DiscardRoomModal from './DiscardRoomModal.svelte';
  import ProposalView from './ProposalView.svelte';
  import AzureCard from './AzureCard.svelte';
  import FindingsCard from './FindingsCard.svelte';
  import HandoffCard from './HandoffCard.svelte';
  import Icon from './Icon.svelte';
  import { layout } from './layout.svelte';
  import { openFiles, openSession } from './router.svelte';
  import RoomIndicator from './RoomIndicator.svelte';
  import StateBadge from './StateBadge.svelte';

  let { id, onclose }: { id: number; onclose: () => void } = $props();

  type Tab = 'overview' | 'proposal' | 'findings' | 'azure' | 'handoff';
  // A pre-room keeps no plan or findings: its agent writes a proposal.
  const TABS: [Tab, string][] = [['overview', 'Overview'], ['findings', 'Findings'], ['azure', 'Azure'], ['handoff', 'Handoff']];
  const PRE_ROOM_TABS: [Tab, string][] = [['overview', 'Overview'], ['proposal', 'Proposal']];
  let tab = $state<Tab>('overview');

  let room = $state<Room | null>(null);
  let sessions = $state<Session[]>([]);
  let tools = $state<Tool[]>([]);
  let toolName = $state('');
  let scope = $state<SessionScope>('room');
  const tool = $derived(tools.find((t) => t.name === toolName));
  let error = $state('');
  let busy = $state(false);
  let plan = $state<ReleasePlan | null>(null);
  let deleting = $state(false);
  // The room list is refreshed every few seconds: a pre-room's proposal
  // follows it, so the agent's changes show while this window is open.
  const proposalRoom = $derived(data.rooms.find((t) => t.id === id) ?? room);
  let discarding = $state(false);
  let anchor = $state('');
  let findings = $state<Findings>({ findings: [], invalid: [] });
  let filesError = $state('');
  let titles = $state<Record<string, string>>({});
  const LIST = 3;

  // Whether agents are told the plan rules and how to record findings
  // (`--append-system-prompt`).
  // Remembered in this browser only.
  const INSTRUCTIONS_KEY = 'atreon.agentInstructions';
  function readInstructions(): boolean {
    try {
      return localStorage.getItem(INSTRUCTIONS_KEY) !== 'off';
    } catch {
      return true;
    }
  }
  let agentInstructions = $state(readInstructions());
  $effect(() => {
    try {
      localStorage.setItem(INSTRUCTIONS_KEY, agentInstructions ? 'on' : 'off');
    } catch {
      // Storage unavailable; the choice lasts until reload.
    }
  });

  // Tools that cannot reach other worktrees always start anchor-only.
  const options = $derived<LaunchOptions>({
    tool: toolName,
    anchor,
    scope: tool?.supports_extra_dirs ? scope : 'anchor',
    agentInstructions,
  });

  const openFindings = $derived(
    findings.findings.filter((f) => f.status === 'open' || f.status === 'acknowledged').length,
  );
  const activeTool = $derived(ensureRun(room?.active_run)?.tool ?? undefined);

  // Default anchor: "frontend" if present, else the first repository ID in
  // ASCII order (the same rule the adapters document).
  function defaultAnchor(t: Room): string {
    const ids = t.members.map((m) => m.repo_id).sort();
    return ids.includes('frontend') ? 'frontend' : (ids[0] ?? '');
  }

  async function load() {
    try {
      let all: Session[];
      let allTools: Tool[];
      [room, all, allTools] = await Promise.all([
        api.room(id),
        api.sessions(id),
        api.tools(),
      ]);
      // The shell is always there beside the agent (the console): it is not
      // an agent to start or a conversation worth listing.
      tools = allTools.filter((t) => t.name !== 'shell');
      sessions = all.filter((s) => !s.last_run?.console && s.tool !== 'shell');
      if (!anchor && room) anchor = defaultAnchor(room);
      if (!toolName) toolName = tools.find((t) => t.available)?.name ?? '';
    } catch (e) {
      error = errorMessage(e);
    }
    void loadTitles();
    await loadFiles();
  }

  // Titles come from the agents' own records and may take a moment
  // (OpenCode is asked with a command); the list shows without them.
  async function loadTitles() {
    try {
      titles = await api.sessionTitles(id);
    } catch {
      // Conversations fall back to the agent's name.
    }
  }

  // Newest conversation first.
  const ordered = $derived(
    [...sessions].sort((a, b) =>
      (b.last_run?.started_at ?? b.created_at).localeCompare(a.last_run?.started_at ?? a.created_at),
    ),
  );
  const titleOf = (s: Session) => titles[s.id] ?? `${label(s.tool)} conversation`;
  const branches = $derived([
    ...new Set(room?.members.flatMap((m) => (m.branch ? [m.branch] : [])) ?? []),
  ]);

  // Findings are files; a problem reading them must not hide the rest of
  // the room.
  async function loadFiles() {
    try {
      findings = await api.findings(id);
      filesError = '';
    } catch (e) {
      filesError = errorMessage(e);
    }
  }

  async function act(action: () => Promise<unknown>) {
    busy = true;
    error = '';
    try {
      await action();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
      await load();
      void refreshRooms();
    }
  }

  async function launch() {
    busy = true;
    error = '';
    try {
      const run = await api.launch(id, options, newIdempotencyKey());
      void refreshRooms();
      openSession(run.id);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
    }
  }

  async function resume(session: Session) {
    busy = true;
    error = '';
    try {
      const run = await api.resume(id, session, agentInstructions, newIdempotencyKey());
      void refreshRooms();
      openSession(run.id);
    } catch (e) {
      error = errorMessage(e);
      busy = false;
    }
  }

  function canResume(session: Session): boolean {
    const t = tools.find((x) => x.name === session.tool);
    return (
      !!t?.available &&
      t.supports_resume &&
      !!session.native_session_id &&
      room?.state === 'ready' &&
      !room.active_run
    );
  }

  async function checkRelease() {
    plan = null;
    await act(async () => {
      plan = await api.releasePlan(id);
    });
  }

  function onkey(event: KeyboardEvent) {
    if (event.key === 'Escape' && !deleting && !discarding) onclose();
  }

  const label = (name: string) => AGENT_LABELS[name] ?? name;

  onMount(load);
</script>

<svelte:window onkeydown={onkey} />

<div class="backdrop" role="presentation" onclick={onclose}></div>
<div class="modal inspector" role="dialog" aria-modal="true" aria-labelledby="room-title">
  <header>
    <div class="heading">
      {#if room}<RoomIndicator {room} />{/if}
      <h2 id="room-title">{room?.title ?? 'Room'}</h2>
      <span class="number">#{id}</span>
    </div>
    {#if room}
      <div class="facts">
        <span>{room.pre_room ? 'Pre-room, detached at each base' : room.kind.charAt(0).toUpperCase() + room.kind.slice(1)}</span>
        {#each branches as b (b)}
          <span class="fact mono" title="Branch"><Icon name="branch" size={13} />{b}</span>
        {/each}
        <span title={new Date(room.created_at).toLocaleString()}>Created {ago(room.created_at)}</span>
      </div>
    {/if}
    <button class="icon close" aria-label={layout.phone ? 'Back' : 'Close'} onclick={onclose}>
      <Icon name={layout.phone ? 'arrow-left' : 'x'} size={layout.phone ? 18 : 16} />
    </button>
  </header>

  <div class="tabs" role="tablist">
    {#each room?.pre_room ? PRE_ROOM_TABS : TABS as [key, name] (key)}
      <button role="tab" class:on={tab === key} aria-selected={tab === key} onclick={() => (tab = key)}>
        {name}
        {#if key === 'findings' && openFindings > 0}<span class="count">{openFindings}</span>{/if}
      </button>
    {/each}
  </div>

  <div class="body">
    {#if !room}
      {#if error}<p class="error">{error}</p>{:else}<p class="muted">Loading…</p>{/if}
    {:else if tab === 'overview'}
      {#if room.last_error}<pre class="callout bad">{room.last_error}</pre>{/if}
      {#if error}<p class="error">{error}</p>{/if}

      <section>
        {#if room.active_run}
          <div class="running">
            {#if activeTool}<AgentIcon tool={activeTool} size={18} />{/if}
            <span class="grow"><strong>{activeTool ? label(activeTool) : 'An agent'}</strong> is running</span>
            <button class="primary small" onclick={() => openSession(room!.active_run!)}>
              Open session<Icon name="chevron-right" size={14} />
            </button>
          </div>
        {:else if room.state === 'ready'}
          <div class="start-row">
            <div class="segmented" role="radiogroup" aria-label="Agent">
              {#each tools as t (t.name)}
                <label class:on={toolName === t.name} class:off={!t.available} title={t.available ? label(t.name) : (t.problem ?? 'Not available')}>
                  <input type="radio" name="tool" value={t.name} bind:group={toolName} disabled={!t.available} />
                  {#if t.name === 'shell'}<Icon name="terminal" size={15} />{:else}<AgentIcon tool={t.name} size={15} dim={!t.available} />{/if}
                  <span>{label(t.name)}</span>
                </label>
              {/each}
            </div>
            <button class="primary" disabled={busy || !anchor || !tool?.available} onclick={launch}>
              <Icon name="play" size={13} />Start
            </button>
          </div>
          {#if room.members.length > 1 || tool?.supports_system_prompt}
            <div class="options">
              {#if room.members.length > 1}
                <label class="inline">
                  Starts in
                  <select bind:value={anchor}>
                    {#each room.members as m (m.repo_id)}<option value={m.repo_id}>{m.repo_id}</option>{/each}
                  </select>
                </label>
                {#if tool?.supports_extra_dirs}
                  <label class="inline">
                    Access
                    <select bind:value={scope}>
                      <option value="room">Every worktree</option>
                      <option value="anchor">This worktree only</option>
                    </select>
                  </label>
                {/if}
              {/if}
              {#if tool?.supports_system_prompt}
                <label
                  class="check"
                  title={room.pre_room
                    ? 'Tells the agent, in its system prompt, its pre-room job: feedback on the idea, risks, related findings and the rooms to propose'
                    : 'Tells the agent, in its system prompt, to read and keep the room plan, how to record findings and, when connected, how to read Azure DevOps work items'}
                >
                  <input type="checkbox" bind:checked={agentInstructions} />
                  Atreon instructions
                </label>
              {/if}
            </div>
          {/if}
          {#if tool?.problem}
            <p class="callout warn"><Icon name="alert" size={15} />{tool.problem}</p>
          {/if}
        {:else}
          <p class="muted">Agents start while the room is ready.</p>
        {/if}
      </section>

      {#if sessions.length > 0}
        <section>
          <h3>Recent conversations</h3>
          {@render conversations(ordered.slice(0, LIST))}
        </section>
      {/if}

      <section>
        <h3>Worktrees</h3>
        <ul class="rows">
          {#each room.members as m (m.repo_id)}
            <li title={m.path}>
              <Icon name="folder" size={15} />
              <strong>{m.repo_id}</strong>
              <span class="mono branch">{m.branch ?? 'detached'}</span>
              <span class="muted small mono grow-text">from {m.base_ref} · {m.base_commit.slice(0, 7)}</span>
              {#if m.state !== 'created'}<StateBadge state={m.state} />{/if}
              {#if m.state === 'created'}
                <button
                  class="icon"
                  title="Open in Files"
                  aria-label="Open {m.repo_id} in Files"
                  onclick={() => openFiles(m.path)}
                >
                  <Icon name="files" size={14} />
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      </section>

      {#if plan}
        <section class="plan">
          <h3>Remove worktrees</h3>
          {#if plan.worktrees.length === 0}
            <p class="muted">No worktrees remain to remove.</p>
          {/if}
          {#each plan.worktrees as w (w.repo_id)}
            <div class="check-item">
              <div class="line">
                {#if w.blockers.length}<span class="bad-icon"><Icon name="alert-circle" size={15} /></span>{:else}<span class="ok-icon"><Icon name="check-circle" size={15} /></span>{/if}
                <strong>{w.repo_id}</strong>
                <span class="mono muted small">{w.path}</span>
              </div>
              {#if w.blockers.length > 0}
                <ul class="error">
                  {#each w.blockers as b, i (i)}<li>{b}</li>{/each}
                </ul>
              {:else if w.ignored.length > 0}
                <p class="small">These ignored paths will be deleted:</p>
                <ul class="mono small">
                  {#each w.ignored as p (p)}<li>{p}</li>{/each}
                </ul>
              {:else}
                <p class="muted small">Clean, no ignored files.</p>
              {/if}
            </div>
          {/each}
          {#if plan.blocked}
            <p class="error">Resolve the items above, then check again.</p>
          {:else}
            <p class="muted small">Branches, base checkouts and the room's own files are kept.</p>
            <div class="plan-actions">
              <button class="ghost small" onclick={() => (plan = null)}>Cancel</button>
              <button
                class="danger small"
                disabled={busy}
                onclick={() =>
                  act(async () => {
                    await api.releaseRoom(id);
                    plan = null;
                  })}>Remove worktrees</button
              >
            </div>
          {/if}
        </section>
      {/if}
    {:else if tab === 'proposal'}
      {@const p = proposalRoom?.proposal}
      {#if proposalRoom?.proposal_error}<p class="error">The proposal could not be read: {proposalRoom.proposal_error}</p>{/if}
      {#if p}
        <ProposalView proposal={p} />
        <p class="muted small">Updated {ago(p.updated_at)}{p.updated_by ? ` by ${p.updated_by}` : ''}.</p>
      {:else if !proposalRoom?.proposal_error}
        <p class="muted">
          No proposal yet. Ask the agent for its verdict and the rooms to open: it records them with
          <code>atreon proposal</code>, and they show here and in a pop-up.
        </p>
      {/if}
    {:else if tab === 'findings'}
      {#if filesError}<p class="error">Could not read findings: {filesError}</p>{/if}
      <FindingsCard {room} {findings} onchange={loadFiles} />
    {:else if tab === 'azure'}
      <AzureCard roomId={room.id} />
    {:else}
      <HandoffCard
        {room}
        {sessions}
        {tools}
        {tool}
        {options}
        canLaunch={room.state === 'ready' && !room.active_run}
      />
    {/if}
  </div>

  {#if room}
    <footer>
      {#if room.pre_room}
        {#if room.state !== 'provisioning'}
          <button class="ghost small danger-text push" disabled={busy} onclick={() => (discarding = true)}>
            <Icon name="trash" size={14} />Discard pre-room
          </button>
        {/if}
      {:else}
      {#if room.state === 'ready'}
        <button
          class="small"
          disabled={busy || !!room.active_run || !!room.active_console}
          title="Nothing is deleted"
          onclick={() => act(() => api.closeRoom(id))}>Close room</button
        >
        {#if room.active_run || room.active_console}
          <span class="blocked">Stop its session to close</span>
        {/if}
      {/if}
      {#if room.state === 'closed'}
        <button class="small" disabled={busy} onclick={() => act(() => api.reopenRoom(id))}>Reopen</button>
      {/if}
      {#if room.state === 'provision_failed'}
        <button class="small" disabled={busy} onclick={() => act(() => api.retryRoom(id))}>Retry setup</button>
      {/if}
      {#if room.state === 'closed' || room.state === 'provision_failed'}
        <button class="small" disabled={busy} onclick={() => { tab = 'overview'; void checkRelease(); }}>Remove worktrees…</button>
      {/if}
      {#if room.state !== 'provisioning'}
        <button class="ghost small danger-text push" disabled={busy} onclick={() => (deleting = true)}>
          <Icon name="trash" size={14} />Delete room
        </button>
      {/if}
      {/if}
    </footer>
  {/if}
</div>

{#snippet conversations(list: Session[])}
  <ul class="rows convos">
    {#each list as s (s.id)}
      <li>
        {#if s.tool === 'shell'}<Icon name="terminal" size={16} />{:else}<AgentIcon tool={s.tool} size={16} />{/if}
        <span class="grow-text">
          <span class="convo-title" class:fallback={!titles[s.id]} title={titleOf(s)}>{titleOf(s)}</span>
        </span>
        {#if s.last_run && (s.last_run.state === 'running' || s.last_run.state === 'starting')}
          <StateBadge state={s.last_run.state} dot />
        {/if}
        <span
          class="muted small when"
          title="{s.runs} {s.runs === 1 ? 'run' : 'runs'} · in {s.anchor_repo}{s.scope === 'room' ? ', every worktree' : ''}"
        >
          {ago(s.last_run?.started_at ?? s.created_at)}
        </span>
        {#if canResume(s)}
          <button class="small" disabled={busy} onclick={() => resume(s)} title="Continue this conversation">
            <Icon name="play" size={12} />Resume
          </button>
        {:else if s.last_run && (s.last_run.state === 'running' || s.last_run.state === 'starting')}
          <button class="small" onclick={() => openSession(s.last_run!.id)}>Open</button>
        {:else if tools.find((t) => t.name === s.tool)?.supports_resume && !s.native_session_id}
          <span class="muted small" title="Linked once the agent records the conversation, usually after its first message">Not linked</span>
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#if discarding && room}
  <DiscardRoomModal
    roomId={room.id}
    ondiscarded={() => {
      void refreshRooms();
      onclose();
    }}
    oncancel={() => (discarding = false)}
  />
{/if}

{#if deleting && room}
  <DeleteRoomModal
    roomId={room.id}
    ondeleted={() => {
      void refreshRooms();
      onclose();
    }}
    oncancel={() => (deleting = false)}
  />
{/if}

<style>
  .inspector {
    width: min(720px, calc(100vw - 48px));
    height: min(640px, calc(100vh - 48px));
    max-height: none;
    padding: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  header {
    position: relative;
    padding: 16px 52px 10px 20px;
  }

  .heading {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .heading h2 {
    font-size: var(--fs-lg);
    letter-spacing: -0.01em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .number {
    color: var(--ink-3);
    font-size: var(--fs-md);
    font-variant-numeric: tabular-nums;
  }

  .facts {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin-top: 4px;
    padding-left: 16px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .fact {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-xs);
  }

  .blocked {
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .close {
    position: absolute;
    top: 12px;
    right: 12px;
  }

  .tabs {
    display: flex;
    gap: 2px;
    padding: 0 14px;
    border-bottom: 1px solid var(--line);
  }

  .tabs button {
    height: 32px;
    padding: 0 8px;
    border: none;
    border-radius: 0;
    background: transparent;
    box-shadow: none;
    color: var(--ink-3);
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
  }

  .tabs button:hover {
    color: var(--ink);
  }

  .tabs button.on {
    color: var(--ink);
    border-bottom-color: var(--accent);
  }

  .count {
    font-size: var(--fs-xs);
    color: var(--ink-3);
    background: var(--chrome);
    border-radius: 999px;
    padding: 0 6px;
    line-height: 16px;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 20px 20px;
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  section h3 {
    margin-bottom: 6px;
    font-size: var(--fs-xs);
    font-weight: 600;
    color: var(--ink-3);
  }


  footer {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 10px 14px;
    border-top: 1px solid var(--line);
    background: var(--chrome);
  }

  .push {
    margin-left: auto;
  }

  .danger-text {
    color: var(--danger);
  }

  .danger-text:hover:not(:disabled) {
    background: var(--danger-soft);
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .grow-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .running {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 8px 8px 12px;
    border-radius: var(--r-md);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
  }

  .start-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .segmented {
    flex: 1;
    display: flex;
    padding: 2px;
    gap: 2px;
    border-radius: var(--r-md);
    background: var(--sunken);
    border: 1px solid var(--line);
  }

  .segmented label {
    flex: 1;
    flex-direction: row;
    justify-content: center;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 8px;
    border-radius: calc(var(--r-md) - 2px);
    color: var(--ink-2);
    font-size: var(--fs-base);
    cursor: pointer;
    white-space: nowrap;
  }

  .segmented label:hover:not(.off) {
    color: var(--ink);
  }

  .segmented label.on {
    background: var(--surface);
    color: var(--ink);
    box-shadow: var(--shadow-raise);
  }

  .segmented label.off {
    color: var(--ink-3);
    cursor: default;
  }

  .segmented label:has(input:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .segmented input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .options {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 18px;
    margin-top: 10px;
  }

  label.inline {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  label.inline select {
    height: 26px;
    font-size: var(--fs-sm);
  }

  .options label.check {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--ink-2);
  }

  .callout {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin: 10px 0 0;
    padding: 8px 10px;
    border-radius: var(--r-md);
    font-size: var(--fs-sm);
  }

  .callout.warn {
    background: var(--warn-soft);
    color: var(--warn);
  }

  .callout.bad {
    background: var(--danger-soft);
    color: var(--danger);
    white-space: pre-wrap;
    font-family: var(--font-mono);
    font-size: 12px;
    margin: 0;
  }

  .rows {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }

  .rows li {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 38px;
    padding: 4px 8px 4px 12px;
    color: var(--ink-3);
  }

  .rows li + li {
    border-top: 1px solid var(--line);
  }

  .rows strong {
    color: var(--ink);
    font-weight: 500;
  }

  .branch {
    color: var(--accent);
    font-size: var(--fs-sm);
  }

  .convo-title {
    color: var(--ink);
  }

  .convo-title.fallback {
    color: var(--ink-2);
  }

  .when {
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }




  .plan {
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .plan-actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    flex-wrap: wrap;
    color: var(--ink);
  }

  .check-item ul {
    margin: 4px 0 0;
    padding-left: 22px;
  }

  .ok-icon {
    color: var(--ok);
    align-self: center;
  }

  .bad-icon {
    color: var(--danger);
    align-self: center;
  }

  /* Phone: a full screen under the notch, Back at the top left, tabs that
     scroll sideways, rows that wrap, and the footer above the home indicator. */
  :global(html.phone) {
    .inspector {
      inset: 0;
      width: 100%;
      height: 100%;
      max-height: none;
      padding: 0 env(safe-area-inset-right) 0 env(safe-area-inset-left);
      border: none;
      border-radius: 0;
      box-shadow: none;
      animation: screen-in 240ms var(--ease-out);
    }

    header {
      padding: calc(4px + env(safe-area-inset-top)) 14px 10px 54px;
    }

    .close {
      top: calc(4px + env(safe-area-inset-top));
      right: auto;
      left: 6px;
      color: var(--ink-2);
    }

    .heading {
      min-height: 44px;
    }

    .facts {
      padding-left: 0;
    }

    .tabs {
      overflow-x: auto;
      scrollbar-width: none;
      padding: 0 8px;
    }

    .tabs button {
      flex: none;
      padding: 0 12px;
    }

    .body {
      padding: 16px 16px 24px;
      overscroll-behavior: contain;
    }

    .start-row {
      flex-direction: column;
      align-items: stretch;
    }

    .segmented label {
      min-height: 40px;
    }

    .options {
      flex-direction: column;
      align-items: stretch;
    }

    label.inline {
      justify-content: space-between;
    }

    .rows li {
      flex-wrap: wrap;
      row-gap: 2px;
      padding-block: 6px;
    }

    .rows .grow-text {
      flex-basis: 100%;
      order: 1;
    }

    .convos .grow-text {
      flex-basis: 0;
      order: 0;
    }

    footer {
      flex-wrap: wrap;
      padding: 8px 12px calc(8px + env(safe-area-inset-bottom));
    }
  }

  @keyframes screen-in {
    from {
      opacity: 0;
      transform: translateX(24px);
    }
  }

  /* The findings and handoff panels sit flat inside the window. */
  .body :global(.card) {
    border: none;
    padding: 0;
    margin: 0;
    background: none;
  }

  .body :global(.card > h2),
  .body :global(.card > .head > h2) {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  .body :global(.card > .head) {
    justify-content: flex-end;
  }
</style>
