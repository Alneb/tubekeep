<script>
  // "Share → tubekeep" from another app on the phone (the manifest's share_target opens /share?url=&text=&title=).
  // One tap queues the shared video, optionally onto the user's Watch later list; the last choice is remembered.
  import { post } from "../lib/api.js";
  import { param } from "../lib/router.svelte.js";
  import { sharedLink, videoId } from "../lib/share.js";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";

  const link = $derived(sharedLink({ url: param("url"), text: param("text"), title: param("title") }));
  const title = $derived((param("title") || "").trim());
  const id = $derived(videoId(link));

  let first = $state(false);
  let busy = $state(false);
  let done = $state(null); // {ok, text}
  let last = $state(localStorage.getItem("tk.share.later") !== "false");

  async function send(later) {
    busy = true;
    done = null;
    localStorage.setItem("tk.share.later", String((last = later)));
    try {
      const r = await post("/queue", { targets: [link], later, priority: first });
      const on = later ? " It is on your Watch later list." : "";
      if (r.queued.length) {
        done = { ok: true, text: `Queued.${on}${r.run_refused ? ` Not started yet: ${r.run_refused}` : ""}` };
      } else {
        const why = r.skipped[0]?.reason || "nothing to add";
        const known = { "already in the library": "Already in the library.", "already in the queue": "Already in the queue." }[why];
        done = { ok: !!known, text: known ? `${known}${on}` : `Not added: ${why}` };
      }
    } catch (e) {
      done = { ok: false, text: e.message };
    }
    busy = false;
  }
</script>

<div class="tk-share">
  <Head title="Add to tubekeep" />
  {#if !link}
    <p class="tk-error">Nothing to add: the shared text has no link.</p>
    {#if param("text") || param("title")}<p class="tk-sub tk-share-raw">{param("title") || ""} {param("text") || ""}</p>{/if}
  {:else}
    <div class="tk-card-box tk-share-what">
      <div>
        {#if title && title !== link}<strong>{title}</strong>{/if}
        <div class="tk-sub tk-share-link">{link}</div>
      </div>
    </div>
    {#if done?.ok}
      <p class="tk-ok">{done.text}</p>
      <div class="tk-share-buttons">
        {#if id && done.text.startsWith("Already")}<a class="tk-btn primary" href={`/watch/${id}`}><Icon name="play" size={16} />Watch it</a>{/if}
        <a class="tk-btn" href="/downloads">See the queue</a>
        <a class="tk-btn" href="/">Done</a>
      </div>
    {:else}
      <div class="tk-share-buttons">
        <button class="tk-btn" class:primary={last} disabled={busy} onclick={() => send(true)}><Icon name="clock" size={16} />Add to Watch later</button>
        <button class="tk-btn" class:primary={!last} disabled={busy} onclick={() => send(false)}><Icon name="plus" size={16} />Just add</button>
      </div>
      <label class="tk-check"><input type="checkbox" bind:checked={first} /> Download first</label>
      {#if done}<p class="tk-error">{done.text}</p>{/if}
    {/if}
  {/if}
</div>
