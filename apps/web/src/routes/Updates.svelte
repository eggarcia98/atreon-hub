<script lang="ts">
  // Update this instance from its source branch: check what is new, build
  // and install it, then the server restarts itself. When the new server
  // answers, the page reloads by itself (lib/update.svelte.ts).
  import { onMount } from 'svelte';
  import {
    api,
    errorMessage,
    isConnectionError,
    type UpdateCheck,
    type UpdateCommit,
    type UpdateJob,
    type UpdateJobState,
    type UpdateStatus,
  } from '../lib/api';
  import { ask } from '../lib/confirm.svelte';
  import Icon from '../lib/Icon.svelte';

  const POLL_MS = 2_000;

  let status = $state<UpdateStatus | null>(null);
  let check = $state<UpdateCheck | null>(null);
  let log = $state('');
  let logOffset = 0;
  let stopSessions = $state(false);
  let busy = $state(false);
  let error = $state('');
  let logBox = $state<HTMLPreElement | null>(null);

  const job = $derived(status?.job ?? null);
  const active = $derived(
    !!job && (['building', 'waiting', 'installing', 'restarting'] as UpdateJobState[]).includes(job.state),
  );

  const STATES: Record<UpdateJobState, string> = {
    building: 'Building',
    waiting: 'Waiting for sessions to finish',
    installing: 'Installing',
    restarting: 'Restarting the server',
    succeeded: 'Updated',
    failed: 'Failed',
    cancelled: 'Cancelled',
  };

  const short = (c: string | null | undefined) => (c ? c.slice(0, 8) : 'unknown');
  const when = (iso: string) => new Date(iso).toLocaleString();

  type Role = 'target' | 'new' | 'failed' | 'current';
  /** The commit that the last update failed to install, if any. */
  const failedTarget = $derived(job?.state === 'failed' ? job.target : null);
  /** Rows of the commit list: what is new, then where this instance stands. */
  const rows = $derived.by(() => {
    if (!check) return [];
    const list: { c: UpdateCommit; role: Role }[] = check.commits.map((c) => ({
      c,
      role: c.commit === failedTarget ? 'failed' : c.commit === check!.target ? 'target' : 'new',
    }));
    if (check.current) list.push({ c: check.current, role: 'current' });
    return list;
  });
  const ROLES: Record<Role, { label: string; badge: string } | null> = {
    target: { label: 'update to', badge: '' },
    new: null,
    failed: { label: 'failed last time', badge: 'bad' },
    current: { label: 'running', badge: 'ok' },
  };

  async function loadStatus() {
    try {
      status = await api.updateStatus();
    } catch (e) {
      if (!isConnectionError(e)) error = errorMessage(e);
    }
  }

  async function loadLog() {
    if (status?.channel !== 'developer') return;
    try {
      const chunk = await api.updateLog(logOffset);
      // A new job starts the log over.
      if (chunk.offset < logOffset) log = '';
      if (chunk.text) {
        const stick = !logBox || logBox.scrollTop + logBox.clientHeight >= logBox.scrollHeight - 8;
        log += chunk.text;
        if (stick) queueMicrotask(() => logBox && (logBox.scrollTop = logBox.scrollHeight));
      }
      logOffset = chunk.offset;
    } catch {
      // The status poll reports problems.
    }
  }

  async function act(f: () => Promise<void>) {
    busy = true;
    error = '';
    try {
      await f();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  const runCheck = () =>
    act(async () => {
      check = await api.checkUpdate();
    });

  const start = () =>
    act(async () => {
      if (!check) return;
      log = '';
      logOffset = 0;
      await api.startUpdate(crypto.randomUUID(), check.target, stopSessions);
      await loadStatus();
    });

  const stopNow = () =>
    act(async () => {
      const ok = await ask(
        'Stop every running agent session and console now, and install the update as soon as it is built? Open tabs resume their sessions after the restart.',
        { confirmLabel: 'Stop sessions', danger: true },
      );
      if (!ok) return;
      await api.updateStopSessions();
      await loadStatus();
    });

  const cancel = () =>
    act(async () => {
      await api.cancelUpdate();
      await loadStatus();
    });

  const rollBack = () =>
    act(async () => {
      const ok = await ask(
        'Put the previous version back and restart the server? Running sessions are stopped; open tabs resume them after the restart.',
        { confirmLabel: 'Roll back', danger: true },
      );
      if (!ok) return;
      log = '';
      logOffset = 0;
      await api.rollBack(crypto.randomUUID(), true);
      await loadStatus();
    });

  onMount(() => {
    void loadStatus().then(loadLog);
    const timer = setInterval(() => {
      if (!active) return;
      void loadStatus().then(loadLog);
    }, POLL_MS);
    return () => clearInterval(timer);
  });
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Updates</h1>
      <p>Build the latest version of this instance from its source branch and install it. The server restarts by itself; your rooms, plans and data are kept, and a backup is taken first.</p>
    </div>
  </div>

  {#if error}<p class="notice bad">{error}</p>{/if}

  {#if status}
    <div class="panel">
      <div class="panel-head">
        <h2>This instance</h2>
        {#if status.channel === 'developer'}
          <span class="badge">{status.repository} · origin/{status.branch}</span>
        {/if}
      </div>
      <div class="panel-body">
        <dl>
          <dt>Version</dt>
          <dd>{status.version}</dd>
          <dt>Commit</dt>
          <dd class="mono" title={status.commit ?? ''}>
            {short(status.commit)}
            {#if status.dirty}<span class="badge warn">modified</span>{/if}
          </dd>
        </dl>
        {#if job?.state === 'succeeded' && job.target === status.commit}
          <p class="notice"><Icon name="check-circle" size={15} />Updated to {short(job.target)} on {when(job.updated_at)}.</p>
        {/if}
        {#if status.channel === 'unavailable'}
          <p class="hint">Updating from here is not available: {status.reason}</p>
          <p class="hint">
            To turn it on, add this to the instance config, then run <code>sudo atreon upgrade</code> once
            (see <em>Administration → Update from the web UI</em>):
          </p>
          <pre class="snippet">[update]
repository = "atreon-hub"
branch = "main"</pre>
        {/if}
      </div>
    </div>

    {#if status.channel === 'developer'}
      {#if job && (active || job.state !== 'succeeded' || job.target !== status.commit)}
        <div class="panel">
          <div class="panel-head">
            <h2>{active ? 'Update in progress' : 'Last update'}</h2>
            <span
              class="badge"
              class:ok={job.state === 'succeeded'}
              class:bad={job.state === 'failed'}
              class:warn={job.state === 'waiting'}
            >
              {#if active}<span class="spinner" aria-hidden="true"></span>{/if}
              {STATES[job.state]}
            </span>
          </div>
          <div class="panel-body">
            <p class="hint">
              {short(job.from)} → <span class="mono">{short(job.target)}</span> · started {when(job.started_at)}
            </p>
            {#if job.error}<p class="error">{job.error}</p>{/if}
            {#if job.state === 'waiting' && !job.stop_sessions}
              <p class="hint">
                The new version is built. It is installed as soon as no agent session or console is running.
              </p>
            {/if}
            {#if job.state === 'restarting' && job.backup}
              <p class="hint">Backup: <span class="mono">{job.backup}</span></p>
            {/if}
            {#if log}
              <pre class="log" bind:this={logBox}>{log}</pre>
            {/if}
            {#if job.state === 'building' || job.state === 'waiting'}
              <div class="buttons">
                {#if !job.stop_sessions}
                  <button class="danger" disabled={busy} onclick={stopNow}>
                    <Icon name="stop" size={14} />Stop sessions and update
                  </button>
                {/if}
                <button disabled={busy} onclick={cancel}>Cancel</button>
              </div>
            {/if}
          </div>
        </div>
      {/if}

      {#if !active}
        <div class="panel">
          <div class="panel-head">
            <h2>Check for updates</h2>
            <button disabled={busy} onclick={runCheck}>
              <Icon name="refresh" size={14} />{busy && !check ? 'Checking…' : 'Check now'}
            </button>
          </div>
          <div class="panel-body">
            {#if !check}
              <p class="hint">Fetches origin/{status.branch} and lists what this instance does not have yet.</p>
            {:else if check.up_to_date}
              <p class="notice"><Icon name="check-circle" size={15} />This instance runs the latest commit of origin/{status.branch}.</p>
            {:else}
              <p class="hint">
                {#if check.ahead !== null}
                  {check.ahead} new commit{check.ahead === 1 ? '' : 's'} on origin/{status.branch}:
                {:else}
                  The running commit is not on origin/{status.branch}. Latest commits:
                {/if}
              </p>
              <ul class="commits">
                {#each rows as { c, role } (c.commit)}
                  {#if role === 'current' && check.ahead !== null && check.ahead > check.commits.length}
                    <li class="gap">…and {check.ahead - check.commits.length} more</li>
                  {/if}
                  <li class={role}>
                    <span class="mono">{short(c.commit)}</span>
                    <span class="subject">
                      {c.subject}
                      {#if ROLES[role]}
                        <span class="badge {ROLES[role]?.badge}">
                          {ROLES[role]?.label}{role === 'current' && status.dirty ? ', modified' : ''}
                        </span>
                      {/if}
                    </span>
                    <span class="muted small">{c.author} · {when(c.date)}</span>
                  </li>
                {/each}
              </ul>
              <label class="check">
                <input type="checkbox" bind:checked={stopSessions} />
                Stop running sessions instead of waiting for them (open tabs resume them after the restart)
              </label>
              <div class="buttons">
                <button class="primary" disabled={busy} onclick={start}>
                  <Icon name="download" size={14} />Update to {short(check.target)}
                </button>
              </div>
            {/if}
          </div>
        </div>

        {#if status.can_roll_back}
          <div class="panel">
            <div class="panel-head">
              <h2>Previous version</h2>
              <button disabled={busy} onclick={rollBack}><Icon name="resume" size={14} />Roll back</button>
            </div>
            <div class="panel-body">
              <p class="hint">
                The version replaced by the last update is kept. Roll back if this one misbehaves. If it
                does not start at all, the previous version comes back by itself.
              </p>
            </div>
          </div>
        {/if}
      {/if}
    {/if}
  {:else if !error}
    <p class="muted"><span class="spinner"></span>Loading…</p>
  {/if}
</div>

<style>
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 16px;
    margin: 0 0 8px;
    font-size: var(--fs-sm);
  }

  dt {
    color: var(--ink-3);
  }

  dd {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .hint {
    margin: 0 0 8px;
    color: var(--ink-3);
    font-size: var(--fs-sm);
  }

  .snippet,
  .log {
    margin: 0 0 12px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--chrome);
    font-family: var(--font-mono, monospace);
    font-size: var(--fs-xs);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .log {
    max-height: 340px;
    overflow: auto;
  }

  .commits {
    list-style: none;
    margin: 0 0 12px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    max-height: 320px;
    overflow: auto;
  }

  .commits li {
    display: grid;
    grid-template-columns: max-content 1fr max-content;
    gap: 12px;
    align-items: baseline;
    padding: 6px 10px;
    font-size: var(--fs-sm);
    border-bottom: 1px solid var(--line);
  }

  .commits li:last-child {
    border-bottom: 0;
  }

  /* Each row's role shows in a left stripe, the badge and the text weight:
     new commits in the accent color, the one to install in bold, a commit
     that failed to install in red, and the running one green and dimmed. */
  .commits li.new,
  .commits li.target {
    box-shadow: inset 3px 0 0 var(--accent);
  }

  .commits li.target .subject {
    font-weight: 600;
  }

  .commits li.target .mono {
    color: var(--accent);
  }

  .commits li.failed {
    box-shadow: inset 3px 0 0 var(--danger);
    background: var(--danger-soft);
  }

  .commits li.failed .subject {
    text-decoration: line-through;
    text-decoration-color: var(--danger);
  }

  .commits li.failed .mono {
    color: var(--danger);
  }

  .commits li.current {
    box-shadow: inset 3px 0 0 var(--ok);
    background: var(--ok-soft);
    color: var(--ink-2);
  }

  .commits li.current .mono {
    color: var(--ok);
  }

  .commits li.gap {
    display: block;
    color: var(--ink-3);
    font-style: italic;
  }

  .subject .badge {
    margin-left: 6px;
    vertical-align: 1px;
  }

  .subject {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
    font-size: var(--fs-sm);
  }

  .buttons {
    display: flex;
    gap: 8px;
  }

  .badge .spinner {
    margin-right: 2px;
  }

  /* Phone: each fact under its label, and a commit's date under its subject. */
  :global(html.phone) {
    dl {
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
    }

    dd {
      flex-wrap: wrap;
      overflow-wrap: anywhere;
    }

    dd + dt {
      margin-top: 8px;
    }

    .commits li {
      grid-template-columns: max-content minmax(0, 1fr);
      gap: 0 10px;
    }

    .commits li > :nth-child(3) {
      grid-column: 2;
      color: var(--ink-3);
      font-size: var(--fs-xs);
    }

    .buttons {
      flex-wrap: wrap;
    }
  }
</style>
