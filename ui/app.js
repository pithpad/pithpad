// Pithpad UI. Talks to the Rust side only through `invoke`.
// Outside the app (a plain browser), mock-backend.js provides the same commands.
"use strict";

const invoke = window.__TAURI__?.core?.invoke ?? window.__PITHPAD_MOCK__.invoke;
const listen = window.__TAURI__?.event?.listen ?? window.__PITHPAD_MOCK__?.listen ?? (async () => {});

const SAVE_DELAY_MS = 600;
const SEARCH_DELAY_MS = 120;
const MARK_START = "\u0002";
const MARK_END = "\u0003";

const $ = (id) => document.getElementById(id);
const el = {
  search: $("search"), newNote: $("new-note"), allNotes: $("all-notes"), allCount: $("all-count"),
  tagList: $("tag-list"), vaultMeta: $("vault-meta"),
  listTitle: $("list-title"), listMeta: $("list-meta"), noteList: $("note-list"), listEmpty: $("list-empty"),
  editor: $("editor"), title: $("title"), tags: $("tags"), body: window.noteEditor,
  mic: $("mic"), voice: $("voice"), voiceState: $("voice-state"), voiceOpen: $("voice-open"), voiceStop: $("voice-stop"),
  saveState: $("save-state"), pin: $("pin"), del: $("delete"),
  wordCount: $("word-count"), edited: $("edited"), toast: $("toast"),
  modes: $("modes"), related: $("related"), relatedEmpty: $("related-empty"),
  aiDot: $("ai-dot"), aiText: $("ai-text"), aiBar: $("ai-bar"), aiBarFill: $("ai-bar-fill"),
  aiDetail: $("ai-detail"), aiRetry: $("ai-retry"),
  writer: document.querySelector(".writer"), wGet: $("w-get"), wDownload: $("w-download"),
  wProgress: $("w-progress"), wBar: $("w-bar"), wProgressText: $("w-progress-text"),
  wActions: $("w-actions"), wError: $("w-error"),
  draft: $("draft"), draftText: $("draft-text"), draftTags: $("draft-tags"),
  draftActions: $("draft-actions"), draftMeta: $("draft-meta"),
  navTrash: $("nav-trash"), trashCount: $("trash-count"), trashHead: $("trash-head"), emptyTrash: $("empty-trash"),
  notice: $("notice"), noticeText: $("notice-text"), noticeActions: $("notice-actions"),
  rail: $("rail"), historyOpen: $("history-open"), historyClose: $("history-close"),
  historyPanel: $("history-panel"), versions: $("versions"),
  toastText: $("toast-text"), toastAction: $("toast-action"),
};

const state = {
  tag: null,        // active tag filter
  query: "",        // active search text
  mode: "hybrid",   // hybrid | meaning | words
  ai: { state: "starting" },
  current: null,    // the open note, as last saved
  dirty: false,     // editor differs from `current`
  saveTimer: 0,
  saving: Promise.resolve(),
  searchTimer: 0,
  trash: false,     // the list shows the trash
  history: null,    // { versions, viewing, currentBlocks } while History is open
  writer: { state: "idle" },
  downloads: {},    // model id -> latest model-download event
  job: null,        // { id, noteId, task, text } while the writing model works
};

// ---------- helpers ----------

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
}

/** Escapes note text, then turns the backend's match markers into <mark>. */
function marked(s) {
  return escapeHtml(s).split(MARK_START).join("<mark>").split(MARK_END).join("</mark>");
}

function parseTags(text) {
  return text.split(/[\s,]+/).map((t) => t.replace(/^#+/, "")).filter(Boolean);
}

function formatTags(tags) {
  return tags.map((t) => "#" + t).join(" ");
}

function when(ms) {
  const d = new Date(ms);
  const now = new Date();
  const mins = Math.round((now - d) / 60000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins} min ago`;
  const sameDay = d.toDateString() === now.toDateString();
  if (sameDay) return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  const yesterday = new Date(now); yesterday.setDate(now.getDate() - 1);
  if (d.toDateString() === yesterday.toDateString()) return "Yesterday";
  const opts = { day: "numeric", month: "short" };
  if (d.getFullYear() !== now.getFullYear()) opts.year = "numeric";
  return d.toLocaleDateString([], opts);
}

function words(text) {
  const n = (text.match(/\S+/g) || []).length;
  return `${n.toLocaleString()} ${n === 1 ? "word" : "words"}`;
}

let toastTimer = 0;
/** A short message at the bottom; `action` ({ label, run }) adds a button. */
function toast(msg, action) {
  el.toastText.textContent = msg;
  el.toastAction.hidden = !action;
  el.toastAction.onclick = action ? () => { el.toast.hidden = true; action.run(); } : null;
  if (action) el.toastAction.textContent = action.label;
  el.toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.toast.hidden = true; }, action ? 8000 : 4000);
}

/** Two clicks for what can't be undone: the first relabels the button, the
 *  second (within 4 s) runs `run`. */
function confirmClick(button, label, run) {
  if (button.dataset.armed) {
    clearTimeout(Number(button.dataset.armed));
    delete button.dataset.armed;
    button.textContent = button.dataset.label;
    button.classList.remove("confirm");
    return run();
  }
  button.dataset.label = button.textContent;
  button.textContent = label;
  button.classList.add("confirm");
  button.dataset.armed = setTimeout(() => {
    delete button.dataset.armed;
    button.textContent = button.dataset.label;
    button.classList.remove("confirm");
  }, 4000);
}

function count(n, one = "note", many = "notes") {
  return `${n} ${n === 1 ? one : many}`;
}

/** "today at 4:05 PM", "yesterday at 6:22 PM", "on 12 Dec at 9:10 AM". */
function at(ms) {
  const d = new Date(ms);
  const now = new Date();
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  if (d.toDateString() === now.toDateString()) return `today at ${time}`;
  const yesterday = new Date(now); yesterday.setDate(now.getDate() - 1);
  if (d.toDateString() === yesterday.toDateString()) return `yesterday at ${time}`;
  const opts = { day: "numeric", month: "short" };
  if (d.getFullYear() !== now.getFullYear()) opts.year = "numeric";
  return `on ${d.toLocaleDateString([], opts)} at ${time}`;
}

function day(ms) {
  return new Date(ms).toLocaleDateString([], { day: "numeric", month: "long" });
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (err) {
    toast(`Something went wrong: ${err}`);
    throw err;
  }
}

// ---------- sidebar ----------

async function refreshTags() {
  const tags = await call("list_tags");
  el.tagList.replaceChildren(
    ...tags.map(({ tag, count }) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "nav";
      b.setAttribute("aria-current", String(state.tag === tag));
      b.innerHTML = `<span class="hash">#</span>${escapeHtml(tag)}<span class="count num">${count}</span>`;
      b.addEventListener("click", () => setTag(state.tag === tag ? null : tag));
      return b;
    }),
  );
  if (!tags.length) {
    const p = document.createElement("span");
    p.className = "meta empty-tags";
    p.textContent = "No tags yet";
    el.tagList.append(p);
  }
  el.allNotes.setAttribute("aria-current", String(state.tag === null && !state.trash));
}

