# NoteAI

Private notes with on-device AI. A Rust + Tauri desktop app: notes live in one
SQLite file on your computer, and later milestones add small AI models that run
on the CPU inside the app (no Ollama, no server, no account).

## Status

| Milestone | What | State |
|---|---|---|
| M1 | Tauri app, SQLite notes, editor, tags, pinning, keyword search (FTS5) | done |
| M2 | Embeddings with candle, background indexing, search by meaning, related notes | done |
| M3 | Local LLM (Qwen2.5-0.5B / SmolLM2): summaries, title and tag suggestions | |
| M4 | Ask your notes, model settings, packaging | |

## Layout

```
crates/noteai-core/   storage, keyword + meaning search, ranking (no UI, no model)
crates/noteai-ai/     on-device models with candle: downloads and runs MiniLM
src-tauri/            the desktop app: window, commands the UI calls
ui/                   plain HTML/CSS/JS front end, no build step
```

## Run it

Linux needs WebKitGTK and friends once (Ubuntu/Debian):

```sh
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev \
  libjavascriptcoregtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev \
  libxdo-dev libssl-dev build-essential
```

Then:

```sh
cargo run -p noteai                              # start the app
cargo test --workspace                           # fast tests, no model needed
cargo test --release -p noteai-ai -- --ignored   # real-model tests (downloads ~90 MB once)
```

Notes are stored in `~/.local/share/dev.noteai.app/notes.db` on Linux.

## Search by meaning

On first start the app downloads `sentence-transformers/all-MiniLM-L6-v2`
(about 90 MB, pinned to one commit) into `~/.local/share/dev.noteai.app/models/`.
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

To look at the UI without building the app, open `ui/index.html` in a browser:
it falls back to an in-memory stand-in for the Rust side (`ui/mock-backend.js`),
with sample notes that are not saved.

Installers (`.deb`, AppImage) come from the Tauri CLI:

```sh
cargo install tauri-cli --version "^2" --locked
cargo tauri build
```

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl K | Search |
| Ctrl N | New note |
| Ctrl S | Save now (it also saves as you type) |
| Enter in search | Open the top result |
| Esc in search | Clear the search |
