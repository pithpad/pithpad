// Voice typing, shared by the main window and quick capture. The app listens
// and recognizes (src-tauri/src/dictation.rs); this follows its events.
"use strict";

/** `onText(text)` gets finished words to insert. `onState(state)` gets
 *  { phase, open, muted }: phase is "off", "starting", "listening" or
 *  "finishing", open is the sentence being spoken. */
window.createDictation = function createDictation({ invoke, listen, onText, onState, onError }) {
  // How long a stop waits for the last words before giving up on them.
  const STOP_WAIT_MS = 10000;
  const prefix = `${location.pathname}-${Date.now()}`;
  let count = 0;
  let job = null;
  let ended = null; // { promise, resolve } for the running job
  let state = { phase: "off", open: "", muted: false };

  const set = (change) => { state = { ...state, ...change }; onState(state); };

  function end() {
    job = null;
    set({ phase: "off", open: "", muted: false });
    ended?.resolve();
    ended = null;
  }

  const ready = listen("dictation", ({ payload: e }) => {
    if (e.job !== job) return;
    if (e.kind === "listening") { if (state.phase === "starting") set({ phase: "listening" }); }
    else if (e.kind === "muted") set({ muted: true });
    else if (e.kind === "text") {
      if (e.text) onText(e.text);
      if (e.open != null) set({ open: e.open, muted: state.muted && !e.open });
    } else if (e.kind === "done") end();
    else if (e.kind === "error") { end(); onError(e.message); }
  });

  async function start() {
    if (job) return;
    job = `${prefix}-${++count}`;
    const mine = job;
    let resolve;
    ended = { promise: new Promise((r) => { resolve = r; }), resolve };
    set({ phase: "starting", open: "", muted: false });
    try {
      await ready;
      await invoke("dictation_start", { job: mine });
    } catch (err) {
      if (job === mine) { end(); onError(String(err)); }
    }
  }

  /** Ends it. Resolves once the last words have been handed to `onText`. */
  async function stop() {
    if (!job) return;
    const mine = job;
    const { promise } = ended;
    if (state.phase !== "finishing") {
      set({ phase: "finishing" });
      invoke("dictation_stop", { job: mine }).catch(() => {});
    }
    let timer;
    await Promise.race([promise, new Promise((r) => { timer = setTimeout(r, STOP_WAIT_MS); })]);
    clearTimeout(timer);
    if (job === mine) end();
  }

  return { start, stop, get active() { return job != null; } };
};
