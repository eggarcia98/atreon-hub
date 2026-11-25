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
  <form class="card" onsubmit={submit}>
    <h1>Connect to an instance</h1>
    <p class="muted">
      Paste the API token printed by <code>ai-manager instance token</code> on the Ubuntu host.
      It is stored only in this browser, for this address.
    </p>
    <label>
      API token
      <input type="password" bind:value={token} autocomplete="off" required />
    </label>
    {#if error}<p class="error">{error}</p>{/if}
    <button class="primary" disabled={busy || !token.trim()}>Connect</button>
  </form>
</div>

<style>
  .wrap {
    max-width: 460px;
    margin: 15vh auto 0;
    padding: 0 16px;
  }

  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
</style>
