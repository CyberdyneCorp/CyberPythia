<script lang="ts">
  import { fullTime, repoUrl, timeAgo } from '$lib/format';
  import type { ConnectionsViewModel } from '$lib/viewmodels/ConnectionsViewModel.svelte';

  let { vm }: { vm: ConnectionsViewModel } = $props();
  const LEVELS: Record<string, string> = { succeeded: 'ok', failed: 'err', degraded: 'warn', running: 'busy', pending: 'busy' };
  let onlyProblems = $state(false);
  const jobs = $derived(vm.syncJobs.filter((j) => !onlyProblems || j.errors.length || j.status === 'failed'));
</script>

<section class="panel">
  <header>
    <h2>Syncs</h2><span class="grow"></span>
    <label class="small muted"><input type="checkbox" bind:checked={onlyProblems} /> Only with problems</label>
    <button class="secondary" onclick={() => vm.loadSyncActivity()}>Refresh</button>
  </header>
  <div class="scroll-y">
    <table>
      <thead><tr><th>Repository</th><th>Result</th><th>Started</th><th>Problem</th></tr></thead>
      <tbody>
        {#each jobs as j (j.id)}
          <tr>
            <td><a href={repoUrl(j.repository_id)}>{j.repository_full_name ?? '—'}</a></td>
            <td><span class="state {LEVELS[j.status] ?? ''}">{j.status}</span></td>
            <td class="muted" title={fullTime(j.started_at)}>{j.started_at ? timeAgo(j.started_at) : 'waiting'}</td>
            <td class="small muted problem">{j.errors[0] ?? ''}</td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if !jobs.length}<p class="empty">{onlyProblems ? 'No problems.' : 'No syncs yet.'}</p>{/if}
  </div>
</section>

<div class="columns">
  <section class="panel">
    <header><h2>Daily runs</h2><span class="subtle small">every day at 03:00 UTC</span></header>
    <div class="scroll-y">
      <table>
        <thead><tr><th>When</th><th>Queued</th><th>Skipped</th><th>Not queued</th></tr></thead>
        <tbody>
          {#each vm.syncRuns as r (r.id)}
            <tr>
              <td class="muted" title={fullTime(r.finished_at)}>{timeAgo(r.finished_at)}</td>
              <td class="num">{r.enqueued}</td><td class="num">{r.skipped}</td>
              <td class="num">{#if r.failed}<span class="state err">{r.failed}</span>{:else}0{/if}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !vm.syncRuns.length}<p class="empty">No daily run yet.</p>{/if}
    </div>
  </section>
  <section class="panel">
    <header><h2>Messages from GitHub</h2></header>
    <div class="scroll-y">
      <table>
        <thead><tr><th>Event</th><th>Repository</th><th>Result</th><th>When</th></tr></thead>
        <tbody>
          {#each vm.deliveries as d, i (i)}
            <tr>
              <td>{d.event.replaceAll('_', ' ')}{d.action ? ` ${d.action}` : ''}</td>
              <td class="muted">{d.repository_full_name ?? '—'}</td>
              <td><span class="state {d.outcome === 'processed' ? 'ok' : ''}">{d.outcome}</span></td>
              <td class="muted" title={fullTime(d.received_at)}>{timeAgo(d.received_at)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if !vm.deliveries.length}<p class="empty">None yet. They need a GitHub App.</p>{/if}
    </div>
  </section>
</div>

<style>
  td a {
    color: var(--tx);
  }
  .problem {
    max-width: 36ch;
    overflow-wrap: anywhere;
  }
  .panel > .scroll-y {
    overflow-x: auto;
  }
  label {
    display: inline-flex;
    gap: 0.4rem;
    align-items: center;
  }
</style>
