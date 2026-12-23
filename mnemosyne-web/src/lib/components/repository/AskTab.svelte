<script lang="ts">
  import ContextPackPanel from '$lib/components/ContextPackPanel.svelte';
  import { repoUrl } from '$lib/format';
  import { renderMarkdown } from '$lib/markdown';
  import type { AskViewModel } from '$lib/viewmodels/AskViewModel.svelte';

  let { vm, repoId, fullName }: { vm: AskViewModel; repoId: string; fullName: string } = $props();
  const IDEAS = {
    ask: ['What does this project do?', 'How do I run it locally?', 'What changed recently?'],
    'context-pack': ['Fix a bug in the login', 'Add a new setting', 'Update the dependencies']
  };

  function use(idea: string) {
    vm.question = idea;
    void vm.submit();
  }
</script>

<div class="segments" role="group" aria-label="What you need">
  <button aria-pressed={vm.mode === 'ask'} onclick={() => (vm.mode = 'ask')}>Ask a question</button>
  <button aria-pressed={vm.mode === 'context-pack'} onclick={() => (vm.mode = 'context-pack')}>Prepare a task for an agent</button>
</div>
<form
  class="ask"
  onsubmit={(e) => {
    e.preventDefault();
    void vm.submit();
  }}
>
  <textarea
    rows="2"
    aria-label={vm.mode === 'ask' ? 'Question' : 'Task'}
    placeholder={vm.mode === 'ask' ? 'Ask anything about this repository…' : 'Describe the task. You get the docs, issues and files that matter for it.'}
    bind:value={vm.question}
    onkeydown={(e) => {
      if (e.key === 'Enter' && !e.shiftKey) {
        e.preventDefault();
        void vm.submit();
      }
    }}
  ></textarea>
  <button disabled={vm.busy || vm.question.trim().length < 3}>{vm.mode === 'ask' ? 'Ask' : 'Prepare'}</button>
</form>

{#if vm.error}<p class="error" role="alert">{vm.error}</p>{/if}
{#if vm.busy}
  <p class="state busy" role="status">{vm.mode === 'ask' ? 'Reading the repository…' : 'Collecting what matters…'}</p>
{:else if vm.askResult}
  <section class="panel answer">
    <div class="body">
      {#if vm.askResult.grounded === false}
        <p class="state warn">Nothing in the repository supports this answer</p>
      {/if}
      <!-- eslint-disable-next-line svelte/no-at-html-tags — sanitized with DOMPurify -->
      <article class="prose">{@html renderMarkdown(vm.askResult.answer)}</article>
      {#if vm.askResult.sources.length}
        <div class="sources">
          <h3>Sources</h3>
          <ol>
            {#each vm.askResult.sources as source, i (i)}
              <li><a href={repoUrl(repoId, 'documentation', { doc: source.path })}>{source.title || source.path}</a> <span class="subtle small">{source.path}</span></li>
            {/each}
          </ol>
        </div>
      {/if}
    </div>
  </section>
{:else if vm.contextPack}
  <ContextPackPanel pack={vm.contextPack} {repoId} {fullName} />
{:else}
  <div class="chips ideas">
    {#each IDEAS[vm.mode] as idea (idea)}<button class="secondary" onclick={() => use(idea)}>{idea}</button>{/each}
  </div>
{/if}

<style>
  .ask {
    display: flex;
    gap: 0.6rem;
    align-items: flex-end;
    margin: 0.8rem 0 1rem;
  }
  textarea {
    flex: 1;
    min-width: 0;
    resize: vertical;
    line-height: 1.5;
    font-size: 0.92rem;
  }
  .ideas button {
    border-radius: 999px;
    font-size: 0.8rem;
  }
  .prose {
    max-width: 80ch;
  }
  .sources {
    margin-top: 1.4rem;
    border-top: 1px solid var(--line);
    padding-top: 0.9rem;
  }
  h3 {
    font-size: 0.8rem;
  }
  ol {
    margin: 0.5rem 0 0;
    padding-left: 1.4rem;
    line-height: 1.8;
  }
</style>
