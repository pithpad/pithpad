// Preview-only stand-in for the Rust commands, used when ui/index.html is
// opened in a normal browser (no Tauri). The real app never loads this:
// window.__TAURI__ exists there and app.js uses it instead.
// Notes live in memory and vanish on reload. Search is a plain word match,
// not FTS5; it exists so the UI can be looked at and clicked through.
"use strict";

if (!window.__TAURI__) {
  const day = 86400000;
  const now = Date.now();
  let nextId = 1;
  const notes = [];
  const add = (title, body, tags, ago, pinned = false) =>
    notes.push({ id: nextId++, title, body, tags: [...tags].sort(), pinned, created_at: now - ago, updated_at: now - ago });

  add("Welcome to Pithpad", "Pithpad keeps every note in one SQLite file on this computer.\n\n## Try it\n- Write anything. It saves as you type.\n- Add tags in the bar above, like #ideas or #work.\n- Press Ctrl+K and search: words match as you type.", ["start"], 3 * day);
  add("Offline sync kickoff", "Met with Sara and Imran to scope sync for the desktop app. Notes stay in one local SQLite file; sync is optional and must never block typing.\n\n## Decisions\n- Keep everything on the device.\n- Conflicts: last write wins per note for v1.", ["meeting", "rust"], 120000, true);
  add("candle vs llama.cpp notes", "Qwen 0.5B Q4 gave usable speed on the ThinkPad. SmolLM2-135M was quicker but its summaries were thin.", ["rust"], day + 3600000);
  add("Weekend groceries", "eggs, coffee, oat milk, bread", [], 4 * day);

  const S = "\u0002", E = "\u0003";
  const norm = (t) => t.trim().replace(/^#+/, "").toLowerCase().replace(/[^\p{L}\p{N}_\-/]/gu, "").slice(0, 40);
  const normAll = (ts) => [...new Set((ts || []).map(norm).filter(Boolean))].sort();
  const find = (id) => {
    const n = notes.find((x) => x.id === id);
    if (!n) throw `note ${id} not found`;
    return n;
  };
  const preview = (body) => {
    const flat = body.split("\n").map((l) => l.trim().replace(/^[#\-*> ]+/, "")).filter(Boolean).join(" ");
    return flat.length > 140 ? flat.slice(0, 140) + "…" : flat;
  };
  const summary = (n) => ({ id: n.id, title: n.title, preview: preview(n.body), tags: n.tags, pinned: n.pinned, updated_at: n.updated_at });
  const order = (a, b) => (b.pinned - a.pinned) || (b.updated_at - a.updated_at) || (b.id - a.id);
  const markIn = (text, terms) =>
    terms.reduce((s, t) => s.replace(new RegExp(`(${t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\w*)`, "gi"), `${S}$1${E}`), text);
  const clone = (x) => JSON.parse(JSON.stringify(x));
  const live = () => notes.filter((n) => !n.deleted_at);
  const versions = []; // { id, note_id, title, body, tags, saved_at, reason }
  let nextVersion = 1;
  const keep = (n, reason) => {
    const last = versions.filter((v) => v.note_id === n.id).at(-1);
    if (last && last.title === n.title && last.body === n.body && last.tags.join() === n.tags.join()) return;
    if (reason === "edit" && last && Date.now() - last.saved_at < 600000) return;
    versions.push({ id: nextVersion++, note_id: n.id, title: n.title, body: n.body, tags: [...n.tags], saved_at: Date.now(), reason });
  };

  const commands = {
    list_notes: ({ tag }) => live().filter((n) => !tag || n.tags.includes(norm(tag))).sort(order).map(summary),
    get_note: ({ id }) => find(id),
    create_note: ({ tags }) => {
      add("", "", normAll(tags), 0);
      return notes[notes.length - 1];
    },
    update_note: ({ id, update }) => {
      const n = find(id);
      const next = {
        title: update.title ?? n.title,
        body: update.body ?? n.body,
        pinned: update.pinned ?? n.pinned,
        tags: update.tags ? normAll(update.tags) : n.tags,
      };
      if (n.deleted_at) throw `note ${id} is in the trash; restore it to edit it`;
      const edited = next.title !== n.title || next.body !== n.body || next.tags.join() !== n.tags.join();
      if (edited) keep(n, "edit");
      Object.assign(n, next);
      if (edited) n.updated_at = Math.max(Date.now(), n.updated_at + 1);
      return n;
    },
    delete_note: ({ id }) => { find(id).deleted_at = Date.now(); return null; },
    list_trash: () => notes.filter((n) => n.deleted_at).sort((a, b) => b.deleted_at - a.deleted_at)
      .map((n) => ({ note: summary(n), deleted_at: n.deleted_at, purge_at: n.deleted_at + 30 * day })),
    restore_note: ({ id }) => { const n = find(id); n.deleted_at = null; return n; },
    delete_forever: ({ id }) => { notes.splice(notes.findIndex((n) => n.id === id && n.deleted_at), 1); return null; },
    empty_trash: () => { const gone = notes.filter((n) => n.deleted_at).length; for (let i = notes.length - 1; i >= 0; i--) if (notes[i].deleted_at) notes.splice(i, 1); return gone; },
    list_versions: ({ id }) => versions.filter((v) => v.note_id === id).reverse()
      .map((v) => ({ id: v.id, saved_at: v.saved_at, reason: v.reason, words: `${v.title} ${v.body}`.split(/\s+/).filter(Boolean).length })),
    get_version: ({ version }) => clone(versions.find((v) => v.id === version)),
    save_version: ({ id, reason }) => { keep(find(id), reason); return null; },
    restore_version: ({ version }) => {
      const v = versions.find((x) => x.id === version);
      const n = find(v.note_id);
      keep(n, "restore");
      Object.assign(n, { title: v.title, body: v.body, tags: [...v.tags], updated_at: Date.now() });
      return n;
    },
    search_notes: ({ query, tag }) => {
      const terms = query.toLowerCase().split(/[^\p{L}\p{N}_]+/u).filter(Boolean);
      if (!terms.length) return [];
      const hay = (n) => (n.title + " " + n.body).toLowerCase();
      return live()
        .filter((n) => (!tag || n.tags.includes(norm(tag))) && terms.every((t) => hay(n).includes(t)))
        .map((n) => ({
          note: summary(n),
          title_marked: markIn(n.title, terms),
          snippet: markIn(preview(n.body), terms),
          score: terms.reduce((s, t) => s + (n.title.toLowerCase().includes(t) ? 5 : 1), 0),
          matched_by: "words",
          similarity: null,
        }))
        .sort((a, b) => b.score - a.score);
    },
    list_tags: () => {
      const counts = {};
      live().forEach((n) => n.tags.forEach((t) => { counts[t] = (counts[t] || 0) + 1; }));
      return Object.entries(counts).map(([tag, count]) => ({ tag, count })).sort((a, b) => b.count - a.count || a.tag.localeCompare(b.tag));
    },
    // No model in the browser: "related" is shared tags, scored made-up.
    related_notes: ({ id }) => {
      const me = find(id);
      return notes
        .filter((n) => n.id !== id && n.tags.some((t) => me.tags.includes(t)))
        .map((n, i) => ({ note: summary(n), similarity: 0.62 - i * 0.07 }));
    },
    ai_status: () => ({ state: "ready", indexed: notes.length, total: notes.length, model: "all-MiniLM-L6-v2" }),
    ai_retry: () => null,
    // The browser has no model: canned drafts, streamed word by word.
    writer_status: () => ({ state: "ready", model: "Qwen2.5-0.5B" }),
    // Questions: notes sharing a word with the question, a canned answer.
    ask_notes: ({ question }) => {
      const job = ++lastJob;
      const words = question.toLowerCase().match(/[a-z0-9]{4,}/g) || [];
      const hits = notes.filter((n) => words.some((w) => `${n.title} ${n.body}`.toLowerCase().includes(w))).slice(0, 4);
      const sources = hits.map((n) => ({ note: summary(n), excerpt: n.body.slice(0, 300), similarity: 0.5 }));
      setTimeout(() => emit("writer-output", { kind: "sources", job, sources, total_notes: notes.length }), 150);
      const first = hits[0] ? (hits[0].body.split(/(?<=[.!?])\s/)[0] || hits[0].body) : "";
      const text = hits.length ? `Your note says: ${first}` : "No note matches this question.";
      setTimeout(() => {
        const enc = new TextEncoder();
        const citations = hits.length ? [{ start: 0, end: enc.encode(text).length, source: 0, quote_start: 0, quote_end: enc.encode(first).length }] : [];
        emit("writer-output", { kind: "done", job, note_id: null, task: null, text, tags: [], citations, truncated: false, stopped: false, tokens: 20, seconds: 0.6, model: hits.length ? "Qwen2.5-0.5B" : "" });
      }, 700);
      return job;
    },
    settings_overview: () => ({
      settings: mockSettings,
      writing_models: [
        { id: "qwen-0.5", name: "Qwen2.5-0.5B", about: "The default. Quick, and good enough for most notes.", bytes: 498e6, downloaded: true, on_disk: 498e6 },
        { id: "qwen-1.5", name: "Qwen2.5-1.5B", about: "Fuller summaries and better titles, at about two thirds of the speed.", bytes: 1124e6, downloaded: false, on_disk: 0 },
      ],
      search_models: [
        { id: "minilm", name: "all-MiniLM-L6-v2", about: "English. Small and quick.", bytes: 91e6, downloaded: true, on_disk: 91e6 },
        { id: "e5", name: "multilingual-e5-small", about: "About 100 languages. Slower to index.", bytes: 488e6, downloaded: false, on_disk: 0 },
      ],
      speech_models: [{ id: "tinyasr-en", name: "TinyASR English", about: "English, with punctuation. About 100 MB of memory while in use.", bytes: 35.3e6, downloaded: window.__PITHPAD_MOCK__.speech !== false, on_disk: 0 }],
      threads: 8, cpus: 16, default_threads: 8, memory_available: 6.1e9,
      models_dir: "browser preview", notes_file: "browser preview (nothing is saved)",
      models_bytes: 589e6, notes_bytes: 0, downloads: [],
    }),
    settings_update: ({ patch }) => {
      for (const [k, v] of Object.entries(patch)) if (v !== undefined) mockSettings[k] = k === "threads" && v === 0 ? null : v;
      return mockSettings;
    },
    // The browser preview zooms the page itself.
    set_zoom: ({ level }) => {
      mockZoom = Math.min(2, Math.max(0.5, Math.round(level * 100) / 100));
      document.documentElement.style.zoom = mockZoom;
      return mockZoom;
    },
    zoom_level: () => mockZoom,
    model_download: () => { throw "Downloads need the desktop app."; },
    model_cancel: () => null,
    reindex_notes: () => null,
    delete_models: () => { throw "Nothing to delete in the browser preview."; },
    open_folder: () => { throw "Folders open in the desktop app only."; },
    writer_stop: ({ job }) => { stopped.add(job); return null; },
    writer_run: ({ id, task }) => {
      const job = ++lastJob;
      const n = find(id);
      const text = task === "summary"
        ? `${n.title || "This note"} in short: ${n.body.split(/(?<=[.!?])\s/)[0] || n.body}`.slice(0, 220)
        : task === "title" ? (n.body.split(/\s+/).slice(0, 4).join(" ") || "Untitled thoughts")
        : "";
      const tags = task === "tags" ? ["draft", "ideas"].filter((t) => !n.tags.includes(t)) : [];
      const words = text.split(/(?=\s)/);
      let i = 0;
      const step = () => {
        if (task === "summary" && i < words.length && !stopped.has(job)) {
          emit("writer-output", { kind: "text", job, text: words[i++] });
          return setTimeout(step, 60);
        }
        emit("writer-output", { kind: "done", job, note_id: id, task, text: task === "tags" ? tags.join(" ") : text, tags, citations: [], truncated: false, stopped: stopped.has(job), tokens: words.length, seconds: words.length * 0.06, model: "Qwen2.5-0.5B" });
      };
      setTimeout(step, 300);
      return job;
    },
    writer_rewrite: ({ id, task, text }) => {
      const job = ++lastJob;
      const out = task === "list"
        ? text.split(/(?<=[.!?])\s+/).filter(Boolean).map((s) => `- ${s}`).join("\n")
        : text.replace(/^./, (c) => c.toUpperCase()).replace(/\bi\b/g, "I");
      setTimeout(() => emit("writer-output", { kind: "done", job, note_id: id, task, text: out, tags: [], citations: [], truncated: false, stopped: false, tokens: out.split(/\s+/).length, seconds: 0.8, model: "Qwen2.5-0.5B" }), 300);
      return job;
    },
  };
  let lastJob = 0;
  let mockZoom = 1;
  const mockSettings = { writing_model: "qwen-0.5", search_model: "minilm", threads: null, load_on_first_use: true, free_when_idle: true, capture_shortcut: "CommandOrControl+Shift+Space", keep_running: true, last_speed: { model: "Qwen2.5-0.5B", tokens_per_second: 38, threads: 8 } };
  const stopped = new Set();
  const listeners = {};
  const emit = (name, payload) => (listeners[name] || []).forEach((cb) => cb({ payload }));

  // Pasted images live as blob URLs until reload.
  const images = new Map();
  commands.save_image = (bytes) => {
    const src = `images/mock-${images.size + 1}.png`;
    images.set(src, URL.createObjectURL(new Blob([bytes])));
    return src;
  };

  // Quick capture: a rough stand-in for pithpad_core::split_capture.
  commands.capture_save = ({ text }) => {
    const tags = [];
    const lines = text.split("\n").map((l) => l.replace(/(^|\s)#([\p{L}][\p{L}\p{N}_/-]*)(?=\s|$)/gu, (_, sp, t) => { tags.push(t); return ""; }).trimEnd());
    const kept = lines.filter((l, i) => l.trim() || !text.split("\n")[i].trim());
    while (kept.length && !kept[0].trim()) kept.shift();
    const title = (kept.shift() || "").replace(/^#+\s*/, "").trim();
    const body = kept.join("\n").trim();
    if (!title && !body) throw "Nothing to save yet.";
    add(title, body, normAll(tags), 0);
    const note = notes[notes.length - 1];
    emit("note-captured", note.id);
    return note;
  };
  // Voice typing: a canned sentence, word by word, until stopped.
  let speaking = null;
  commands.dictation_status = () => ({ id: "tinyasr-en", bytes: 35.3e6, downloaded: window.__PITHPAD_MOCK__.speech !== false });
  commands.dictation_start = ({ job }) => {
    const words = "Remember to ask Sara about the sync plan before Friday.".split(" ");
    let n = 0;
    const say = (m) => emit("dictation", { job, ...m });
    setTimeout(() => say({ kind: "listening" }), 50);
    const timer = setInterval(() => {
      n++;
      if (n > words.length) { say({ kind: "text", text: words.join(" "), open: "" }); n = 0; }
      else say({ kind: "text", text: "", open: words.slice(0, n).join(" ") });
    }, 120);
    speaking = { job, end: () => { clearInterval(timer); if (n) say({ kind: "text", text: words.slice(0, n).join(" "), open: "" }); say({ kind: "done" }); } };
    return null;
  };
  commands.dictation_stop = ({ job }) => { if (speaking?.job === job) { const s = speaking; speaking = null; setTimeout(s.end, 60); } return null; };
  commands.capture_close = () => { window.__PITHPAD_MOCK__.closed = (window.__PITHPAD_MOCK__.closed || 0) + 1; return null; };
  commands.capture_open_note = ({ id }) => { emit("open-note", id); return null; };
  commands.capture_info = () => ({ wayland: true, command: "pithpad --capture", tray: true, mac: false });

  window.__PITHPAD_MOCK__ = {
    images,
    async invoke(cmd, args = {}) {
      if (!commands[cmd]) throw `unknown command ${cmd}`;
      return clone(commands[cmd](args));
    },
    async listen(name, cb) { (listeners[name] ||= []).push(cb); return () => {}; },
  };
}
