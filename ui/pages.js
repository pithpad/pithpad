// The two pages that replace the note list and editor: Ask your notes, and
// Models & settings. Uses the helpers and state from app.js.
"use strict";

const pg = {
  layout: document.querySelector(".layout"),
  navAsk: $("nav-ask"), navSettings: $("nav-settings"),
  ask: $("ask-page"), settings: $("settings-page"),
  // Ask
  askEmpty: $("ask-empty"), askTurn: $("ask-turn"), askQuestion: $("ask-question"),
  askPast: $("ask-past"), askNew: $("ask-new"),
  askAnswer: $("ask-answer"), askStop: $("ask-stop"), askSave: $("ask-save"), askCopy: $("ask-copy"),
  askForm: $("ask-form"), askInput: $("ask-input"), askGo: $("ask-go"), askMeta: $("ask-meta"),
  askNeed: $("ask-need"), sources: $("sources"), sourcesCount: $("sources-count"),
  sourceList: $("source-list"), also: $("also"), alsoList: $("also-list"),
  // Settings
  writingModels: $("writing-models"), searchModels: $("search-models"), speechModels: $("speech-models"),
  mem: $("mem"), memNeed: $("mem-need"), memFree: $("mem-free"), memBar: $("mem-bar"),
  threads: $("threads"), threadsValue: $("threads-value"), threadsMax: $("threads-max"), threadsNote: $("threads-note"),
  lazyLoad: $("lazy-load"), freeIdle: $("free-idle"),
  modelsPath: $("models-path"), modelsSize: $("models-size"), notesPath: $("notes-path"), notesSize: $("notes-size"),
  zoomIn: $("zoom-in"), zoomOut: $("zoom-out"), zoomReset: $("zoom-reset"), zoomValue: $("zoom-value"),
  shortcut: $("shortcut"), shortcutOff: $("shortcut-off"), shortcutNote: $("shortcut-note"),
  desktopKey: $("desktop-key"), captureCommand: $("capture-command"), copyCommand: $("copy-command"),
  keepRunning: $("keep-running"), trayNote: $("tray-note"),
  openModels: $("open-models"), reindex: $("reindex"), deleteModels: $("delete-models"),
};

let view = "notes";

function showView(next) {
  if (view === next) return;
  view = next;
  pg.layout.classList.toggle("page-view", next !== "notes");
  pg.ask.hidden = next !== "ask";
  pg.settings.hidden = next !== "settings";
  pg.navAsk.setAttribute("aria-current", String(next === "ask"));
  pg.navSettings.setAttribute("aria-current", String(next === "settings"));
  el.allNotes.setAttribute("aria-current", String(next === "notes" && !state.tag && !state.trash));
  el.navTrash.setAttribute("aria-current", String(next === "notes" && state.trash));
  if (next === "ask") { renderAskNeed(); pg.askInput.focus(); }
  if (next === "settings") refreshSettings();
  if (next !== "notes") flushSave();
}
window.showView = showView;

