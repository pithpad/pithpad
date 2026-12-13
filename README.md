# NoteAI

Private notes with on-device AI. A Rust + Tauri desktop app: notes live in one
SQLite file on your computer, and later milestones add small AI models that run
on the CPU inside the app (no Ollama, no server, no account).

## Status

| Milestone | What | State |
|---|---|---|
| M1 | Tauri app, SQLite notes, editor, tags, pinning, keyword search (FTS5) | done |
| M2 | Embeddings with candle, background indexing, search by meaning, related notes | done |
| M3 | Local LLM (Qwen2.5-0.5B): summaries, title and tag suggestions | done |
| M4 | Ask your notes, model settings, packaging | |

## Layout

```
crates/noteai-core/   storage, keyword + meaning search, ranking (no UI, no model)
crates/noteai-ai/     on-device models with candle: MiniLM embeddings, Qwen2.5 writing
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
cargo test --release -p noteai-ai -- --ignored   # real-model tests (downloads ~580 MB once)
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

## Writing with Qwen

The "Write with Qwen" panel next to each note summarizes it, suggests a
title, or suggests tags. It uses `Qwen/Qwen2.5-0.5B-Instruct` in 4-bit GGUF
form (491 MB, pinned), downloaded only when you press **Download model**, and
run in-process by candle's quantized Qwen2 code.

- Summaries stream in as they are written; **Stop** ends one early.
- Nothing changes the note until you press *Add to top of note*, *Use this
  title* or a suggested tag. Every draft is labelled as one: a 0.5B model
  sometimes gets a detail wrong.
- Suggested tags that are another form of a tag you already use ("meetings"
  for `#meeting`) become that tag.
- The model leaves memory after 10 idle minutes and reloads in about a second.
- Notes longer than about 1,200 tokens are read from the start only.

Speed on an i7-12700H laptop (release build): about 1.3 s before the first
word, then about 40 word pieces (tokens) a second.

### Build notes

- `.cargo/config.toml` builds x86-64 for `x86-64-v3` (AVX2 + FMA, any x86 PC
  from 2013 on). candle picks its fast quantized kernels at compile time;
  without this, reading a prompt is about 3x slower.
- The app uses half the logical CPUs, at most 8, for the models. On CPUs with
  fast and slow cores, using all of them made generation 4x slower. Set
  `RAYON_NUM_THREADS` to override.
- Debug builds keep candle's debug checks and run the writing model about 2-3x
  slower; use `cargo run --release -p noteai` to judge speed.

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
