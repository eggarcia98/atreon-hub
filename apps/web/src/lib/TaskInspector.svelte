<script lang="ts">
  // The task window: start or open its agent, its worktrees, findings,
  // handoff, history and lifecycle. Opened from the sidebar or the overview.
  import { onMount } from 'svelte';
  import {
    AGENT_LABELS,
    api,
    errorMessage,
    newIdempotencyKey,
    type Findings,
    type HandoffState,
    type LaunchOptions,
    type ReleasePlan,
    type Run,
    type Session,
    type SessionScope,
    type Task,
    type Tool,
  } from './api';
  import AgentIcon from './AgentIcon.svelte';
  import { ago, ensureRun, refreshTasks } from './data.svelte';
  import DeleteTaskModal from './DeleteTaskModal.svelte';
  import FindingsCard from './FindingsCard.svelte';
  import HandoffCard from './HandoffCard.svelte';
  import Icon from './Icon.svelte';
  import { openSession } from './router.svelte';
  import StateBadge from './StateBadge.svelte';

  let { id, onclose }: { id: number; onclose: () => void } = $props();

  type Tab = 'overview' | 'findings' | 'handoff' | 'history';
  let tab = $state<Tab>('overview');

  let task = $state<Task | null>(null);
  let runs = $state<Run[]>([]);
  let sessions = $state<Session[]>([]);
  let tools = $state<Tool[]>([]);
  let toolName = $state('');
  let scope = $state<SessionScope>('task');
  const tool = $derived(tools.find((t) => t.name === toolName));
  let error = $state('');
  let busy = $state(false);
  let plan = $state<ReleasePlan | null>(null);
  let deleting = $state(false);
  let anchor = $state('');
  let findings = $state<Findings>({ findings: [], invalid: [] });
  let handoff = $state<HandoffState | null>(null);
  let filesError = $state('');

  // Whether agents are told how to record findings (`--append-system-prompt`).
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
  const activeTool = $derived(ensureRun(task?.active_run)?.tool ?? undefined);
  // The tool of a listed run, from its session.
  const toolOf = (run: Run) => run.tool ?? sessions.find((s) => s.id === run.session_id)?.tool;

  // Default anchor: "frontend" if present, else the first repository ID in
  // ASCII order (the same rule the adapters document).
  function defaultAnchor(t: Task): string {
    const ids = t.members.map((m) => m.repo_id).sort();
    return ids.includes('frontend') ? 'frontend' : (ids[0] ?? '');
  }

  async function load() {
    try {
      let all: Session[];
      [task, runs, all, tools] = await Promise.all([
        api.task(id),
        api.runs(id),
        api.sessions(id),
        api.tools(),
      ]);
      // Consoles are recorded as sessions too, but are not conversations.
      sessions = all.filter((s) => !s.last_run?.console);
      if (!anchor && task) anchor = defaultAnchor(task);
      if (!toolName) toolName = tools.find((t) => t.available)?.name ?? '';
    } catch (e) {
      error = errorMessage(e);
    }
    await loadFiles();
  }

  // Findings and the handoff are files; a problem reading them must not
  // hide the rest of the task.
  async function loadFiles() {
    try {
      [findings, handoff] = await Promise.all([api.findings(id), api.handoff(id)]);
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
      void refreshTasks();
    }
  }

  async function launch() {
    busy = true;
    error = '';
    try {
      const run = await api.launch(id, options, newIdempotencyKey());
      void refreshTasks();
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
      void refreshTasks();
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
      task?.state === 'ready' &&
      !task.active_run
    );
  }

  async function checkRelease() {
    plan = null;
    await act(async () => {
      plan = await api.releasePlan(id);
    });
  }

  function onkey(event: KeyboardEvent) {
    if (event.key === 'Escape' && !deleting) onclose();
  }

  const label = (name: string) => AGENT_LABELS[name] ?? name;

  onMount(load);
</script>

<svelte:window onkeydown={onkey} />

