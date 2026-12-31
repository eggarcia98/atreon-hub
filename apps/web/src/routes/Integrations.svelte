<script lang="ts">
  // Connections to outside services, and what the instance can install and
  // switch on. Azure DevOps' token is sent once and never shown back.
  import { ask } from '../lib/confirm.svelte';
  import { onMount } from 'svelte';
  import { api, errorMessage, type AzureSettings } from '../lib/api';
  import ChromeCard from '../lib/ChromeCard.svelte';
  import Icon from '../lib/Icon.svelte';

  let azure = $state<AzureSettings | null>(null);
  let loaded = $state(false);
  let editing = $state(false);
  let organization = $state('');
  let project = $state('');
  let pat = $state('');
  let busy = $state(false);
  let error = $state('');
  let notice = $state('');

  async function load() {
    try {
      azure = (await api.integrations()).azure_devops;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loaded = true;
    }
  }

  function edit() {
    organization = azure?.organization ?? '';
    project = azure?.project ?? '';
    pat = '';
    error = '';
    notice = '';
    editing = true;
  }

  async function act(f: () => Promise<void>) {
    busy = true;
    error = '';
    notice = '';
    try {
      await f();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }

  const test = () =>
    act(async () => {
      // The form is also shown, without `editing`, before anything is saved.
      const r =
        editing || !azure
          ? await api.testAzure(organization, project, pat.trim() || undefined)
          : await api.testAzure(azure.organization, azure.project);
      notice = `Connected. Work item types: ${r.work_item_types.join(', ') || 'none'}.`;
    });

  const save = (event: SubmitEvent) => {
    event.preventDefault();
    return act(async () => {
      azure = await api.saveAzure(organization, project, pat.trim() || undefined);
      pat = '';
      editing = false;
      if (azure.skill_error) error = `Saved, but the agent skill was not written: ${azure.skill_error}`;
      else notice = 'Saved. Agents can use the atreon-azure skill in new sessions.';
    });
  };

  const remove = async () => {
    const ok = await ask(
      'Remove the Azure DevOps connection and its token from this instance? Links already saved in rooms are kept.',
      { confirmLabel: 'Remove', danger: true },
    );
    if (!ok) return;
    return act(async () => {
      await api.removeAzure();
      azure = null;
      editing = false;
      notice = 'Removed.';
    });
  };

  onMount(load);
</script>

<div class="page">
  <div class="page-head">
    <div>
      <h1>Integrations</h1>
      <p>
        Services and tools this instance uses on your behalf. Agents reach outside services through the
        <code>atreon</code> command, never with the token itself.
      </p>
    </div>
  </div>

  {#if error}<p class="notice bad">{error}</p>{/if}
  {#if notice}<p class="notice"><Icon name="check-circle" size={15} />{notice}</p>{/if}

  {#if loaded}
    <div class="panel">
      <div class="panel-head">
        <h2>Azure DevOps</h2>
        {#if azure && !editing}
          <span class="badge ok"><Icon name="check" size={12} />Connected</span>
        {/if}
      </div>
      <div class="panel-body">
        <p class="hint">
          Read work items (epics, stories, bugs, tasks and their links) into rooms and post progress comments.
          Uses the Boards REST API only, which needs no paid plan.
        </p>

        {#if editing || !azure}
          <form class="form" onsubmit={save}>
            <label>
              Organization
              <input bind:value={organization} placeholder="contoso or https://dev.azure.com/contoso" required />
            </label>
            <label>
              Project
              <input bind:value={project} placeholder="Web App" required />
            </label>
            <label class="wide">
              Personal access token
              <input
                type="password"
                autocomplete="off"
                bind:value={pat}
                placeholder={azure?.token_set ? 'Saved; leave empty to keep it' : 'Paste the token'}
                required={!azure?.token_set}
              />
            </label>
            <p class="hint wide">
              Create it in Azure DevOps under <em>User settings → Personal access tokens</em> with only the
              <strong>Work Items: Read &amp; write</strong> scope and a short expiry. It is stored on the server
              in the instance's data directory (mode 0600) and is never shown again.
            </p>
            <div class="buttons wide">
              <button class="primary" disabled={busy}>{busy ? 'Working…' : 'Save'}</button>
              <button type="button" disabled={busy || !organization || !project || (!pat && !azure?.token_set)} onclick={test}>Test connection</button>
              {#if azure}<button type="button" disabled={busy} onclick={() => (editing = false)}>Cancel</button>{/if}
            </div>
          </form>
        {:else}
          <dl>
            <dt>Organization</dt><dd class="mono">{azure.organization}</dd>
            <dt>Project</dt><dd>{azure.project}</dd>
            <dt>Token</dt><dd><Icon name="lock" size={13} /> Saved</dd>
            <dt>Agent skill</dt>
            <dd class="skill">
              {#if azure.skill_locations.length}
                <span><code>atreon-azure</code> in {#each azure.skill_locations as l, i}{i ? ', ' : ''}<code>{l}</code>{/each}</span>
              {:else}
                <span class="warn">Not installed{azure.skill_error ? `: ${azure.skill_error}` : ''}. Save again to retry.</span>
              {/if}
            </dd>
          </dl>
          <p class="hint">
            The <code>atreon-azure</code> skill teaches Claude Code, Codex and OpenCode the <code>atreon azure</code>
            commands. Ask an agent about a work item, for example <em>“read story 1234 with its tasks”</em>.
          </p>
          <div class="buttons">
            <button disabled={busy} onclick={test}>Test connection</button>
            <button disabled={busy} onclick={edit}><Icon name="pencil" size={14} />Edit</button>
            <button class="danger" disabled={busy} onclick={remove}><Icon name="trash" size={14} />Remove</button>
          </div>
        {/if}
      </div>
    </div>
    <ChromeCard kind="simulator" />
    <ChromeCard kind="browser" />
  {/if}
</div>

<style>
  .hint {
    color: var(--ink-3);
    font-size: var(--fs-sm);
    margin-bottom: 12px;
  }

  .form {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px 14px;
    max-width: 640px;
  }

  .wide {
    grid-column: 1 / -1;
  }

  .form .hint {
    margin: 0;
  }

  .buttons {
    display: flex;
    gap: 8px;
  }

  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 16px;
    margin: 0 0 14px;
  }

  dt {
    color: var(--ink-3);
  }

  dd {
    margin: 0;
    display: flex;
    align-items: center;
    gap: 5px;
  }

  dd.skill {
    flex-wrap: wrap;
  }

  .warn {
    color: var(--danger);
  }

  .badge.ok {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  /* Phone: one field per line, and each fact under its label. */
  :global(html.phone) {
    .form,
    dl {
      grid-template-columns: minmax(0, 1fr);
    }

    dl {
      gap: 2px;
    }

    dd {
      flex-wrap: wrap;
      overflow-wrap: anywhere;
    }

    dd + dt {
      margin-top: 8px;
    }

    .buttons {
      flex-wrap: wrap;
    }
  }
</style>
