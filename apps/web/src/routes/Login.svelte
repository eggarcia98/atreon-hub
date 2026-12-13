<script lang="ts">
  import { ApiError, api, clearToken, errorMessage, setToken, type Instance } from '../lib/api';

  let {
    onconnected,
    initialError = '',
  }: { onconnected: (instance: Instance) => void; initialError?: string } = $props();

  let token = $state('');
  let busy = $state(false);
  let error = $state('');

  $effect(() => {
    if (initialError) error = initialError;
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = '';
    setToken(token.trim());
    try {
      onconnected(await api.instance());
    } catch (e) {
      clearToken();
      error =
        e instanceof ApiError && e.status === 401
          ? 'The token was not accepted by this instance.'
          : errorMessage(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="wrap">
  <form class="window" onsubmit={submit}>
    <div class="brand">
      <span class="mark" aria-hidden="true"></span>
      <strong>Atreon</strong>
    </div>
    <h1>Connect to an instance</h1>
    <p class="lead">
      Paste the API token that <code>atreon instance token</code> prints on the server. It stays in
      this browser, for this address only.
    </p>
    <label>
      API token
      <!-- svelte-ignore a11y_autofocus -->
      <input type="password" bind:value={token} autocomplete="off" required autofocus />
    </label>
    {#if error}<p class="notice bad">{error}</p>{/if}
    <button class="primary" disabled={busy || !token.trim()}>{busy ? 'Connecting…' : 'Connect'}</button>
  </form>
</div>

<style>
  .wrap {
    height: 100vh;
    height: 100dvh;
    overflow: auto;
    display: grid;
    place-items: center;
    padding: max(16px, env(safe-area-inset-top)) max(16px, env(safe-area-inset-right))
      max(16px, env(safe-area-inset-bottom)) max(16px, env(safe-area-inset-left));
    background: var(--chrome);
  }

  .window {
    width: min(420px, 100%);
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 28px;
    background: var(--surface);
    border: 1px solid var(--line);
    border-radius: 14px;
    box-shadow: var(--shadow-pop);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: var(--fs-md);
  }

  .mark {
    width: 22px;
    height: 22px;
    border-radius: 6px;
    background: var(--accent);
    position: relative;
  }

  .mark::after {
    content: '';
    position: absolute;
    inset: 6px 6px 0;
    border-radius: 3px 3px 0 0;
    background: var(--surface);
  }

  h1 {
    font-size: var(--fs-lg);
    margin-top: 8px;
  }

  .lead {
    color: var(--ink-2);
    margin-top: -8px;
  }

  .notice {
    margin: 0;
  }

  button {
    height: 34px;
  }

  /* Phone: the form sits in the upper third, clear of the keyboard. */
  :global(html.phone) {
    .wrap {
      place-items: start center;
      padding-top: max(10vh, env(safe-area-inset-top));
    }

    .window {
      padding: 22px 18px;
    }
  }
</style>
