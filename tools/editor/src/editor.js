// The visual Markdown editor, bundled into ui/vendor/editor.js as the
// global `PithpadEditor`. Notes stay Markdown: this only turns Markdown into
// an editable document and back.

import { Editor, Extension } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import CodeBlock from "@tiptap/extension-code-block";
import { TaskList, TaskItem } from "@tiptap/extension-list";
import { Placeholder } from "@tiptap/extensions";
import HardBreak from "@tiptap/extension-hard-break";
import Image from "@tiptap/extension-image";
import { Table, TableRow, TableHeader, TableCell } from "@tiptap/extension-table";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Markdown } from "tiptap-markdown";

// Markdown reads "- a", "- b", "- [x] c" as one list, but the editor can't
// mix bullets and checkboxes in a list. Split such a list into runs of plain
// items and runs of checklist items; the text stays the same.
const SplitMixedLists = Extension.create({
  name: "splitMixedLists",
  addStorage() {
    return {
      markdown: {
        parse: {
          updateDOM(element) {
            for (const list of element.querySelectorAll("ul")) {
              const items = [...list.children].filter((c) => c.tagName === "LI");
              const isTask = (li) => li.classList.contains("task-list-item");
              if (!items.some(isTask)) continue;
              const runs = [];
              for (const li of items) {
                const last = runs[runs.length - 1];
                if (last && last.task === isTask(li)) last.items.push(li);
                else runs.push({ task: isTask(li), items: [li] });
              }
              const lists = runs.map((run) => {
                const ul = document.createElement("ul");
                // The blank line that made Markdown call the whole list loose
                // sits between the runs, not inside them.
                ul.setAttribute("data-tight", "true");
                if (run.task) {
                  ul.className = "contains-task-list";
                  ul.setAttribute("data-type", "taskList");
                }
                ul.append(...run.items);
                return ul;
              });
              list.replaceWith(...lists);
            }
          },
        },
      },
    };
  },
});

