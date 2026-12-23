<script lang="ts">
  import { getContext, untrack } from 'svelte';
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import type { AppContext } from '$lib/appContext';
  import { githubUrl, repoUrl } from '$lib/format';
  import type { SearchResult } from '$lib/models';
  import { KINDS, SearchViewModel, type Kind } from '$lib/viewmodels/SearchViewModel.svelte';

  const ctx = getContext<AppContext>('app');
  const vm = new SearchViewModel(ctx.intelligenceApi, ctx.repositoriesApi);

  $effect(() => {
    void vm.loadOrganizations();
  });
  $effect(() => {
    const wanted = page.url.searchParams;
    // Only a new address starts a search, not what is typed.
    untrack(() => void vm.runFrom(wanted));
  });

  function show() {
    if (vm.query.trim().length >= 2) void goto(vm.address, { keepFocus: true, noScroll: true });
  }
  function choose(kind: Kind) {
    vm.kind = kind;
    show();
  }
  function target(r: SearchResult): string {
    if (r.number !== undefined) return `${githubUrl(r.full_name)}/issues/${r.number}`;
    if (vm.kind === 'code' && r.path) return githubUrl(r.full_name, r.path, r.start_line);
    return repoUrl(r.repository_id, 'documentation', r.path ? { doc: r.path } : {});
  }
</script>

<svelte:head><title>{vm.searched && vm.query ? `${vm.query} · ` : ''}Search · Mnemosyne</title></svelte:head>

<div class="page-head"><h1>Search</h1></div>
<form
  class="toolbar"
  onsubmit={(e) => {
    e.preventDefault();
    show();
  }}
>
  <!-- svelte-ignore a11y_autofocus -->
  <input class="search" type="search" aria-label="Search" placeholder="Search all repositories…" bind:value={vm.query} minlength="2" required autofocus />
  {#if vm.kind !== 'repositories' && vm.organizations.length > 1}
    <select bind:value={vm.organization} aria-label="Organization" onchange={show}>
      <option value="">All organizations</option>
      {#each vm.organizations as o (o)}<option value={o}>{o}</option>{/each}
    </select>
  {/if}
  <button disabled={vm.busy || vm.query.trim().length < 2}>{vm.busy ? 'Searching…' : 'Search'}</button>
</form>
<div class="segments" role="group" aria-label="What to search">
  {#each KINDS as k (k.id)}<button aria-pressed={vm.kind === k.id} onclick={() => choose(k.id)}>{k.label}</button>{/each}
</div>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}

{#if vm.repos.length}
  <ul class="panel">
    {#each vm.repos as r (r.repository_id)}
      <li>
        <a href={repoUrl(r.repository_id)}>{r.full_name}</a>
        <span class="subtle small">{r.primary_language ?? ''}</span>
        {#if r.description}<p class="muted small">{r.description}</p>{/if}
      </li>
    {/each}
  </ul>
{:else if vm.results.length}
  <ul class="panel">
    {#each vm.results as r, i (i)}
      {@const href = target(r)}
      <li>
        <a {href} target={href.startsWith('http') ? '_blank' : undefined} rel="noreferrer">{vm.kind === 'code' ? `${r.path}${r.start_line ? `:${r.start_line}` : ''}` : r.title || r.path}</a>
        {#if r.symbol}<span class="chip">{r.symbol}</span>{/if}
        <span class="subtle small">
          {r.full_name}{r.number !== undefined ? ` #${r.number}${r.state ? `, ${r.state}` : ''}` : ''}
        </span>
        {#if r.excerpt}
          {#if vm.kind === 'code'}<pre class="source">{r.excerpt}</pre>
          {:else}<p class="muted small excerpt">{r.excerpt}</p>{/if}
        {/if}
      </li>
    {/each}
  </ul>
{:else if vm.searched && !vm.busy && !vm.error}
  <div class="panel empty">
    Nothing found.{#if vm.kind === 'code'} Only repositories that index “Project + code” or “Everything” can be searched.{/if}
  </div>
{/if}

<style>
  .search {
    max-width: none;
  }
  .segments {
    margin-bottom: 1rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    padding: 0.8rem 1rem;
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  li a {
    font-weight: 500;
    margin-right: 0.5rem;
    overflow-wrap: anywhere;
  }
  p {
    margin: 0.3rem 0 0;
  }
  .excerpt {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  pre {
    margin: 0.5rem 0 0;
    max-height: 15rem;
    overflow: auto;
  }
</style>