function setTag(tag) {
  window.showView?.("notes");
  if (state.trash) { leaveTrash(); showEditor(null); }
  state.tag = tag;
  refreshTags();
  refreshList();
}

// ---------- list ----------

async function refreshList() {
  if (state.trash) return refreshTrashList();
  el.trashHead.hidden = true;
  const searching = state.query.trim() !== "";
  let rows;
  if (searching) {
    const hits = await call("search_notes", { query: state.query, tag: state.tag, mode: state.mode });
    rows = hits.map((h) => ({
      ...h.note, titleHtml: marked(h.title_marked), textHtml: marked(h.snippet), how: howFound(h),
    }));
  } else {
    const notes = await call("list_notes", { tag: state.tag });
    rows = notes.map((n) => ({ ...n, titleHtml: escapeHtml(n.title), textHtml: escapeHtml(n.preview) }));
  }

  const scope = state.tag ? `#${state.tag}` : "All notes";
  el.listTitle.textContent = searching ? `Results in ${scope}` : scope;
  el.listMeta.textContent = `${rows.length} ${rows.length === 1 ? "note" : "notes"}`;
  el.modes.hidden = !searching;

  el.noteList.replaceChildren(...rows.map(renderItem));
  el.listEmpty.hidden = rows.length > 0;
  el.listEmpty.textContent = searching
    ? emptySearchText()
    : state.tag ? `No notes tagged #${state.tag}.` : "No notes yet. Press New note to write one.";

  if (!searching && !state.tag) {
    el.allCount.textContent = rows.length;
    el.vaultMeta.textContent = `${rows.length} ${rows.length === 1 ? "note" : "notes"} · on this computer only`;
  }
}

function renderItem(n) {
  const li = document.createElement("li");
  const b = document.createElement("button");
  b.type = "button";
  b.className = "item";
  b.dataset.id = n.id;
  b.setAttribute("aria-current", String(state.current?.id === n.id));
  const title = n.title.trim() ? n.titleHtml : "Untitled";
  const pin = n.pinned
    ? `<svg class="pin" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-label="Pinned" role="img"><path d="M9 3h6l-1 6 4 4H6l4-4z"/><path d="M12 13v8"/></svg>`
    : "";
  b.innerHTML = `
    <span class="row"><span class="t${n.title.trim() ? "" : " untitled"}">${title}</span>${pin}<span class="meta">${when(n.updated_at)}</span></span>
    ${n.textHtml ? `<span class="p">${n.textHtml}</span>` : ""}
    ${n.how ? `<span class="meta how"><span>${n.how}</span></span>` : ""}`;
  b.addEventListener("click", () => openNote(n.id));
  li.append(b);
  return li;
}

// ---------- trash ----------

async function refreshTrashList() {
  const items = await call("list_trash");
  if (!state.trash) return;
  const rows = items.map((t) => ({
    ...t.note, updated_at: t.deleted_at,
    titleHtml: escapeHtml(t.note.title), textHtml: escapeHtml(t.note.preview), how: daysLeft(t.purge_at),
  }));
  el.listTitle.textContent = "Trash";
  el.listMeta.textContent = count(rows.length);
  el.modes.hidden = true;
  el.trashHead.hidden = rows.length === 0;
  el.noteList.replaceChildren(...rows.map(renderItem));
  el.listEmpty.hidden = rows.length > 0;
  el.listEmpty.textContent = "The trash is empty. Deleted notes wait here for 30 days.";
  el.trashCount.textContent = rows.length || "";
}

function daysLeft(purgeAt) {
  const days = Math.ceil((purgeAt - Date.now()) / 86400000);
  return days <= 1 ? "Last day in the trash" : `${days} days left`;
}

