<script>
  // Shows the open question (dialogs.svelte.js) as a real <dialog>: it takes the focus, Esc and a press outside cancel
  // it, and the focus goes back where it was.
  import { dialogs } from "./dialogs.svelte.js";
  const q = $derived(dialogs.open);
  let text = $state("");
  let checked = $state(false);
  let outside = false;
  function show(el) {
    text = q.field?.value ?? "";
    checked = false;
    el.showModal();
    return { destroy: () => el.close() };
  }
</script>

{#if q}
  {#key q}
    <dialog class="tk-dialog" use:show aria-labelledby="tk-ask" oncancel={(e) => { e.preventDefault(); q.done(null); }}
      onpointerdown={(e) => (outside = e.target === e.currentTarget)} onclick={(e) => outside && e.target === e.currentTarget && q.done(null)}>
      <form onsubmit={(e) => { e.preventDefault(); q.done({ text, checked }); }}>
        <h2 id="tk-ask">{q.title}</h2>
        {#if q.text}<p>{q.text}</p>{/if}
        {#if q.field}
          <label class="field">{q.field.label}
            <input class="tk-input" bind:value={text} type={q.field.type ?? "text"} placeholder={q.field.placeholder} inputmode={q.field.inputmode} />
            {#if q.field.hint}<span class="tk-sub">{q.field.hint}</span>{/if}
          </label>
        {/if}
        {#if q.check}<label class="tk-check"><input type="checkbox" bind:checked /> {q.check}</label>{/if}
        <div class="tk-dialog-buttons">
          {#if !q.only}<button type="button" class="tk-btn" onclick={() => q.done(null)}>Cancel</button>{/if}
          <button class="tk-btn" class:danger={q.danger} class:primary={!q.danger}>{q.ok}</button>
        </div>
      </form>
    </dialog>
  {/key}
{/if}
