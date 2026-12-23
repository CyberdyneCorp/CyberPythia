<script lang="ts">
  import { goto } from '$app/navigation';
  import type { RepositoriesApi } from '$lib/api/mnemosyneApi';
  import { QuickSearchViewModel } from '$lib/viewmodels/QuickSearchViewModel.svelte';

  let { api }: { api: RepositoriesApi } = $props();
  const vm = new QuickSearchViewModel(api);
  let dialog: HTMLDialogElement;

  export function open() {
    vm.type('');
    dialog.showModal();
    void vm.load();
  }

  function follow(href: string | undefined) {
    if (!href) return;
    dialog.close();
    void goto(href);
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown') vm.move(1);
    else if (event.key === 'ArrowUp') vm.move(-1);
    else if (event.key === 'Enter') follow(vm.items[vm.active]?.href);
    else return;
    event.preventDefault();
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      open();
    }
  }}
/>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={dialog} aria-label="Quick search" onclick={(e) => e.target === dialog && dialog.close()}>
  <input
    role="combobox"
    aria-expanded="true"
    aria-controls="quick-items"
    aria-activedescendant={`quick-${vm.active}`}
    placeholder="Go to a repository, or search everything…"
    value={vm.query}
    oninput={(e) => vm.type(e.currentTarget.value)}
    {onkeydown}
  />
  <ul id="quick-items" role="listbox">
    {#each vm.items as item, i (item.href)}
      <li role="option" id={`quick-${i}`} aria-selected={i === vm.active}>
        <a href={item.href} tabindex="-1" onclick={() => dialog.close()} onpointermove={() => (vm.active = i)}>
          <span>{item.label}</span><span class="subtle small">{item.hint}</span>
        </a>
      </li>
    {:else}
      <li class="empty">{vm.query ? 'Nothing found.' : 'Type to search.'}</li>
    {/each}
  </ul>
</dialog>

<style>
  dialog {
    margin-top: 12vh;
    width: min(560px, calc(100% - 2rem));
    padding: 0;
    background: var(--panel);
    color: var(--tx);
    border: 1px solid var(--line2);
    border-radius: 12px;
    overflow: hidden;
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.55);
  }
  input {
    width: 100%;
    border: none;
    border-bottom: 1px solid var(--line);
    border-radius: 0;
    padding: 0.95rem 1.1rem;
    font-size: 0.95rem;
    background: transparent;
    outline: none;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0.4rem;
    max-height: 50vh;
    overflow-y: auto;
  }
  a {
    display: flex;
    justify-content: space-between;
    gap: 1rem;
    padding: 0.55rem 0.7rem;
    border-radius: 7px;
    color: var(--tx);
  }
  li[aria-selected='true'] a {
    background: var(--acb);
  }
</style>
