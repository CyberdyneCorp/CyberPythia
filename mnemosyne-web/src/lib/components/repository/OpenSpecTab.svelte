<script lang="ts">
  import { renderMarkdown } from '$lib/markdown';
  import type { RepositoryDetailViewModel } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  let { vm }: { vm: RepositoryDetailViewModel } = $props();
  const PARTS = ['proposal', 'design', 'tasks'] as const;
  const sorted = $derived([...vm.openspec].sort((a, b) => Number(b.status === 'active') - Number(a.status === 'active')));

  function done(tasks: string | null): string {
    const boxes = tasks?.match(/^\s*[-*] \[[ xX]\]/gm) ?? [];
    return boxes.length ? `${boxes.filter((b) => /x/i.test(b)).length} of ${boxes.length} tasks done` : '';
  }
</script>

{#each sorted as change, i (i)}
  <details class="panel change">
    <summary>
      <strong>{change.change_id}</strong>
      <span class="state {change.status === 'active' ? 'warn' : 'ok'}">{change.status}</span>
      <span class="muted small">{done(change.tasks)}</span>
      {#if change.affected_specs.length}<span class="subtle small">{change.affected_specs.join(', ')}</span>{/if}
    </summary>
    <div class="body">
      {#each PARTS as part (part)}
        {#if change[part]}
          <!-- eslint-disable-next-line svelte/no-at-html-tags — sanitized with DOMPurify -->
          <section><h3>{part}</h3><div class="prose">{@html renderMarkdown(change[part])}</div></section>
        {/if}
      {/each}
    </div>
  </details>
{:else}
  {#if !vm.loading}<div class="panel empty">This repository has no OpenSpec changes.</div>{/if}
{/each}

<style>
  .change {
    margin-bottom: 0.6rem;
  }
  summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.3rem 1rem;
    padding: 0.75rem 1rem;
    cursor: pointer;
  }
  .change[open] summary {
    border-bottom: 1px solid var(--line);
  }
  h3 {
    text-transform: capitalize;
    margin-bottom: 0.6rem;
  }
  section + section {
    margin-top: 1.6rem;
    border-top: 1px solid var(--line);
    padding-top: 1.2rem;
  }
  .prose {
    max-width: 82ch;
  }
</style>
