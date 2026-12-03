<script lang="ts">
  // Adds a global skill: the hub writes SKILL.md (front matter plus the
  // instructions) to the folders of the agents the operator chooses. An
  // existing skill is never replaced.
  import { AGENT_LABELS, AGENTS, api, errorMessage, type Tool } from './api';
  import AgentIcon from './AgentIcon.svelte';

  let {
    tools,
    onadded,
    oncancel,
  }: { tools: Tool[]; onadded: () => void; oncancel: () => void } = $props();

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

  async function add() {
    busy = true;
    error = '';
    try {
      await api.createSkill({
        name: finalName,
        description: description.trim(),
        body,
        tools: [...selected],
      });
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
  <h2 id="skill-title">Add skill</h2>
  {#if error}<p class="error">{error}</p>{/if}

  <div class="form">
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
        {#if bodyEdited}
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
        <label class="check">
          <input
            type="checkbox"
            checked={chosen[a] || implied}
            disabled={implied}
            onchange={(e) => (chosen[a] = e.currentTarget.checked)}
          />
          <AgentIcon tool={a} dim={!installed(a)} />
          <span>
            {AGENT_LABELS[a]}
            {#if !installed(a)}<span class="muted">(not installed)</span>{/if}
            {#if implied}
              <span class="muted">— also reads Claude Code's and Codex's skills</span>
            {/if}
          </span>
        </label>
      {/each}
    </fieldset>

    {#if destinations.length > 0 && validName}
      <p class="muted small">
        Saved as
        {#each destinations as d, i (d)}{i > 0 ? ' and ' : ''}<span class="mono"
            >{d}/{finalName}/SKILL.md</span
          >{/each}
      </p>
    {/if}
  </div>

  <div class="row">
    <button
      class="primary"
      disabled={busy || !validName || !description.trim() || selected.length === 0}
      onclick={add}
    >
      {busy ? 'Adding…' : 'Add skill'}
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
</style>