function bytes(n) {
  if (n >= 1e9) return `${(n / 1e9).toFixed(1)} GB`;
  if (n >= 1e6) return `${Math.round(n / 1e6)} MB`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} KB`;
  return `${n} B`;
}

function home(path) { return path.replace(/^\/home\/[^/]+/, "~").replace(/^\/Users\/[^/]+/, "~"); }

// ---------- Ask your notes ----------

const ask = {
  job: null,        // { id, question, text, sources, total }
  last: null,       // the finished answer, for Save and Copy
  past: [],         // earlier answers in this conversation, oldest first
};

// A conversation keeps earlier questions on the page. Each question is still
// answered on its own: in testing, both writing models answered follow-ups
// such as "by when?" worse when shown the earlier turns.

/** Moves the finished answer up into the conversation above. */
function archiveLast() {
  const t = ask.last;
  if (!t) return;
  ask.past.push(t);
  ask.last = null;
  const div = document.createElement("div");
  div.className = "turn past";
  div.innerHTML = `<div class="q-block"><span class="meta">You asked</span><p class="question"></p></div>
    <div class="a-block"><div class="answer"></div></div>
    <div class="ask-actions"></div>`;
  div.querySelector(".question").textContent = t.question;
  const show = () => {
    for (const d of pg.askPast.children) d.classList.toggle("showing", d === div);
    renderSources(t.sources, t.citations, t.total);
  };
  renderAnswer(t.text, t.citations || [], t.sources, div.querySelector(".answer"), show);
  if (t.sources.length) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "btn small";
    b.textContent = "Show its sources";
    b.addEventListener("click", show);
    div.querySelector(".ask-actions").append(b);
  }
  pg.askPast.append(div);
}

function newConversation() {
  if (ask.job) return;
  ask.past = [];
  ask.last = null;
  pg.askPast.replaceChildren();
  pg.askTurn.hidden = true;
  pg.askEmpty.hidden = false;
  pg.sources.hidden = true;
  pg.askNew.hidden = true;
  pg.askMeta.textContent = "Reads the 4 closest notes · nothing leaves this computer";
  setAskBusy(false);
  pg.askInput.focus();
}

/** Explains what's missing before a question can be answered. */
function renderAskNeed() {
  const w = state.writer;
  let msg = "";
  if (w.state === "missing") msg = `Answers need the writing model (${w.model}, ${mb(w.bytes)} MB).`;
  else if (state.ai.state !== "ready" && state.ai.state !== "indexing") msg = "Waiting for the search model to get ready…";
  pg.askNeed.replaceChildren();
  pg.askNeed.hidden = !msg;
  if (!msg) return;
  const span = document.createElement("span");
  span.textContent = msg;
  pg.askNeed.append(span);
  if (w.state === "missing") {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "btn small";
    b.textContent = "Open settings";
    b.addEventListener("click", () => showView("settings"));
    pg.askNeed.append(b);
  }
}

function setAskBusy(busy) {
  pg.askGo.disabled = busy;
  pg.askStop.hidden = !busy;
  // An answer worth keeping cites something; "Your notes don't say" isn't.
  const turns = [...ask.past, ask.last].filter(Boolean);
  pg.askSave.hidden = busy || !turns.some((t) => t.citations?.length);
  pg.askSave.textContent = turns.length > 1 ? "Save conversation as a note" : "Save as a note";
  pg.askCopy.hidden = busy || !ask.last?.text;
  pg.askNew.hidden = !turns.length && !busy;
  pg.askNew.disabled = busy;
}

async function submitQuestion(e) {
  e.preventDefault();
  const question = pg.askInput.value.trim();
  if (!question || ask.job) return;
  if (state.writer.state === "missing") { renderAskNeed(); return; }
  archiveLast();
  for (const d of pg.askPast.children) d.classList.remove("showing");
  ask.job = { id: null, question, text: "", sources: [], total: 0, early: [] };
  pg.askEmpty.hidden = true;
  pg.askTurn.hidden = false;
  pg.askQuestion.textContent = question;
  pg.askAnswer.textContent = "";
  pg.askAnswer.classList.add("streaming");
  pg.sources.hidden = true;
  pg.askMeta.textContent = "Finding the closest notes…";
  pg.askInput.value = "";
  setAskBusy(true);
  const job = ask.job;
  try {
    job.id = await invoke("ask_notes", { question });
    // When the model is already loaded, the first events can arrive before
    // the job id does: replay the ones that belong to this question.
    for (const out of job.early.splice(0)) if (out.job === job.id && ask.job === job) window.onAskOutput(out);
  } catch (err) {
    finishAsk();
    pg.askAnswer.textContent = `Couldn't ask: ${err}`;
  }
}

function finishAsk() {
  ask.job = null;
  pg.askAnswer.classList.remove("streaming");
  setAskBusy(false);
}