<div class="backdrop" role="presentation" onclick={onclose}></div>
<div class="modal inspector" role="dialog" aria-modal="true" aria-labelledby="task-title">
  <header>
    <div class="heading">
      <span class="number">#{id}</span>
      <h2 id="task-title">{task?.title ?? 'Task'}</h2>
    </div>
    <div class="facts">
      {#if task}
        <StateBadge state={task.state} />
        <span class="sep" aria-hidden="true"></span>
        <span class="fact">{task.kind.charAt(0).toUpperCase() + task.kind.slice(1)}</span>
        <span class="sep" aria-hidden="true"></span>
        <span class="fact">Created {ago(task.created_at)}</span>
      {/if}
    </div>
    <button class="icon close" aria-label="Close" onclick={onclose}><Icon name="x" /></button>
  </header>

  <div class="tabs" role="tablist">
    {#each [['overview', 'Overview'], ['findings', 'Findings'], ['handoff', 'Handoff'], ['history', 'History']] as [key, name] (key)}
      <button
        role="tab"
        class:on={tab === key}
        aria-selected={tab === key}
        onclick={() => (tab = key as Tab)}
      >
        {name}
        {#if key === 'findings' && openFindings > 0}<span class="count">{openFindings}</span>{/if}
        {#if key === 'history' && sessions.length > 0}<span class="count">{sessions.length}</span>{/if}
      </button>
    {/each}
  </div>

  <div class="body">
    {#if !task}
      {#if error}<p class="error">{error}</p>{:else}<p class="muted">Loading…</p>{/if}
    {:else if tab === 'overview'}
      {#if task.last_error}<pre class="callout bad">{task.last_error}</pre>{/if}
      {#if error}<p class="error">{error}</p>{/if}

      <section>
        <h3>Agent</h3>
        {#if task.active_run}
          <div class="running">
            {#if activeTool}<AgentIcon tool={activeTool} size={20} />{/if}
            <div class="grow">
              <strong>{activeTool ? label(activeTool) : 'An agent'} is running</strong>
              <span class="muted small">Closing its tab or this window never stops it.</span>
            </div>
            <button class="primary" onclick={() => openSession(task!.active_run!)}>
              Open session<Icon name="chevron-right" size={14} />
            </button>
          </div>
        {:else if task.state === 'ready'}
          <div class="choices" role="radiogroup" aria-label="Agent">
            {#each tools as t (t.name)}
              <label class="choice" class:on={toolName === t.name} class:off={!t.available} title={t.available ? '' : (t.problem ?? 'Not available')}>
                <input type="radio" name="tool" value={t.name} bind:group={toolName} disabled={!t.available} />
                {#if t.name === 'shell'}<Icon name="terminal" size={18} />{:else}<AgentIcon tool={t.name} size={18} dim={!t.available} />{/if}
                <span>{label(t.name)}</span>
              </label>
            {/each}
          </div>
          <div class="launch-row">
            {#if task.members.length > 1}
              <label>
                Starts in
                <select bind:value={anchor}>
                  {#each task.members as m (m.repo_id)}<option value={m.repo_id}>{m.repo_id}</option>{/each}
                </select>
              </label>
            {/if}
            {#if tool?.supports_extra_dirs && task.members.length > 1}
              <label>
                Access
                <select bind:value={scope}>
                  <option value="task">Every task worktree</option>
                  <option value="anchor">This worktree only</option>
                </select>
              </label>
            {/if}
            <button class="primary start" disabled={busy || !anchor || !tool?.available} onclick={launch}>
              <Icon name="play" size={14} />Start {tool ? label(tool.name) : ''}
            </button>
          </div>
          {#if tool?.supports_system_prompt}
            <label class="check">
              <input type="checkbox" bind:checked={agentInstructions} />
              Tell the agent how to record findings
            </label>
          {/if}
          {#if tool?.problem}
            <p class="callout warn"><Icon name="alert" size={15} />{tool.problem}</p>
          {/if}
          <p class="hint">
            A new conversation in <span class="mono">{anchor}</span>{#if tool?.supports_extra_dirs && scope === 'task' && task.members.length > 1}, with access to every worktree{/if}.
            The agent's own approval prompts stay in charge. Continue an earlier conversation from History.
          </p>
        {:else}
          <p class="muted">Agents start while the task is ready.</p>
        {/if}
      </section>

      <section>
        <h3>Worktrees</h3>
        <ul class="worktrees">
          {#each task.members as m (m.repo_id)}
            <li>
              <Icon name="branch" size={15} />
              <div class="grow">
                <div class="line">
                  <strong>{m.repo_id}</strong>
                  <span class="mono branch">{m.branch}</span>
                  {#if m.state !== 'created'}<StateBadge state={m.state} />{/if}
                </div>
                <div class="sub mono" title={m.path}>
                  from {m.base_ref} · {m.base_commit.slice(0, 8)} · {m.path}
                </div>
              </div>
            </li>
          {/each}
        </ul>
      </section>

      <section>
        <h3>Lifecycle</h3>
        <div class="lifecycle">
          {#if task.state === 'ready'}
            <button
              disabled={busy || !!task.active_run || !!task.active_console}
              title={task.active_run || task.active_console ? 'Stop its agent and console first' : 'Nothing is deleted'}
              onclick={() => act(() => api.closeTask(id))}>Close task</button
            >
          {/if}
          {#if task.state === 'closed'}
            <button disabled={busy} onclick={() => act(() => api.reopenTask(id))}>Reopen</button>
          {/if}
          {#if task.state === 'provision_failed'}
            <button disabled={busy} onclick={() => act(() => api.retryTask(id))}>Retry setup</button>
          {/if}
          {#if task.state === 'closed' || task.state === 'provision_failed'}
            <button disabled={busy} onclick={checkRelease}>Remove worktrees…</button>
          {/if}
          {#if task.state !== 'provisioning'}
            <button class="danger push" disabled={busy} onclick={() => (deleting = true)}>
              <Icon name="trash" size={14} />Delete task…
            </button>
          {/if}
        </div>

        {#if plan}
          <div class="plan">
            {#if plan.worktrees.length === 0}
              <p class="muted">No worktrees remain to remove.</p>
            {/if}
            {#each plan.worktrees as w (w.repo_id)}
              <div class="check-item">
                <div class="line">
                  {#if w.blockers.length}<span class="bad-icon"><Icon name="alert-circle" size={15} /></span>{:else}<span class="ok-icon"><Icon name="check-circle" size={15} /></span>{/if}
                  <strong>{w.repo_id}</strong>
                  <span class="mono muted">{w.path}</span>
                </div>
                {#if w.blockers.length > 0}
                  <ul class="error">
                    {#each w.blockers as b, i (i)}<li>{b}</li>{/each}
                  </ul>
                {:else if w.ignored.length > 0}
                  <p class="small">These ignored paths will be deleted:</p>
                  <ul class="mono">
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
              <p class="muted small">Branches, base checkouts and the task's own files are kept.</p>
              <button
                class="danger"
                disabled={busy}
                onclick={() =>
                  act(async () => {
                    await api.releaseTask(id);
                    plan = null;
                  })}>Remove worktrees</button
              >
            {/if}
          </div>
        {/if}
      </section>
    {:else if tab === 'findings'}
      {#if filesError}<p class="error">Could not read findings: {filesError}</p>{/if}
      <FindingsCard {task} {findings} onchange={loadFiles} />
    {:else if tab === 'handoff'}
      {#if filesError}<p class="error">Could not read the handoff: {filesError}</p>{/if}
      {#if handoff}
        <HandoffCard
          {task}
          current={handoff}
          {findings}
          {sessions}
          {tools}
          {tool}
          {options}
          canLaunch={task.state === 'ready' && !task.active_run}
          onchange={loadFiles}
        />
      {/if}
    {:else}
      {#if error}<p class="error">{error}</p>{/if}
      <section>
        <h3>Conversations</h3>
        {#if sessions.length === 0}
          <p class="muted">No conversations yet.</p>
        {:else}
          <ul class="history">
            {#each sessions as s (s.id)}
              <li>
                {#if s.tool === 'shell'}<Icon name="terminal" size={16} />{:else}<AgentIcon tool={s.tool} size={16} />{/if}
                <div class="grow">
                  <div class="line">
                    <strong>{label(s.tool)}</strong>
                    <span class="muted small">in {s.anchor_repo}{s.scope === 'task' ? ', all worktrees' : ''}</span>
                  </div>
                  <div class="sub">
                    {s.runs} {s.runs === 1 ? 'run' : 'runs'}
                    {#if s.last_run}· last {ago(s.last_run.started_at)}{/if}
                  </div>
                </div>
                {#if s.last_run}<StateBadge state={s.last_run.state} dot />{/if}
                {#if canResume(s)}
                  <button class="small" disabled={busy} onclick={() => resume(s)}>
                    <Icon name="resume" size={14} />Resume
                  </button>
                {:else if tools.find((t) => t.name === s.tool)?.supports_resume && !s.native_session_id}
                  <span class="muted small" title="Linked once the tool records the conversation, usually after its first message">Not linked yet</span>
                {/if}
                {#if s.last_run}
                  <button class="icon" title="Open the last run" aria-label="Open the last run" onclick={() => openSession(s.last_run!.id)}>
                    <Icon name="external" size={14} />
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </section>

      <section>
        <h3>Runs</h3>
        {#if runs.length === 0}
          <p class="muted">No runs yet.</p>
        {:else}
          <table>
            <thead><tr><th>Started</th><th>Program</th><th>State</th><th>Exit</th><th></th></tr></thead>
            <tbody>
              {#each runs as run (run.id)}
                <tr>
                  <td title={new Date(run.started_at).toLocaleString()}>{ago(run.started_at)}</td>
                  <td>
                    {#if run.console}Console{:else}{toolOf(run) ? label(toolOf(run)!) : 'Agent'}{/if}
                    {#if run.tool_version}<span class="muted mono">{run.tool_version}</span>{/if}
                  </td>
                  <td><StateBadge state={run.state} /></td>
                  <td class="mono">{run.exit_code ?? ''}{run.exit_signal ? `signal ${run.exit_signal}` : ''}</td>
                  <td class="right">
                    <button class="icon" title="Open" aria-label="Open run" onclick={() => openSession(run.id)}>
                      <Icon name="external" size={14} />
                    </button>
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      </section>
    {/if}
  </div>
</div>

{#if deleting && task}
  <DeleteTaskModal
    taskId={task.id}
    ondeleted={() => {
      void refreshTasks();
      onclose();
    }}
    oncancel={() => (deleting = false)}
  />
{/if}

<style>
  .inspector {
    width: min(880px, calc(100vw - 48px));
    height: min(760px, calc(100vh - 48px));
    max-height: none;
    padding: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  header {
    position: relative;
    padding: 20px 56px 12px 24px;
  }

  .heading {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .number {
    color: var(--ink-3);
    font-size: var(--fs-lg);
    font-weight: 500;
  }

  .heading h2 {
    font-size: var(--fs-xl);
    letter-spacing: -0.015em;
  }

  .facts {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 6px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .sep {
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--line-strong);
  }

  .close {
    position: absolute;
    top: 14px;
    right: 14px;
  }

  .tabs {
    display: flex;
    gap: 4px;
    padding: 0 18px;
    border-bottom: 1px solid var(--line);
  }

  .tabs button {
    height: 36px;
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
    padding: 20px 24px 28px;
    display: flex;
    flex-direction: column;
    gap: 26px;
  }

  section h3 {
    margin-bottom: 10px;
    font-size: var(--fs-sm);
    color: var(--ink-2);
  }

  .grow {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .running {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border-radius: var(--r-md);
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
  }

  .choices {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .choice {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    height: 36px;
    padding: 0 14px 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
    background: var(--surface);
    color: var(--ink);
    font-size: var(--fs-base);
    cursor: pointer;
  }

  .choice:hover {
    border-color: oklch(0.78 0.01 95);
  }

  .choice.on {
    border-color: var(--accent);
    background: var(--accent-soft);
    box-shadow: 0 0 0 1px var(--accent);
  }

  .choice.off {
    color: var(--ink-3);
    cursor: default;
  }

  .choice:has(input:focus-visible) {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .choice input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .launch-row {
    display: flex;
    gap: 10px;
    align-items: flex-end;
    flex-wrap: wrap;
    margin-top: 14px;
  }

  .start {
    margin-left: auto;
  }

  label.check {
    margin-top: 12px;
  }

  .hint {
    margin-top: 10px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
    max-width: 72ch;
  }

  .callout {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin: 12px 0 0;
    padding: 10px 12px;
    border-radius: var(--r-md);
    font-size: var(--fs-sm);
  }

  .callout :global(.icon) {
    margin-top: 1px;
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

  .worktrees,
  .history {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }

  .worktrees li,
  .history li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
    color: var(--ink-3);
  }

  .worktrees li {
    align-items: flex-start;
  }

  .worktrees li :global(.icon) {
    margin-top: 2px;
  }

  .worktrees li + li,
  .history li + li {
    border-top: 1px solid var(--line);
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
    color: var(--ink);
  }

  .branch {
    color: var(--accent);
  }

  .sub {
    margin-top: 2px;
    font-size: var(--fs-xs);
    color: var(--ink-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lifecycle {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .push {
    margin-left: auto;
  }

  .plan {
    margin-top: 14px;
    padding: 14px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    display: flex;
    flex-direction: column;
    gap: 10px;
    align-items: flex-start;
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

  td.right {
    text-align: right;
    padding: 4px 6px;
  }

  td {
    vertical-align: middle;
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