// A fence must be longer than any run of backticks inside the code, or the
// code's own ``` would end the block early.
function fenceFor(code) {
  const longest = Math.max(0, ...(code.match(/`+/g) ?? []).map((run) => run.length));
  return "`".repeat(Math.max(3, longest + 1));
}

const codeBlockMarkdown = {
  serialize(state, node) {
    // In a tight list item the code follows its text with no blank line.
    if (state.inTightList) state.flushClose(1);
    const fence = fenceFor(node.textContent);
    state.write(fence + (node.attrs.language || "") + "\n");
    state.text(node.textContent, false);
    state.ensureNewLine();
    state.write(fence);
    state.closeBlock(node);
  },
};

// Inside a code block the text is code, not Markdown: copying gives the code
// as it is (no \* escapes), and Tab indents instead of leaving the editor.
const CodeBlockText = Extension.create({
  name: "codeBlockText",
  // Ahead of the Markdown clipboard, which would escape the code.
  priority: 1000,
  addProseMirrorPlugins() {
    return [
      new Plugin({
        key: new PluginKey("codeBlockText"),
        props: {
          clipboardTextSerializer: (slice, view) => {
            const { $from, $to } = view.state.selection;
            if (!$from.parent.type.spec.code || !$from.sameParent($to)) return null;
            return slice.content.textBetween(0, slice.content.size, "\n");
          },
        },
      }),
    ];
  },
  addKeyboardShortcuts() {
    const inCode = () => this.editor.isActive("codeBlock");
    return {
      Tab: () => {
        if (!inCode()) return false;
        this.editor.view.dispatch(this.editor.state.tr.insertText("  "));
        return true;
      },
      "Shift-Tab": () => {
        if (!inCode()) return false;
        const { state, view } = this.editor;
        const { $from } = state.selection;
        const lineStart = $from.start() + $from.parent.textBetween(0, $from.parentOffset).lastIndexOf("\n") + 1;
        const spaces = /^ {0,2}/.exec(state.doc.textBetween(lineStart, $from.end()))[0].length;
        if (spaces) view.dispatch(state.tr.delete(lineStart, lineStart + spaces));
        return true;
      },
    };
  },
});

// Markdown tables (GFM): a header row, then body rows, one line each.
const tableMarkdown = {
  serialize(state, table) {
    const cellText = (cell) => {
      // Render the cell on its own, then make it fit on one table line: a
      // pipe would end the cell and a new line would end the row.
      const start = state.out.length;
      cell.forEach((block, _, i) => {
        if (i) state.write(" ");
        if (block.isTextblock) state.renderInline(block);
        else state.text(block.textContent);
      });
      const text = state.out.slice(start);
      state.out = state.out.slice(0, start);
      return text.replace(/\s*\n\s*/g, " ").replace(/\|/g, "\\|").trim();
    };
    // Settle the blank line before the table and any quote or list marker
    // first, so cellText doesn't take them back off.
    if (state.inTightList) state.flushClose(1);
    state.write("");
    const rows = [];
    table.forEach((row) => {
      const cells = [];
      row.forEach((cell) => cells.push(cellText(cell)));
      rows.push(cells);
    });
    const width = Math.max(...rows.map((r) => r.length));
    const line = (cells) => `| ${Array.from({ length: width }, (_, i) => cells[i] ?? "").join(" | ")} |`;
    const aligns = [];
    table.firstChild.forEach((cell) => aligns.push(cell.attrs.align));
    const rule = Array.from({ length: width }, (_, i) =>
      ({ left: ":---", center: ":---:", right: "---:" })[aligns[i]] ?? "---");
    state.write(line(rows[0]));
    state.ensureNewLine();
    state.write(`| ${rule.join(" | ")} |`);
    for (const cells of rows.slice(1)) {
      state.ensureNewLine();
      state.write(line(cells));
    }
    state.closeBlock(table);
  },
};

// Images sit in the text as Markdown has them (`![alt](images/…)`). The
// note keeps the path as written; `imageSrc` turns it into an address the
// window can load, and `data-src` carries the path through copy and paste.
const NoteImage = (imageSrc) =>
  Image.extend({
    addAttributes() {
      return {
        ...this.parent?.(),
        src: {
          default: null,
          parseHTML: (el) => el.getAttribute("data-src") ?? el.getAttribute("src"),
          renderHTML: (attrs) => (attrs.src ? { src: imageSrc(attrs.src), "data-src": attrs.src } : {}),
        },
      };
    },
  // data: images are let in so they can be saved as files (see localizeImages).
  }).configure({ inline: true, allowBase64: true });

/** Image files among those pasted or dropped. Some webviews (WebKitGTK)
 *  list them only as items, not in `files`. */
function imageFiles(transfer) {
  const isImage = (f) => f && f.type.startsWith("image/");
  const files = [...(transfer?.files ?? [])].filter(isImage);
  if (files.length) return files;
  return [...(transfer?.items ?? [])]
    .filter((i) => i.kind === "file" && i.type.startsWith("image/"))
    .map((i) => i.getAsFile())
    .filter(isImage);
}

/** An image address that only lasts while the window is open: what a
 *  webview gives for a pasted picture, or a picture inlined as data. */
const isTemporarySrc = (src) => /^(blob:|data:image\/)/i.test(src ?? "");

const extensions = (placeholder, imageSrc) => [
  StarterKit.configure({
    // Links open through the app (Ctrl+click), never inside its window.
    link: { openOnClick: false, autolink: true, linkOnPaste: true, HTMLAttributes: { rel: "noopener noreferrer", target: null } },
    // Underline has no Markdown form.
    underline: false,
    hardBreak: false,
    codeBlock: false,
  }),
  CodeBlock.extend({
    addStorage() {
      return { markdown: codeBlockMarkdown };
    },
  }),
  CodeBlockText,
  NoteImage(imageSrc),
  Table.extend({ addStorage: () => ({ markdown: tableMarkdown }) }).configure({ renderWrapper: true }),
  TableRow,
  TableHeader,
  TableCell,
  // With `breaks` on, a plain new line is a line break, so write one instead
  // of Markdown's "\" + new line.
  HardBreak.extend({
    addStorage() {
      return {
        markdown: {
          serialize(state, node, parent, index) {
            for (let i = index + 1; i < parent.childCount; i++) {
              if (parent.child(i).type !== node.type) {
                // Inside a paragraph the serializer buffers text and indents
                // each line when it flushes; write() here would also leave a
                // stale start-of-line flag and indent the first line twice.
                if (state.inlineContext) state.inlineContext.text += "\n";
                else state.write("\n");
                return;
              }
            }
          },
          parse: {},
        },
      };
    },
  }),
  // Checklists are written without blank lines between items, like the
  // other lists (tightLists only reaches bullet and numbered lists).
  TaskList.extend({
    addAttributes() {
      return { ...this.parent?.(), tight: { default: true, rendered: false } };
    },
  }),
  TaskItem.configure({ nested: true }),
  Placeholder.configure({ placeholder }),
  SplitMixedLists,
  Markdown.configure({
    html: false,
    tightLists: true,
    bulletListMarker: "-",
    linkify: true,
    // A new line is a new line, as it was in the plain text box.
    breaks: true,
    transformPastedText: true,
    transformCopiedText: true,
  }),
];

/** Markdown of the whole document, without the blank lines it ends with. */
const markdownOf = (editor) => editor.storage.markdown.getMarkdown().replace(/\s+$/, "");

/**
 * Makes an editor inside `element`. `onChange` runs after the person edits,
 * not when the app replaces the content. `saveImage(file)` stores a pasted
 * or dropped image and resolves to the path the note uses for it;
 * `imageSrc(path)` is the address to show that path from.
 */
export function createEditor({
  element, placeholder = "", onChange = () => {}, onSelection = () => {},
  saveImage = null, imageSrc = (src) => src,
}) {
  let quiet = false;
  // Saves each image, then puts them in at `pos`, in order, as one step.
  const addImages = async (files, pos) => {
    const srcs = [];
    for (const file of files) {
      try {
        srcs.push(await saveImage(file));
      } catch (err) {
        onImageError(err);
      }
    }
    if (!srcs.length || editor.isDestroyed) return;
    const at = Math.min(pos ?? editor.state.selection.from, editor.state.doc.content.size);
    editor.chain().focus().insertContentAt(at, srcs.map((src) => ({ type: "image", attrs: { src } }))).run();
  };
  let onImageError = () => {};
  // A pasted or dropped picture can arrive as HTML with a temporary
  // blob: or data: address instead of a file (WebKitGTK on Linux does
  // this). Such an image is saved as a file like any other, then its
  // address becomes the saved path; one that can't be saved is removed,
  // so a note never keeps an address that stops working.
  const saving = new Set();
  const setImageSrc = (temp, src) => {
    if (editor.isDestroyed) return;
    const { tr } = editor.state;
    editor.state.doc.descendants((node, pos) => {
      if (node.type.name !== "image" || node.attrs.src !== temp) return;
      const at = tr.mapping.map(pos);
      if (src) tr.setNodeMarkup(at, null, { ...node.attrs, src });
      else tr.delete(at, at + node.nodeSize);
    });
    if (tr.docChanged) editor.view.dispatch(tr.setMeta("addToHistory", false));
  };
  const localizeImages = () => {
    if (!saveImage || !editor.isEditable) return;
    editor.state.doc.descendants((node) => {
      const temp = node.attrs?.src;
      if (node.type.name !== "image" || !isTemporarySrc(temp) || saving.has(temp)) return;
      saving.add(temp);
      (async () => {
        let src = null;
        try {
          const blob = await (await fetch(temp)).blob();
          src = await saveImage(new File([blob], "pasted", { type: blob.type || "image/png" }));
        } catch (err) {
          onImageError(err);
        }
        setImageSrc(temp, src);
        saving.delete(temp);
      })();
    });
  };
  const editor = new Editor({
    element,
    extensions: extensions(placeholder, imageSrc),
    content: "",
    editorProps: {
      attributes: { class: "md-doc", spellcheck: "true", "aria-label": "Note", role: "textbox", "aria-multiline": "true" },
      handlePaste(view, event) {
        const files = imageFiles(event.clipboardData);
        if (!files.length || !saveImage || !view.editable || view.state.selection.$from.parent.type.spec.code) return false;
        event.preventDefault();
        addImages(files);
        return true;
      },
      handleDrop(view, event, _slice, moved) {
        const files = imageFiles(event.dataTransfer);
        if (moved || !files.length || !saveImage || !view.editable) return false;
        event.preventDefault();
        const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
        addImages(files, at?.pos);
        return true;
      },
    },
    onUpdate: () => {
      if (quiet) return;
      onChange();
      localizeImages();
    },
    onSelectionUpdate: () => onSelection(),
    onFocus: () => onSelection(),
    onBlur: () => onSelection(),
  });

  return {
    editor,
    getMarkdown: () => markdownOf(editor),
    /** Replaces the content without an undo step or a change event. */
    setMarkdown(md) {
      quiet = true;
      try {
        editor.chain().setMeta("addToHistory", false).setContent(md ?? "", { emitUpdate: false }).run();
      } finally {
        quiet = false;
      }
    },
    /** Puts Markdown at the top, as one step Ctrl Z can undo. */
    prepend(md) {
      editor.chain().insertContentAt(0, md).run();
    },
    focus: (where = "end") => editor.commands.focus(where),
    /** Saves image files and puts them in at the cursor. */
    addImages: (files) => addImages([...files]),
    /** Called with the error when an image can't be saved. */
    set onImageError(f) { onImageError = f; },
    isEmpty: () => editor.isEmpty,
    destroy: () => editor.destroy(),
  };
}

/** For tests: Markdown in, Markdown out, through the same document model. */
export function roundTrip(md) {
  const element = document.createElement("div");
  const ed = createEditor({ element });
  ed.setMarkdown(md);
  const out = ed.getMarkdown();
  ed.destroy();
  return out;
}
