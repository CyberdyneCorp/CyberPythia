<script lang="ts">
  import { githubUrl } from '$lib/format';
  import type { CodeSearchViewModel } from '$lib/viewmodels/CodeSearchViewModel.svelte';

  let { vm, fullName }: { vm: CodeSearchViewModel; fullName: string } = $props();
</script>

<form
  class="toolbar"
  onsubmit={(e) => {
    e.preventDefault();
    void vm.search();
  }}
>
  <input class="search" type="search" aria-label="Search code" placeholder="Describe what the code does, for example “retry failed webhooks”" bind:value={vm.query} />
  <button disabled={vm.busy || vm.query.trim().length < 2}>{vm.busy ? 'Searching…' : 'Search'}</button>
</form>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}
{#if vm.notIndexed}
  <div class="panel empty">
    The source code of this repository is not indexed. To search it, an administrator can change
    “Indexed content” to <strong>Project + code</strong> in the <a href="/">repository list</a> and sync again.
  </div>
{:else if vm.searched && !vm.busy && !vm.results.length}
  <div class="panel empty">No code matches.</div>
{/if}

{#each vm.results as match, i (i)}
  <section class="panel code-match">
    <header>
      <a class="mono" href={githubUrl(fullName, match.path, match.start_line, match.end_line)} target="_blank" rel="noreferrer">{match.path}:{match.start_line}</a>
      {#if match.symbol_name}<span class="chip">{match.chunk_type} {match.symbol_name}</span>{/if}
    </header>
    <pre class="source">{match.excerpt}</pre>
  </section>
{/each}

<style>
  .search {
    max-width: none;
  }
  .mono {
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }
  pre {
    margin: 0;
    border: none;
    border-radius: 0 0 10px 10px;
    max-height: 24rem;
    overflow: auto;
  }
</style>
