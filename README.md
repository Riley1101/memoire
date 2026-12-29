<p align="center">
  <img src="crates/memoire-gpui/icons/128x128@2x.png" alt="" width="128" height="128">
</p>

<h1 align="center">Memoire</h1>

<p align="center">Writing at the speed of thought.</p>

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/style-paper-dark.webp">
  <img src=".github/shots/style-paper-light.webp" alt="The Memoire editor showing a chapter called The Map That Moved on a warm paper page." width="900">
</picture>
</p>

Memoire is a free, open-source writing app for whole books. Your writing is
plain Markdown in a folder on your own disk.

## What's new in 0.4.0

Memoire has been rebuilt from the ground up as a native app in Rust, drawn on the
GPU. Same library, same files, same look, and much faster. It's a big change, so
keep a backup of your writing.

- **Native and fast.** Typing takes about 8 ms a keystroke in a 100,000-word
  manuscript, and stays smooth past 400,000 words.
- **Your settings come with you.** Updating from 0.3 keeps your library, history,
  goals, binder colours and preferences.
- **A library sidebar.** Favourites at the top, binders as a tree you can open
  in place, and a right-click menu to rename, duplicate, move, set a status or
  trash anything.
- **Open with Memoire.** Open Word, Scrivener, RTF, Markdown and text files with
  Memoire from your file manager, or drop them on the window, to import them.
- **Screenplays.** Write scripts in the standard elements, stored as plain
  Fountain. They export as script pages, in Courier with a title page and page
  numbers. Turn them on in **Settings → Writing**.
- **A codex that reads along.** It points out who goes missing across your
  chapters, and names you use often that have no entry yet.
