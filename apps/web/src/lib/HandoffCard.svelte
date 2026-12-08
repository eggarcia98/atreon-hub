<script lang="ts">
  // Starts an agent from the room plan. The handoff is not stored: the
  // server generates it from the plan (summary, scope, progress, open
  // questions, next steps, findings, recent log) and the operator confirms
  // the exact text first.
  import {
    api,
    ApiError,
    errorMessage,
    newIdempotencyKey,
    type HandoffPreview,
    type LaunchOptions,
    type Session,
    type Room,
    type Tool,
  } from './api';
  import { go } from './router.svelte';

  let {
    room,
    sessions,
    tools,
    tool,
    options,
    canLaunch,
  }: {
    room: Room;
    sessions: Session[];
    tools: Tool[];
    tool: Tool | undefined;
    options: LaunchOptions;
    canLaunch: boolean;
  } = $props();

  let error = $state('');
  let busy = $state(false);
  let preview = $state<HandoffPreview | null>(null);
  // Describe every room worktree (path, branch) and say they work together.
  let describeRepositories = $state(true);

  // Where the handoff goes: a new session of the tool chosen in the Agent
  // card, or the latest session of any tool that can be resumed by its
  // exact ID (sessions are listed newest first).
  let target = $state<'new' | 'continue'>('new');
  const lastSession = $derived(
    sessions.find((s) => {
      const t = tools.find((x) => x.name === s.tool);
      return !!s.native_session_id && !!t?.available && t.supports_resume && t.supports_initial_prompt;
    }),
  );
  $effect(() => {
    if (!lastSession && target === 'continue') target = 'new';
  });
  const continuing = $derived(target === 'continue' && !!lastSession);

  function sessionLabel(s: Session): string {
    return `started ${new Date(s.created_at).toLocaleString()}, ${s.runs} run${s.runs === 1 ? '' : 's'}`;
  }

  async function showPreview() {
    busy = true;
    error = '';
    try {
      preview = await api.previewHandoff(room.id, {
        tool: continuing && lastSession ? lastSession.tool : options.tool,
        anchor: options.anchor,
        scope: options.scope,
        describe_repositories: room.members.length > 1 && describeRepositories,
        resume_session: continuing ? lastSession?.id : undefined,
      });
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  async function confirmAndStart() {
    if (!preview) return;
    busy = true;
    error = '';
    try {
      const handoff = { text: preview.text, describeRepositories: preview.describe_repositories };
      const session = sessions.find((s) => s.id === preview?.resume_session);
      const run = session
        ? await api.resume(room.id, session, options.agentInstructions, newIdempotencyKey(), handoff)
        : await api.launch(
            room.id,
            { ...options, tool: preview.tool, anchor: preview.anchor, scope: preview.scope },
            newIdempotencyKey(),
            handoff,
          );
      go(`/runs/${run.id}`);
    } catch (e) {
      error = errorMessage(e);
      if (e instanceof ApiError && e.code === 'handoff_changed') preview = null;
      busy = false;
    }
  }
</script>

<div class="card">
  <h2>Handoff</h2>
  <p class="muted">
    A new session can start from the room plan. The hub writes its first message from the plan:
    summary, scope, progress, work in progress, open questions, next steps, open findings and the
    latest log. Agents keep the plan with <code>atreon plan</code>; the room docs show it in full.
  </p>
  {#if error}<p class="error">{error}</p>{/if}

  <div class="launch">
    <h3>Start from the plan</h3>
    {#if !canLaunch}
      <p class="muted">Agents can only start while the room is ready and has no active run.</p>
    {:else}
      <div class="targets">
        <label class="check">
          <input type="radio" value="new" bind:group={target} onchange={() => (preview = null)} />
          <span>New session <span class="muted">({options.tool || 'no tool'}, from the Agent card)</span></span>
        </label>
        {#if lastSession}
          <label class="check">
            <input
              type="radio"
              value="continue"
              bind:group={target}
              onchange={() => (preview = null)}
            />
            <span>
              Continue the last session:
              <strong>{lastSession.tool}</strong> in <strong>{lastSession.anchor_repo}</strong>
              <span class="muted">({sessionLabel(lastSession)})</span>
            </span>
          </label>
        {/if}
      </div>
      {#if continuing && lastSession}
        <p class="muted">The handoff becomes the next message of that conversation.</p>
      {:else if !tool?.supports_initial_prompt}
        <p class="muted">{options.tool || 'The selected tool'} cannot receive a handoff; choose an agent in the Agent card.</p>
      {:else}
        <p class="muted">
          Starts in <strong>{options.anchor}</strong>, {options.scope === 'room'
            ? 'all room worktrees'
            : 'anchor only'}, as chosen in the Agent card.
        </p>
      {/if}
      {#if room.members.length > 1}
        <label class="check">
          <input
            type="checkbox"
            bind:checked={describeRepositories}
            onchange={() => (preview = null)}
          />
          <span>
            Describe all room repositories (paths, branches) and that they work together
            {#if !tool?.supports_extra_dirs}
              <span class="muted">— {options.tool} is not granted them; it will ask before using them</span>
            {/if}
          </span>
        </label>
      {/if}
      <button
        disabled={busy || (!continuing && !tool?.supports_initial_prompt)}
        onclick={showPreview}
      >
        Preview first message…
      </button>
    {/if}

    {#if preview}
      <div class="preview">
        <p>
          <span class="badge {preview.resume_session ? 'warn' : 'ok'}"
            >{preview.resume_session ? 'Continues session' : 'New session'}</span
          >
          <strong>{preview.tool}</strong> in <strong>{preview.anchor}</strong>
          ({preview.scope === 'room' ? 'all room worktrees' : 'anchor only'}) will receive exactly this
          {preview.resume_session ? 'next' : 'first'} message:
        </p>
        <pre>{preview.text}</pre>
        <div class="row">
          <button class="primary" disabled={busy} onclick={confirmAndStart}>Confirm and start</button>
          <button disabled={busy} onclick={() => (preview = null)}>Cancel</button>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--ink);
    font-size: var(--fs-base);
    padding: 2px 0;
  }

  .targets {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 8px;
  }

  .launch {
    margin-top: 12px;
  }

  h3 {
    font-size: var(--fs-base);
  }

  .preview {
    margin-top: 12px;
  }

  pre {
    background: var(--sunken);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    padding: 12px;
    white-space: pre-wrap;
    max-height: 360px;
    overflow: auto;
  }
</style>
