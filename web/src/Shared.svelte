<script>
  // A share link's page: the same watch page as signed in (player, SponsorBlock, chapters, captions, comments,
  // transcript), read-only: nothing is saved and no other part of the library is reachable. The server decides
  // what it may show (share.rs); this reads its JSON under the share's own path instead of /api/v1.
  import { setApiBase } from "./lib/api.js";
  import Watch from "./pages/Watch.svelte";

  // /s/l/<token>/v/<id>, /s/l/<token> (a link to one video: the server answered with this page), /s/v/<id>
  const m = location.pathname.match(/^\/s\/(?:l\/([0-9a-f]{32})\/?)?(?:v\/([\w-]{11}))?\/?$/);
  const base = m?.[1] ? `/s/l/${m[1]}` : "/s";
  setApiBase(`${base}/api`);
  let id = $state(m?.[2] ?? null);
  let error = $state(null);
  // A link to one video names it nowhere in the path: the server says which (the landing's JSON).
  if (m && !m[2] && m[1])
    fetch(`${base}/api/target`, { credentials: "omit" })
      .then((r) => (r.ok ? r.json() : Promise.reject()))
      .then((t) => (id = t.video), () => (error = "There is nothing here."));
</script>

<div class="tk-shared">
  <header class="tk-top">
    <div class="tk-brand"><span class="tk-home"><span class="tk-logo"><svg width="10" height="10" viewBox="0 0 10 10"><path d="M2 1l7 4-7 4z" fill="currentColor" /></svg></span>tubekeep</span></div>
    <span class="tk-sub">Shared with you · read-only</span>
  </header>
  <main class="tk-main"><div class="tk-content">
    {#if id}<Watch {id} readonly />{:else if error || !m}<p class="tk-sub">There is nothing here.</p>{/if}
  </div></main>
</div>
