// The visual Markdown editor, bundled into ui/vendor/editor.js as the
// global `PithpadEditor`. Notes stay Markdown: this only turns Markdown into
// an editable document and back.

import { Editor, Extension } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { TaskList, TaskItem } from "@tiptap/extension-list";
import { Placeholder } from "@tiptap/extensions";
import HardBreak from "@tiptap/extension-hard-break";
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

const extensions = (placeholder) => [
  StarterKit.configure({
    // Links open through the app (Ctrl+click), never inside its window.
    link: { openOnClick: false, autolink: true, linkOnPaste: true, HTMLAttributes: { rel: "noopener noreferrer", target: null } },
    // Underline has no Markdown form.
    underline: false,
    hardBreak: false,
  }),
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
 * not when the app replaces the content.
 */
export function createEditor({ element, placeholder = "", onChange = () => {}, onSelection = () => {} }) {
  let quiet = false;
  const editor = new Editor({
    element,
    extensions: extensions(placeholder),
    content: "",
    editorProps: { attributes: { class: "md-doc", spellcheck: "true", "aria-label": "Note", role: "textbox", "aria-multiline": "true" } },
    onUpdate: () => { if (!quiet) onChange(); },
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
