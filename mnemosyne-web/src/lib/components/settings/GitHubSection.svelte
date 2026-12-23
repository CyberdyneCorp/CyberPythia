<script lang="ts">
  import type { ConnectionsViewModel } from '$lib/viewmodels/ConnectionsViewModel.svelte';

  let { vm }: { vm: ConnectionsViewModel } = $props();
  const LOW_LIMIT = 5000;
  let token = $state('');
  let appId = $state('');
  let installationId = $state('');
  let privateKey = $state('');
  let webhookSecret = $state('');
  // Deleting a connection deletes everything indexed through it, so its owner must be typed.
  let deleting = $state<string | null>(null);
  let typed = $state('');

  async function submitToken(event: SubmitEvent) {
    event.preventDefault();
    if (await vm.connect(token)) token = '';
  }
  async function submitApp(event: SubmitEvent) {
    event.preventDefault();
    if (await vm.connectApp(appId, installationId, privateKey, webhookSecret)) {
      appId = installationId = privateKey = webhookSecret = '';
    }
  }
  async function remove(id: string) {
    await vm.remove(id);
    deleting = null;
  }
</script>

{#each vm.connections as c (c.id)}
  {@const test = vm.testResults[c.id]}
  <section class="panel connection">
    <header>
      <h2>{c.owner}</h2>
      <span class="chip">{c.kind === 'github_app' ? 'GitHub App' : 'Access token'}</span>
      <span class="state {c.status === 'active' ? 'ok' : c.status === 'deleting' ? 'busy' : 'err'}">{c.status}</span>
      <span class="grow"></span>
      <button class="secondary" onclick={() => vm.test(c.id)}>Test</button>
      <button class="secondary" disabled={vm.busy} onclick={() => vm.discover(c.id)}>{vm.busy ? 'Looking…' : 'Find new repositories'}</button>
      {#if c.status !== 'deleting'}
        <button class="secondary danger" onclick={() => { deleting = c.id; typed = ''; }}>Delete</button>
      {/if}
    </header>
    <div class="body">
      <p><strong class="num">{c.repository_count}</strong> repositories <span class="subtle">· may read {c.permissions.join(', ').replaceAll('_', ' ')} · ends in {c.token_hint}</span></p>
      {#if test}
        <p class="state {test.ok ? 'ok' : 'err'}">
          {test.ok ? 'Works' : 'Does not work'}{#if test.rate_limit}, {test.rate_limit.remaining.toLocaleString()} of {test.rate_limit.limit.toLocaleString()} requests left this hour{/if}
        </p>
        {#if test.rate_limit && test.rate_limit.limit <= LOW_LIMIT}
          <p class="small muted">This is GitHub's low limit. With many repositories, some syncs will fail; a GitHub App gets more.</p>
        {/if}
      {/if}
      {#if vm.discovered}
        <p>Found {vm.discovered.length} repositories. Choose what to index in the <a href="/">repository list</a>.</p>
      {/if}
      {#if deleting === c.id}
        <div class="confirm">
          <p class="error">This deletes {c.repository_count} repositories and everything indexed from them. It cannot be undone.</p>
          <label for="confirm-owner">Type <strong>{c.owner}</strong> to confirm</label>
          <div class="row">
            <input id="confirm-owner" bind:value={typed} autocomplete="off" />
            <button class="secondary danger" disabled={typed !== c.owner} onclick={() => remove(c.id)}>Delete everything</button>
            <button class="secondary" onclick={() => (deleting = null)}>Cancel</button>
          </div>
        </div>
      {/if}
    </div>
  </section>
{/each}

<details class="panel" open={vm.loaded && !vm.connections.length}>
  <summary>Add a connection</summary>
  <div class="body columns">
    <form onsubmit={submitApp}>
      <h2>GitHub App <span class="chip">recommended</span></h2>
      <p class="muted small">
        Higher limits, and changes arrive within seconds. The easiest way is “Create App” under
        <a href="/connections?section=organizations">Organizations</a>. To use an App that you already have, fill this in.
      </p>
      <label>App ID<input bind:value={appId} required /></label>
      <label>Installation ID<input bind:value={installationId} required /></label>
      <label>Private key<textarea class="mono" bind:value={privateKey} rows="4" placeholder="-----BEGIN PRIVATE KEY-----" required></textarea></label>
      <label>Webhook secret<input type="password" bind:value={webhookSecret} autocomplete="off" required /></label>
      <button disabled={vm.busy || !appId || privateKey.length < 40}>Connect App</button>
    </form>
    <form onsubmit={submitToken}>
      <h2>Access token</h2>
      <p class="muted small">
        A fine-grained token that may read contents, issues, pull requests and metadata. Quick to set
        up, but limited to about 5,000 requests per hour, and changes only arrive with the daily sync.
      </p>
      <label>Token<input type="password" bind:value={token} placeholder="github_pat_…" minlength="8" autocomplete="off" required /></label>
      <button disabled={vm.busy || token.length < 8}>Connect</button>
    </form>
  </div>
</details>

<style>
  p {
    margin: 0 0 0.6rem;
  }
  .body > :last-child {
    margin-bottom: 0;
  }
  .confirm {
    border-top: 1px solid var(--line);
    padding-top: 0.9rem;
    margin-top: 0.9rem;
  }
  summary {
    padding: 0.8rem 1rem;
    font-weight: 600;
    cursor: pointer;
  }
  details[open] summary {
    border-bottom: 1px solid var(--line);
  }
  details .body {
    gap: 2rem;
  }
  form {
    display: grid;
    gap: 0.8rem;
    justify-items: start;
  }
  form p {
    margin: 0;
  }
  label {
    font-size: 0.8rem;
    color: var(--tx2);
  }
  form label {
    display: grid;
    gap: 0.3rem;
    width: 100%;
  }
</style>
