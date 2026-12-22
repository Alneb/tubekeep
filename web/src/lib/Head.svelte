<script>
  // A page's heading: its name, how many, what one can do here (children, at the right), and on a phone, where there
  // is no bar on top, the search and the menu, with the runner and new problems when they have something to say.
  import Icon from "./Icon.svelte";
  import { session } from "./session.svelte.js";
  import { shell, toggleMenu } from "./shell.svelte.js";
  import { tasks, trouble, unseenProblems } from "./tasks.svelte.js";
  let { title = "", n = null, children = null, name = null, wraps = false } = $props();
  const unseen = $derived(session.me?.admin ? unseenProblems(tasks.status) : 0);
  const stuck = $derived(trouble(tasks.status));
</script>

<header class="tk-head" class:wraps>
  {#if name}{@render name()}{:else}<h1>{title}</h1>{/if}
  {#if n !== null}<span class="n">{n}</span>{/if}
  <div class="end">
    {@render children?.()}
    {#if shell.phone}
      <div class="phone">
        {#if stuck}<a class="tk-icon-btn" href="/downloads" aria-label={stuck.title}><Icon name="tasks" size={22} /><span class="tk-badge tk-bad">!</span></a>{/if}
        {#if unseen}<a class="tk-icon-btn" href="/problems" aria-label={`${unseen} new problems`}><Icon name="alert" size={22} /><span class="tk-badge tk-bad">{unseen > 99 ? "99+" : unseen}</span></a>{/if}
        <a class="tk-icon-btn" href="/search" aria-label="Search"><Icon name="search" size={22} /></a>
        <button class="tk-icon-btn" aria-label="Menu" aria-expanded={shell.drawer} onclick={toggleMenu}><Icon name="menu" size={22} /></button>
      </div>
    {/if}
  </div>
</header>
