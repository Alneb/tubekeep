<script>
  // Which channel: the name of one there is (offered while typing) or of a new one, and which of the two it is.
  // now: the channel it is in, which needs no word.
  import { channelNamed } from "./channels.js";
  let { value = $bindable(""), channels, now = null } = $props();
  const uid = $props.id();
  const known = $derived(channelNamed(channels, value));
</script>

<label class="field">Channel
  <input class="tk-input" bind:value list={uid} required autocomplete="off" />
  {#if value !== now}<span class="tk-sub">{known ? `${now ? "Moves" : "Adds"} to your channel “${known.name}”` : value.trim() ? "A new channel" : "Type a name"}</span>{/if}
</label>
<datalist id={uid}>{#each channels as c (c.id)}<option value={c.name}></option>{/each}</datalist>