/** Handles `writer-output` for a question; returns true when it was one. */
window.onAskOutput = function onAskOutput(out) {
  const job = ask.job;
  if (!job) return false;
  if (job.id == null) { job.early.push(out); return false; } // kept until the id is known
  if (out.job !== job.id) return false;
  switch (out.kind) {
    case "sources":
      job.sources = out.sources;
      job.total = out.total_notes;
      renderSources(job.sources, null, job.total);
      pg.askMeta.textContent = out.sources.length
        ? `Reading ${out.sources.length} ${out.sources.length === 1 ? "note" : "notes"}…`
        : "No note is close to this question.";
      break;
    case "text":
      job.text += out.text;
      pg.askAnswer.textContent = job.text;
      pg.askMeta.textContent = "Writing… press Stop to end early";
      break;
    case "done":
      finishAsk();
      ask.last = { question: job.question, text: out.text, sources: job.sources, citations: out.citations, total: job.total };
      renderAnswer(out.text, out.citations, job.sources, pg.askAnswer, () => {
        for (const d of pg.askPast.children) d.classList.remove("showing");
        renderSources(job.sources, out.citations, job.total);
      });
      renderSources(job.sources, out.citations, job.total);
      setAskBusy(false);
      pg.askMeta.textContent = out.model
        ? [
            `${out.model} · ${out.tokens} tokens in ${out.seconds.toFixed(1)} s`,
            out.stopped ? "stopped early" : null,
            `read ${job.sources.length} closest ${job.sources.length === 1 ? "note" : "notes"}`,
            ask.past.length ? "answered on its own, without the questions above" : null,
            "nothing leaves this computer",
          ].filter(Boolean).join(" · ")
        : "Try other words, or check the note is saved.";
      break;
    case "error": {
      finishAsk();
      pg.askAnswer.textContent = "";
      const p = document.createElement("span");
      p.className = "note-line";
      p.textContent = out.message;
      pg.askAnswer.append(p);
      pg.askMeta.textContent = "";
      renderAskNeed();
      break;
    }
  }
  return true;
};

/** Numbers cited sources 1, 2, … in the order the answer first cites them. */
function citeNumbers(citations) {
  const order = new Map();
  for (const c of citations || []) if (!order.has(c.source)) order.set(c.source, order.size + 1);
  return order;
}

/** Writes an answer into `target`, with its citation marks. `showSources`
 *  puts this answer's sources in the panel before a mark scrolls to one. */
function renderAnswer(text, citations, sources, target, showSources) {
  const nums = citeNumbers(citations);
  // Byte offsets from Rust → string positions: encode once, slice bytes.
  const at = byteToIndex(text);
  // Shown without Markdown marks; Copy and "Save as a note" keep them.
  const show = displayChars(text);
  const plain = (from, to) => show.slice(at(from), at(to)).join("");
  const frag = document.createDocumentFragment();
  let done = 0;
  for (const c of [...citations].sort((a, b) => a.end - b.end)) {
    if (c.end < done) continue;
    frag.append(plain(done, c.end));
    const a = document.createElement("a");
    a.className = "cite";
    a.href = `#src-${c.source}`;
    a.textContent = nums.get(c.source);
    a.title = `From “${sources[c.source]?.note.title || "Untitled"}”`;
    a.addEventListener("click", (e) => {
      e.preventDefault();
      showSources?.();
      document.getElementById(`src-${c.source}`)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
      document.getElementById(`src-${c.source}`)?.focus({ preventScroll: true });
    });
    frag.append(a);
    done = c.end;
  }
  frag.append(plain(done, Infinity));
  target.replaceChildren(frag);
}

/** Source cards. Before the answer is done (`citations` null) every note
 *  read is shown plainly; after, cited notes come first with their quoted
 *  sentences marked, and the rest are listed as "also read". */
