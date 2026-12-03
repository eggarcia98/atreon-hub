<script lang="ts">
  // Adds a global skill: the hub writes SKILL.md (front matter plus the
  // instructions) to the folders of the agents the operator chooses. An
  // existing skill is never replaced. With `editName`, edits that skill
  // instead: every copy gets the new text, and the agents with access are
  // exactly the ones checked (unchecking one removes the copy written for it).
  import { onMount } from 'svelte';
  import { AGENT_LABELS, AGENTS, api, errorMessage, type SkillDetail, type Tool } from './api';
  import AgentIcon from './AgentIcon.svelte';

  let {
    tools,
    editName,
    onadded,
    oncancel,
  }: { tools: Tool[]; editName?: string; onadded: () => void; oncancel: () => void } = $props();

  let detail = $state<SkillDetail | null>(null);
  // Agents that already see the skill being edited.
  const hasAccess = $derived(new Set(detail?.copies.flatMap((c) => c.tools) ?? []));
  const otherFiles = $derived(!!detail?.copies.some((c) => c.has_other_files));
  // A copy belongs to the first agent of its folder (OpenCode also reads
  // Claude Code's and Codex's). Copies outside the home are never changed,
  // so their agent keeps access.
  const lockedBy = $derived(
    new Set(detail?.copies.filter((c) => c.read_only).map((c) => c.tools[0]) ?? []),
  );

  let name = $state('');
  let description = $state('');
  let error = $state('');
  let busy = $state(false);

  // Lowercase letters, digits and single hyphens, as the standard asks.
  function toName(raw: string): string {
    return raw
      .toLowerCase()
      .normalize('NFD')
      .replace(/[̀-ͯ]/g, '')
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+/, '')
      .slice(0, 64);
  }
  const finalName = $derived(name.replace(/-+$/, ''));
  const validName = $derived(/^[a-z0-9]+(-[a-z0-9]+)*$/.test(finalName));

  const title = $derived(
    finalName
      ? finalName
          .split('-')
          .map((w) => w.charAt(0).toUpperCase() + w.slice(1))
          .join(' ')
      : 'Skill title',
  );
  const template = (heading: string) => `# ${heading}

## When to use
- Describe the situations where this skill applies.
- Say when it should not be used.

## Instructions
1. First step.
2. Second step.

## Examples
- Request: "…"
  Result: …
`;
  // The instructions follow the name until the operator edits them.
  let body = $state(template('Skill title'));
  let bodyEdited = $state(false);
  $effect(() => {
    if (!bodyEdited) body = template(title);
  });

  onMount(async () => {
    if (!editName) return;
    try {
      const d = await api.skill(editName);
      detail = d;
      name = d.name;
      description = d.description;
      bodyEdited = true;
      body = d.body;
      for (const a of AGENTS) chosen[a] = d.copies.some((c) => c.tools.includes(a));
    } catch (e) {
      error = errorMessage(e);
    }
  });

  // Every installed agent is chosen by default.
  // svelte-ignore state_referenced_locally
  let chosen = $state<Record<string, boolean>>(
    Object.fromEntries(AGENTS.map((a) => [a, !!tools.find((t) => t.name === a)?.available])),
  );
  // OpenCode reads Claude Code's and Codex's folders, so it always sees a
  // skill written for either of them.
  const openCodeImplied = $derived(chosen['claude-code'] || chosen['codex']);
  const selected = $derived(
    AGENTS.filter((a) => chosen[a] || (a === 'opencode' && openCodeImplied)),
  );
  const destinations = $derived.by(() => {
    const out: string[] = [];
    if (chosen['claude-code']) out.push('~/.claude/skills');
    if (chosen['codex']) out.push('~/.agents/skills');
    if (out.length === 0 && chosen['opencode']) out.push('~/.config/opencode/skills');
    return out;
  });

  const installed = (a: string) => !!tools.find((t) => t.name === a)?.available;

  // Copies that saving removes: those of agents now left out.
  const removing = $derived(
    detail?.copies.filter((c) => !c.read_only && !(selected as readonly string[]).includes(c.tools[0])) ?? [],
  );

  async function add() {
    busy = true;
    error = '';
    try {
      if (detail) {
        await api.updateSkill(detail.name, {
          description: description.trim(),
          body,
          tools: [...selected],
          version: detail.version,
        });
      } else {
        await api.createSkill({
          name: finalName,
          description: description.trim(),
          body,
          tools: [...selected],
        });
      }
      onadded();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && !busy && oncancel()} />

<div class="backdrop" role="presentation" onclick={oncancel}></div>
<div class="modal card" role="dialog" aria-modal="true" aria-labelledby="skill-title">
  <h2 id="skill-title">{editName ? `Edit ${editName}` : 'Add skill'}</h2>
  {#if error}<p class="error">{error}</p>{/if}
  {#if editName && !detail && !error}<p class="muted">Loading…</p>{/if}
  {#if detail?.copies_differ}
    <p class="warn-text">
      The copies of this skill are not the same. Saving writes the text below (from
      <span class="mono">{detail.copies.find((c) => !c.read_only)?.location}</span>) to all of them.
    </p>
  {/if}

  {#if !editName || detail}
  <div class="form">
    {#if !editName}
    <label>
      Name
      <input
        class="mono"
        value={name}
        oninput={(e) => {
          name = toName(e.currentTarget.value);
          e.currentTarget.value = name;
        }}
        placeholder="release-notes"
        maxlength="64"
        autocomplete="off"
      />
    </label>
    {/if}
    <label>
      Description
      <textarea
        bind:value={description}
        rows="2"
        maxlength="1024"
        placeholder="What it does and when to use it. Agents read this to decide when to apply the skill."
        onkeydown={(e) => e.key === 'Enter' && e.preventDefault()}
      ></textarea>
    </label>
    <label>
      <span class="label-row">
        Instructions
        {#if bodyEdited && !editName}
          <button
            type="button"
            class="link"
            onclick={() => {
              bodyEdited = false;
              body = template(title);
            }}>Reset template</button
          >
        {/if}
      </span>
      <textarea
        class="mono"
        bind:value={body}
        rows="14"
        oninput={() => (bodyEdited = true)}
      ></textarea>
    </label>

    <fieldset>
      <legend>Agents with access</legend>
      {#each AGENTS as a (a)}
        {@const implied = a === 'opencode' && openCodeImplied}
        {@const locked = lockedBy.has(a)}
        {@const had = hasAccess.has(a)}
        <label class="check">
          <input
            type="checkbox"
            checked={chosen[a] || implied || locked}
            disabled={implied || locked || (!!detail && otherFiles && !had)}
            onchange={(e) => (chosen[a] = e.currentTarget.checked)}
          />
          <AgentIcon tool={a} dim={!installed(a)} />
          <span>
            {AGENT_LABELS[a]}
            {#if !installed(a)}<span class="muted">(not installed)</span>{/if}
            {#if locked}
              <span class="muted">— reads a copy the hub does not change</span>
            {:else if detail && had && !selected.includes(a)}
              <span class="warn-text">— loses access on save</span>
            {:else if implied}
              <span class="muted">— also reads Claude Code's and Codex's skills</span>
            {/if}
          </span>
        </label>
      {/each}
    </fieldset>

    {#if detail}
      <p class="muted small">
        The new text is saved in every copy that stays. Other front matter fields are kept.
        {#if otherFiles}
          This skill has other files, so it can be given to more agents only by copying its folder by
          hand.
        {/if}
        {#if detail.copies.some((c) => c.read_only)}
          Copies outside the service user's home are not changed.
        {/if}
      </p>
      {#if removing.length > 0}
        <p class="warn-text small">
          Saving deletes
          {#each removing as c, i (c.location)}{i > 0 ? ', ' : ''}<span class="mono"
              >{c.location}</span
            >{/each}{otherFiles ? ' with every file in it' : ''}.
        </p>
      {/if}
    {:else if destinations.length > 0 && validName}
      <p class="muted small">
        Saved as
        {#each destinations as d, i (d)}{i > 0 ? ' and ' : ''}<span class="mono"
            >{d}/{finalName}/SKILL.md</span
          >{/each}
      </p>
    {/if}
  </div>
  {/if}

  <div class="row">
    <button
      class="primary"
      disabled={busy ||
        (editName ? !detail : !validName) ||
        !description.trim() ||
        selected.length === 0}
      onclick={add}
    >
      {#if editName}{busy ? 'Saving…' : 'Save'}{:else}{busy ? 'Adding…' : 'Add skill'}{/if}
    </button>
    <button disabled={busy} onclick={oncancel}>Cancel</button>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 45%);
    z-index: 10;
  }

  .modal {
    position: fixed;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(640px, calc(100vw - 32px));
    max-height: calc(100vh - 64px);
    overflow: auto;
    z-index: 11;
    margin: 0;
  }

  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-bottom: 16px;
  }

  textarea.mono {
    font-size: 12.5px;
    line-height: 1.5;
  }

  fieldset {
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 8px 12px;
  }

  legend {
    color: var(--muted);
    font-size: 12.5px;
  }

  label.check {
    flex-direction: row;
    align-items: center;
    gap: 8px;
    color: var(--text);
    font-size: 14px;
    padding: 3px 0;
  }

  .label-row {
    display: flex;
    gap: 8px;
  }

  button.link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: 12.5px;
  }

  .small {
    font-size: 12.5px;
    margin: 0;
  }

  .warn-text {
    color: var(--warn);
  }
</style>
