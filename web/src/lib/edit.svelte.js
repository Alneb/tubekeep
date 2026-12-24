// Changing an own video or channel: one dialog for the whole app (Edit.svelte), opened from menus and pages.
export const editing = $state({ open: null });

/** `at`: where the video plays now, for "use this moment" as its picture. `changed` is called after saving. */
export const editVideo = (v, changed, at = null) => (editing.open = { video: v, changed, at });
export const editChannel = (channel, changed) => (editing.open = { channel, changed });
