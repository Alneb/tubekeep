// Who is signed in, and how this server signs people in (`login`: our own form; `proxy`: Authelia & co.).
import { get } from "./api.js";

export const session = $state({ ready: false, mode: null, me: null, signedOut: false, error: null });

export async function loadSession() {
  try {
    // Both at once: the page waits for them.
    const me = get("/me");
    me.catch(() => {});
    session.mode = (await get("/auth")).mode;
    session.me = await me;
    session.signedOut = false;
  } catch (e) {
    if (e.status !== 401) session.error = e.message;
  }
  session.ready = true;
}