async function refreshTrashCount() {
  const items = await call("list_trash");
  el.trashCount.textContent = items.length || "";
}

async function showTrash() {
  window.showView?.("notes");
  await flushSave();
  state.trash = true;
  state.tag = null;
  if (state.query) { state.query = ""; el.search.value = ""; }
  el.navTrash.setAttribute("aria-current", "true");
  showEditor(null);
  await Promise.all([refreshTags(), refreshList()]);
}

function leaveTrash() {
  state.trash = false;
  el.navTrash.setAttribute("aria-current", "false");
  el.trashHead.hidden = true;
}

async function restoreNote(id) {
  const note = await call("restore_note", { id });
  if (state.trash) leaveTrash();
  showEditor(note);
  await Promise.all([refreshList(), refreshTags(), refreshTrashCount()]);
  toast(`Restored “${note.title.trim() || "Untitled"}”`);
}

async function deleteForever(id) {
  await call("delete_forever", { id });
  showEditor(null);
  await refreshList();
  await refreshTrashCount();
  toast("Deleted for good");
}

async function emptyTrash() {
  const n = await call("empty_trash");
  showEditor(null);
  await refreshList();
  el.trashCount.textContent = "";
  toast(`Deleted ${count(n)} for good`);
}

function showNotice(html, actions) {
  el.noticeText.innerHTML = html;
  el.noticeActions.replaceChildren(...actions);
  el.notice.hidden = false;
}

function hideNotice() {
  el.notice.hidden = true;
  el.noticeActions.replaceChildren();
}

function noticeButton(label, kind, onClick) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `btn small${kind ? ` ${kind}` : ""}`;
  b.textContent = label;
  b.addEventListener("click", () => onClick(b));
  return b;
}

const TAGS_HINT = el.tags.placeholder;

/** Locks or unlocks the title, tags and text. */
function setReadOnly(on) {
  el.editor.classList.toggle("readonly", on);
  el.title.readOnly = on;
  el.tags.readOnly = on;
  el.tags.placeholder = on ? "" : TAGS_HINT;
  el.body.readOnly = on;
}

// ---------- history ----------

async function openHistory() {
  if (!state.current) return;
  await flushSave();
  state.history = { versions: [], viewing: null, currentBlocks: null };
  el.historyPanel.hidden = false;
  el.rail.classList.add("history-open");
  el.historyOpen.setAttribute("aria-expanded", "true");
  el.versions.replaceChildren();
  await loadVersions();
  el.versions.querySelector("button")?.focus();
}

function closeHistory() {
  if (!state.history) return;
  if (state.history.viewing) backToCurrent();
  state.history = null;
  el.historyPanel.hidden = true;
  el.rail.classList.remove("history-open");
  el.historyOpen.setAttribute("aria-expanded", "false");
}

async function loadVersions() {
  const h = state.history;
  const id = state.current?.id;
  if (!h || id == null) return;
  const versions = await call("list_versions", { id });
  if (state.history !== h || state.current?.id !== id) return;
  h.versions = versions;
  renderVersions();
}

const REASON = { ai: "before an AI result was added", restore: "before a version was restored" };

function renderVersions() {
  const h = state.history;
  const rows = [{ id: null, title: "Now", sub: "current text" }].concat(
    h.versions.map((v) => ({
      id: v.id,
      title: at(v.saved_at).replace(/^on /, "").replace(/^./, (c) => c.toUpperCase()),
      sub: REASON[v.reason] ?? count(v.words, "word", "words"),
    })),
  );
  el.versions.replaceChildren(
    ...rows.map((r) => {
      const li = document.createElement("li");
      const b = document.createElement("button");
      b.type = "button";
      b.className = "version";
      b.setAttribute("aria-current", String(r.id === h.viewing));
      b.innerHTML = `<span class="t">${escapeHtml(r.title)}</span><span class="meta">${escapeHtml(r.sub)}</span>`;
      b.addEventListener("click", () => (r.id === null ? backToCurrent() : viewVersion(r.id)));
      li.append(b);
      return li;
    }),
  );
  if (!h.versions.length) {
    const li = document.createElement("li");
    li.className = "meta";
    li.style.padding = "4px 12px 0";
    li.textContent = "No earlier versions yet. The next time you edit this note, the text before your edit is kept here.";
    el.versions.append(li);
  }
}

async function viewVersion(id) {
  const h = state.history;
  if (!h) return;
  const v = await call("get_version", { version: id });
  if (state.history !== h || state.current?.id !== v.note_id) return;
  // The editor still holds the current text: remember its paragraphs.
  if (!h.viewing) h.currentBlocks = el.body.blockTexts();
  h.viewing = id;
  setReadOnly(true);
  el.title.value = v.title;
  el.tags.value = formatTags(v.tags);
  el.body.value = v.body;
  const now = new Set(h.currentBlocks);
  const changed = el.body.blockTexts().flatMap((t, i) => (t && !now.has(t) ? [i] : []));
  el.body.highlightBlocks(changed);
  updateFooter();
  showNotice(
    `The note as it was ${escapeHtml(at(v.saved_at))}.${changed.length ? ' <span class="faint">Highlighted lines differ from now.</span>' : ""}`,
    [noticeButton("Restore this version", "primary", () => restoreVersion(id)), noticeButton("Back to current", "", backToCurrent)],
  );
  renderVersions();
}

