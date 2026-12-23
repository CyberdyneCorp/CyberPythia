<script lang="ts">
  import { getContext, onDestroy, untrack } from 'svelte';
  import { page } from '$app/state';
  import type { AppContext } from '$lib/appContext';
  import AskTab from '$lib/components/repository/AskTab.svelte';
  import CodeTab from '$lib/components/repository/CodeTab.svelte';
  import DocsTab from '$lib/components/repository/DocsTab.svelte';
  import FilesTab from '$lib/components/repository/FilesTab.svelte';
  import MemoryTab from '$lib/components/repository/MemoryTab.svelte';
  import OpenSpecTab from '$lib/components/repository/OpenSpecTab.svelte';
  import OverviewTab from '$lib/components/repository/OverviewTab.svelte';
  import WorkItemsTab from '$lib/components/repository/WorkItemsTab.svelte';
  import SyncState from '$lib/components/SyncState.svelte';
  import { githubUrl, modeLabel, repoUrl } from '$lib/format';
  import type { AuthViewModel } from '$lib/viewmodels/AuthViewModel.svelte';
  import { AskViewModel } from '$lib/viewmodels/AskViewModel.svelte';
  import { CodeSearchViewModel } from '$lib/viewmodels/CodeSearchViewModel.svelte';
  import { RepositoryDetailViewModel, TABS, tabFrom } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  const ctx = getContext<AppContext>('app');
  const auth = getContext<AuthViewModel>('authVm');
  const repoId = $derived(page.params.id!);
  // Quick search goes from one repository to another without leaving this page.
  const vm = $derived(new RepositoryDetailViewModel(ctx.repositoriesApi, repoId));
  const askVm = $derived(new AskViewModel(ctx.contextApi, repoId));
  const codeVm = $derived(new CodeSearchViewModel(ctx.codeApi, repoId));

  $effect(() => {
    const shown = vm;
    untrack(() => void shown.loadHeader());
    return () => shown.close();
  });
  $effect(() => {
    const [shown, tab] = [vm, tabFrom(page.url.searchParams.get('tab'))];
    untrack(() => void shown.open(tab));
  });
  onDestroy(() => vm.close());

  const repo = $derived(vm.summary?.repository);
  const name = $derived(repo?.full_name ?? '');
  const failure = $derived(vm.job?.steps.find((s) => s.error)?.error ?? '');
</script>

<svelte:head><title>{name || 'Repository'} · Mnemosyne</title></svelte:head>

<div class="head">
  <div class="title">
    <a class="small" href="/">Repositories</a>
    <h1>{name || '…'}</h1>
    {#if repo}
      {#if repo.description}<p class="muted">{repo.description}</p>{/if}
      <p class="meta small">
        {#if repo.primary_language}<span>{repo.primary_language}</span>{/if}
        <span>Indexed: {modeLabel(repo.indexing_mode)}</span>
        <SyncState state={vm.job?.status ?? null} syncedAt={repo.last_synced_at} {failure} />
      </p>
    {/if}
  </div>
  {#if repo}
    <div class="row">
      <a class="button" href={githubUrl(name)} target="_blank" rel="noreferrer">Open on GitHub</a>
      {#if auth.isAdmin}
        <button class="secondary" disabled={vm.syncing} onclick={() => vm.sync()}>{vm.syncing ? 'Syncing…' : 'Sync now'}</button>
      {/if}
    </div>
  {/if}
</div>

<nav class="tabs" aria-label="Repository">
  {#each TABS as tab (tab.id)}
    <a href={repoUrl(repoId, tab.id)} data-sveltekit-noscroll aria-current={vm.tab === tab.id ? 'page' : undefined}>{tab.label}</a>
  {/each}
</nav>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}

{#key vm}
  {#if vm.tab === 'overview'}<OverviewTab {vm} api={ctx.intelligenceApi} />
  {:else if vm.tab === 'agent-context'}<AskTab vm={askVm} {repoId} fullName={name} />
  {:else if vm.tab === 'code-context'}<CodeTab vm={codeVm} fullName={name} />
  {:else if vm.tab === 'documentation'}<DocsTab {vm} fullName={name} />
  {:else if vm.tab === 'openspec'}<OpenSpecTab {vm} />
  {:else if vm.tab === 'issues'}<WorkItemsTab kind="issues" list={vm.issues} fullName={name} />
  {:else if vm.tab === 'pull-requests'}<WorkItemsTab kind="pulls" list={vm.pullRequests} fullName={name} />
  {:else if vm.tab === 'files'}<FilesTab {vm} fullName={name} />
  {:else}<MemoryTab {vm} />{/if}
{/key}

<style>
  .head {
    display: flex;
    align-items: flex-start;
    gap: 1rem;
    flex-wrap: wrap;
    margin-bottom: 1rem;
  }
  .title {
    flex: 1;
    min-width: min(100%, 320px);
  }
  h1 {
    margin-top: 0.25rem;
    overflow-wrap: anywhere;
  }
  p {
    margin: 0.35rem 0 0;
  }
  .meta {
    display: flex;
    gap: 0.4rem 1.2rem;
    flex-wrap: wrap;
    color: var(--tx2);
  }
  .button {
    border: 1px solid var(--line);
    border-radius: 7px;
    padding: 0.4rem 0.85rem;
    font-size: 0.85rem;
    font-weight: 500;
    color: var(--tx2);
    background: var(--panel);
  }
  .button:hover {
    border-color: var(--line2);
    color: var(--tx);
  }
</style>
