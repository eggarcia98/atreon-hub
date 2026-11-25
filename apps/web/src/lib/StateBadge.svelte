<script lang="ts">
  let { state }: { state: string } = $props();

  const tone = $derived(
    ['ready', 'running', 'succeeded', 'created'].includes(state)
      ? 'ok'
      : ['provisioning', 'starting', 'closed', 'pending', 'removing'].includes(state)
        ? 'warn'
        : ['provision_failed', 'failed', 'interrupted', 'clone_failed'].includes(state)
          ? 'bad'
          : '',
  );
</script>

<span class="badge {tone}">{state.replace('_', ' ')}</span>
