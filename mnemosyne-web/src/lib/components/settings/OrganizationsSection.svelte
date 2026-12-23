<script lang="ts">
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import { MODES } from '$lib/format';
  import type { IndexingMode } from '$lib/models';
  import type { ConnectionsViewModel } from '$lib/viewmodels/ConnectionsViewModel.svelte';

  let { vm }: { vm: ConnectionsViewModel } = $props();
  let mode = $state<IndexingMode>('project_intelligence');
  let turningOff = $state('');
  let confirm: ConfirmDialog;

  /** GitHub takes the description of the new App as a form. */
  async function createApp(org: string) {
    const boot = await vm.fetchAppManifest(org);
    if (!boot) return;
    const form = document.createElement('form');
    form.method = 'POST';
    form.action = boot.post_url;
    const input = document.createElement('input');
    input.type = 'hidden';
    input.name = 'manifest';
    input.value = JSON.stringify(boot.manifest);
    form.appendChild(input);
    document.body.appendChild(form);
    form.submit();
  }
</script>

{#if vm.orgMessage}<p class="state ok" role="status">{vm.orgMessage}</p>{/if}
<div class="toolbar">
  <label class="muted small" for="org-mode">“Index all” indexes</label>
  <select id="org-mode" bind:value={mode}>
    {#each MODES as m (m.value)}<option value={m.value}>{m.label}: {m.detail}</option>{/each}
  </select>
</div>
<div class="panel">
  <div class="scroll-x">
    <table>
      <thead><tr><th>Organization</th><th>Indexed</th><th>Daily sync</th><th></th></tr></thead>
      <tbody>
        {#each vm.organizations as org (org.login)}
          {@const busy = vm.orgBusy === org.login}
          <tr>
            <td><strong>{org.login}</strong></td>
            <td class="num">{org.enabled_repos} of {org.total_repos}</td>
            <td>
              <label class="switch"><input type="checkbox" checked={org.sync_enabled} onchange={(e) => vm.toggleOrganization(org.login, e.currentTarget.checked)} /> {org.sync_enabled ? 'on' : 'off'}</label>
            </td>
            <td>
              <div class="actions">
                <button class="secondary" disabled={busy || !org.enabled_repos} onclick={() => vm.syncOrganization(org.login)}>Sync now</button>
                <button class="secondary" disabled={busy} onclick={() => vm.indexOrganization(org.login, true, mode)}>Index all</button>
                <button class="secondary danger" disabled={busy || !org.enabled_repos} onclick={() => { turningOff = org.login; confirm.open(); }}>Stop indexing all</button>
                <button class="secondary" onclick={() => createApp(org.login)}>Create App</button>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {#if !vm.organizations.length}<p class="empty">No organizations yet. Connect GitHub first.</p>{/if}
</div>

<ConfirmDialog bind:this={confirm} title={`Stop indexing all of ${turningOff}?`} action="Stop indexing" onConfirm={() => vm.indexOrganization(turningOff, false)}>
  Its repositories disappear from search, answers and all scores, and are no longer synced. You can
  index them again at any time.
</ConfirmDialog>

<style>
  .actions {
    display: flex;
    gap: 0.4rem;
    justify-content: flex-end;
  }
  .actions button {
    padding: 0.3rem 0.65rem;
    font-size: 0.8rem;
  }
  .switch {
    display: inline-flex;
    gap: 0.4rem;
    align-items: center;
    cursor: pointer;
  }
  .switch input {
    accent-color: var(--ac);
  }
</style>