function backToCurrent() {
  const h = state.history;
  if (!h?.viewing || !state.current) return;
  h.viewing = null;
  el.body.highlightBlocks([]);
  fillEditor(state.current);
  setReadOnly(false);
  hideNotice();
  renderVersions();
}

async function restoreVersion(id) {
  const note = await call("restore_version", { version: id });
  if (state.current?.id !== note.id) return;
  if (state.history) state.history.viewing = null;
  el.body.highlightBlocks([]);
  state.current = note;
  fillEditor(note);
  setReadOnly(false);
  hideNotice();
  await loadVersions();
  await Promise.all([refreshList(), refreshTags()]);
  toast("Version restored. The text before it is kept in History.");
}

/** Keeps the note as it is now in its history, before an AI result changes it. */
async function keepForAi() {
  if (!state.current) return;
  await flushSave();
  try { await invoke("save_version", { id: state.current.id, reason: "ai" }); } catch { /* not worth blocking the edit */ }
}

function howFound(hit) {
  const sim = hit.similarity == null ? "" : ` · ${hit.similarity.toFixed(2)}`;
  return { words: "Found by words", meaning: `Found by meaning${sim}`, both: `Found by words and meaning${sim}` }[hit.matched_by];
}

function emptySearchText() {
  const q = state.query.trim();
  const aiReady = state.ai.state === "ready" || state.ai.state === "indexing";
  if (state.mode === "meaning" && !aiReady) return "Search by meaning starts once the search model is ready.";
  if (state.mode === "words") return `No notes contain “${q}”.`;
  return `Nothing matches “${q}” by words or meaning.`;
}

function setMode(mode) {
  state.mode = mode;
  for (const b of el.modes.querySelectorAll("button")) b.setAttribute("aria-pressed", String(b.dataset.mode === mode));
  refreshList();
}

// ---------- related notes ----------

async function refreshRelated() {
  const id = state.current?.id;
  if (id == null) return;
  let rows = [];
  try { rows = await invoke("related_notes", { id }); } catch { /* panel stays empty */ }
  if (state.current?.id !== id) return;
  el.related.replaceChildren(...rows.map((r) => {
    const li = document.createElement("li");
    const b = document.createElement("button");
    b.type = "button";
    b.className = "rel";
    b.innerHTML = `<span class="t">${escapeHtml(r.note.title.trim() || "Untitled")}</span><span class="num">${r.similarity.toFixed(2)}</span>`;
    b.addEventListener("click", () => openNote(r.note.id));
    li.append(b);
    return li;
  }));
  const s = state.ai.state;
  el.relatedEmpty.textContent = rows.length ? ""
    : s === "ready" ? "No other note is close in meaning yet."
    : s === "error" ? "Needs the search model."
    : "Appears once this note is indexed.";
}

// ---------- AI status ----------

/** Reads the status now, and again every 2 s until it settles. Events do the
 *  real work; this only guards against a missed one. */
async function pollAiStatus() {
  try { showAiStatus(await invoke("ai_status")); } catch { /* keep the last one */ }
  if (state.ai.state !== "ready" && state.ai.state !== "error") setTimeout(pollAiStatus, 2000);
}

function mb(bytes) { return Math.round(bytes / 1e6); }

function showAiStatus(st) {
  const before = state.ai;
  state.ai = st;
  el.aiDot.className = "dot" + (st.state === "ready" ? " ready" : st.state === "error" ? " error" : "");
  el.aiBar.hidden = true;
  el.aiRetry.hidden = st.state !== "error";
  el.aiDetail.textContent = "";
  switch (st.state) {
    case "downloading": {
      el.aiText.textContent = "Downloading search model";
      el.aiBar.hidden = false;
      el.aiBarFill.style.width = `${Math.min(100, (st.done / st.total) * 100)}%`;
      el.aiDetail.textContent = `${mb(st.done)} of ${mb(st.total)} MB · once only`;
      break;
    }
    case "loading": el.aiText.textContent = "Loading search model"; break;
    case "indexing": {
      el.aiText.textContent = "Indexing notes";
      el.aiBar.hidden = false;
      el.aiBarFill.style.width = `${(st.indexed / Math.max(1, st.total)) * 100}%`;
      el.aiDetail.textContent = `${st.indexed} of ${st.total} · on this CPU`;
      break;
    }
    case "ready": {
      el.aiText.textContent = "Search by meaning ready";
      el.aiDetail.textContent = `${st.model} · ${st.total} ${st.total === 1 ? "note" : "notes"} indexed`;
      break;
    }
    case "error": {
      el.aiText.textContent = "Search model unavailable";
      el.aiDetail.textContent = st.message;
      break;
    }
    default: el.aiText.textContent = "Starting search model…";
  }
  window.onAiStatusForPages?.(st);
  // When the index catches up, results and related notes can change.
  if (st.state === "ready" && (before.state !== "ready" || before.indexed !== st.indexed || before.total !== st.total)) {
    if (state.query.trim()) refreshList();
    refreshRelated();
  }
}

// ---------- writing model ----------

const TASK_LABEL = { summary: "Summarize", title: "Suggest title", tags: "Suggest tags" };
const REWRITE_LABEL = { grammar: "Fix grammar", list: "Make a list" };
const MAX_REWRITE_CHARS = 2000; // as in pithpad-ai

