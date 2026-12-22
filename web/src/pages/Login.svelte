<script>
  // The built-in sign-in (`--auth login`). Behind a proxy (`--auth proxy`) there is nothing to fill in here:
  // the proxy did not pass a user, so the page says so instead of showing a form that cannot work.
  import { post } from "../lib/api.js";
  import Icon from "../lib/Icon.svelte";
  import { session } from "../lib/session.svelte.js";

  let name = $state("");
  let password = $state("");
  let error = $state(null);
  let busy = $state(false);

  async function submit(e) {
    e.preventDefault();
    busy = true;
    error = null;
    try {
      session.me = await post("/login", { name, password });
      session.signedOut = false;
    } catch (x) {
      error = x.message;
    } finally {
      busy = false;
    }
  }
</script>

<div class="tk-login">
<div class="box">
  <h1><span class="tk-logo"><Icon name="mark" size={14} /></span>tubekeep</h1>
  {#if session.mode === "proxy"}
    <p>Your sign-in proxy did not say who you are. Reload the page to sign in again.</p>
    <button class="tk-btn primary" onclick={() => location.reload()}>Reload</button>
  {:else}
    <form onsubmit={submit}>
      <label>Name<input class="tk-input" bind:value={name} autocomplete="username" autocapitalize="none" required /></label>
      <label>Password<input class="tk-input" type="password" bind:value={password} autocomplete="current-password" required /></label>
      {#if error}<p class="tk-error">{error}</p>{/if}
      <button class="tk-btn primary" disabled={busy}>Sign in</button>
    </form>
  {/if}
</div>
</div>
