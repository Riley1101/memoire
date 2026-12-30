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

## New in 0.4.2: a companion that reads, and never writes for you

<p align="center">
<a href="https://www.memoirewriter.app/companion">
  <img src=".github/shots/companion.gif" alt="The companion reads a chapter as a story and leaves two notes, each underlined on the page." width="900">
</a>
</p>

- **Ask about your writing**, or pick a reader: Proofread, Clarity, Story, Poem or Essay.
- **Full read** runs three of them, one at a time, and waits for you after each.
- **Notes stay on your words.** Mark one done, or say it's on purpose. Only small
  fixes can change your text, and only when you accept them.
- **Off until you turn it on**, in **Settings → AI** on the desktop. It runs on
  OpenRouter with your own key, or on Claude Code or OpenAI Codex with the plan you have.

[Watch a full read](https://www.memoirewriter.app/companion)

## Features

- **Plain Markdown** in a folder on your own disk.
- **Fast.** A native app in Rust, smooth past 400,000 words.
- **Binders** for chapters and scenes, in the order you choose.
- **A codex** that finds your characters, places and items in every chapter.
- **Branching history**, so no draft is lost.
- **Screenplays**, exported as script pages.
- **Export** to Word, PDF, EPUB, a web page or Markdown, and sync to GitHub or
  Dropbox if you like.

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

[Try it in your browser](https://www.memoirewriter.app/write), without the companion.

## Install

Download the build for your computer from [Releases](https://github.com/Riley1101/memoire/releases).

- **macOS** (Apple silicon or Intel): open the `.dmg` and drag **Memoire** into
  Applications, then follow the steps below the first time.
- **Windows**: run the `.exe` installer (or the `.msi`). If SmartScreen warns you,
  choose **More info → Run anyway**.
- **Linux**: the `.AppImage` runs anywhere; there's also a `.deb` and an `.rpm`.

<details>
<summary><b>Homebrew, apt and dnf</b></summary>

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

</details>

<details>
<summary><b>Opening it the first time on macOS</b></summary>

Memoire isn't notarized by Apple yet, so macOS blocks it once, however you installed it.

1. Open **Memoire**. When macOS says it can't be opened, choose **Done**, not **Move to Trash**.
2. Go to **System Settings → Privacy & Security** and scroll down to **Security**.
3. Next to the message about Memoire, choose **Open Anyway**, then confirm. The
   button goes after about an hour; if it's gone, open Memoire again.

</details>

Memoire updates itself, and refuses any update it can't verify. Installs from apt or
dnf are updated there instead; if you downloaded a `.deb` or `.rpm` by hand, add the
repository above to get updates.

## Your data

Nothing leaves your computer unless you turn on GitHub or Dropbox sync, or the companion.

With the companion on, what you ask it to read, the text around it and what it looks
up in your library go to OpenRouter, Anthropic or OpenAI, whichever you run it on. Your
conversations and its notes stay on your computer, unencrypted, in `~/.memorie/notes.db`.

Memoire backs up your writings, their history, your notes and your settings once a day
to `~/.memorie/backups`. Under **Settings → Storage** you can choose another folder, back
up now, or go back to an earlier backup. The backups aren't encrypted, so if you choose a
folder that syncs, your notes and conversations go with it. Sign-ins are never included.

If your library has a `.memoire` folder, the notes and conversations are kept there
instead, with your goals and personal dictionary. Sync carries the goals and dictionary,
and leaves out the notes and conversations unless you turn them on in **Settings → Cloud
sync**. If you turn them off again they're removed from Dropbox and from your GitHub
repository's current files, but the repository's history still has them.

## Feedback

Found a bug or have an idea? [Open an issue](https://github.com/Riley1101/memoire/issues).
To build Memoire or contribute, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Memoire is released under the [MIT License](LICENSE.md). The patched GPUI crates
in `vendor/` are by Zed Industries, under Apache 2.0, and epub-builder there is by
Lizzie Crowdagger, under MPL 2.0. The bundled fonts and dictionary keep their own
licenses.