function showWriterStatus(st) {
  state.writer = st;
  const missing = st.state === "missing";
  const dl = missing ? state.downloads[st.id] : null;
  const downloading = Boolean(dl && (dl.state === "downloading" || dl.state === "queued"));
  el.wGet.hidden = !missing || downloading;
  el.wProgress.hidden = !downloading;
  el.wActions.hidden = missing;
  if (missing) {
    el.wDownload.textContent = `Download ${st.model} · ${mb(st.bytes)} MB`;
    el.wDownload.dataset.id = st.id;
  }
  if (downloading) {
    const pct = dl.total ? Math.min(100, (dl.done / dl.total) * 100) : 0;
    el.wBar.style.width = `${pct}%`;
    el.wProgressText.textContent = dl.total
      ? `Downloading ${st.model}: ${mb(dl.done)} of ${mb(dl.total)} MB · once only`
      : `Starting the download of ${st.model}…`;
  }
  el.wError.hidden = st.state !== "error";
  if (st.state === "error") el.wError.textContent = st.message;
  if (st.state === "loading" && state.job) setDraftMeta(`Loading ${st.model}…`);
  renderWriterButtons();
  window.onWriterStatusForPages?.(st);
}

/** Progress of model downloads, from the `model-download` event. */
function onModelDownload(ev) {
  if (ev.state === "done" || ev.state === "cancelled") delete state.downloads[ev.id];
  else state.downloads[ev.id] = ev;
  if (ev.state === "error") toast(ev.message);
  if (ev.state === "done" && ev.id === speechModel) toast("Voice typing is ready. Press the microphone and speak.");
  showWriterStatus(state.writer);
  window.onModelDownloadForPages?.(ev);
}

function renderWriterButtons() {
  const running = state.job?.task;
  el.writer.setAttribute("aria-busy", String(Boolean(running)));
  for (const b of el.wActions.querySelectorAll("button")) {
    const mine = b.dataset.task === running;
    b.textContent = mine ? "Stop" : TASK_LABEL[b.dataset.task];
    b.classList.toggle("stop", mine);
    b.disabled = Boolean(running) && !mine;
  }
}

function setDraftMeta(text) { el.draftMeta.textContent = text; }

function clearDraft() {
  el.draft.hidden = true;
  el.draftText.textContent = "";
  el.draftTags.replaceChildren();
  el.draftActions.replaceChildren();
  setDraftMeta("");
}

async function runTask(task) {
  if (state.job) {
    if (state.job.task === task) invoke("writer_stop", { job: state.job.id }).catch(() => {});
    return;
  }
  if (!state.current) return;
  await flushSave();
  const noteId = state.current.id;
  clearDraft();
  el.draft.hidden = false;
  el.draftText.classList.add("streaming");
  setDraftMeta(state.writer.state === "ready" ? "Writing…" : "Loading the model…");
  state.job = { id: null, noteId, task, text: "" };
  renderWriterButtons();
  try {
    state.job.id = await invoke("writer_run", { id: noteId, task });
  } catch (err) {
    state.job = null;
    renderWriterButtons();
    setDraftMeta(`Couldn't start: ${err}`);
  }
}

/** Rewrites the selected text with the writing model; the result waits in
 *  the panel until it replaces the selection or goes below it. */
async function runRewrite(task, sel) {
  if (!state.current || el.editor.classList.contains("readonly")) return;
  if (state.job) { toast("The model is busy. Wait for it, or press Stop."); return; }
  if (state.writer.state === "missing") { toast("Download the writing model first, in the Write Using AI panel."); return; }
  if ([...sel.markdown].length > MAX_REWRITE_CHARS) { toast("That's a long selection. Select a few paragraphs at most."); return; }
  closeHistory();
  const noteId = state.current.id;
  const words = (sel.text.match(/\S+/g) || []).length;
  clearDraft();
  el.draft.hidden = false;
  el.draftText.classList.add("streaming");
  setDraftMeta(state.writer.state === "ready" ? "Writing…" : "Loading the model…");
  state.job = { id: null, noteId, task, text: "", sel, label: `${REWRITE_LABEL[task]} · from ${count(words, "selected word", "selected words")}` };
  renderWriterButtons();
  el.draftActions.replaceChildren(draftButton("Stop", () => {
    if (state.job?.id != null) invoke("writer_stop", { job: state.job.id }).catch(() => {});
  }));
  el.draft.scrollIntoView({ block: "nearest" });
  try {
    state.job.id = await invoke("writer_rewrite", { id: noteId, task, text: sel.markdown });
  } catch (err) {
    state.job = null;
    renderWriterButtons();
    el.draftActions.replaceChildren();
    setDraftMeta(`Couldn't start: ${err}`);
  }
}
el.body.onRewrite = runRewrite;
el.body.onImageError = (msg) => toast(`Couldn't add the image: ${msg}`);

function onWriterOutput(out) {
  if (window.onAskOutput?.(out)) return; // a question, not a note job
  const job = state.job;
  if (!job || (job.id != null && out.job !== job.id)) return;
  if (out.kind === "text") {
    job.text += out.text;
    if (job.noteId === state.current?.id) {
      el.draftText.textContent = job.text;
      setDraftMeta("Writing… press Stop to end early");
    }
    return;
  }
  state.job = null;
  renderWriterButtons();
  el.draftText.classList.remove("streaming");
  if (job.noteId !== state.current?.id) return; // switched notes; drop it
  if (out.kind === "error") {
    el.draftText.textContent = "";
    el.draftActions.replaceChildren();
    setDraftMeta(out.message);
    return;
  }
  showDraft(out, job);
}

