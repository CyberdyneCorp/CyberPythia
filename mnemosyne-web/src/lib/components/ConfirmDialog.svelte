<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    title,
    action,
    onConfirm,
    children
  }: { title: string; action: string; onConfirm: () => void; children: Snippet } = $props();

  let dialog: HTMLDialogElement;

  export function open() {
    dialog.showModal();
  }
</script>

<dialog bind:this={dialog} aria-label={title}>
  <form method="dialog">
    <h2>{title}</h2>
    <div class="muted text">{@render children()}</div>
    <div class="actions">
      <button class="secondary">Cancel</button>
      <button class="secondary danger" onclick={onConfirm}>{action}</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    background: var(--panel);
    color: var(--tx);
    border: 1px solid var(--line2);
    border-radius: 12px;
    padding: 1.3rem;
    max-width: 430px;
    width: calc(100% - 2rem);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.55);
  }
  .text {
    margin: 0.6rem 0 1.2rem;
    line-height: 1.55;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 0.6rem;
  }
</style>
