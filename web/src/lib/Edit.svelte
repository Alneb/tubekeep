<script>
  // The details of an own video (title, date, description, channel, picture) or channel (name, picture).
  import { get, patch, post } from "./api.js";
  import { allChannels, channelNamed, destination } from "./channels.js";
  import ChannelField from "./ChannelField.svelte";
  import Icon from "./Icon.svelte";
  import { editing } from "./edit.svelte.js";
  import { duration } from "./format.js";
  import { repaint } from "./own.js";

  const { video, channel, changed, at } = editing.open; // the component lives as long as the dialog
  const id = (video ?? channel).id;
  const pictureOf = video ? `/thumb/${id}` : `/channel-art/${id}/poster`;
  let was = $state(video ? null : { title: channel.name });
  let form = $state({ title: channel?.name ?? "", date: "", description: "", channel: "" });
  let channels = $state([]);
  let picture = $state(null); // { file, url } chosen, or { at }
  let noPicture = $state(false);
  let error = $state(null);
  let saving = $state(false);
  let pickFile = $state();

  // A list's card says less than the form needs.
  if (video)
    Promise.all([get(`/videos/${id}`), allChannels()]).then(([v, all]) => {
      channels = all;
      form = { title: v.title, date: (v.upload_date ?? "").slice(0, 10), description: v.description ?? "", channel: v.channel_name };
      was = { ...form, channel_id: v.channel_id };
    }, (e) => (error = e.message));

  const close = () => (editing.open = null);
  function show(el) {
    el.showModal();
    return { destroy: () => el.close() };
  }
  function choose(e) {
    const file = e.currentTarget.files[0];
    if (!file) return;
    if (picture?.url) URL.revokeObjectURL(picture.url);
    picture = { file, url: URL.createObjectURL(file) };
  }
  async function sendPicture() {
    if (picture.at != null) return post(`/own/videos/${id}/frame`, { at: picture.at });
    const r = await fetch(`/api/v1/own/${video ? "videos" : "channels"}/${id}/picture`, {
      method: "PUT", credentials: "same-origin", headers: { "content-type": "application/octet-stream" }, body: picture.file });
    if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error ?? `The picture was refused (${r.status})`);
  }
  async function save(e) {
    e.preventDefault();
    saving = true;
    error = null;
    try {
      if (video) {
        const change = {};
        for (const k of ["title", "date", "description"]) if (form[k] !== was[k]) change[k] = form[k];
        if (form.channel !== was.channel && channelNamed(channels, form.channel)?.id !== was.channel_id) change.into = destination(channels, form.channel);
        if (Object.keys(change).length) await patch(`/own/videos/${id}`, change);
      } else if (form.title !== was.title) await patch(`/own/channels/${id}`, { name: form.title });
      if (picture) {
        await sendPicture();
        repaint(pictureOf);
      }
      close();
      changed?.();
    } catch (e) {
      error = e.message;
    }
    saving = false;
  }
</script>

<dialog class="tk-dialog tk-edit" use:show aria-labelledby="tk-edit" oncancel={(e) => { e.preventDefault(); if (!saving) close(); }}>
  <h2 id="tk-edit">{video ? "Edit details" : "Edit channel"}</h2>
  {#if error}<p class="tk-error" role="alert">{error}</p>{/if}
  {#if was}
    <form onsubmit={save}>
      <div class="picture" class:round={!video}>
        <span class="frame">
          {#if picture?.at != null}<span class="moment"><Icon name="film" size={26} />at {duration(picture.at)}</span>
          {:else if picture}<img src={picture.url} alt="As chosen" />
          {:else if !noPicture}<img src={pictureOf} alt="As it is now" onerror={() => (noPicture = true)} />
          {:else}<Icon name="film" size={26} />{/if}
        </span>
        <span class="tk-inline">
          <button type="button" class="tk-btn small" onclick={() => pickFile.click()}>Choose a picture</button>
          {#if video && at > 0 && !video.audio}<button type="button" class="tk-btn small" class:on={picture?.at != null} onclick={() => (picture = { at })}>Use this moment ({duration(at)})</button>{/if}
        </span>
        <input type="file" accept="image/jpeg,image/png,image/webp" hidden bind:this={pickFile} onchange={choose} aria-label="Picture" />
      </div>
      <label class="field">{video ? "Title" : "Name"}<input class="tk-input" bind:value={form.title} required maxlength="300" /></label>
      {#if video}
        <ChannelField bind:value={form.channel} {channels} now={was.channel} />
        <label class="field">Date<input class="tk-input" type="date" bind:value={form.date} required /></label>
        <label class="field">Description<textarea class="tk-input" rows="5" bind:value={form.description}></textarea></label>
      {/if}
      <div class="tk-dialog-buttons">
        <button type="button" class="tk-btn" disabled={saving} onclick={close}>Cancel</button>
        <button class="tk-btn primary" disabled={saving}>{saving ? "Saving" : "Save"}</button>
      </div>
    </form>
  {:else if error}
    <div class="tk-dialog-buttons"><button class="tk-btn" onclick={close}>Close</button></div>
  {/if}
</dialog>
