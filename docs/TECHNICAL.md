# Pithpad: technical notes

For people who want to build Pithpad, change it, or understand how it works.
The user guide is the [README](../README.md).

Pithpad is a Rust + Tauri 2 desktop app. Notes live in one SQLite file; the
AI models run on the CPU inside the app with
[candle](https://github.com/huggingface/candle). There is no Python, no
Ollama and no model server.

**Contents:** [Status](#status) · [Layout](#layout) · [Run it](#run-it) ·
[Note editor](#note-editor) · [Search by meaning](#search-by-meaning) · [Write Using AI](#write-using-ai) ·
[Ask your notes](#ask-your-notes) · [Models & settings](#models--settings) ·
[Conversations in Ask](#conversations-in-ask) · [Trash and history](#trash-and-history) · [Speed](#speed) · [Memory](#memory) · [Build notes](#build-notes) · [Installers](#installers) ·
[Releasing](#releasing)

## Status

| Milestone | What | State |
|---|---|---|
| M1 | Tauri app, SQLite notes, editor, tags, pinning, keyword search (FTS5) | done |
| M2 | Embeddings with candle, background indexing, search by meaning, related notes | done |
| M3 | Local LLM (Qwen2.5-0.5B): summaries, title and tag suggestions | done |
| M4 | Ask your notes, model settings, packaging | done |

## Layout

```
crates/pithpad-core/   storage, keyword + meaning search, ranking (no UI, no model)
crates/pithpad-ai/     on-device models with candle: MiniLM embeddings, Qwen2.5 writing
src-tauri/            the desktop app: window, commands the UI calls
ui/                   plain HTML/CSS/JS front end, no build step
```

## Run it

Linux needs WebKitGTK and friends once (Ubuntu/Debian):

```sh
sudo apt install -y libasound2-dev libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev \
  libxdo-dev libssl-dev build-essential
```

Then:

```sh
cargo run -p pithpad                              # start the app
cargo test --workspace                           # fast tests, no model needed
cargo test --release -p pithpad-ai -- --ignored   # real-model tests (downloads ~590 MB once)
```

Notes are stored in `~/.local/share/dev.pithpad.app/notes.db` on Linux. (The
app was called NoteAI up to 0.1; on first start, 0.2 moves the old
`dev.noteai.app` folder there.)

## Note editor

Notes are stored as Markdown. The editor shows them formatted with
[TipTap](https://tiptap.dev) (ProseMirror) and
[tiptap-markdown](https://github.com/aguingand/tiptap-markdown), which turns
Markdown into an editable document and back.

- `ui/vendor/editor.js` is a prebuilt bundle, so the app has no JavaScript
  build step. Its source is `tools/editor/src/editor.js`; all versions are
  pinned in `tools/editor/package.json`. To change it:

  ```sh
  cd tools/editor && npm ci && npm run build
  ```

  The licences of the bundled packages are in
  `ui/vendor/editor.LICENSES.txt` (all MIT, BSD-2-Clause, ISC or Python-2.0).

- `ui/note-editor.js` is the toolbar, the menu over selected text, the "/"
  menu, links and the Markdown source view. It gives `app.js` the same
  `value` / `focus()` / `input` interface the old text box had.
- **What is kept as written:** text, line breaks (a single new line stays a
  new line), lists, checklists, links, code blocks (a fence grows past any ``` inside the code),
  tables (with column alignment; a `|` in a cell is written `\|`). A note's text is only
  rewritten when its body is edited; changing the title or tags saves the
  body exactly as loaded.
- **What is normalised on edit:** `*` bullets become `-`, `_em_` becomes
  `*em*`, and a blank line is put between a heading and the list under it.
- `tools/editor/test/roundtrip.html` sends each case in `test/cases.js`
  through the editor and back. Open it in a browser, or run
  `google-chrome --headless=new --allow-file-access-from-files --dump-dom
  file://$PWD/tools/editor/test/roundtrip.html` and read the `<pre>`.
- prosemirror-markdown is pinned to 1.13.9: from 1.14 it buffers inline text,
  and tiptap-markdown 0.9's whitespace trimming around bold and italic then
  removes letters ("call the **venue**" saved as "ll the **venue**").
- Lists, previews and search snippets show plain text
  (`crates/pithpad-core/src/plain.rs` strips the Markdown marks for display).
  Ask answers and source cards do the same in `ui/pages.js`
  (`displayChars`), hiding marks in place so the quoted byte ranges still
  line up; Copy and "Save as a note" keep the Markdown.
- Links open in the browser on Ctrl+click through the `open_link` command,
  which accepts only `http`, `https` and `mailto` addresses.

### Images

- A pasted, dropped or picked image is sent to `save_image` as raw bytes
  (not JSON). The app checks it is PNG, JPEG, GIF or WebP by its first
  bytes (no SVG: it can carry scripts), at most 20 MB, and saves it as
  `<data dir>/images/<sha256>.<ext>`. The same image twice is one file.
- The note holds plain Markdown, `![alt](images/<name>)`. The editor keeps
  that path in the document and only shows the image from
  `pithpad-img://localhost/<name>` (`http://pithpad-img.localhost/` on
  Windows), a protocol that serves names of exactly that form from the
  images folder and nothing else. The rendered `<img>` carries the path in
  `data-src`, so copy and paste inside a note keeps it.
- At start-up, image files that no note, note in the trash, or saved
  version names are deleted (`Store::referenced_images`).
- **The AI never sees images.** `strip_images` (pithpad-core) takes
  `![…](…)` out, alt text included, of: the text that is embedded
  (`embedding_text`), so search by meaning, related notes and Ask's
  excerpts; the note given to summarize, title and tags; and a selection
  sent to be rewritten. A rewrite that replaces a selection puts the
  selection's images back after the new text. Text without images comes
  out unchanged, so those notes keep their embeddings. Word search still
  finds an image's alt text, and previews leave images out.

## Quick capture

A second window, `capture` (`ui/capture.html`), opens over other apps. It
is made the first time it's needed, then hidden rather than closed, so the
next open is instant. `src-tauri/src/capture.rs` holds the window, tray and
shortcut code.

- **Three ways in:** the global shortcut (`tauri-plugin-global-shortcut`,
  default `CommandOrControl+Shift+Space`, saved as `capture_shortcut`), the
  tray menu, and `pithpad --capture`. `tauri-plugin-single-instance` hands a
  second launch's arguments to the running app, which opens the window.
- **Wayland** gives apps no global keys, so the settings page shows the
  `--capture` command to bind in the desktop's own keyboard settings.
- **Saving:** `capture_save` runs `pithpad_core::split_capture`: the first
  line (up to 120 characters) is the title, `#tag` words anywhere become
  tags and leave the text, code spans and fences are left alone. The main
  window gets a `note-captured` event and refreshes its list; **Open note**
  sends `open-note`.
- **Drafts:** Esc hides the window and keeps the text (in `localStorage`).
- **Tray:** with `keep_running` on (the default), closing the main window
  hides it. The main window starts hidden and setup shows it, so a cold
  `--capture` start shows only the capture window. Without a tray, closing
  the capture window then quits. On Linux the tray needs
  `libayatana-appindicator3-1`, a dependency of the `.deb`; if it is
  missing, Pithpad runs without a tray and closing quits as before.

## Voice typing

`src-tauri/src/dictation.rs`, `crates/pithpad-ai/src/speech.rs`,
`ui/dictation.js`. English only for now.

- **Model:** [TinyASR](https://github.com/dkaraush/tinyasr), a Rust speech
  recognizer with its own CPU code (not candle). Its source is copied into
  `vendor/tinyasr`; `PITHPAD.md` there says which commit and why. The model
  is an optional 35 MB download, loaded on first use and dropped when idle.
- **Microphone:** opened in Rust with `cpal`, because WebKitGTK has no
  dependable microphone access. Building on Linux needs `libasound2-dev`.
  macOS asks for permission with the text in `Info.plist`; the signed app
  needs `Entitlements.plist`.
- **Flow:** `dictation_start` opens the microphone, then loads the model, so
  nothing said meanwhile is lost. Sound is mixed to mono, resampled to
  16 kHz and recognized on its own thread. `dictation` events carry finished
  words, which are inserted at the cursor, and the sentence still being
  spoken, which is only shown. It never touches the note until finished.
- **Stopping:** switching notes, saving a capture or leaving the page waits
  for the last words first, so they land in the right note. Closing a window
  turns the microphone off, as do two minutes without a word.
- **No AI correction:** Qwen2.5-0.5B was tried on the transcripts and made
  them worse (word errors 5.7% to 19.2% on 21 clips): it rewrites sentences
  that were right and leaves misheard names alone.
- **Measured:** 7.8% word errors on 147 FLEURS English clips fed as live
  audio; 14.4% with loud white noise. To repeat on your own recordings:
  `cargo run --release -p pithpad-ai --example dictate -- <rate> <files>`.
  To try the real microphone:
  `PITHPAD_LISTEN=10 cargo test -p pithpad microphone -- --ignored --nocapture`.

## Search by meaning

On first start the app downloads `sentence-transformers/all-MiniLM-L6-v2`
(about 90 MB, pinned to one commit) into `~/.local/share/dev.pithpad.app/models/`.
After that it works offline. The model runs inside the app with
[candle](https://github.com/huggingface/candle), on the CPU.

- Each note is embedded whole and sentence by sentence, so one relevant
  sentence in a long note is still found, and shown as the snippet.
- A background thread re-embeds a note after it changes; tag-only edits are
  skipped by content hash.
- Search fuses the keyword ranking (FTS5) with the meaning ranking
  (reciprocal rank fusion). Matches below 0.25 cosine similarity are dropped.
- "Close in meaning" under each note lists its nearest neighbours.

Notes past roughly 2,500 words are only searched by meaning in their first
part; keyword search still covers all of it.

## Write Using AI

The "Write Using AI" panel (Qwen2.5) next to each note summarizes it, suggests a
title, or suggests tags.

- Summaries stream in as they are written; **Stop** ends one early.
- Nothing changes the note until you press *Add to top of note*, *Use this
  title* or a suggested tag. Every draft is labelled as one: a small model
  sometimes gets a detail wrong.
- Suggested tags that are another form of a tag you already use ("meetings"
  for `#meeting`) become that tag.
- Notes longer than about 1,200 tokens are read from the start only.
- **Rewrite a selection** (`tasks::rewrite`): the menu over selected text
  offers *Fix grammar* and *Make a list*. The selection goes to the model as
  Markdown, at most 2,000 characters; the result can replace it or go below
  it, as one step Ctrl Z undoes. Before applying, the editor checks the
  selected text is still there, so a stale result never lands on other
  words. *Shorter* was tried and left out: on sample paragraphs both
  Qwen2.5 models dropped facts in about half the cases
  (`cargo run --release -p pithpad-ai --example rewrite`).

## Ask your notes

Ask a question in plain words. Pithpad finds the four closest notes (keyword
and meaning search together), hands their best-matching sentences to the
writing model, and streams its answer. When the notes don't hold the answer
it says "Your notes don't say."

Citations are not written by the model: a 0.5B model asked to cite either
copied the notes back or dropped the numbers. Instead, each sentence of the
answer is matched afterwards, with the search model, to the source sentence
it rests on. A sentence is cited only when the two are close in meaning *and*
either very close or share at least two content words, so a citation always
points at a line that really says it; a sentence with no support gets no
number. The quoted lines are highlighted in the Sources column. Answers can
be saved as a note (tagged `#answer`) with their sources listed.

## Models & settings

Models download only when you ask for one (the search model fetches itself on
first start), with progress, **Cancel**, and resume from where it stopped.
All revisions are pinned to one commit.

| Model | Use | Download | Notes |
|---|---|---|---|
| all-MiniLM-L6-v2 | search (default) | 91 MB | English |
| multilingual-e5-small | search | 488 MB | ~100 languages; re-indexes once when chosen |
| Qwen2.5-0.5B-Instruct (Q4_K_M) | writing (default) | 498 MB | quick |
| Qwen2.5-1.5B-Instruct (Q4_K_M) | writing | 1.1 GB | fuller summaries and better titles, about two thirds of the speed |

Also in settings: CPU threads (applies at the next start), loading the writing
model at startup or on first use, freeing the models' memory after 5 idle minutes,
the size of the models folder and the notes file, **Re-index notes**, and
**Delete models** (notes are never touched). Settings live in
`settings.json` next to `notes.db`.

Each search model needs its own cut-offs, measured with
`cargo run --release -p pithpad-ai --example similarity <model-id>`:
MiniLM spreads scores widely (unrelated near 0, related 0.3 to 0.6), while e5
packs everything into 0.7 to 0.9. With e5, "close in meaning" therefore only
shows notes that are clearly related.

SmolLM2-135M was tried as a third, quicker writing model and dropped: its
titles were sentence fragments and its answers made things up
(`examples/prompts.rs`, `examples/ask.rs`).

## Conversations in Ask

Questions asked one after another stay on the Ask page as a conversation,
each with its own sources (*Show its sources*), and *Save conversation as a
note* keeps them all. *New conversation* clears the page.

Each question is still answered on its own. Follow-ups were tried three
ways (the earlier turns in the chat prompt, the previous question joined to
the new one, and the earlier answer quoted in the question) and none was
reliable: on both Qwen2.5 models "By when?" or "Where?" after a question
often got "Your notes don't say", or the question echoed back. The meta line
under an answer says so when there are earlier questions.

## Trash and history

`crates/pithpad-core/src/history.rs`, schema migration 3.

- **Trash:** Delete sets `notes.deleted_at`. A trashed note leaves lists, tag
  counts, keyword search and the index status; its vectors are deleted at
  once, so search by meaning, related notes and Ask drop it too, and the
  indexer embeds it again if it is restored. It can be read but not edited.
  Notes are deleted for good after 30 days (checked at startup), with
  *Delete forever*, or with *Empty trash*.
- **History:** `note_versions` keeps earlier states of a note. The app saves
  as you type, so a version is kept only when an edit comes 10 minutes or
  more after the newest one (holding the note as it was before that edit),
  plus always before an AI result is added and before an older version is
  restored. Identical copies are skipped; each note keeps its newest 50.
- The history view shows a version read-only in the editor and highlights
  the top-level blocks whose text isn't in the current note. It does this
  with a style rule by block position, so the editor's document is never
  touched.

## Speed

Measured on an i7-12700H laptop, release build, 8 threads:

| | Qwen2.5-0.5B | Qwen2.5-1.5B |
|---|---|---|
| Writing speed | about 30 tokens/s | about 22 tokens/s |
| Answer to a question (reads ~220 tokens of notes) | 3 to 5 s | 2.5 to 5.5 s |
| Summary of a short note | about 2 s | 2 to 8 s (longer summaries) |

Reading the prompt takes 1 to 2.5 s and varies between runs. The settings
page shows the speed last measured on your machine.

## Memory

The app keeps the AI models in memory only while they are used
(`src-tauri/src/idle.rs`). Each model sits in an `IdleSlot`: it loads on
first use, and leaves after 5 idle minutes unless "Free AI memory" is turned
off in Settings. The search model loads again in a fraction of a second;
related notes use stored vectors and don't need it. After a model is
dropped, and after each writing job, `pithpad_ai::release_memory()` asks
glibc to hand the freed pages back to the system (otherwise it keeps about
300 MB of them).

The writing models run on `crates/pithpad-ai/src/qwen2.rs`, an adapted copy
of candle's `quantized_qwen2.rs`. The maths is the same (answers are
identical, token for token); the difference is that the token table stays
quantized and only the rows in use are decoded. candle turns the whole table
into f32 on load, 545 MB for Qwen2.5-0.5B.

Measured with `cargo run --release -p pithpad-ai --example memory`
(resident memory of the process; the last row is the running app):

| | before | now |
|---|---|---|
| Search model loaded | 104 MB | 104 MB |
| + Qwen2.5-0.5B loaded | 1,069 MB | 632 MB |
| + Qwen2.5-1.5B loaded | 2,022 MB | 1,231 MB |
| Writing model dropped | 408 MB | 106 MB |
| The app after 5 idle minutes (whole process) | 278 MB | 161 MB, of which 14 MB is its own data (the rest is shared libraries) |

With Qwen2.5-1.5B, candle also keeps a re-packed copy of its Q4_K and Q6_K
matrices for faster maths, built on the first answer (about 1 GB more while
the model is loaded). Qwen2.5-0.5B's matrices aren't packed (its width, 896,
doesn't fit those formats), so it doesn't grow.

## Build notes

- `.cargo/config.toml` builds x86-64 for `x86-64-v3` (AVX2 + FMA, any x86 PC
  from 2013 on). candle picks its fast quantized kernels at compile time;
  without this, reading a prompt is about 3x slower.
- The app uses half the logical CPUs, at most 8, for the models. On CPUs with
  fast and slow cores, using all of them made generation 4x slower. Set
  `RAYON_NUM_THREADS` to override.
- Debug builds keep candle's debug checks and run the writing model about 2-3x
  slower; use `cargo run --release -p pithpad` to judge speed.

To look at the UI without building the app, open `ui/index.html` in a browser:
it falls back to an in-memory stand-in for the Rust side (`ui/mock-backend.js`),
with sample notes that are not saved.

## Installers

```sh
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

This writes `target/release/bundle/deb/Pithpad_0.3.6_amd64.deb` and
`target/release/bundle/appimage/Pithpad_0.3.6_amd64.AppImage`. Models are not
inside the installer; the app downloads the ones you pick.

## Releasing

Every push to `main` is released automatically
(`.github/workflows/auto-release.yml`):

1. `.github/scripts/bump_version.py` takes the newest `v*` tag, raises its
   patch number by one (0.3.2 → 0.3.3) and writes it into `Cargo.toml`,
   `src-tauri/tauri.conf.json`, `Cargo.lock` and the installer names in the
   README and this file.
2. The workflow commits that as "Release vX.Y.Z", tags it and pushes both.
3. `release.yml` runs the tests and builds the installers on three GitHub
   machines at once, then publishes them together with `SHA256SUMS`:
   - Linux (Ubuntu 22.04, so the AppImage also runs on older systems):
     `.deb` and `.AppImage`;
   - Windows: `_x64-setup.exe` (NSIS, installs per user) and `.msi`;
   - macOS: `_universal.dmg`, one app for Apple Silicon and Intel.

   The installers are not code-signed. The macOS app has an ad-hoc
   signature (`signingIdentity: "-"`), which Apple Silicon needs to run it
   at all; Gatekeeper still asks the first time. Signing for real needs an
   Apple Developer ID (signing and notarization) and a Windows code-signing
   certificate, added as repository secrets.

Pull before you push again: the version commit lands on `main` after yours.

- **Skip a release:** put `[skip release]` in the commit message. Pushes
  that only change Markdown, `docs/` or `assets/` never release.
- **Minor or major version:** set it in `Cargo.toml` yourself (for example
  `0.4.0`); the next release uses it as is instead of adding one.
- **Release notes:** write `docs/release-notes/vX.Y.Z.md` before pushing to
  use your own text; otherwise GitHub lists the commits since the last
  release.
- **By hand:** pushing a tag (`git tag -a vX.Y.Z -m "Pithpad X.Y.Z" && git
  push origin vX.Y.Z`) still builds and publishes that tag; set the same
  version in `Cargo.toml` and `tauri.conf.json` first. A tag with a suffix,
  such as `v1.0.0-rc.1`, is published as a pre-release.
- **Try a build without releasing:** Actions → Release → Run workflow,
  with no tag. The installers are attached to the run, nothing is
  published.
- **Run it again:** Actions → Auto release → Run workflow releases the
  current `main` as the next version. Re-running `release.yml` for an
  existing tag replaces its files and keeps the notes.

`.github/workflows/ci.yml` checks every push to `main` and every pull
request: formatting, clippy with warnings as errors, the tests, and that
`ui/vendor/editor.js` matches what `tools/editor` builds.

The logo sources are in `assets/`: `logo-icon.svg` (app icon), `logo-mark.svg`
(the bare mark, used in the top bar), `logo-avatar.svg` and
`social-preview.svg`. The PNG icons in `src-tauri/icons/` are rendered from
`logo-icon.svg`.

