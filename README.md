<p align="center">
  <img src="assets/logo-icon.svg" width="112" alt="Pithpad logo">
</p>

<h1 align="center">Pithpad</h1>

<p align="center">
  <b>Private notes with AI that runs on your own computer.</b><br>
  Summaries, search by meaning and answers from your notes. No account, no cloud, no internet needed after setup.
</p>

<p align="center">
  <a href="https://github.com/pithpad/pithpad/releases/latest"><b>Download</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#install">Install</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#questions">Questions</a>
</p>

<p align="center">
  <img src="docs/screenshots/editor.png" width="860" alt="A formatted meeting note with headings, a list and a checklist, and a summary written by the built-in AI">
</p>

## Features

- **Write notes, and they save as you type.** Add `#tags`, pin the notes that
  matter, and find anything with search (Ctrl K).
- **Formatted as you write.** Headings, bold, lists, checklists, links, quotes,
  code, tables and images look like the real thing, with a toolbar, a menu over selected
  text, and a "/" menu for blocks. Notes are still saved as plain Markdown,
  and the **Markdown** button (M↓, Ctrl /) shows the text itself. Hover over
  any tool to see its name and shortcut.
- **Images.** Paste or drop an image into a note, or add one from the
  toolbar. Images stay on this computer, next to your notes, and the AI
  never reads them.
- **Quick capture from any app.** Press Ctrl Shift Space anywhere, type a
  thought, press Enter, and it's a new note. The first line becomes the
  title and `#tags` become tags. Pithpad keeps running in the system tray
  when you close its window, so the shortcut always works.
- **Type by voice (English).** Press the microphone above a note, or
  Ctrl Shift D, and speak. Words appear as you talk, with punctuation. It
  needs one 35 MB download; after that your voice is turned into text on
  your computer and never saved.
- **Search finds what you meant, not only the words you typed.** Searching for
  "laptop speed" also finds a note about a ThinkPad benchmark.
- **Related notes.** Under each note, Pithpad lists the notes closest to it in
  meaning.
- **Summaries, titles and tags.** One click asks the built-in AI to summarize
  a note, suggest a title, or suggest tags. Nothing changes until you accept
  it.
- **Fix grammar, or make a list.** Select some text and the menu over it
  offers **Fix grammar** and **Make a list**. The result waits beside the note
  until you replace the selection with it or add it below.
- **Trash and history.** Deleted notes wait in the **Trash** for 30 days, and
  **History** keeps earlier versions of each note, so a slip or an AI change
  can always be undone.
- **Ask your notes.** Ask a question in plain words and get a short answer
  taken from your notes. Every claim links to the exact line it came from. If
  your notes don't say, Pithpad tells you so instead of guessing. Earlier
  questions stay on the page, and a conversation can be saved as a note.
- **Many languages.** Switch to the multilingual search model to search in
  about 100 languages.
- **Works on an ordinary laptop.** The AI runs on the processor (CPU). You
  don't need a graphics card.

## Screenshots

| Ask your notes | Search by meaning |
|---|---|
| <img src="docs/screenshots/ask.png" alt="An answer from your notes, with numbered sources and the quoted lines highlighted"> | <img src="docs/screenshots/search.png" alt="Search results found by words and by meaning"> |
| **Answers show where they came from.** The quoted lines are highlighted in the note. | **Results found by meaning**, with the matching sentence shown. |

<p align="center">
  <img src="docs/screenshots/settings.png" width="860" alt="Models and settings page with the writing model, search model and zoom">
  <br><i>Choose your models, see how much space they take, and decide how many processor threads to use.</i>
</p>

## Install