- **Runs in a browser too.** [Try it at memoirewriter.app/write](https://www.memoirewriter.app/write):
  the same app, keeping its library in the browser.

Not in 0.4.0: the AI assistant, Revise, margin notes and comparing versions word
by word. A new [companion](#a-companion-that-reads-with-you), which leaves notes
and never writes for you, came in 0.4.2.

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/inspector-dark.webp">
  <img src=".github/shots/inspector-light.webp" alt="The scene panel beside the page, with the scene's status, synopsis and the codex entries it mentions." width="900">
</picture>
</p>

## Features

### Write

- **A quiet page** with four page styles (Paper, Classic, Minimal and Technical), each in light and dark.
- **Command palette.** Press ⌘K to find a writing, open the codex or run any command.
- **Smart punctuation, spellcheck and focus mode**, so nothing gets between you and the page.
- **A scene panel** for each scene's status and synopsis, and the characters, places and items it mentions.
- **Goals, not streaks.** Track progress without the guilt loop.

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/palette-dark.webp">
  <img src=".github/shots/palette-light.webp" alt="The command palette open over the editor." width="900">
</picture>
</p>

### Organise

- **Binders.** Folders become chapters and writings become scenes, nested as deep as you need, in the order you choose.
- **A library** with your binders and recent writings, and a sidebar of favourites and coloured binders.
- **A codex** for characters, locations, factions and items. Memoire finds each one in your writing and shows where it appears, chapter by chapter.

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/library-dark.webp">
  <img src=".github/shots/library-light.webp" alt="Home, with two binders, recent writings as pages, and the library sidebar showing favourites and the binder tree." width="900">
</picture>
</p>
<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/codex-dark.webp">
  <img src=".github/shots/codex-light.webp" alt="The codex for the book The Salt Atlas: entries by kind, and a chart of who appears in which chapter." width="900">
</picture>
</p>

### Keep every draft

- **Branching history.** Undo history branches instead of overwriting.
- **Go back to any version**, on any branch, and carry on from there.
- **Recently deleted.** Nothing is lost to a mis-click.

<p align="center">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset=".github/shots/history-dark.webp">
  <img src=".github/shots/history-light.webp" alt="The branching history panel beside the page." width="900">
</picture>
</p>

### A companion that reads with you

On the desktop. It's off until you turn it on in **Settings → AI**, and it never
writes your prose.

- **Ask about your writing**, or pick a reader: Proofread, Clarity, Story, Poem or Essay.
- **Notes stay with your words.** Each one is underlined on the page and waits
  beside it until you're done. Only spelling, grammar, punctuation and citation
  fixes can change the text, and only when you accept them.
- **Tell it about your book:** the tense, the spelling, and what you do on purpose,
  so it leaves those alone.
- **Runs on OpenRouter** with your own key, or on **Claude Code** or **OpenAI
  Codex** with the Claude or ChatGPT plan you already have.

### Share and sync

- **Export** to Word, PDF, EPUB, a web page or Markdown, with a title page and table of contents.
- **Optional sync** to your own GitHub repository or Dropbox folder, published as you close the app if you like.

## Install

Download the build for your computer from [Releases](https://github.com/Riley1101/memoire/releases).

- **macOS** (Apple silicon or Intel): open the `.dmg` and drag **Memoire** into
  Applications, then see [Opening it the first time on macOS](#opening-it-the-first-time-on-macos).
- **Windows**: run the `.exe` installer (or the `.msi`). If SmartScreen warns you,
  choose **More info → Run anyway**.
- **Linux**: the `.AppImage` runs anywhere; there's also a `.deb` and an `.rpm`.

Or use a package manager.

**Homebrew** (macOS)

```sh
brew tap riley1101/tap
brew trust --cask riley1101/tap/memoire
brew install --cask riley1101/tap/memoire
```

**apt** (Ubuntu 22.04, Debian 12 or newer, x86-64)

```sh
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSL https://riley1101.github.io/memoire/memoire.asc -o /etc/apt/keyrings/memoire.asc
sudo curl -fsSL https://riley1101.github.io/memoire/memoire.sources -o /etc/apt/sources.list.d/memoire.sources
sudo apt update && sudo apt install memoire
```

**dnf** (Fedora, x86-64)

```sh
sudo curl -fsSL https://riley1101.github.io/memoire/memoire.repo -o /etc/yum.repos.d/memoire.repo
sudo dnf install memoire
```

### Opening it the first time on macOS

Memoire isn't notarized by Apple yet, so macOS blocks it the first time, however you
installed it. On macOS 15 and newer, right-clicking and choosing **Open** no longer gets past this.

1. Open **Memoire**. When macOS says it can't be opened, choose **Done**, not **Move to Trash**.
2. Go to **System Settings → Privacy & Security** and scroll down to **Security**.
3. Next to the message about Memoire, choose **Open Anyway**, then confirm.

The button is only there for about an hour after you try to open the app; if it's gone, open
Memoire again. You only need to do this once.

0.3 updates to 0.4 by itself, and your library and settings carry over.

## Updates

Memoire checks for new versions in the background and downloads them quietly.
Nothing is installed until you restart, and you'll be offered a restart when an update is ready.
You can also check by hand in **Settings → Updates** or from the command palette.
Installs from apt or dnf are updated by your package manager instead. If you downloaded
a `.deb` or `.rpm` by hand, add the repository above to get updates.

Every update is signed, and Memoire refuses any update it can't verify.

## Your data

Your writing is plain Markdown on your own disk. Nothing leaves your machine unless you
turn on GitHub or Dropbox sync, or the companion.

With the companion on, what you ask it to read, the text around it and what it
looks up in your library go to OpenRouter, to Anthropic if it runs on Claude
Code, or to OpenAI if it runs on OpenAI Codex. Your conversations and its notes are
kept on your computer, unencrypted, in `~/.memorie/notes.db`; they aren't synced.

If your library has a `.memoire` folder, they're kept there instead, with your goals
and personal dictionary. Sync carries the goals and dictionary, and leaves out the notes
and conversations unless you turn them on in **Settings → Cloud sync**. If you turn them
off again they're removed from Dropbox and from your GitHub repository's current files,
but the repository's history still has them.

Memoire backs up your writings, their history, your notes and your settings once a day
to `~/.memorie/backups`. Under **Settings → Storage** you can choose another folder, back
up now, or go back to an earlier backup. The backups aren't encrypted, so if you choose a
folder that syncs, your notes and conversations go with it. Sign-ins are never included.

## Feedback

Found a bug or have an idea? Open an issue at
[github.com/Riley1101/memoire/issues](https://github.com/Riley1101/memoire/issues).

Want to build Memoire from source or contribute? See [CONTRIBUTING.md](CONTRIBUTING.md).

## Roadmap

A mobile companion is planned.

A plugin API is being explored.

## License

Memoire is released under the [MIT License](LICENSE.md). The patched GPUI crates
in `vendor/` are by Zed Industries, under Apache 2.0, and epub-builder there is by
Lizzie Crowdagger, under MPL 2.0. The bundled fonts and dictionary keep their own
licenses.