function renderSources(sources, citations, total) {
  pg.sources.hidden = !sources.length;
  pg.sourceList.replaceChildren();
  const nums = citeNumbers(citations);
  const cited = citations ? sources.map((s, i) => i).filter((i) => nums.has(i)).sort((a, b) => nums.get(a) - nums.get(b)) : sources.map((s, i) => i);
  for (const i of cited) {
    const s = sources[i];
    const b = document.createElement("button");
    b.type = "button";
    b.className = "source" + (citations ? "" : " reading");
    b.id = `src-${i}`;
    const quotes = (citations || []).filter((c) => c.source === i);
    b.innerHTML = `<span class="head"><span class="n">${citations ? nums.get(i) : ""}</span><span class="t"></span><span class="meta"></span></span><span class="x"></span>`;
    b.querySelector(".t").textContent = s.note.title.trim() || "Untitled";
    b.querySelector(".meta").textContent = when(s.note.updated_at);
    b.querySelector(".x").append(markQuotes(s.excerpt, quotes));
    b.addEventListener("click", () => { showView("notes"); openNote(s.note.id); });
    pg.sourceList.append(b);
  }
  const rest = citations ? sources.filter((s, i) => !nums.has(i)) : [];
  pg.also.hidden = !rest.length;
  pg.alsoList.textContent = rest.map((s) => s.note.title.trim() || "Untitled").join(" · ");
  pg.sourcesCount.textContent = citations && total && nums.size ? `${nums.size} of ${total} notes` : "";
  pg.also.querySelector(".meta").textContent = citations && !nums.size ? "Read, nothing quoted" : "Also read, not quoted";
}

/**
 * Turns UTF-8 byte offsets, as the Rust side reports them, into string
 * indexes, in one pass over the text. Offsets past the end give the length.
 */
function byteToIndex(text) {
  const index = new Map([[0, 0]]);
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.codePointAt(i);
    bytes += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
    if (c > 0xffff) i++; // the second half of a surrogate pair
    index.set(bytes, i + 1);
  }
  return (byte) => {
    let b = Math.min(byte, bytes);
    while (!index.has(b)) b--; // inside a character: round down
    return index.get(b);
  };
}

/**
 * What to show for each character of a Markdown excerpt: the character, a
 * replacement ("•" for a bullet, "☑" for a ticked item) or "" to hide a mark
 * such as ** or the (url) of a link. Positions stay the same as in the note,
 * so the quoted ranges still land on the right words.
 */
