// Every channel of the library, `[{ id, name, … }]` (the server gives at most 200 at a time).
import { get } from "./api.js";

export async function allChannels() {
  const out = [];
  for (let page = 1; ; page++) {
    const p = await get(`/channels?page=${page}&size=200`);
    out.push(...p.items);
    if (!p.items.length || out.length >= p.total) return out;
  }
}
const same = (a, b) => a.trim().normalize("NFC").toLowerCase() === b.trim().normalize("NFC").toLowerCase();
export const channelNamed = (channels, name) => channels.find((c) => same(c.name, name)) ?? null;
/** What the server wants to hear about a channel's name: the one there is, or a new one. */
export const destination = (channels, name) => {
  const c = channelNamed(channels, name);
  return c ? { channel: c.id } : { name: name.trim() };
};