Pithpad runs on **Windows 10 and 11**, **macOS 11 or newer** (Apple Silicon
and Intel) and **Linux**. On Intel and AMD computers it needs a processor from
2013 or later (with AVX2), which covers nearly all of them.
Download it from the [latest release](https://github.com/pithpad/pithpad/releases/latest).

### Windows

Download `Pithpad_…_x64-setup.exe` and run it. Pithpad installs for your
account only, without asking for administrator rights. (The `.msi` file
is the same app, for IT departments.)

Pithpad isn't code-signed yet, so the first time Windows shows **"Windows
protected your PC"**. Click **More info**, then **Run anyway**.

### macOS

Download `Pithpad_…_universal.dmg`, open it and drag **Pithpad** into
**Applications**.

Pithpad isn't signed by Apple yet, so macOS won't open it with a double
click the first time. In **Applications**, right-click (or Control-click)
**Pithpad**, choose **Open**, then **Open** again. If macOS says the app is
damaged, run this once in Terminal, then open it as usual:

```sh
xattr -cr /Applications/Pithpad.app
```

On a Mac, use ⌘ where this guide says Ctrl.

### Linux

**Ubuntu, Debian, Linux Mint, Pop!_OS:** download the `.deb` file, then run:

```sh
sudo apt install ./Pithpad_0.3.6_amd64.deb
```

Pithpad then appears in your app menu.

**Any other Linux:** download the `.AppImage` file, then run:

```sh
chmod +x Pithpad_0.3.6_amd64.AppImage
./Pithpad_0.3.6_amd64.AppImage
```

**Upgrading from NoteAI 0.1?** Pithpad used to be called NoteAI. Your notes,
models and settings are moved over automatically the first time Pithpad
starts. You can remove the old app with `sudo apt remove note-ai`.

## Getting started

1. **Open Pithpad.** On first start it downloads its small search model
   (91 MB). After that, search works offline.
2. **Write a note.** Click **New note** (or press Ctrl N). Tags like
   `#ideas` go in the bar under the title. Use the toolbar, or type `/` on a
   new line, for headings, lists and checklists.
3. **Try the AI.** Under a note, in **Write Using AI**, press
   **Download model** once (about 500 MB). Then click **Summarize**. After
   the download it works offline.
4. **Ask a question.** Click **Ask your notes** in the sidebar and type
   something your notes can answer.
5. **Change models.** Open **Models & settings** at the bottom of the sidebar.

### Keyboard shortcuts

| Keys | What it does |
|---|---|
| Ctrl K | Search |
| Ctrl N | New note |
| Ctrl S | Save now (it also saves as you type) |
| Enter in search | Open the top result |
| Esc in search | Clear the search |
| Ctrl B / Ctrl I | Bold / italic |
| Ctrl L | Add a link to the selected text |
| Ctrl+click a link | Open it in your browser |
| / at the start of a line | Insert a heading, list, checklist, quote, code block, image, table, the date and time, or a divider |
| Ctrl / | Switch between formatted view and Markdown |
| Ctrl Z | Undo, including AI text added to a note |
| Ctrl + / Ctrl − | Zoom in / out (also Ctrl and the mouse wheel) |
| Ctrl 0 | Back to 100% zoom |
| Ctrl Shift D | Start or stop voice typing |
| Ctrl Shift Space, from any app | Quick capture (change it in **Models & settings**) |

## Privacy

- **Your notes never leave your computer.** They are kept in one file:
  `~/.local/share/dev.pithpad.app/notes.db`.
- **The AI runs inside Pithpad.** Nothing is sent to an online AI service,
  and there is no account to create.
- **Pithpad goes online only to download a model you chose**, from Hugging
  Face. Each model is downloaded once.

## Which models to choose

| Model | What it does | Size | Pick it if |
|---|---|---|---|
| all-MiniLM-L6-v2 | search (default) | 91 MB | you write in English |
| multilingual-e5-small | search | 488 MB | you write in other languages, or mix them |
| TinyASR English | voice typing (optional) | 35 MB | you want to dictate notes |
| Qwen2.5-0.5B | writing (default) | 498 MB | you want quick results |
| Qwen2.5-1.5B | writing | 1.1 GB | you want better summaries and can wait a little longer |

On a recent laptop, an answer takes about 3 to 5 seconds and a short summary
about 2 seconds.

## Questions

**Do I need a graphics card or a fast computer?**
No. Pithpad runs on the processor. The default models need about 600 MB of
memory.

**Does it work offline?**
Yes. It needs the internet only to download models.

**Can the AI be wrong?**
Yes. Small models sometimes get a detail wrong. That's why summaries and
rewrites are drafts you accept or discard, answers show their sources so you
can check them, and History keeps the note as it was before an AI change.

**Where can I see how much space it uses, or free it up?**
In **Models & settings → Storage**. **Delete models** removes the downloaded
models and never touches your notes.

**Windows or Mac?**
Yes. Each release has a Windows installer and a Mac app (`.dmg`); see
[Install](#install).

**The quick capture shortcut does nothing on Linux.**
On Wayland (the default on most new Linux desktops), apps can't see keys
pressed in other apps. Add the shortcut in your desktop's keyboard settings
instead, running `pithpad --capture`. **Models & settings → Quick capture**
shows the exact command, with a Copy button.

**How do I quit Pithpad completely?**
Closing the window keeps it in the system tray so quick capture works.
Choose **Quit Pithpad** from the tray icon, or turn off **Keep Pithpad
running when its window is closed** in **Models & settings**.

**Found a problem?**
[Open an issue](https://github.com/pithpad/pithpad/issues).

## For developers

Building from source, architecture, model details, measurements and the release
process are in **[docs/TECHNICAL.md](docs/TECHNICAL.md)**.