function draftButton(label, onClick) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "btn small";
  b.textContent = label;
  b.addEventListener("click", onClick);
  return b;
}

function showDraft(out, job) {
  const speed = out.seconds > 0 ? ` in ${out.seconds.toFixed(1)} s` : "";
  const notes = [`Draft by ${out.model}${speed}`];
  if (job?.label) notes.unshift(job.label);
  if (out.stopped) notes.push("stopped early");
  if (out.truncated) notes.push("read the first part of the note only");
  notes.push("check it before keeping");
  setDraftMeta(notes.join(" · "));
  el.draftActions.replaceChildren();
  el.draftTags.replaceChildren();

  if (!out.text.trim()) {
    el.draftText.textContent = "";
    setDraftMeta(`${out.model} had nothing to suggest for this note.`);
    return;
  }
  if (job?.sel) {
    el.draftText.textContent = out.text;
    const apply = (below) => async () => {
      await keepForAi();
      const done = below ? el.body.insertBelow(job.sel, out.text) : el.body.replaceSelection(job.sel, out.text);
      if (!done) { toast("That text has changed since. Select it again and retry."); return; }
      clearDraft();
    };
    const replace = draftButton("Replace selection", apply(false));
    replace.classList.add("primary");
    el.draftActions.append(replace, draftButton("Insert below", apply(true)), draftButton("Discard", clearDraft));
    setDraftMeta(`${notes.join(" · ")} · Ctrl Z undoes it`);
  } else if (out.task === "summary") {
    el.draftText.textContent = out.text;
    el.draftActions.append(
      draftButton("Add to top of note", async () => {
        await keepForAi();
        el.body.prepend(out.text); // one step, so Ctrl Z takes it back out
        clearDraft();
        toast("Summary added to the note");
      }),
      draftButton("Copy", async () => {
        try { await navigator.clipboard.writeText(out.text); toast("Copied"); } catch { toast("Couldn't copy"); }
      }),
      draftButton("Discard", clearDraft),
    );
  } else if (out.task === "title") {
    el.draftText.textContent = out.text;
    el.draftActions.append(
      draftButton("Use this title", async () => {
        await keepForAi();
        el.title.value = out.text;
        onEdit();
        clearDraft();
      }),
      draftButton("Discard", clearDraft),
    );
  } else {
    el.draftText.textContent = "";
    for (const tag of out.tags) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "chip";
      b.textContent = `#${tag}`;
      b.title = `Add #${tag} to this note`;
      b.addEventListener("click", () => {
        const have = parseTags(el.tags.value);
        if (!have.includes(tag)) { el.tags.value = formatTags([...have, tag]); onEdit(); }
        b.remove();
        if (!el.draftTags.children.length) clearDraft();
      });
      el.draftTags.append(b);
    }
    el.draftActions.append(draftButton("Discard", clearDraft));
  }
}

function markCurrentInList() {
  for (const b of el.noteList.querySelectorAll(".item")) {
    b.setAttribute("aria-current", String(Number(b.dataset.id) === state.current?.id));
  }
}

// ---------- editor ----------

function showEditor(note) {
  closeHistory();
  state.current = note;
  state.dirty = false;
  el.editor.hidden = !note;
  if (!note) return markCurrentInList();
  fillEditor(note);
  const trashed = note.deleted_at != null;
  el.editor.classList.toggle("trashed", trashed);
  setReadOnly(trashed);
  el.rail.hidden = trashed;
  for (const b of [el.historyOpen, el.pin, el.del]) b.hidden = trashed;
  if (trashed) {
    const forever = note.deleted_at + 30 * 86400000;
    showNotice(
      `In the Trash since ${escapeHtml(at(note.deleted_at))}. Deleted for good on ${escapeHtml(day(forever))}.`,
      [
        noticeButton("Restore", "primary", () => restoreNote(note.id)),
        noticeButton("Delete forever", "danger", (b) => confirmClick(b, "Click again to delete forever", () => deleteForever(note.id))),
      ],
    );
  } else {
    hideNotice();
  }
  el.pin.setAttribute("aria-pressed", String(note.pinned));
  el.pin.textContent = note.pinned ? "Pinned" : "Pin";
  updateFooter();
  setSaveState("Saved");
  markCurrentInList();
  el.related.replaceChildren();
  el.relatedEmpty.textContent = "";
  refreshRelated();
  // A draft belongs to the note it was made for.
  if (!state.job || state.job.noteId !== note.id) clearDraft();
}

function fillEditor(note) {
  el.title.value = note.title;
  el.tags.value = formatTags(note.tags);
  el.body.value = note.body;
  updateFooter();
}

function updateFooter() {
  el.wordCount.textContent = words(el.body.value);
  el.edited.textContent = state.current ? `Edited ${when(state.current.updated_at)}` : "";
}

function setSaveState(text) {
  el.saveState.textContent = text;
}

async function openNote(id) {
  if (state.current?.id === id) return;
  await flushSave();
  showEditor(await call("get_note", { id }));
}

function onEdit() {
  if (!state.current || el.editor.classList.contains("readonly")) return;
  state.dirty = true;
  setSaveState("Editing…");
  updateFooter();
  clearTimeout(state.saveTimer);
  state.saveTimer = setTimeout(save, SAVE_DELAY_MS);
}

