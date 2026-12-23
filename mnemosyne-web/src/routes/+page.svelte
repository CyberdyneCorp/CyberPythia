<script lang="ts">
  import { getContext, untrack } from 'svelte';
  import type { AppContext } from '$lib/appContext';
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import SyncState from '$lib/components/SyncState.svelte';
  import { gradeClass, MODES, repoUrl } from '$lib/format';
  import type { IndexingMode, Repository } from '$lib/models';
  import type { AuthViewModel } from '$lib/viewmodels/AuthViewModel.svelte';
  import { RepositoryListViewModel, type View } from '$lib/viewmodels/RepositoryListViewModel.svelte';

  const ctx = getContext<AppContext>('app');
  const auth = getContext<AuthViewModel>('authVm');
  const vm = new RepositoryListViewModel(ctx.repositoriesApi);
  const VIEWS: { id: View; label: string }[] = [
    { id: 'indexed', label: 'Indexed' },
    { id: 'failed', label: 'Sync failed' },
    { id: 'off', label: 'Not indexed' },
    { id: 'all', label: 'All' }
  ];
  const JOB_REFRESH_MS = 8000;

  let bulkMode = $state<IndexingMode>('project_intelligence');
  let turningOff = $state<Repository | null>(null);
  let confirmOff: ConfirmDialog;

  async function start() {
    await vm.load();
    if (vm.count('indexed')) vm.view = 'indexed';
    await vm.loadStates(ctx.intelligenceApi, ctx.githubApi);
  }
  $effect(() => untrack(() => void start()));

  $effect(() => {
    if (!vm.syncing) return;
    const timer = setInterval(() => void vm.loadJobs(ctx.githubApi).catch(() => {}), JOB_REFRESH_MS);
    return () => clearInterval(timer);
  });

  const shown = $derived(vm.filtered);
  const ticked = $derived(shown.filter((r) => vm.selected.includes(r.id)));
  const affected = $derived(turningOff ? 1 : ticked.length);

  function askTurnOff(repo: Repository | null) {
    turningOff = repo;
    confirmOff.open();
  }
  function turnOff() {
    if (turningOff) void vm.setSelection(turningOff, false);
    else void vm.bulkSetSelection(false);
  }
</script>

<svelte:head><title>Repositories · Mnemosyne</title></svelte:head>

<div class="page-head"><h1>Repositories</h1></div>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}

