<script lang="ts">
  import { page } from '$app/state';
  import MoreEntries from '$lib/components/MoreEntries.svelte';
  import { githubUrl, repoUrl } from '$lib/format';
  import { renderMarkdown } from '$lib/markdown';
  import type { RepositoryDetailViewModel } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  let { vm, fullName }: { vm: RepositoryDetailViewModel; fullName: string } = $props();
  let filter = $state('');

  const shown = $derived(
    vm.docs.items.filter((d) => `${d.path}\n${d.title}`.toLowerCase().includes(filter.trim().toLowerCase()))
  );
  const readme = $derived(vm.docs.items.find((d) => d.path.toLowerCase() === 'readme.md')?.path ?? null);
  const wanted = $derived(page.url.searchParams.get('doc') ?? readme);
  const doc = $derived(vm.selectedDoc);
  // Written by whoever can push to the repository: renderMarkdown sanitizes it before {@html}.
  const html = $derived(doc?.content ? renderMarkdown(doc.content) : '');

  $effect(() => {
    void vm.openDoc(wanted);
  });
</script>

{#if !vm.docs.items.length && !vm.docs.loading}
  <div class="panel empty">No docs were found in this repository.</div>
{:else}
  <div class="split">
    <div class="panel list">
      <div class="filter"><input type="search" aria-label="Filter docs" placeholder={`Filter ${vm.docs.items.length} docs`} bind:value={filter} /></div>
      <ul>
        {#each shown as d (d.id)}
          <li>
            <a href={repoUrl(vm.repoId, 'documentation', { doc: d.path })} data-sveltekit-noscroll aria-current={doc?.id === d.id ? 'page' : undefined}>
              <span>{d.title || d.path}</span>
              <span class="subtle small path">{d.path}</span>
            </a>
          </li>
        {/each}
      </ul>
      <MoreEntries list={vm.docs} />
    </div>
    <article class="panel">
      {#if doc}
        <header>
          <span class="mono small">{doc.path}</span><span class="grow"></span>
          <a class="small" href={githubUrl(fullName, doc.path)} target="_blank" rel="noreferrer">Open on GitHub</a>
        </header>
        <div class="body">
          {#if doc.quarantined}<p class="state err">Not stored, because it appears to contain a secret</p>
          <!-- eslint-disable-next-line svelte/no-at-html-tags — sanitized with DOMPurify -->
          {:else if html}<div class="prose">{@html html}</div>
          {:else}<p class="muted">This document is empty.</p>{/if}
        </div>
      {:else}<p class="empty">{vm.docs.loading || wanted ? (vm.docs.loading ? 'Loading…' : 'This document is not indexed.') : 'Choose a document.'}</p>{/if}
    </article>
  </div>
{/if}

<style>
  .split {
    display: grid;
    grid-template-columns: 290px minmax(0, 1fr);
    gap: 1rem;
    align-items: start;
  }
  .list {
    position: sticky;
    top: 68px;
    max-height: calc(100vh - 90px);
    overflow-y: auto;
    scrollbar-width: thin;
  }
  .filter {
    padding: 0.6rem;
    position: sticky;
    top: 0;
    background: var(--panel);
  }
  .filter input {
    width: 100%;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0 0.4rem 0.5rem;
  }
  li a {
    display: block;
    padding: 0.4rem 0.6rem;
    border-radius: 6px;
    color: var(--tx);
    font-size: 0.85rem;
  }
  li a:hover {
    background: var(--panel2);
  }
  li a[aria-current] {
    background: var(--acb);
  }
  .path {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .prose {
    max-width: 82ch;
  }
  @media (max-width: 760px) {
    .split {
      grid-template-columns: minmax(0, 1fr);
    }
    .list {
      position: static;
      max-height: 40vh;
    }
  }
</style>
