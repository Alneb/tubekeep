<script>
  // The built-in sign-in (`--auth login`). Behind a proxy (`--auth proxy`) there is nothing to fill in here:
  // the proxy did not pass a user, so the page says so instead of showing a form that cannot work.
  import { post } from "../lib/api.js";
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
  <div class="tk-brand"><span class="tk-logo"><svg width="10" height="10" viewBox="0 0 10 10"><path d="M2 1l7 4-7 4z" fill="currentColor" /></svg></span>tubekeep</div>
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
