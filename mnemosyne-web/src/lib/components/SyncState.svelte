<script lang="ts">
  import { fullTime, timeAgo } from '$lib/format';

  let {
    state,
    syncedAt,
    failure = ''
  }: { state: string | null; syncedAt: string | null; failure?: string } = $props();
</script>

{#if state === 'pending'}
  <span class="state busy">waiting to sync</span>
{:else if state === 'running'}
  <span class="state busy">syncing</span>
{:else if state === 'failed'}
  <span class="state err" title={failure}>failed, synced {timeAgo(syncedAt)}</span>
{:else if state === 'degraded'}
  <span class="state warn" title={failure}>partly synced {timeAgo(syncedAt)}</span>
{:else if syncedAt}
  <span class="state ok" title={fullTime(syncedAt)}>synced {timeAgo(syncedAt)}</span>
{:else}
  <span class="state">never synced</span>
{/if}