{#if vm.loading && !vm.repositories.length}
  <p class="muted">Loading…</p>
{:else if !vm.repositories.length}
  <div class="panel empty">
    <p>No repositories yet.</p>
    {#if auth.isAdmin}<a href="/connections">Connect GitHub to find them</a>
    {:else}<p class="small">An administrator has to connect GitHub first.</p>{/if}
  </div>
{:else}
  <div class="toolbar">
    <input class="search" type="search" aria-label="Filter repositories" placeholder="Filter by name, description or language" bind:value={vm.filter} />
    {#if vm.organizations.length > 1}
      <select bind:value={vm.organizationFilter} aria-label="Organization">
        <option value="">All organizations</option>
        {#each vm.organizations as org (org)}<option value={org}>{org}</option>{/each}
      </select>
    {/if}
    <select bind:value={vm.order} aria-label="Sort by">
      <option value="name">Sort by name</option>
      <option value="synced">Last synced first</option>
      <option value="health">Lowest health first</option>
    </select>
    <div class="segments" role="group" aria-label="Show">
      {#each VIEWS as view (view.id)}
        <button aria-pressed={vm.view === view.id} onclick={() => (vm.view = view.id)}>
          {view.label} <span class="subtle num">{vm.count(view.id)}</span>
        </button>
      {/each}
    </div>
  </div>

  {#if ticked.length}
    <div class="panel bulk">
      <strong class="num">{ticked.length} selected</strong>
      <select bind:value={bulkMode} aria-label="What to index">
        {#each MODES as mode (mode.value)}<option value={mode.value}>{mode.label}</option>{/each}
      </select>
      <button disabled={vm.busyBulk} onclick={() => vm.bulkSetSelection(true, bulkMode)}>Index</button>
      <button class="secondary danger" disabled={vm.busyBulk} onclick={() => askTurnOff(null)}>Stop indexing</button>
      <button class="link" onclick={() => (vm.selected = [])}>Clear</button>
    </div>
  {/if}

  <div class="panel">
    <div class="scroll-x">
      <table>
        <thead>
          <tr>
            {#if auth.isAdmin}
              <th class="tick">
                <input
                  type="checkbox"
                  aria-label="Select all shown"
                  checked={ticked.length > 0 && ticked.length === shown.length}
                  indeterminate={ticked.length > 0 && ticked.length < shown.length}
                  onchange={(e) => (vm.selected = e.currentTarget.checked ? shown.map((r) => r.id) : [])}
                />
              </th>
            {/if}
            <th>Repository</th>
            <th class="wide-only">Language</th>
            <th>Health</th>
            <th class="wide-only">Indexed content</th>
            <th class="wide-only">Last sync</th>
            {#if auth.isAdmin}<th></th>{/if}
          </tr>
        </thead>
        <tbody>
          {#each shown as repo (repo.id)}
            {@const grade = vm.grades[repo.id]}
            {@const state = vm.syncStateFor(repo.id)}
            <tr class="repo">
              {#if auth.isAdmin}
                <td class="tick">
                  <input type="checkbox" aria-label={`Select ${repo.full_name}`} checked={vm.selected.includes(repo.id)} onchange={() => vm.toggleSelected(repo.id)} />
                </td>
              {/if}
              <td class="name">
                {#if repo.enabled}<a href={repoUrl(repo.id)}>{repo.full_name}</a>
                {:else}<span class="muted">{repo.full_name}</span>{/if}
                {#if repo.archived}<span class="chip">archived</span>{/if}
                {#if repo.description}<div class="muted small desc">{repo.description}</div>{/if}
                {#if repo.enabled}<div class="narrow-only small"><SyncState {state} syncedAt={repo.last_synced_at} failure={vm.failureOf(repo.id)} /></div>{/if}
              </td>
              <td class="muted wide-only">{repo.primary_language ?? ''}</td>
              <td>
                {#if repo.enabled && grade?.grade}
                  <span class="grade-chip {gradeClass(grade.grade)}" title={`Health score ${grade.overall} of 100, without tests and CI`}>{grade.grade}</span>
                {/if}
              </td>
              <td class="wide-only">
                {#if !auth.isAdmin}
                  <span class="muted">{MODES.find((m) => m.value === repo.indexing_mode)?.label}</span>
                {:else if repo.enabled}
                  <select
                    class="mode"
                    aria-label={`What to index of ${repo.full_name}`}
                    value={repo.indexing_mode}
                    onchange={(e) => {
                      const choice = e.currentTarget.value;
                      if (choice === 'off') {
                        e.currentTarget.value = repo.indexing_mode;
                        askTurnOff(repo);
                      } else void vm.setSelection(repo, true, choice as IndexingMode);
                    }}
                  >
                    {#each MODES as mode (mode.value)}<option value={mode.value} title={mode.detail}>{mode.label}</option>{/each}
                    <option value="off">Stop indexing…</option>
                  </select>
                {/if}
              </td>
              <td class="wide-only">
                {#if repo.enabled}<SyncState {state} syncedAt={repo.last_synced_at} failure={vm.failureOf(repo.id)} />{/if}
              </td>
              {#if auth.isAdmin}
                <td class="act">
                  {#if repo.enabled}
                    <button class="secondary wide-only" disabled={state === 'running' || state === 'pending'} onclick={() => vm.triggerSync(repo)}>Sync</button>
                  {:else}
                    <button class="secondary" onclick={() => vm.setSelection(repo, true, repo.indexing_mode)}>Index</button>
                  {/if}
                </td>
              {/if}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if !shown.length}<p class="empty">No repositories match.</p>{/if}
  </div>
{/if}

<ConfirmDialog bind:this={confirmOff} title={`Stop indexing ${turningOff?.full_name ?? `${affected} repositories`}?`} action="Stop indexing" onConfirm={turnOff}>
  What is indexed disappears from search, answers and all scores, and is no longer synced. You can
  start again at any time.
</ConfirmDialog>

<style>
  td {
    vertical-align: middle;
  }
  .tick {
    width: 1%;
    padding-right: 0;
  }
  .tick input {
    display: block;
    accent-color: var(--ac);
  }
  .name a {
    color: var(--tx);
    font-weight: 600;
  }
  .name a:hover {
    color: var(--ac);
  }
  .desc {
    max-width: 52ch;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mode {
    padding: 0.3rem 0.4rem;
    font-size: 0.8rem;
  }
  .act {
    width: 1%;
    text-align: right;
  }
  .act button {
    padding: 0.3rem 0.65rem;
    font-size: 0.8rem;
  }
  .bulk {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    flex-wrap: wrap;
    padding: 0.6rem 1rem;
    border-color: var(--ac);
  }
  @media (max-width: 760px) {
    .desc {
      max-width: 40vw;
    }
  }
</style>
