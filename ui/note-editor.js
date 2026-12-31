// The note editor: Markdown shown as formatted text (TipTap, in
// vendor/editor.js), a toolbar, a menu over selected text, a "/" menu for
// blocks, and a Markdown source view. app.js uses it like the plain text box
// it replaced: `value`, `focus()`, an "input" event, plus `prepend()`.

(() => {
  const $ = (id) => document.getElementById(id);
  const ui = {
    host: $("md-editor"), toolbar: $("md-toolbar"), block: $("md-block"), tableTools: $("md-table-tools"),
    source: $("md-source"), sourceToggle: $("md-source-toggle"),
    bubble: $("md-bubble"), bubbleTools: document.querySelector("#md-bubble .md-bubble-tools"),
    linkForm: $("md-link-form"), linkUrl: $("md-link-url"), linkRemove: $("md-link-remove"),
    slash: $("md-slash"),
  };
  const listeners = [];
  // The note's text as loaded. Until the body itself is edited, `value`
  // returns it untouched, so a title or tag change never rewrites the body.
  let original = "";
  let edited = false;
  const changed = () => { edited = true; listeners.forEach((f) => f()); };
  let sourceMode = false;

  // ---------- images ----------

  // Notes name images `images/<file>`; the window loads them from the app's
  // pithpad-img protocol (or, in the browser preview, from the mock).
  const tauri = window.__TAURI__?.core;
  const imageSrc = (src) => {
    if (!src?.startsWith("images/")) return src;
    const name = src.slice("images/".length);
    if (tauri) return tauri.convertFileSrc(name, "pithpad-img");
    return window.__PITHPAD_MOCK__?.images?.get(src) ?? src;
  };
  const MAX_IMAGE_MB = 20;
  async function saveImage(file) {
    if (file.size > MAX_IMAGE_MB * 1024 * 1024) throw `That image is too large. Images can be up to ${MAX_IMAGE_MB} MB.`;
    const bytes = new Uint8Array(await file.arrayBuffer());
    // Raw bytes, not JSON: a photo would be megabytes of numbers.
    return (tauri?.invoke ?? window.__PITHPAD_MOCK__.invoke)("save_image", bytes);
  }
  const imagePicker = Object.assign(document.createElement("input"), {
    type: "file", accept: "image/png,image/jpeg,image/gif,image/webp", multiple: true, hidden: true,
  });
  document.body.append(imagePicker);
  imagePicker.addEventListener("change", () => {
    if (imagePicker.files.length) md.addImages(imagePicker.files);
    imagePicker.value = "";
  });

  const md = PithpadEditor.createEditor({
    element: ui.host,
    saveImage,
    imageSrc,
    placeholder: "Start writing… Type / for headings, lists and more",
    onChange: () => { changed(); syncTools(); updateSlash(); },
    onSelection: () => { updateBubble(); syncTools(); updateSlash(); },
  });
  const editor = md.editor;
  md.onImageError = (err) => window.noteEditor.onImageError?.(String(err));
  const chain = () => editor.chain().focus();
  // Whether the cursor has been put in this note's text since it opened.
  // Until then, spoken words go at the end.
  let placed = false;
  for (const type of ["focusin", "pointerdown", "keydown"]) ui.host.addEventListener(type, () => { placed = true; }, true);

  // ---------- commands ----------

  /** The date and time now, the way this computer writes them,
   *  like "18 Dec 2026, 10:25". */
  const nowText = () => new Date().toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

  const commands = {
    bold: () => chain().toggleBold().run(),
    italic: () => chain().toggleItalic().run(),
    strike: () => chain().toggleStrike().run(),
    code: () => chain().toggleCode().run(),
    link: () => openLinkForm(),
    bulletList: () => chain().toggleBulletList().run(),
    orderedList: () => chain().toggleOrderedList().run(),
    taskList: () => chain().toggleTaskList().run(),
    blockquote: () => chain().toggleBlockquote().run(),
    codeBlock: () => chain().toggleCodeBlock().run(),
    horizontalRule: () => chain().setHorizontalRule().run(),
    image: () => imagePicker.click(),
    dateTime: () => {
      // A space first if the cursor is right after a word.
      const { $from } = editor.state.selection;
      const before = $from.parent.textBetween(Math.max(0, $from.parentOffset - 1), $from.parentOffset);
      const text = (before && !/\s/.test(before) ? " " : "") + nowText();
      chain().insertContent({ type: "text", text }).run();
    },
    table: () => chain().insertTable({ rows: 3, cols: 3, withHeaderRow: true }).run(),
    addRow: () => chain().addRowAfter().run(),
    addColumn: () => chain().addColumnAfter().run(),
    deleteRow: () => chain().deleteRow().run(),
    deleteColumn: () => chain().deleteColumn().run(),
    deleteTable: () => chain().deleteTable().run(),
    h1: () => chain().setHeading({ level: 1 }).run(),
    h2: () => chain().setHeading({ level: 2 }).run(),
    h3: () => chain().setHeading({ level: 3 }).run(),
    p: () => chain().setParagraph().run(),
  };
  // Buttons whose pressed state follows the cursor.
  const marks = ["bold", "italic", "strike", "code", "link", "bulletList", "orderedList", "taskList", "blockquote", "codeBlock", "table"];

  function syncTools() {
    updateTableTools();
    for (const b of document.querySelectorAll("#md-toolbar [data-cmd], #md-bubble [data-cmd]")) {
      if (marks.includes(b.dataset.cmd)) b.setAttribute("aria-pressed", String(editor.isActive(b.dataset.cmd)));
    }
    ui.block.value = [1, 2, 3].find((level) => editor.isActive("heading", { level }))
      ? `h${[1, 2, 3].find((level) => editor.isActive("heading", { level }))}`
      : "p";
  }

  // Every tool shows its name and shortcut on hover (with Mac keys on a Mac).
  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  const keys = (label) => mac ? label.replace(/Ctrl /g, "⌘").replace(/Alt /g, "⌥").replace(/Shift /g, "⇧") : label;
  for (const b of document.querySelectorAll(".md-toolbar .tb, .md-pop .tb, #md-block")) {
    const label = b.title || b.getAttribute("aria-label");
    if (label) b.title = keys(label);
  }
  for (const b of document.querySelectorAll("#md-toolbar [data-cmd], #md-bubble [data-cmd], #md-table-tools [data-cmd]")) {
    // Keep the selection: a button click must not take focus from the text.
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => commands[b.dataset.cmd]?.());
  }
  ui.block.addEventListener("change", () => commands[ui.block.value]?.());

  // ---------- menu over selected text, and links ----------

  /** Row and column buttons, just above the table the cursor is in. */
  function updateTableTools() {
    const show = !sourceMode && editor.isFocused && editor.isEditable && editor.isActive("table") && ui.bubble.hidden;
    if (!show) { ui.tableTools.hidden = true; return; }
    const at = editor.view.domAtPos(editor.state.selection.from).node;
    const table = (at.nodeType === Node.ELEMENT_NODE ? at : at.parentElement)?.closest(".tableWrapper, table");
    if (!table) { ui.tableTools.hidden = true; return; }
    ui.tableTools.hidden = false;
    const box = table.getBoundingClientRect();
    const h = ui.tableTools.offsetHeight + 6;
    const view = ui.host.getBoundingClientRect();
    // Above the table if it fits in the note's view, else below it.
    const top = box.top - h >= view.top ? box.top - h : Math.min(box.bottom + 6, view.bottom - h);
    place(ui.tableTools, top, box.left);
  }

  function place(pop, top, left) {
    const box = pop.offsetParent?.getBoundingClientRect() ?? { top: 0, left: 0 };
    const maxLeft = window.innerWidth - pop.offsetWidth - 12;
    pop.style.top = `${Math.max(8, top) - box.top}px`;
    pop.style.left = `${Math.max(8, Math.min(left, maxLeft)) - box.left}px`;
  }

  function updateBubble() {
    if (sourceMode) return hideBubble();
    const { from, to, empty } = editor.state.selection;
    const linkOpen = !ui.linkForm.hidden;
    if (linkOpen) return;
    if (empty || !editor.isFocused || editor.isActive("codeBlock")) return hideBubble();
    ui.bubble.hidden = false;
    ui.tableTools.hidden = true;
    const a = editor.view.coordsAtPos(from);
    const b = editor.view.coordsAtPos(to, -1);
    const mid = (Math.min(a.left, b.left) + Math.max(a.right, b.right)) / 2;
    place(ui.bubble, a.top - ui.bubble.offsetHeight - 10, mid - ui.bubble.offsetWidth / 2);
  }

  function hideBubble() {
    ui.bubble.hidden = true;
    ui.linkForm.hidden = true;
    ui.bubbleTools.hidden = false;
  }

  function openLinkForm() {
    const { from } = editor.state.selection;
    ui.bubble.hidden = false;
    ui.bubbleTools.hidden = true;
    ui.linkForm.hidden = false;
    ui.linkRemove.hidden = !editor.isActive("link");
    ui.linkUrl.value = editor.getAttributes("link").href ?? "";
    const a = editor.view.coordsAtPos(from);
    place(ui.bubble, a.top - ui.bubble.offsetHeight - 10, a.left - 20);
    ui.linkUrl.focus();
    ui.linkUrl.select();
  }

  ui.linkForm.addEventListener("submit", (e) => {
    e.preventDefault();
    let href = ui.linkUrl.value.trim();
    if (href && !/^[a-z][a-z0-9+.-]*:/i.test(href)) href = href.includes("@") ? `mailto:${href}` : `https://${href}`;
    const c = editor.chain().focus().extendMarkRange("link");
    if (!href) c.unsetLink().run();
    else if (editor.state.selection.empty && !editor.isActive("link")) {
      // Nothing selected: the address becomes the link's text.
      c.insertContent({ type: "text", text: ui.linkUrl.value.trim(), marks: [{ type: "link", attrs: { href } }] }).run();
    } else c.setLink({ href }).run();
    hideBubble();
  });
  ui.linkRemove.addEventListener("click", () => {
    editor.chain().focus().extendMarkRange("link").unsetLink().run();
    hideBubble();
  });
  ui.linkForm.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { e.preventDefault(); hideBubble(); editor.commands.focus(); }
  });

  // Links open in the browser with Ctrl+click (a plain click places the cursor).
  ui.host.addEventListener("click", (e) => {
    const a = e.target.closest("a[href]");
    if (!a || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    const tauri = window.__TAURI__?.core?.invoke;
    if (tauri) tauri("open_link", { url: a.getAttribute("href") }).catch(() => {});
    else window.open(a.href, "_blank", "noopener");
  });
  ui.host.addEventListener("mouseover", (e) => {
    const a = e.target.closest("a[href]");
    if (a && !a.title) a.title = `${a.getAttribute("href")} · Ctrl+click to open`;
  });

  // ---------- "/" menu ----------

  const blocks = [
    { id: "h1", label: "Heading 1", hint: "#" },
    { id: "h2", label: "Heading 2", hint: "##" },
    { id: "h3", label: "Heading 3", hint: "###" },
    { id: "bulletList", label: "Bulleted list", hint: "-" },
    { id: "orderedList", label: "Numbered list", hint: "1." },
    { id: "taskList", label: "Checklist", hint: "[ ]" },
    { id: "blockquote", label: "Quote", hint: ">" },
    { id: "codeBlock", label: "Code block", hint: "```" },
    { id: "image", label: "Image", hint: "![]" },
    { id: "dateTime", label: "Date and time", hint: "now", keywords: "today now" },
    { id: "table", label: "Table", hint: "| |" },
    { id: "horizontalRule", label: "Divider", hint: "---" },
  ];
  const slash = { open: false, items: [], index: 0, from: 0 };

  /** The "/word" typed at the start of the current line, if any. */
  function slashQuery() {
    const { $from, empty } = editor.state.selection;
    if (!empty || !$from.parent.isTextblock || $from.parent.type.name === "codeBlock") return null;
    const before = $from.parent.textBetween(0, $from.parentOffset, "\n", "\n");
    const m = /^\/([a-z0-9 ]{0,20})$/i.exec(before);
    return m ? { text: m[1].toLowerCase(), from: $from.pos - before.length } : null;
  }

  function updateSlash() {
    const q = sourceMode ? null : slashQuery();
    const items = q ? blocks.filter((b) => `${b.label} ${b.keywords ?? ""}`.toLowerCase().includes(q.text.trim())) : [];
    if (!q || !items.length) return closeSlash();
    slash.open = true;
    if (slash.items.map((i) => i.id).join() !== items.map((i) => i.id).join()) slash.index = 0;
    slash.items = items;
    slash.from = q.from;
    ui.slash.replaceChildren(...items.map((item, i) => {
      const row = document.createElement("div");
      row.className = "md-slash-item";
      row.id = `md-slash-${item.id}`;
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(i === slash.index));
      const label = document.createElement("span");
      label.textContent = item.label;
      const hint = document.createElement("span");
      hint.className = "hint";
      hint.textContent = item.hint;
      row.append(label, hint);
      row.addEventListener("mousedown", (e) => { e.preventDefault(); chooseSlash(i); });
      return row;
    }));
    ui.slash.hidden = false;
    editor.view.dom.setAttribute("aria-activedescendant", `md-slash-${items[slash.index].id}`);
    const c = editor.view.coordsAtPos(editor.state.selection.from);
    const below = c.bottom + 6;
    const fits = below + ui.slash.offsetHeight < window.innerHeight - 8;
    place(ui.slash, fits ? below : c.top - ui.slash.offsetHeight - 6, c.left);
  }

  function closeSlash() {
    if (!slash.open) return;
    slash.open = false;
    ui.slash.hidden = true;
    editor.view.dom.removeAttribute("aria-activedescendant");
  }

  function chooseSlash(i) {
    const item = slash.items[i];
    if (!item) return;
    editor.chain().focus().deleteRange({ from: slash.from, to: editor.state.selection.from }).run();
    closeSlash();
    commands[item.id]();
  }

  // Capture on the wrapper runs before the editor's own key handling.
  ui.host.addEventListener("keydown", (e) => {
    if (!slash.open) return;
    const n = slash.items.length;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      slash.index = (slash.index + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    } else if (e.key === "Enter" || e.key === "Tab") {
      chooseSlash(slash.index);
    } else if (e.key === "Escape") {
      closeSlash();
    } else return;
    e.preventDefault();
    e.stopPropagation();
    if (slash.open) updateSlash();
  }, true);

  // ---------- keyboard ----------

  ui.host.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && !e.shiftKey && e.key.toLowerCase() === "l") { e.preventDefault(); openLinkForm(); }
  });
  document.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "/" && !$("editor").hidden) { e.preventDefault(); setSourceMode(!sourceMode); }
  });

  // ---------- rewriting the selection (the on-device model, in app.js) ----------

  /** The selection as { from, to, text, markdown }, or null. */
  function selection() {
    const { from, to, empty } = editor.state.selection;
    if (empty || sourceMode) return null;
    const text = editor.state.doc.textBetween(from, to, "\n\n").trim();
    let markdown = "";
    try {
      const { schema } = editor;
      const content = editor.state.doc.slice(from, to).content;
      const blocks = content.firstChild?.isInline ? [schema.nodes.paragraph.create(null, content)] : content;
      markdown = editor.storage.markdown.serializer.serialize(schema.topNodeType.create(null, blocks)).trim();
    } catch { /* plain text below */ }
    // Images aren't sent to the model; they go back in after its text.
    const images = [];
    editor.state.doc.nodesBetween(from, to, (node) => {
      if (node.type.name === "image") images.push({ type: "image", attrs: { ...node.attrs } });
    });
    return text ? { from, to, text, markdown: markdown || text, images } : null;
  }

  /** True if the text `sel` was made from is still where it was. */
  function stillThere(sel) {
    if (sourceMode || sel.to > editor.state.doc.content.size) return false;
    return editor.state.doc.textBetween(sel.from, sel.to, "\n\n").trim() === sel.text;
  }

  for (const b of document.querySelectorAll("#md-bubble [data-rewrite]")) {
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => {
      const sel = selection();
      hideBubble();
      if (sel) window.noteEditor.onRewrite?.(b.dataset.rewrite, sel);
    });
  }

  // ---------- Markdown source view ----------

  function setSourceMode(on) {
    if (on === sourceMode) return;
    if (on) {
      ui.source.value = edited ? md.getMarkdown() : original;
      sourceMode = true;
    } else {
      sourceMode = false;
      md.setMarkdown(ui.source.value);
      if (!edited) original = ui.source.value;
    }
    hideBubble();
    closeSlash();
    ui.tableTools.hidden = true;
    ui.source.hidden = !on;
    ui.host.hidden = on;
    ui.sourceToggle.setAttribute("aria-pressed", String(on));
    for (const c of ui.toolbar.querySelectorAll("button[data-cmd], select")) c.disabled = on;
    (on ? ui.source : editor.view.dom).focus();
  }
  ui.sourceToggle.addEventListener("click", () => setSourceMode(!sourceMode));
  ui.source.addEventListener("input", changed);

  document.addEventListener("scroll", () => { hideBubble(); updateTableTools(); }, true);
  window.addEventListener("resize", () => { hideBubble(); closeSlash(); updateTableTools(); });

  // ---------- what app.js uses ----------

  window.noteEditor = {
    get value() {
      if (!edited) return original;
      return sourceMode ? ui.source.value : md.getMarkdown();
    },
    set value(text) {
      hideBubble();
      closeSlash();
      ui.tableTools.hidden = true;
      original = text ?? "";
      edited = false;
      placed = false;
      md.setMarkdown(original);
      ui.source.value = original;
    },
    focus(where = "end") {
      if (sourceMode) ui.source.focus();
      else md.focus(where);
    },
    /** Adds Markdown at the top of the note, as one undoable step. */
    prepend(text) {
      if (sourceMode) {
        ui.source.value = `${text}\n\n${ui.source.value}`;
        changed();
      } else {
        md.prepend(`${text}\n\n`);
      }
    },
    /** Adds spoken words at the cursor as plain text, spaced from the words
     *  around them. The cursor ends up after them; focus stays where it is. */
    insertSpoken(text) {
      const gap = (before, after) =>
        (before && !/[\s(\[“"'‘]/.test(before) ? " " : "") + text + (after && /[\p{L}\p{N}]/u.test(after) ? " " : "");
      if (sourceMode) {
        const { value, selectionEnd: at } = ui.source;
        ui.source.setRangeText(gap(value[at - 1], value[at]), at, at, "end");
        changed();
        return;
      }
      if (!placed) { editor.commands.setTextSelection(editor.state.doc.content.size); placed = true; }
      const { $to, to } = editor.state.selection;
      const near = (from, end) => $to.parent.isTextblock ? $to.parent.textBetween(from, end, "\n", "\n") : "";
      const before = near(Math.max(0, $to.parentOffset - 1), $to.parentOffset);
      const after = near($to.parentOffset, Math.min($to.parent.content.size, $to.parentOffset + 1));
      editor.commands.insertContentAt(to, { type: "text", text: gap(before, after) });
    },
    addEventListener(type, f) { if (type === "input") listeners.push(f); },
    /** Set by app.js: called with ("grammar" | "list", selection). */
    onRewrite: null,
    /** Set by app.js: called with a message when an image can't be added. */
    onImageError: null,
    /** Puts Markdown in place of a selection, as one undoable step.
     *  False if that text has changed since. */
    replaceSelection(sel, text) {
      if (!stillThere(sel)) return false;
      // The new text, then any images the selection held, so a rewrite
      // never loses one. One step: Ctrl Z undoes both.
      editor.chain().focus().insertContentAt({ from: sel.from, to: sel.to }, text)
        .command(({ tr }) => {
          if (!sel.images?.length) return true;
          const at = tr.mapping.map(sel.to);
          const $at = tr.doc.resolve(at);
          const after = $at.depth > 0 ? $at.after(1) : at;
          const para = editor.schema.nodes.paragraph.create(null, sel.images.map((i) => editor.schema.nodeFromJSON(i)));
          tr.insert(after, para);
          return true;
        })
        .run();
      return true;
    },
    /** Adds Markdown after the block the selection ends in. */
    insertBelow(sel, text) {
      if (!stillThere(sel)) return false;
      const end = editor.state.doc.resolve(sel.to);
      const at = end.depth > 0 ? end.after(1) : sel.to;
      editor.chain().focus().insertContentAt(at, text).run();
      return true;
    },
    /** Read-only shows the note without the toolbar, for the trash and history. */
    set readOnly(on) {
      if (on) setSourceMode(false);
      hideBubble();
      closeSlash();
      editor.setEditable(!on);
      ui.source.readOnly = on;
      ui.toolbar.hidden = on;
    },
    /** The text of each top-level block (paragraph, heading, list…), in order. */
    blockTexts() {
      const out = [];
      editor.state.doc.forEach((node) => out.push(node.textContent.trim()));
      return out;
    },
    /** Marks top-level blocks by index (from 0), or none. A style rule does
     *  it, so the editor's own document is never touched. */
    highlightBlocks(indexes) {
      diffStyle.textContent = indexes
        .map((i) => `#md-editor .md-doc > :nth-child(${i + 1})`)
        .join(",\n") + (indexes.length ? " { background: var(--hl-bg); box-shadow: 0 0 0 4px var(--hl-bg); border-radius: 3px; }" : "");
    },
  };
  const diffStyle = document.createElement("style");
  document.head.append(diffStyle);
})();
