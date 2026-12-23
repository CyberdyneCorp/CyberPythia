<script lang="ts">
  import { getContext, untrack } from 'svelte';
  import { page } from '$app/state';
  import type { AppContext } from '$lib/appContext';
  import ActivitySection from '$lib/components/settings/ActivitySection.svelte';
  import ApiKeysSection from '$lib/components/settings/ApiKeysSection.svelte';
  import GitHubSection from '$lib/components/settings/GitHubSection.svelte';
  import OrganizationsSection from '$lib/components/settings/OrganizationsSection.svelte';
  import type { AuthViewModel } from '$lib/viewmodels/AuthViewModel.svelte';
  import { ConnectionsViewModel } from '$lib/viewmodels/ConnectionsViewModel.svelte';

  const ctx = getContext<AppContext>('app');
  const auth = getContext<AuthViewModel>('authVm');
  const vm = new ConnectionsViewModel(ctx.githubApi, ctx.repositoriesApi, ctx.apiKeysApi);
  const SECTIONS = [
    { id: 'github', label: 'GitHub' },
    { id: 'organizations', label: 'Organizations' },
    { id: 'api-keys', label: 'API keys' },
    { id: 'activity', label: 'Activity' }
  ];

  const section = $derived(page.url.searchParams.get('section') ?? 'github');
  // GitHub sends people back here after they created an App.
  const appConnected = $derived(page.url.searchParams.get('app_connected') === '1');
  const appError = $derived(page.url.searchParams.get('app_error'));

  $effect(() => {
    if (!auth.isAdmin) return;
    untrack(() => {
      vm.load().catch(() => (vm.error = 'could not load the connections'));
      void vm.loadDeliveries();
      void vm.loadSyncActivity();
      void vm.loadOrganizations();
      void vm.loadApiKeys();
    });
  });
</script>

<svelte:head><title>Settings · Mnemosyne</title></svelte:head>

<div class="page-head"><h1>Settings</h1></div>

{#if !auth.isAdmin}
  <div class="panel empty">Only administrators can change the settings.</div>
{:else}
  <nav class="tabs" aria-label="Settings">
    {#each SECTIONS as s (s.id)}
      <a href={s.id === 'github' ? '/connections' : `/connections?section=${s.id}`} aria-current={section === s.id ? 'page' : undefined}>{s.label}</a>
    {/each}
  </nav>
  {#if appConnected}<p class="state ok" role="status">GitHub App connected. Find its repositories below.</p>{/if}
  {#if appError}<p class="state err" role="alert">The GitHub App could not be set up: {appError}</p>{/if}
  {#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}

  {#if section === 'organizations'}<OrganizationsSection {vm} />
  {:else if section === 'api-keys'}<ApiKeysSection {vm} />
  {:else if section === 'activity'}<ActivitySection {vm} />
  {:else}<GitHubSection {vm} />{/if}
{/if}
