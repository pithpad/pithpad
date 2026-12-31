// The quick capture window. Enter saves what you typed as a new note;
// Esc hides the window and keeps the text for next time.
"use strict";

const invoke = window.__TAURI__?.core?.invoke ?? window.__PITHPAD_MOCK__.invoke;
const listen = window.__TAURI__?.event?.listen ?? window.__PITHPAD_MOCK__?.listen ?? (async () => {});

const AUTO_CLOSE_MS = 1600;
const DRAFT_KEY = "pithpad.capture.draft";

const $ = (id) => document.getElementById(id);
const el = {
  text: $("text"), write: $("write"), done: $("done"), hint: $("hint"),
  what: $("what"), open: $("open"), again: $("again"), auto: $("auto"), close: $("close"), mic: $("mic"), foot: document.querySelector(".cap-foot"),
};

let savedId = null;
let saving = false;
let autoTimer = null;

// The draft survives Esc, and a restart.
el.text.value = localStorage.getItem(DRAFT_KEY) ?? "";
el.text.addEventListener("input", () => {
  localStorage.setItem(DRAFT_KEY, el.text.value);
  showHint();
});

function showHint(text = "Saves as a new note", error = false) {
  el.hint.textContent = text;
  el.hint.classList.toggle("error", error);
}

function showWrite() {
  stopAuto();
  savedId = null;
  el.done.hidden = true;
  el.write.hidden = false;
  showHint();
  el.text.focus();
  el.text.setSelectionRange(el.text.value.length, el.text.value.length);
}

function stopAuto() {
  clearTimeout(autoTimer);
  autoTimer = null;
  el.auto.hidden = true;
}

async function save() {
  if (saving) return;
  await voice.stop(); // the last words belong to this note
  if (saving) return;
  if (!el.text.value.trim()) { showHint("Type something first", true); return; }
  saving = true;
  try {
    const note = await invoke("capture_save", { text: el.text.value });
    savedId = note.id;
    el.what.textContent = `“${note.title || note.body.split("\n")[0]}”`;
  } catch (err) {
    showHint(`Couldn't save: ${err}`, true);
    return;
  } finally {
    saving = false;
  }
  el.text.value = "";
  localStorage.removeItem(DRAFT_KEY);
  el.write.hidden = true;
  el.done.hidden = false;
  el.auto.hidden = false;
  el.again.focus();
  autoTimer = setTimeout(hide, AUTO_CLOSE_MS);
}

function hide() {
  stopAuto();
  voice.stop(); // the last words join the draft
  invoke("capture_close").catch(() => {});
  // Ready for next time, before the window shows again.
  setTimeout(showWrite, 0);
}

// ---------- voice typing ----------

const voice = createDictation({
  invoke, listen,
  onText: (text) => {
    const { value, selectionEnd: at } = el.text;
    const before = at > 0 && !/\s/.test(value[at - 1]) ? " " : "";
    const after = at < value.length && !/\s/.test(value[at]) ? " " : "";
    el.text.setRangeText(before + text + after, at, at, "end");
    el.text.scrollTop = el.text.scrollHeight;
    localStorage.setItem(DRAFT_KEY, el.text.value);
  },
  onState: ({ phase, open, muted }) => {
    const on = phase !== "off";
    el.foot.classList.toggle("voice", on);
    el.mic.setAttribute("aria-pressed", String(on));
    if (!on) showHint();
    else if (phase === "starting") showHint("Starting…");
    else if (phase === "finishing") showHint("Finishing…");
    else if (muted) showHint("No sound is coming from the microphone. Is it muted?", true);
    // The newest words, if the sentence is longer than the line.
    else showHint(open.length > 64 ? `…${open.slice(-63)}` : open || "Listening…");
  },
  onError: (msg) => showHint(msg, true),
});

async function toggleVoice() {
  if (voice.active) { voice.stop(); return; }
  if (el.write.hidden) return;
  el.text.focus();
  const model = await invoke("dictation_status").catch(() => null);
  if (model && !model.downloaded) { showHint("Set up voice typing in Pithpad's settings first", true); return; }
  voice.start();
}
el.mic.addEventListener("mousedown", (e) => e.preventDefault());
el.mic.addEventListener("click", toggleVoice);

el.text.addEventListener("keydown", (e) => {
  if (e.isComposing || e.key !== "Enter") return;
  if (e.shiftKey) return; // a new line
  e.preventDefault();
  save();
});

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") { e.preventDefault(); hide(); return; }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "d") { e.preventDefault(); toggleVoice(); return; }
  // Any key on the "Saved" screen means the person is still here.
  if (!el.done.hidden) stopAuto();
});
el.done.addEventListener("pointermove", stopAuto);

el.close.addEventListener("click", hide);
el.again.addEventListener("click", showWrite);
el.open.addEventListener("click", () => {
  stopAuto();
  if (savedId != null) invoke("capture_open_note", { id: savedId }).catch(() => {});
  setTimeout(showWrite, 0);
});

// Each time the window is shown again.
listen("capture-open", showWrite);

showWrite();