function displayChars(text) {
  const show = Array.from(text, () => null).map((_, i) => text[i]);
  const hide = (a, b) => { for (let k = a; k < b; k++) show[k] = ""; };
  let inFence = false;
  let start = 0;
  for (const line of text.split("\n")) {
    const end = start + line.length;
    const t = line.trim();
    if (t.startsWith("```") || t.startsWith("~~~")) { inFence = !inFence; hide(start, end); start = end + 1; continue; }
    if (inFence) { start = end + 1; continue; }
    if (/^([-*_])\s*(\1\s*){2,}$/.test(t)) { hide(start, end); start = end + 1; continue; }
    let i = start;
    while (i < end && /\s/.test(text[i])) i++;
    hide(start, i);
    for (;;) {
      const rest = text.slice(i, end);
      let m;
      if ((m = /^#{1,6}\s+/.exec(rest)) || (m = /^>\s?/.exec(rest))) { hide(i, i + m[0].length); i += m[0].length; continue; }
      if ((m = /^[-*+]\s+\[([ xX])\]\s+/.exec(rest))) {
        hide(i, i + m[0].length);
        show[i] = m[1] === " " ? "☐ " : "☑ ";
        i += m[0].length;
        break;
      }
      if ((m = /^[-*+]\s+/.exec(rest))) { hide(i, i + m[0].length); show[i] = "• "; i += m[0].length; continue; }
      break;
    }
    inlineMarks(text, show, i, end);
    start = end + 1;
  }
  return show;
}

/** Hides inline marks between a and b: **, ~~, `, *em*, _em_, links, escapes. */
function inlineMarks(text, show, a, b) {
  const space = (ch) => ch === undefined || /\s/.test(ch);
  const word = (ch) => ch !== undefined && /[\p{L}\p{N}]/u.test(ch);
  for (let i = a; i < b; i++) {
    const c = text[i];
    const prev = i > a ? text[i - 1] : undefined;
    const next = i + 1 < b ? text[i + 1] : undefined;
    if (c === "\\" && next && /[!-\/:-@[-`{-~]/.test(next)) { show[i] = ""; i++; continue; }
    if (c === "[" || (c === "!" && next === "[")) {
      const open = c === "!" ? i + 1 : i;
      const close = text.indexOf("]", open + 1);
      if (close > 0 && close < b && text[close + 1] === "(") {
        const paren = text.indexOf(")", close + 2);
        if (paren > 0 && paren < b) {
          for (let k = i; k <= open; k++) show[k] = "";
          for (let k = close; k <= paren; k++) show[k] = "";
          i = open; // the link text is still checked for marks
          continue;
        }
      }
    }
    if (c === "`") { show[i] = ""; continue; }
    if ((c === "*" || c === "~") && next === c) { show[i] = show[i + 1] = ""; i++; continue; }
    if (c === "*" || c === "_") {
      const mark = c === "_"
        ? !(word(prev) && word(next)) && space(prev) !== space(next)
        : space(prev) !== space(next);
      if (mark) show[i] = "";
    }
  }
}

/** The excerpt as plain text, with the quoted byte ranges marked. */
function markQuotes(text, quotes) {
  const at = byteToIndex(text);
  const show = displayChars(text);
  const ranges = quotes.map((q) => [at(q.quote_start), at(q.quote_end)]).sort((x, y) => x[0] - y[0]);
  const frag = document.createDocumentFragment();
  // Blank lines left by hidden marks (a code fence) collapse to one.
  const flush = (str, marked) => {
    if (!str) return;
    if (marked) { const m = document.createElement("mark"); m.textContent = str; frag.append(m); } else frag.append(str);
  };
  let done = 0;
  for (const [a, b] of ranges) {
    if (a < done) continue;
    flush(show.slice(done, a).join(""), false);
    flush(show.slice(a, b).join("").trim(), true);
    done = b;
  }
  flush(show.slice(done).join("").replace(/\n{3,}/g, "\n\n"), false);
  return frag;
}

/** One answer as Markdown, with the notes it cites listed under it. */
function answerMarkdown(t) {
  const nums = citeNumbers(t.citations);
  const cited = [...nums.entries()].sort((a, b) => a[1] - b[1]).map(([i, n]) => `${n}. ${t.sources[i].note.title.trim() || "Untitled"}`);
  return `${t.text}${cited.length ? `\n\nSources:\n${cited.join("\n")}` : ""}`;
}

/** Saves the answer, or the whole conversation, as a note. */
async function saveAnswer() {
  const turns = [...ask.past, ask.last].filter(Boolean);
  if (!turns.length) return;
  const body = turns.length === 1
    ? answerMarkdown(turns[0])
    : turns.map((t) => `## ${t.question}\n\n${answerMarkdown(t)}`).join("\n\n");
  const note = await call("create_note", { tags: ["answer"] });
  await call("update_note", { id: note.id, update: { title: turns[0].question, body } });
  await Promise.all([refreshList(), refreshTags()]);
  toast("Saved as a note");
}

pg.askForm.addEventListener("submit", submitQuestion);
pg.askNew.addEventListener("click", newConversation);
pg.askStop.addEventListener("click", () => { if (ask.job?.id != null) invoke("writer_stop", { job: ask.job.id }).catch(() => {}); });
pg.askSave.addEventListener("click", () => saveAnswer().catch((err) => toast(`Couldn't save: ${err}`)));
pg.askCopy.addEventListener("click", async () => {
  try { await navigator.clipboard.writeText(ask.last.text); toast("Copied"); } catch { toast("Couldn't copy"); }
});
pg.navAsk.addEventListener("click", () => showView("ask"));
pg.navSettings.addEventListener("click", () => showView("settings"));
el.allNotes.addEventListener("click", () => showView("notes"));
setAskBusy(false);
pg.askStop.hidden = true;

// ---------- Models & settings ----------

let overview = null;
let deleteArmed = false;

async function refreshSettings() {
  captureInfo = await invoke("capture_info").catch(() => captureInfo);
  try { overview = await invoke("settings_overview"); } catch (err) { toast(`Couldn't read settings: ${err}`); return; }
  for (const ev of overview.downloads) state.downloads[ev.id] = ev;
  renderSettings();
}

function renderSettings() {
  if (!overview) return;
  const o = overview, s = o.settings;
  renderChoices(pg.writingModels, o.writing_models, s.writing_model, "writing");
  renderChoices(pg.searchModels, o.search_models, s.search_model, "search");
  // One model so far, so it is simply the one in use.
  renderChoices(pg.speechModels, o.speech_models, o.speech_models[0]?.id, "speech");

  const chosen = o.writing_models.find((m) => m.id === s.writing_model);
  pg.mem.hidden = !(o.memory_available && chosen);
  if (o.memory_available && chosen) {
    pg.memNeed.textContent = bytes(chosen.bytes);
    pg.memFree.textContent = bytes(o.memory_available);
    pg.memBar.style.width = `${Math.min(100, (chosen.bytes / o.memory_available) * 100)}%`;
  }

  const wanted = s.threads ?? o.default_threads;
  pg.threads.max = o.cpus;
  pg.threads.value = wanted;
  pg.threadsValue.textContent = wanted;
  pg.threadsMax.textContent = o.cpus;
  const notes = [];
  if (wanted !== o.threads) notes.push(`Applies the next time Pithpad starts (now ${o.threads})`);
  else if (s.threads == null) notes.push(`Automatic: half the CPUs, at most 8`);
  if (s.last_speed) notes.push(`Last measured: ${Math.round(s.last_speed.tokens_per_second)} tokens per second with ${s.last_speed.threads} threads (${s.last_speed.model})`);
  pg.threadsNote.textContent = notes.join(" · ");

  renderCapture(s);
  pg.lazyLoad.checked = s.load_on_first_use;
  pg.freeIdle.checked = s.free_when_idle;

  pg.modelsPath.textContent = home(o.models_dir);
  pg.modelsPath.title = o.models_dir;
  pg.modelsSize.textContent = bytes(o.models_bytes);
  pg.notesPath.textContent = home(o.notes_file);
  pg.notesPath.title = o.notes_file;
  pg.notesSize.textContent = bytes(o.notes_bytes);
}

function renderChoices(box, models, current, kind) {
  box.replaceChildren(...models.map((m) => {
    const label = document.createElement("label");
    label.className = "choice" + (m.id === current ? " current" : "");
    const dl = state.downloads[m.id];
    const busy = dl && (dl.state === "downloading" || dl.state === "queued");

    const radio = document.createElement("input");
    radio.type = "radio";
    radio.name = `${kind}-model`;
    radio.checked = m.id === current;
    radio.disabled = !m.downloaded;
    radio.addEventListener("change", () => chooseModel(kind, m));

    const what = document.createElement("span");
    what.className = "what";
    const name = document.createElement("span");
    name.className = "strong";
    name.textContent = m.name;
    const about = document.createElement("span");
    about.className = "muted";
    about.textContent = m.about + (kind === "search" && m.id === current ? indexNote() : "")
      + (kind === "search" && m.id !== current && m.downloaded ? " Choosing it re-indexes every note once." : "");
    what.append(name, about);
    if (busy) {
      const prog = document.createElement("span");
      prog.className = "prog";
      const pct = dl.total ? Math.min(100, (dl.done / dl.total) * 100) : 0;
      prog.innerHTML = `<span class="bar"><span style="width:${pct}%"></span></span><span class="meta num"></span>`;
      prog.querySelector(".meta").textContent = dl.total ? `${bytes(dl.done)} of ${bytes(dl.total)}` : "Waiting…";
      what.append(prog);
    }

    const size = document.createElement("span");
    size.className = "size num";
    size.textContent = bytes(m.bytes);

    const act = document.createElement("span");
    act.className = "act";
    if (m.id === current && m.downloaded) {
      act.innerHTML = `<span class="state">In use</span>`;
    } else if (busy) {
      act.append(button("Cancel", () => invoke("model_cancel", { id: m.id })));
    } else if (!m.downloaded) {
      act.append(button(m.on_disk > 0 ? "Resume" : "Download", () => {
        state.downloads[m.id] = { state: "queued", id: m.id };
        renderSettings();
        invoke("model_download", { id: m.id }).catch((err) => toast(`${err}`));
      }));
    }
    label.append(radio, what, size, act);
    return label;
  }));
}

function button(text, onClick) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "btn small";
  b.textContent = text;
  b.addEventListener("click", (e) => { e.preventDefault(); onClick(); });
  return b;
}

function indexNote() {
  const st = state.ai;
  if (st.state === "ready") return ` ${st.indexed} of ${st.total} notes indexed.`;
  if (st.state === "indexing") return ` Indexing: ${st.indexed} of ${st.total}.`;
  if (st.state === "loading" || st.state === "downloading") return " Loading…";
  return "";
}

async function update(patch) {
  try {
    overview.settings = await invoke("settings_update", { patch });
  } catch (err) {
    toast(`${err}`);
  }
  await refreshSettings();
}

function chooseModel(kind, m) {
  update(kind === "writing" ? { writing_model: m.id } : { search_model: m.id });
  if (kind === "search") toast(`Switching search to ${m.name}; notes re-index in the background`);
}

pg.threads.addEventListener("input", () => { pg.threadsValue.textContent = pg.threads.value; });
pg.threads.addEventListener("change", () => update({ threads: Number(pg.threads.value) }));
pg.lazyLoad.addEventListener("change", () => update({ load_on_first_use: pg.lazyLoad.checked }));
// Display
function showZoom(level) {
  pg.zoomValue.textContent = `${Math.round(level * 100)}%`;
  pg.zoomOut.disabled = level <= 0.5;
  pg.zoomIn.disabled = level >= 2;
  pg.zoomReset.disabled = level === 1;
}
window.pithpadZoom.listeners.push(showZoom);
showZoom(window.pithpadZoom.level);
pg.zoomIn.addEventListener("click", () => window.pithpadZoom.step(1));
pg.zoomOut.addEventListener("click", () => window.pithpadZoom.step(-1));
pg.zoomReset.addEventListener("click", () => window.pithpadZoom.reset());

pg.freeIdle.addEventListener("change", () => update({ free_when_idle: pg.freeIdle.checked }));
pg.openModels.addEventListener("click", () => invoke("open_folder", { which: "models" }).catch((err) => toast(`${err}`)));
pg.reindex.addEventListener("click", async () => {
  await invoke("reindex_notes").catch((err) => toast(`${err}`));
  toast("Re-indexing every note in the background");
});
pg.deleteModels.addEventListener("click", async () => {
  if (!deleteArmed) {
    deleteArmed = true;
    pg.deleteModels.textContent = "Click again to delete";
    pg.deleteModels.classList.add("confirm");
    setTimeout(() => {
      deleteArmed = false;
      pg.deleteModels.textContent = "Delete models";
      pg.deleteModels.classList.remove("confirm");
    }, 4000);
    return;
  }
  deleteArmed = false;
  pg.deleteModels.textContent = "Delete models";
  pg.deleteModels.classList.remove("confirm");
  try { await invoke("delete_models"); toast("Models deleted. Your notes are untouched."); } catch (err) { toast(`${err}`); }
  refreshSettings();
});

// ---------- Quick capture ----------

let captureInfo = null;
let recording = false;

// "CommandOrControl+Shift+Space" as the keyboard shows it.
function keysText(accel) {
  const mac = captureInfo?.mac;
  return accel.split("+").map((k) => {
    if (k === "CommandOrControl") return mac ? "⌘" : "Ctrl";
    if (k === "Control") return mac ? "⌃" : "Ctrl";
    if (k === "Super") return mac ? "⌘" : "Super";
    if (k === "Alt") return mac ? "⌥" : "Alt";
    if (k === "Shift") return mac ? "⇧" : "Shift";
    return k.replace(/^Key/, "").replace(/^Digit/, "");
  }).join(mac ? "" : " ");
}

// A keydown as Tauri spells a shortcut, or null when it needs more keys.
function accelFrom(e) {
  if (["Control", "Shift", "Alt", "Meta", "OS"].includes(e.key)) return null;
  const mac = captureInfo?.mac;
  const mods = [];
  if (mac ? e.metaKey : e.ctrlKey) mods.push("CommandOrControl");
  if (mac ? e.ctrlKey : e.metaKey) mods.push(mac ? "Control" : "Super");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  // A plain key would fire while typing anywhere: ask for a modifier,
  // except for F-keys.
  const fkey = /^F\d+$/.test(e.code);
  if (!fkey && !mods.some((m) => m !== "Shift")) return null;
  return [...mods, e.code].join("+");
}

function renderCapture(s) {
  if (!recording) {
    pg.shortcut.textContent = s.capture_shortcut ? keysText(s.capture_shortcut) : "Set a shortcut";
    pg.shortcut.title = "Click, then press the keys you want";
  }
  pg.shortcutOff.hidden = !s.capture_shortcut;
  const info = captureInfo ?? {};
  pg.desktopKey.hidden = !info.wayland;
  pg.captureCommand.textContent = info.command ?? "pithpad --capture";
  pg.shortcutNote.textContent = info.wayland
    ? "On Wayland this works only while Pithpad is in front. Use the command below for other apps."
    : "Works from any app while Pithpad is running.";
  pg.keepRunning.checked = s.keep_running;
  pg.trayNote.textContent = s.keep_running && !info.tray
    ? "Your desktop shows no tray icon, so closing the window quits Pithpad."
    : "So the shortcut always works. Open or quit Pithpad from its icon in the system tray.";
}

function stopRecording() {
  recording = false;
  pg.shortcut.classList.remove("recording");
  renderSettings();
}

pg.shortcut.addEventListener("click", () => {
  recording = true;
  pg.shortcut.classList.add("recording");
  pg.shortcut.textContent = "Press the keys…";
});
pg.shortcut.addEventListener("blur", () => { if (recording) stopRecording(); });
pg.shortcut.addEventListener("keydown", async (e) => {
  if (!recording) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") { stopRecording(); return; }
  const accel = accelFrom(e);
  if (!accel) { pg.shortcut.textContent = "Add Ctrl, Alt or ⌘…"; return; }
  recording = false;
  pg.shortcut.classList.remove("recording");
  await update({ capture_shortcut: accel });
});
pg.shortcutOff.addEventListener("click", () => update({ capture_shortcut: "" }));
pg.keepRunning.addEventListener("change", () => update({ keep_running: pg.keepRunning.checked }));
pg.copyCommand.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(pg.captureCommand.textContent);
    toast("Command copied");
  } catch {
    toast("Couldn't copy: select the command and copy it");
  }
});

// Live updates while the page is open.
window.onModelDownloadForPages = (ev) => {
  if (view !== "settings") return;
  if (ev.state === "done" || ev.state === "cancelled" || ev.state === "error") refreshSettings();
  else renderSettings();
};
window.onAiStatusForPages = () => { if (view === "settings") renderSettings(); if (view === "ask") renderAskNeed(); };
window.onWriterStatusForPages = () => { if (view === "ask") renderAskNeed(); };
