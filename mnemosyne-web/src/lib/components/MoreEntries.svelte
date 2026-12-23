<script lang="ts" generics="T">
  import type { PagedList } from '$lib/viewmodels/PagedList.svelte';

  let { list }: { list: PagedList<T> } = $props();
</script>

{#if list.loading}
  <p class="empty state busy" role="status">Loading{list.items.length ? `, ${list.items.length} so far` : ''}…</p>
{:else if list.next !== null && list.items.length}
  <p class="empty">
    Showing the first {list.items.length}.
    <button class="secondary" onclick={() => list.load()}>Load more</button>
  </p>
{/if}

<style>
  p {
    margin: 0;
    padding: 1rem;
  }
  .state {
    display: flex;
    justify-content: center;
  }
</style>