/** Saves the editor if it changed. Saves run one after another, never at once. */
function save() {
  clearTimeout(state.saveTimer);
  state.saving = state.saving.then(async () => {
    if (!state.dirty || !state.current) return;
    const id = state.current.id;
    const update = { title: el.title.value, body: el.body.value, tags: parseTags(el.tags.value) };
    state.dirty = false;
    setSaveState("Saving…");
    try {
      const saved = await invoke("update_note", { id, update });
      if (state.current?.id !== id) return; // switched away meanwhile; nothing to show
      const tagsChanged = formatTags(saved.tags) !== formatTags(state.current.tags);
      state.current = saved;
      if (!state.dirty) setSaveState("Saved");
      updateFooter();
      if (state.history && !state.history.viewing) loadVersions();
      await refreshList();
      if (tagsChanged) await refreshTags();
    } catch (err) {
      state.dirty = true;
      setSaveState("Not saved");
      toast(`Couldn't save: ${err}`);
    }
  });
  return state.saving;
}

async function flushSave() {
  // The last spoken words belong to this note: wait for them first.
  await voice.stop();
  return state.dirty ? save() : state.saving;
}

// ---------- voice typing ----------

const VOICE_LABEL = { starting: "Starting…", listening: "Listening", finishing: "Finishing…" };
let speechModel = null; // id of the voice typing model, once known

const voice = createDictation({
  invoke, listen,
  onText: (text) => el.body.insertSpoken(text),
  onState: ({ phase, open, muted }) => {
    const on = phase !== "off";
    el.voice.hidden = !on;
    el.mic.setAttribute("aria-pressed", String(on));
    const quiet = muted && phase === "listening";
    const label = quiet ? "No sound is coming from the microphone. Is it muted?" : VOICE_LABEL[phase] ?? "";
    if (el.voiceState.textContent !== label) el.voiceState.textContent = label;
    el.voiceState.classList.toggle("long", quiet);
    el.voiceOpen.hidden = quiet;
    const words = document.createElement("span");
    words.textContent = open;
    el.voiceOpen.replaceChildren(words);
    el.voiceStop.disabled = phase === "finishing";
  },
  onError: (msg) => toast(msg),
});

async function toggleVoice() {
  if (voice.active) { voice.stop(); return; }
  if (!state.current || el.editor.hidden || el.editor.classList.contains("readonly")) return;
  const model = await call("dictation_status");
  speechModel = model.id;
  if (model.downloaded) { voice.start(); return; }
  const dl = state.downloads[model.id];
  if (dl && dl.state !== "error") {
    toast(dl.total ? `Voice typing is downloading: ${Math.round((dl.done / dl.total) * 100)}%` : "Voice typing is waiting to download");
    return;
  }
  toast(`Voice typing needs a one-time ${mb(model.bytes)} MB download`, {
    label: "Download",
    run: () => invoke("model_download", { id: model.id }).catch((err) => toast(`Couldn't download: ${err}`)),
  });
}
el.mic.addEventListener("mousedown", (e) => e.preventDefault()); // keep the cursor in the text
el.mic.addEventListener("click", toggleVoice);
el.voiceStop.addEventListener("mousedown", (e) => e.preventDefault());
el.voiceStop.addEventListener("click", () => voice.stop());

// A note saved from the quick capture window, opened from there.
async function openCaptured(id) {
  await flushSave();
  window.showView?.("notes");
  if (state.trash) leaveTrash();
  state.tag = null;
  if (state.query) { state.query = ""; el.search.value = ""; }
  await Promise.all([refreshTags(), refreshList()]);
  await openNote(id);
}

async function newNote() {
  await flushSave();
  window.showView?.("notes");
  if (state.trash) leaveTrash();
  const note = await call("create_note", { tags: state.tag ? [state.tag] : [] });
  if (state.query) { state.query = ""; el.search.value = ""; }
  await refreshList();
  if (state.tag) await refreshTags();
  showEditor(note);
  el.title.focus();
}

async function togglePin() {
  if (!state.current) return;
  await flushSave();
  const note = await call("update_note", { id: state.current.id, update: { pinned: !state.current.pinned } });
  state.current = note;
  el.pin.setAttribute("aria-pressed", String(note.pinned));
  el.pin.textContent = note.pinned ? "Pinned" : "Pin";
  await refreshList();
}

/** Moves the note to the trash, with Undo. */
async function onDelete() {
  if (!state.current || state.current.deleted_at != null) return;
  await flushSave();
  const { id } = state.current;
  const title = el.title.value.trim() || "Untitled";
  await call("delete_note", { id });
  showEditor(null);
  await Promise.all([refreshList(), refreshTags(), refreshTrashCount()]);
  toast(`Moved “${title}” to Trash`, { label: "Undo", run: () => restoreNote(id) });
}

// ---------- search ----------

function onSearchInput() {
  window.showView?.("notes");
  if (state.trash) { leaveTrash(); showEditor(null); }
  clearTimeout(state.searchTimer);
  state.searchTimer = setTimeout(() => {
    state.query = el.search.value;
    refreshList();
  }, SEARCH_DELAY_MS);
}

// ---------- wiring ----------

