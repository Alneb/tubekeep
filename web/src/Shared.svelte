<script>
  // A share link's page: the same watch page as signed in (player, SponsorBlock, chapters, captions, comments,
  // transcript), read-only: nothing is saved and no other part of the library is reachable. The server decides
  // what it may show (share.rs); this reads its JSON under the share's own path instead of /api/v1.
  import { setApiBase } from "./lib/api.js";
  import { VIDEO_ID } from "./lib/own.js";
  import Icon from "./lib/Icon.svelte";
  import Watch from "./pages/Watch.svelte";

  // /s/l/<token>/v/<id>, /s/l/<token> (a link to one video: the server answered with this page), /s/v/<id>
  const m = location.pathname.match(new RegExp(`^/s/(?:l/([0-9a-f]{32})/?)?(?:v/(${VIDEO_ID}))?/?$`));
  const base = m?.[1] ? `/s/l/${m[1]}` : "/s";
  setApiBase(`${base}/api`);
  let id = $state(m?.[2] ?? null);
  let error = $state(null);
  const start = Number(new URLSearchParams(location.search).get("t")) || null;
  // A link to one video names it nowhere in the path: the server says which (the landing's JSON).
  if (m && !m[2] && m[1])
    fetch(`${base}/api/target`, { credentials: "omit" })
      .then((r) => (r.ok ? r.json() : Promise.reject()))
      .then((t) => (id = t.video), () => (error = "There is nothing here."));
</script>

<div class="tk-shared">
  <header class="tk-top ground">
    <span class="tk-home"><span class="tk-logo"><Icon name="mark" size={12} /></span>tubekeep</span>
    <span class="tk-sub">Shared with you, to watch only</span>
  </header>
  <main class="tk-main" class:watching={id}><div class="tk-content">
    {#if id}<Watch {id} {start} readonly />{:else if error || !m}<p class="tk-empty"><Icon name="gone" size={34} />There is nothing here. The link may have ended.</p>{/if}
  </div></main>
</div>
