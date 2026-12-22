// tubekeep's own questions, instead of the browser's: `await ask({...})`.
export const dialogs = $state({ open: null });

/**
 * Asks and waits for the answer: null when cancelled, else `{ text, checked }`.
 *   title, text       what it is about
 *   ok, danger        the button's words; red when something is lost
 *   field             a line to fill in: { label, hint, value, placeholder, type, inputmode }
 *   check             a box to tick: its words
 *   only              nothing to decide: one button
 */
export function ask(what) {
  dialogs.open?.done(null);
  return new Promise((resolve) => {
    dialogs.open = { ok: "OK", ...what, done: (answer) => { dialogs.open = null; resolve(answer); } };
  });
}
/** Yes or no. */
export const sure = async (title, text, ok, danger = true) => !!(await ask({ title, text, ok, danger }));
