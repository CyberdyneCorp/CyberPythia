<script lang="ts">
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import { timeAgo } from '$lib/format';
  import type { ApiKey } from '$lib/models';
  import type { ConnectionsViewModel } from '$lib/viewmodels/ConnectionsViewModel.svelte';

  let { vm }: { vm: ConnectionsViewModel } = $props();
  let label = $state('');
  let days = $state('90'); // '' = never expires
  let copied = $state(false);
  let chosen = $state<ApiKey | null>(null);
  let confirmRevoke: ConfirmDialog;

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (await vm.createApiKey(label, days === '' ? null : Number(days))) label = '';
  }
  async function copy(value: string) {
    await navigator.clipboard.writeText(value);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
  function stateOf(k: ApiKey): string {
    if (k.revoked) return 'revoked';
    return k.expires_at && new Date(k.expires_at) < new Date() ? 'expired' : 'active';
  }
</script>

<p class="muted intro">With a key, agents and scripts can read and search through the MCP server and the REST API. A key can't change settings.</p>
<form class="toolbar" onsubmit={create}>
  <input class="search" aria-label="Name of the key" placeholder="Name, for example claude-desktop" bind:value={label} maxlength="200" required />
  <select bind:value={days} aria-label="Expires">
    <option value="7">Expires in 7 days</option>
    <option value="30">Expires in 30 days</option>
    <option value="90">Expires in 90 days</option>
    <option value="365">Expires in 1 year</option>
    <option value="">Never expires</option>
  </select>
  <button disabled={vm.keyBusy || !label.trim()}>Create key</button>
</form>

{#if vm.newKey}
  {@const key = vm.newKey.key}
  <section class="panel new" role="status">
    <h2>Copy this key now. It is not shown again.</h2>
    <div class="row">
      <code>{key}</code>
      <button onclick={() => copy(key)}>{copied ? 'Copied' : 'Copy'}</button>
      <button class="secondary" onclick={() => vm.dismissNewKey()}>Done</button>
    </div>
  </section>
{/if}

<div class="panel">
  <div class="scroll-x">
    <table>
      <thead><tr><th>Name</th><th>Starts with</th><th>State</th><th>Expires</th><th class="wide-only">Created</th><th></th></tr></thead>
      <tbody>
        {#each vm.apiKeys as k (k.id)}
          {@const state = stateOf(k)}
          <tr>
            <td><strong>{k.label}</strong></td>
            <td class="mono small">{k.prefix}…</td>
            <td><span class="state {state === 'active' ? 'ok' : 'err'}">{state}</span></td>
            <td class="muted">{k.expires_at ? timeAgo(k.expires_at) : 'never'}</td>
            <td class="muted wide-only">{timeAgo(k.created_at)}</td>
            <td class="act">
              {#if k.revoked}<button class="secondary danger" onclick={() => vm.deleteApiKey(k.id)}>Remove</button>
              {:else}<button class="secondary danger" onclick={() => { chosen = k; confirmRevoke.open(); }}>Revoke</button>{/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if !vm.apiKeys.length}<p class="empty">No keys yet.</p>{/if}
</div>

<ConfirmDialog bind:this={confirmRevoke} title={`Revoke “${chosen?.label}”?`} action="Revoke" onConfirm={() => chosen && vm.revokeApiKey(chosen.id)}>
  Whatever uses this key stops working at once. This cannot be undone.
</ConfirmDialog>

<style>
  .intro {
    margin: 0 0 0.9rem;
  }
  .new {
    border-color: var(--ac);
    padding: 1rem;
  }
  .new .row {
    margin-top: 0.7rem;
  }
  code {
    overflow-wrap: anywhere;
    background: var(--bg2);
    border-radius: 6px;
    padding: 0.45rem 0.7rem;
  }
  .act {
    text-align: right;
  }
  .act button {
    padding: 0.3rem 0.65rem;
    font-size: 0.8rem;
  }
</style>