el.title.addEventListener("input", onEdit);
el.tags.addEventListener("input", onEdit);
el.body.addEventListener("input", onEdit);
el.tags.addEventListener("blur", () => {
  if (state.current && !state.dirty) el.tags.value = formatTags(state.current.tags);
});
el.title.addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); el.body.focus("start"); }
});
el.newNote.addEventListener("click", newNote);
el.allNotes.addEventListener("click", () => setTag(null));
el.pin.addEventListener("click", togglePin);
el.del.addEventListener("click", onDelete);
el.navTrash.addEventListener("click", showTrash);
el.emptyTrash.addEventListener("click", () => confirmClick(el.emptyTrash, "Click again to empty", emptyTrash));
el.historyOpen.addEventListener("click", () => (state.history ? closeHistory() : openHistory()));
el.historyClose.addEventListener("click", () => { closeHistory(); el.historyOpen.focus(); });
el.search.addEventListener("input", onSearchInput);
for (const b of el.modes.querySelectorAll("button")) b.addEventListener("click", () => setMode(b.dataset.mode));
for (const b of el.wActions.querySelectorAll("button")) b.addEventListener("click", () => runTask(b.dataset.task));
el.wDownload.addEventListener("click", () => {
  const id = el.wDownload.dataset.id;
  state.downloads[id] = { state: "queued", id };
  showWriterStatus(state.writer);
  invoke("model_download", { id }).catch((err) => toast(`Couldn't download: ${err}`));
});
el.aiRetry.addEventListener("click", () => {
  showAiStatus({ state: "starting" });
  invoke("ai_retry").catch(() => {}).finally(pollAiStatus);
});
el.search.addEventListener("keydown", (e) => {
  if (e.key === "Escape") { el.search.value = ""; onSearchInput(); }
  if (e.key === "Enter") { el.noteList.querySelector(".item")?.click(); }
});

// ---------- zoom ----------

// The whole window zooms through the webview, like a browser. The level is
// saved by the backend and applied again at the next start.
const ZOOM_STEPS = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2];
const zoom = {
  level: 1,
  listeners: [],
  async set(level, { quiet = false } = {}) {
    try {
      zoom.level = await invoke("set_zoom", { level });
    } catch (err) {
      toast(`Couldn't change the zoom: ${err}`);
      return;
    }
    zoom.listeners.forEach((f) => f(zoom.level));
    if (!quiet) toast(`Zoom ${Math.round(zoom.level * 100)}%`);
  },
  step(dir) {
    const cur = zoom.level;
    const next = dir > 0
      ? ZOOM_STEPS.find((z) => z > cur + 0.001) ?? ZOOM_STEPS.at(-1)
      : ZOOM_STEPS.findLast((z) => z < cur - 0.001) ?? ZOOM_STEPS[0];
    if (next !== cur) zoom.set(next);
  },
  reset() { if (zoom.level !== 1) zoom.set(1); },
};
window.pithpadZoom = zoom;
invoke("zoom_level").then((l) => { zoom.level = l; zoom.listeners.forEach((f) => f(l)); }, () => {});

// Ctrl and the mouse wheel (or a touchpad pinch, which arrives the same way).
let wheelAt = 0;
window.addEventListener("wheel", (e) => {
  if (!e.ctrlKey) return;
  e.preventDefault();
  const now = Date.now();
  if (now - wheelAt < 120) return;
  wheelAt = now;
  zoom.step(e.deltaY < 0 ? 1 : -1);
}, { passive: false });

document.addEventListener("keydown", (e) => {
  const mod = e.ctrlKey || e.metaKey;
  // Zoom: Ctrl + (or Ctrl =), Ctrl -, Ctrl 0. Also the number pad keys.
  if (mod && !e.altKey) {
    if (e.key === "+" || e.key === "=" || e.code === "NumpadAdd") { e.preventDefault(); zoom.step(1); return; }
    if (e.key === "-" || e.key === "_" || e.code === "NumpadSubtract") { e.preventDefault(); zoom.step(-1); return; }
    if (e.key === "0" || e.code === "Numpad0") { e.preventDefault(); zoom.reset(); return; }
  }
  if (mod && e.key.toLowerCase() === "k") { e.preventDefault(); el.search.focus(); el.search.select(); }
  if (mod && e.key.toLowerCase() === "n") { e.preventDefault(); newNote(); }
  if (mod && e.key.toLowerCase() === "s") { e.preventDefault(); if (state.dirty) save(); }
  if (mod && e.shiftKey && e.key.toLowerCase() === "d") { e.preventDefault(); toggleVoice(); }
});

window.addEventListener("beforeunload", () => { if (state.dirty) save(); });
setInterval(updateFooter, 60000);

(async function start() {
  // Subscribe first (and wait for it), then read the current state, so no
  // update can fall between the two.
  try {
    await Promise.all([
      listen("ai-status", (e) => showAiStatus(e.payload)),
      listen("writer-status", (e) => showWriterStatus(e.payload)),
      listen("writer-output", (e) => onWriterOutput(e.payload)),
      listen("model-download", (e) => onModelDownload(e.payload)),
      listen("note-captured", () => Promise.all([refreshList(), refreshTags()])),
      listen("open-note", (e) => openCaptured(e.payload)),
    ]);
  } catch { /* status is polled below */ }
  pollAiStatus();
  invoke("writer_status").then(showWriterStatus, () => {});
  await Promise.all([refreshTags(), refreshList(), refreshTrashCount()]);
  const first = el.noteList.querySelector(".item");
  if (first) await openNote(Number(first.dataset.id));
})();
