<script lang="ts">
  import ConfirmDialog from '$lib/components/ConfirmDialog.svelte';
  import { fullTime, timeAgo } from '$lib/format';
  import { renderMarkdown } from '$lib/markdown';
  import type { RepositoryDetailViewModel } from '$lib/viewmodels/RepositoryDetailViewModel.svelte';

  let { vm }: { vm: RepositoryDetailViewModel } = $props();
  const KINDS = ['note', 'decision', 'gotcha', 'convention', 'todo'];
  let content = $state('');
  let kind = $state('note');
  let only = $state('');
  let deleting = $state('');
  let confirm: ConfirmDialog;

  const shown = $derived(vm.memories.filter((m) => !only || m.kind === only));

  async function add(event: SubmitEvent) {
    event.preventDefault();
    if (await vm.addMemory(content, kind)) content = '';
  }
</script>

<p class="muted intro">
  What people and agents should remember about this repository. Agents read it and add to it through
  the MCP server. Nothing here is sent to GitHub.
</p>
<form class="add" onsubmit={add}>
  <textarea rows="2" aria-label="New memory" placeholder="For example: we pin the database image, because the tag moves" bind:value={content}></textarea>
  <select bind:value={kind} aria-label="Kind">{#each KINDS as k (k)}<option value={k}>{k}</option>{/each}</select>
  <button disabled={!content.trim()}>Add</button>
</form>

{#if vm.memories.length}
  <div class="segments" role="group" aria-label="Show">
    {#each ['', ...KINDS] as k (k)}<button aria-pressed={only === k} onclick={() => (only = k)}>{k || 'all'}</button>{/each}
  </div>
{/if}
{#each shown as m (m.id)}
  <article class="panel memory">
    <!-- eslint-disable-next-line svelte/no-at-html-tags — sanitized with DOMPurify -->
    <div class="prose">{@html renderMarkdown(m.content)}</div>
    <footer class="small muted">
      <span class="chip">{m.kind}</span>
      <span title={fullTime(m.created_at)}>{m.author}, {timeAgo(m.created_at)}</span>
      <button class="link danger small" onclick={() => { deleting = m.id; confirm.open(); }}>Delete</button>
    </footer>
  </article>
{:else}
  {#if !vm.loading}<div class="panel empty">{vm.memories.length ? 'None of this kind.' : 'Nothing remembered yet.'}</div>{/if}
{/each}

<ConfirmDialog bind:this={confirm} title="Delete this memory?" action="Delete" onConfirm={() => vm.deleteMemory(deleting)}>
  Agents will no longer know it. This cannot be undone.
</ConfirmDialog>

<style>
  .intro {
    margin: 0 0 0.9rem;
    max-width: 75ch;
  }
  .add {
    display: flex;
    gap: 0.6rem;
    align-items: flex-end;
    flex-wrap: wrap;
    margin-bottom: 1rem;
  }
  textarea {
    flex: 1;
    min-width: 220px;
    resize: vertical;
  }
  .segments {
    margin-bottom: 0.9rem;
  }
  .memory {
    padding: 0.9rem 1rem;
    margin-bottom: 0.6rem;
  }
  .memory :global(.prose > :last-child) {
    margin-bottom: 0;
  }
  footer {
    display: flex;
    gap: 0.9rem;
    align-items: center;
    margin-top: 0.7rem;
  }
</style>
