# Memoire on GPUI

> **Done.** 0.4.0 replaced the Tauri app, whose source is at the tag `app-v0.3.3`. This is
> the record of the rewrite, not current instructions.

The plan for replacing the Tauri webview with a native GPUI app, and what has
been learned so far. The Tauri app keeps shipping until the GPUI app reaches
parity; then one PR removes `src/`, the Tauri shell and the npm tooling.

## Why GPUI

- `editor-core` already owns the document, selection, commands and history.
  In-process, the view calls it directly: no `invoke` per keystroke, no UTF-16
  conversion, no contenteditable ↔ DOM mapping (`rust-editor.svelte`,
  `editor/dom.js`, `input-rules.js` go away rather than being ported).
- GPU-drawn text, built for an editor (Zed). WebKitGTK on Linux is the slowest
  part of the current stack.

## Layout

```text
Cargo.toml              workspace root (src-tauri, crates/*)
rust-toolchain.toml     1.100: gpui 0.3 needs a newer std than 1.97
crates/
  editor-core/          the engine, unchanged (moved from src-tauri/crates/)
  memoire-core/         backend with no Tauri in it: AppState, writings, history,
                        codex, search, export, sync, indexer, AI workers
  memoire-gpui/         the new app; without its `desktop` feature, the editor
  web/                  the app in a web page (WebAssembly), for the website
src-tauri/              Tauri shell: commands, editor wire format, window wiring
src/                    Svelte UI, frozen as the behaviour reference
```

Run: `cargo run -p memoire-gpui -- path/to/writing.md` (the binary is `memoire`)

## Phases

| Phase | Work | Gate |
| --- | --- | --- |
| Setup | Root workspace, `memoire-gpui` drawing an `editor-core` document read-only | done |
| 0 | Extract `memoire-core`: fs, undotree, codex, search, export, git, dropbox, workers. `tauri::State` → plain `AppState`, `AppHandle.emit` → an event sink. Tauri app unchanged in behaviour | done |
| 1 | **Editor spike**: caret, selection, typing, IME, undo, marks through `editor-core` commands; virtualised scrolling | done; IME confirmed on Hyprland |
| 2 | **Foundations for an identical UI**: design tokens generated from `app.css`, `localStorage` carried over, bundled fonts, icons, component kit, window frame | in progress (below) |
| 3 | **Writing screen** (`[lexical]`), the screen used all day: paper surface per flavour, title and byline, Markdown styles, autosave and version history through `memoire-core`, toolbar and command bar, find, outline, stats and goals, scene info, focus mode, smart punctuation and auto-pair, spellcheck, link popover, slash menu, history, backlinks, margin notes, codex mentions | |
| 4 | **Home and library** (`/`): redesigned as folders and pages (below): binder sidebar and tree with drag to move, recents, trash | in progress |
| 5 | **Overlays**: ⌘K, project search, shortcuts, import and export dialogs, toasts, the closing screen | |
| 6 | **Other screens**: settings, binders, codex | |
| 7 | **AI**: assistant, chat, Revise, grammar, all on OpenRouter | |
| 8 | **Cutover**: packaging, updater, macOS frame and menus, Windows settings import (WebView2), then the last Tauri update ships this app and Tauri and Svelte go | packaging, updater, menus and the Windows settings import done; the macOS frame to come |

Each screen is ported against screenshots of the Tauri app side by side, in
every flavour, light and dark. A screen is done when the two can't be told
apart, not when it works.

### Phase 1 go / no-go

All must hold, or the rewrite stops and the Tauri app loses nothing:

1. IME composition works under fcitx5 on Wayland, and on macOS.
2. A 100k-character document types and scrolls without visible lag.
3. Spellcheck squiggles from a Rust dictionary (`spellbook` + Hunspell dictionaries).
4. Copy and paste of Markdown and HTML (rich paste is a feature today).

## The editing surface (Phase 1, so far)

`crates/memoire-gpui/src/editor/`:

- `mod.rs` — `EditorView`. Each text block is GPUI's own `StyledText`; a
  canvas under it paints the selection and caret and hands the block's
  `TextLayout` back for hit-testing. Blocks render through `gpui::list`,
  so only the visible ones are laid out; an edit splices the list where the
  block ids changed and re-measures the blocks it touched. A caret moved
  to a block that isn't on screen scrolls to it first, then the paint scrolls
  it fully into view. Arrow keys, Home/End, word motion,
  clicks, drag, double/triple click, Enter, Backspace by grapheme, ⌘B/⌘I,
  Tab/⇧Tab in lists, copy/cut/paste as Markdown, undo/redo, ⌘S. Every edit is
  an `editor-core` command, applied in process.
- `input.rs` — the platform input handler. The input method sees the caret's
  block; a composition lives in the view only, drawn underlined, and reaches
  the engine as one `InsertText` when committed, so it never adds history.
- `text.rs` — one display string per block with one `char` per engine offset,
  and the conversions between engine chars, layout bytes and IME UTF-16.

Measured so far:

| Check | Result |
| --- | --- |
| Typing, Enter, End, selection, undo, save | Driven with `wtype` in a headless sway: correct, file round-trips (`**bold**`) |
| 120k-character document | Edit → caret painted, release: median 7.2 ms, p95 9.3 ms rendering every block; **median 2.8 ms, p95 4.9 ms** virtualised |
| Virtualised scrolling | Ctrl+↓ to the end, 60× ↓ across two screens, Ctrl+↑ back: caret stays on screen and lands on the right line |
| IME logic | Tests drive the input handler: composition stays out of the document, commits as one undo step, replaces a selection, UTF-16 ranges across emoji |
| IME on a real compositor | Not yet verified: headless sway never activates text-input for the app (it does enable it and send the cursor rectangle). Needs a manual check on Hyprland + fcitx5 and on macOS |
| Bold / semibold | Fixed with static instances of Source Serif 4; bold italic still falls back to italic |

Testing note: each `wtype` invocation creates a new virtual keyboard and its
first key is dropped; drive a sequence in one invocation, starting with a
throwaway key. Below `-d 40` key repeats get lost under load.

### Typing in long writings

The cost of a key, measured from outside the app with
`scripts/bench/typing_bench.py`: a release build on a fresh `HOME`, 200
characters typed with one `wtype -d 40` call (about 22 keys a second, so
46 ms between keys) at the end of a generated article, CPU of the whole
process summed from the first key until idle, less the idle baseline,
divided by 200. Backlog is how long it stays busy after the last key. Median
of 3 runs on an i7-1360P under Hyprland; the typed text reached the saved
file in every run.

| Words | 1k | 10k | 50k | 100k | 200k | 400k |
| --- | --- | --- | --- | --- | --- | --- |
| CPU per key | 4.5 ms | 4.8 ms | 6.0 ms | 7.6 ms | 10.2 ms | 15.9 ms |
| Backlog | < 0.1 s | < 0.1 s | < 0.1 s | < 0.1 s | < 0.1 s | < 0.1 s |

![CPU per keystroke by article length, GPUI against Tauri 0.3.3](images/typing-cpu-per-key.svg)

![Seconds behind after the last key, GPUI against Tauri 0.3.3](images/typing-backlog.svg)

Until this fix (at `64a261a`) a key cost 48 ms at 100k words, 162 ms at
200k and 472 ms at 400k, and typing fell 87 s behind at 400k. The word count, asked for
after every edit, listed every text block's id and then looked each one up
with `Document::block`, a search of the whole tree that allocates each
block's children as it goes: O(blocks²) a key. The fix, and the rules it
leaves:

- Whatever reads the whole writing walks the blocks in order
  (`text_block_refs`); it never looks blocks up by id one at a time. The same
  pattern was in the character count, find, the scene panel's contents (a
  lookup per heading, every frame) and the drawing of each block on screen.
- The word count keeps each block's count beside a copy of the block, and
  recounts only blocks that differ, so a key recounts one paragraph. The
  character and selection counts are kept until the text (or the
  selection) changes. Anything a `render` asks for runs on every frame,
  caret blinks included, so it is cached there or it is cheap.
- What was left at 400k words was the engine's edit (about 4.5 ms), the
  word count's walk (4 ms) and the render (2 ms); the table above predates
  the engine fix below.
- `Document::block` remembers the top-level index it last found each id
  under, and checks it on use, so a lookup is not a search of the whole
  writing. A command looks up several blocks; replace-all runs thousands of
  commands, and 5,000 replacements at the end of a 400k-word writing went
  from 4.7 s to 125 ms. `apply_all` folds a batch's undo steps into its
  entry once, and starts an entry of its own rather than joining the edit
  before it.
- The scene panel's codex section keeps the entries the writing names and
  its plain text per revision: it had rebuilt them on every frame, caret
  blinks included (6 ms at 400k words).
- Autosave stays on the main thread: about 30 ms at 400k words (Markdown
  21 ms, the version 4–10 ms), once, two seconds after typing stops.

`scripts/bench/charts.py` redraws the two charts from the medians. The Tauri
figures are the shipped 0.3.3 AppImage, measured the same way.

Pasted HTML (a web page, Word, Google Docs) comes in as Markdown, ported
from `html-paste.js` into `editor/html_paste.rs`. GPUI's clipboard only reads
plain text, so the HTML is read with `arboard`, off the main thread: when the
app owns the clipboard, its own event loop has to answer the request.

Spellcheck (`spell.rs`) reads a Hunspell dictionary with `spellbook`: the
system's for the locale (`/usr/share/hunspell`) when there is one, else the
bundled en_US from SCOWL (`assets/dictionaries`, licence alongside), which
leaves words in other scripts alone. It loads off the main thread at start.
Misspellings get a wavy underline, except the word the caret ends; a
right-click offers up to five corrections and "Add to dictionary", kept in
`writing.personalDictionary`. On and off in Settings and the palette, as the
Svelte app's `writing.spellcheck`.

Tables draw as a grid after `.markdown table`: equal columns (GPUI has no
table layout), the header row bold on a muted ground. Each cell is an
ordinary stack of editable blocks, so the caret, typing and saving work as
in a list item. Up and Down take the nearest block in the direction of travel,
then the nearest across, so they move by row; a click breaks ties across.

Pictures (`editor/figure.rs`). A paragraph holding only an image is a
figure (`Block::figure` in `editor-core`): drawn as the picture, its own
size shrunk to the column and to 70% of the window's height, its description
(alt text) as a caption under it. Its two caret positions sit either side,
drawn as a tall bar. A click selects it, with a menu (Description, sizes,
Replace…, Show file, Remove); a double-click edits the description.

A figure can be resized by dragging a handle on either side (it stays
centred) or with the menu's Auto, Small, Medium and Full. The width is a
percentage of the column, written after the alt text as Obsidian does:
`![The quay|50%](…)` (`editor_core::split_width`). Exports drop it from the
alt text; other Markdown apps show it as part of the description. Typing beside a
figure starts a paragraph of its own, and a delete at its edge selects it
rather than join it to text, so it stays a figure. A missing file or a
picture that can't be had shows a card saying so.

Pictures come in by paste (GPUI's clipboard does carry images), by dropping
files on the writing, from the palette's "Insert image…" or `/image` (the
system file picker). `memoire_core::images` copies each into the binder's
`Images` folder (`Images` at the top for loose writings), named by a slug
and the bytes' hash so the same picture is kept once, and the writing links
to it relatively. `Images` folders are hidden from binders and reserved,
Dropbox sync carries them, and moving a writing rewrites its image links,
copying pictures into the binder it lands in. Once something leaves the
trash for good (Delete forever, Empty Trash, the 30-day purge), pictures
the app saved that no writing links to, in the library, the trash or any
version, are removed (`images::remove_unused`); a file put in `Images` by
hand, or saved in the last day, is never touched.

A picture on the web (`http`, `https`) is fetched when its figure first
comes into view (`images::download`, on the sync runtime: PNG, JPEG, GIF or
WebP, up to 25 MB) and kept in memory for the rest of the run, shared by
every writing; a card says so while it loads or if it can't be had. It
isn't copied into the binder: the writing keeps the link, and the figure's
menu opens it in the browser instead of showing a file.

An image amid text is drawn as a picture glyph, as GPUI's shaped text can't
hold one.

Exports carry pictures (`memoire_core::export`): each writing's links are
made absolute as it is loaded, then HTML embeds them, EPUB packs each file
once under `images/`, Word converts them to PNG and PDF hands them to Typst.
A figure is centred at its width with its description as the caption; a
picture amid text is a line high. A missing or web picture keeps its alt
text, as before.

## Foundations (Phase 2)

**Tokens.** `crates/memoire-gpui/src/theme/tokens.rs` is generated from the
Svelte app's own compiled CSS by `scripts/gpui-tokens/run.sh`. Headless
Chromium resolves the cascade for every class combination the layout puts on
its root (light/dark × 7 palettes × 4 flavours, and 2 densities for lengths).
Colours are then resolved by `color.py` to the CSS Color 4 spec, because
Chromium paints an oklch `color-mix` with a powerless hue (anything mixed with
`white` or `transparent`) as hue 0, which is pink. The two agree on all 5,782
values where Chromium isn't affected. Rerun the script after changing the CSS;
the tokens can't drift while both apps exist.

**Settings and history.** The Svelte app keeps far more than the theme in
`localStorage`: the daily word log, goals, binder colours, panel widths, the
last writing, export settings. `store.rs` keeps the same keys with the same
JSON values in `~/.memorie/ui-state.json`, so each ported screen reads what its
Svelte counterpart read. It imports WebKit's database whenever that is newer,
so while both apps are in use whichever ran last wins. Linux (WebKitGTK) and
macOS read WebKit's SQLite file; Windows reads WebView2's LevelDB folder
(`%LOCALAPPDATA%\com.memoire.app\EBWebView\Default\Local Storage\leveldb`)
with `rusty-leveldb`, from a copy, as the Tauri app may hold its lock. The
reader is tested against a database written the way Chromium writes one; not
yet against a real WebView2 profile.

**First launch, saving, the log and the menu bar.** With no
`~/.memorie/config.yaml` the app writes the default one, as the Tauri app
did, so a first install has a library to write in. Writings, the config, the
settings and the version history are saved through `fs::write_atomic`: a
hidden file beside the real one, flushed, then renamed over it. Started from
anywhere but a terminal, what the app reports goes to
`~/.memorie/logs/memoire.log` (Settings › Storage shows it), panics with
their backtrace. macOS gets a menu bar (Memoire, File, Edit, View, Help) and
⌘Q, which saves first as closing the window does; Ctrl+Q quits elsewhere.

**Fonts.** GPUI ignores a variable font's weight axis, so weights are static
instances (`fonttools varLib.instancer`) with their name tables set to the
real family. Public Sans' default instance calls itself "Public Sans Thin",
which silently fell back to a system sans until renamed. Bundled now: Source
Serif 400/500/600/700, italic and bold italic, Public Sans 400/600/700, Playfair Display
400/600, JetBrains Mono 400. Still to add: a slanted Public Sans, since WebKit
synthesises its italic and GPUI doesn't.

**Prose.** `editor/prose.rs` is `.markdown`: the typography plugin's computed
values (read in headless Chromium from the built CSS, per flavour and theme)
as ems of the writing's size. Block margins collapse as CSS collapses them
(`margins` in `editor/mod.rs`), so the vertical rhythm measures the same as
the web editor to the pixel. Two things the cascade does that are easy to
miss: `.font-writer` compiles to the serif in every flavour (`@theme inline`),
and `ch` in `.writing-surface` comes from the system UI face, not Public Sans
(Liberation Sans via fontconfig on Linux). Text CSS draws with `::before`,
`::after` and `text-indent` (quote marks, the manuscript indent) is a
`Decoration` around a block's text that the caret never enters. Known
differences: inline code keeps the line's size (GPUI sets a line in one size,
CSS uses 0.9em) and has no padding; no letter-spacing; no drop cap in Paper
yet. Code blocks copy the web app's near-invisible light-mode text on purpose
(`--tw-prose-pre-code` meant for a dark block).

**Interface font.** `--font-ui` is `-apple-system, BlinkMacSystemFont,
'Public Sans', …`, and the webview never gets past the first entry: macOS has
it, and on Linux WebKitGTK asks fontconfig, which always answers (Liberation
Sans here, measured to the pixel against the Tauri sidebar). So the chrome is
set in the system UI face (`theme::system_ui()`), not Public Sans.

**Library sidebar.** `library.rs` is the docked panel from
`binder-sidebar.svelte`: home and search, the shared codex, binders with
their colours (chosen, or hashed from the name as `binderColour` does) and
counts, the trash and settings. The toolbar's library button toggles
`libraryOpen` and shows pressed while the panel is docked (the web app left it
unpressed, unlike the scene panel's). Still to come: the rows' navigation (the
screens they open aren't ported), the binder context menu and new-binder
field, the sync row, and the sheet below 1024px.

**Home and the shell.** The GPUI app has its own home, simpler than the
web app's list/grid: the writing to continue (`lastWriting`, with its last
lines), the five before it, and "All writings". Typing anywhere finds by title;
arrows and Enter open. Times are when the writer last saved (the history
file's mtime), not the file's, which sync touches. `shell.rs` owns the frame,
the library panel and which screen shows, and saves the open writing before
it is left or the window closes. The sidebar's home and binder rows navigate
(a binder shows its writings; choosing it again shows all).

**Slash menu and selection pill.** `editor/slash.rs` is `slash-items.js`: the
items in the engine's commands, the trigger (a `/` at a word start, no space
since, in a paragraph or heading) and the fuzzy ranking. `editor/popover.rs` draws the menu and, under a
finished selection, the Bold/Italic pill (lit when the selection carries the
mark). Both hang from what the caret's block painted (`EditorView::anchor`):
when that moves, the paint asks for one more frame, and GPUI's `anchored`
flips them above the line when there's no room below, which Tauri never did.
While the menu is open it takes ↑ ↓ Enter Tab; Escape shuts it until the
query changes, or lets go of a selection. An item runs as one edit with the
`/query` it replaces. The placeholder says `/`, not Tauri's stale `:`.

**Text field and links.** `ui/field.rs` is the one-line field GPUI lacks,
on the platform input method like the editor. `TextField::multiline` is the
same field as a text area: wrapped by GPUI's own text layout, Enter breaks
the line, ↑ ↓ move between rows, ⌘/Ctrl+Enter submits. Clicks and the caret
go through `ui/text_layout.rs`, shared with the editor, which keeps them on
the row a soft wrap draws them on. The link editor
(`editor/links.rs`, `editor-link-popover.svelte`): ⌘K on a selection or a
link opens the form (with nothing to edit, ⌘K goes on to the command menu);
`/link` and the pill's Link button open it too, `/link` asking for the text as
well. A caret in a link shows where it goes, with edit and remove; ⌘-click or
clicking the address follows it, and a `#writing/` link opens that writing.

**Command menu.** `palette.rs` is `cmdk.svelte`, opened with ⌘K from anywhere
(the sidebar's Search and the writing's ⌘K chip too). It lists recent writings,
title matches, and writings whose text holds the query (`memoire_core::search`
on a background thread, after a 180ms pause). It also offers the open
writing's commands: go home (⌘⇧H, the keyboard way home), save, show the
library. It creates "title" or a new untitled writing (⌘N) beside the open
writing or in the binder home shows. Two changes from Tauri: commands match
only when every typed word is in their label or keywords, and Create comes
after the matches, so Enter on an existing title opens it rather than making
a twin.

**Keys.** `keymap.rs` binds every key in the app, per platform: the macOS HIG
on a Mac, the GNOME HIG and Windows conventions elsewhere (Ctrl+Home for the
start of the writing, Ctrl+, for settings, Alt+Up for the folder above, F3
for the next match on Windows). Tooltips, menus and the command menu read
their key labels back from those bindings with `keymap::hint`, so a hint
can't name a key that does something else. ⌘? / Ctrl+? (also ⌘/ and Ctrl+/)
opens `shortcuts.rs`, a glass sheet listing them. Ctrl+U no longer opens the
history; it moved to Ctrl+Alt+Shift+H.

**Versions and history.** `versions.rs` holds the shared `UndoTree` (the
config's `undotree_dir`) as `AppState` does without the rest of it. A writing
opens from its current version before the file, as `read_writing` does, and
each save records a version, as `save_writing` does. Before this the GPUI app
wrote the file only, so the Tauri app (which reads the history first) showed
an older text. `history.rs` is `GitGraph.svelte`: ⌥⇧⌘H (Ctrl+Alt+Shift+H) or the toolbar's clock
opens the panel in the library's place (one or the other, as in Tauri).
Versions are newest first on lanes, and clicking one saves unsaved edits and
then goes back to it. One change: a branch newer than its parent lane's last
version used to curve into nothing; the parent lane now runs on up to it.
Compare (Revise mode) waits for Revise.

**Still to come in this phase:** the 79 Lucide icons as SVG assets; a small
component kit matching the shadcn primitives the UI uses (button, field,
tooltip, popover, menu, dialog, sheet, toast, resizable panels); the window
frame with the floating sidebar and paper on it.

## The core seam (Phase 0)

- A UI owns an `Arc<memoire_core::AppState>`, made by `load_startup()` then
  `AppState::start(startup, events)`. `start` also tidies the trash and
  watches the content directory for the indexer.
- Background work reports through `EventSink::emit(event, json)`, with the
  event names the Svelte app already listens for (`index-progress`, chat
  stream events). Tauri forwards them to the webview; GPUI will turn them into
  entity updates.
- `read_writing` / `save_writing` are the one read and save path: version
  history first, then disk; one write, one version, one watcher event.
- `sync_on_exit` is the auto-push. Writing out unsaved text first is the UI's
  job (the webview flush in Tauri).
- Most Tauri commands still hold their own glue (lock config, call a module).
  Move a command's body into `AppState` when the GPUI app first needs it,
  rather than all at once.

## Known gaps and risks

| Area | Status |
| --- | --- |
| Rich-text editing surface | Ours to build on `editor-core`: layout, caret, hit-testing, tables, images |
| Spellcheck | GPUI has none; `spellbook` + squiggle rendering |
| Accessibility | gpui 0.3 ships AccessKit roles and actions (`examples/a11y.rs`); a text editor role still needs checking |
| HTML clipboard | GPUI's clipboard is text and images; HTML reading needs checking per platform |
| Fonts | Bundled fonts must be TTF/OTF (the web build ships woff2). GPUI does not apply a variable font's weight axis, so bold and semibold ship as static instances (made with `fonttools varLib.instancer`). Bold italic is the 700 instance of Adobe's variable italic (4.005R) at opsz 14, where its widths match the bundled italic, subset to the same characters |
| Markdown in AI chat, code highlighting | gpui-component's markdown view; tree-sitter or syntect instead of shiki |
| Widgets | gpui-component (1.0 on crates.io) covers dialogs, menus, select, inputs |
| Glass / blur | Liquid glass from a backdrop blur added to a vendored GPUI (`vendor/README.md`): `Chrome::glass` blurs and saturates what's behind, under a thin tint with a bright rim. Drawn by the wgpu renderer (Linux); Metal and Direct3D don't blur yet, so glass is solid there |
| API churn | gpui is pre-1.0 (0.3 on crates.io); pin versions, upgrade deliberately |
| Shared lockfile | Adding gpui bumped a few Tauri deps within semver (tokio, libc, toml); the Tauri crate still checks |

## Packaging and updates

`.github/workflows/release.yml` packages the GPUI app with cargo-packager
0.11.8 (config in `crates/memoire-gpui/Cargo.toml`): the `.app` (archived
for the updater) and a DMG for both Mac architectures, NSIS and MSI
installers for Windows, an AppImage and a `.deb` for Linux, and an RPM made
with cargo-generate-rpm, since cargo-packager has none. Every file is signed
with the key the Tauri app's updater trusts. Both workflows run by hand only.
`release.yml` with "prerelease" ticked makes a draft prerelease of any
branch; unticked it makes the stable draft and fast-forwards `main` to that
commit. Drafts are published by hand. `build.yml` builds and tests the app on
all four targets, with the formatting and clippy checks.

Installs of the Tauri app (0.3.x) update onto this one through their own
updater, so each installer is made to replace the Tauri app's:

- The product name (`memoire`), identifier (`com.memoire.app`) and binary
  (`memoire`, renamed from `memoire-gpui`) are the Tauri app's, so the NSIS
  installer writes to the same folder and registry keys, the Mac bundle keeps
  its identity, and the Linux packages keep `/usr/bin/memoire`.
- The MSI uses Tauri's UpgradeCode (`packaging/wix/main.wxs`); cargo-packager
  derives a different one, which would install a second copy beside it. The
  template also relaunches the app after an update (`AUTOLAUNCHAPP`).
- `latest.json` keeps the Tauri updater's shape and every key the Tauri app
  was shipped under (`darwin-*`, `windows-x86_64-{msi,nsis}`,
  `linux-x86_64-{appimage,deb,rpm}`): a Debian or RPM install sent an AppImage
  fails to update. `.github/scripts/updater-manifests.py` writes it from the
  release's signatures.

The GPUI app's own updater (`src/updater.rs`, `cargo-packager-updater`)
can't read that shape, so it reads `latest-gpui.json`, keyed
`<os>-<arch>-<format>` by how the copy was installed (an NSIS install in the
user's local app data, an MSI one elsewhere). Like the Tauri app it looks 10 s
after launch and every 6 hours, downloads in the background and offers
Restart in a toast that stays. Debian and RPM installs don't update
themselves, nor do debug builds. Like the Tauri app, Restart publishes to
cloud sync first when auto-push on exit is on (on Windows the installer ends
the process, so it has to come first). Settings' Updates pane shows the
version, looks on demand, shows the download's progress and the release's
notes, and offers Restart; ⌘K has "Check for updates" / "Restart to update".

The AppImage leaves out the Wayland, xkbcommon and some xcb libraries
(`excluded-libraries`): copies from the CI's Ubuntu 22.04 shadow the host's
and break newer Mesa on Wayland (tauri#15976).

Still to check on real machines before 0.4.0 ships: a 0.3.3 install of each
kind updating to it, and the Mac and Windows packages at all (built only in
CI). macOS code signing and notarization aren't set up, as they weren't for
the Tauri app.

## Import and "Open with"

Import (`src/import_dialog.rs`) is the Tauri dialog on the same
`memoire_core::import`: Word (`.docx`, optionally split at headings),
Scrivener (`.scriv`), RTF, Markdown and plain text, and folders of Markdown
(Obsidian vaults). It opens from the Home toolbar, the command menu and
⌘⇧I / Ctrl+Shift+I, and with its files listed when files are dropped on
Home.

"Open with" offers the app for every type import takes, never as the type's
default: `file-associations` in `Cargo.toml` (role `viewer` on macOS), a
ProgId listed in each type's `OpenWithProgids` in the WiX template (its
stock `Extension` would take over `.docx` and `.txt`), and `MimeType` in the
Linux desktop files. Linux knows no type for Scrivener, so
`packaging/linux/memoire-mime.xml` adds `.scrivx`, the file inside a
`.scriv`, which on Windows and Linux is a plain folder; import takes a
`.scrivx` as its project. A file in the library opens as itself; anything
else opens in import.

macOS hands the files to the running app (`on_open_urls`). Windows and Linux
start the app again, so `src/open_with.rs` keeps one copy: the first listens
on a local socket (`$XDG_RUNTIME_DIR/memoire-open.sock`, a named pipe per
user on Windows) and a later one hands its files over, waits for the answer
and quits; launched with none, it brings the window forward. A socket left by
a crash is taken over. Without a runtime folder each copy runs on its own.

Checked on Linux (Hyprland): the hand-over, a second plain launch, and a
stale socket. Still to check in the built packages: the Windows and Mac
"Open with" entries, and a `.scriv` on a Mac without Scrivener, where it's
only a folder.

## Scene panel

Ctrl+Shift+O, the toolbar's panel button or the command menu opens it at the
paper's right; whether it's open is remembered across writings (`outlineOpen`).
It holds the scene's status as a row of chips (a click sets a preset, a second
clears it; + asks for one of the writer's own, which shows as a chip of its
own) and the synopsis as plain serif text, edited in place, both written to
the writing's front matter (`scene.rs` keeps every other field as it was); and
the writings that link here, found on a background thread. The headings are
on the contents rail instead (`toc_rail.rs`): a dash for each down the
paper's right edge, two levels deep, the one being read in the accent; it
opens into their titles when the pointer reaches it, and the closed rail
draws at most 22 dashes, round the one being read. Notes and "In this scene" wait for the
features behind them.

## Trash

The trash icon at the library's foot, or the command menu, opens the trash as
a page in Home's place, the library beside it with the icon lit (an open writing
is saved and closed first, as for settings). Each item is a row: what it was,
where it lived, when it went; the row under the pointer or selected shows Put
back and Delete as text. The top bar says how many and that they're kept 30
days, with Empty trash… at its end. What's done is said in a toast. Keys: ↑ ↓
pick, ↵ puts back, ⌫ asks to delete forever, Esc goes back to the binder or
folder Home was showing. Deleting forever asks in a bar at the foot of the
page, with Cancel lit; Tab lights Delete forever instead. Double-click puts an
item back.

"Move to trash" in the command menu (shown only once typed for), or on a tile,
trashes it and says so in a toast with Undo (`offerUndo` in
`trash.svelte.js`); trashing the open writing goes to its folder first.
Anything past the 30 days goes at startup, as in Tauri.

## Toasts

`toast.rs`, after `toast.js` over svelte-sonner: a stack in the bottom-right
corner, newest at the bottom, three at most. Success and error kinds, each a
message, an optional line under it and an optional text action (Undo). Each goes
after 4 s, but not while the pointer is over the stack; ones that came due go
1.5 s after it leaves. A close button shows on hover. `toast::show(Toast, cx)`
from anywhere. Failures that only went to stderr before (opening, making,
renaming or moving a writing or folder, a link to a missing writing) are error
toasts now. Sticky toasts, keys and Try again come when something needs them.


## Word count and goals

`stats.rs` and `goals.rs`, after `editor-stats.svelte` and `writingState`.
The command bar is one pill, the count ("N of M words" with a selection), with
⌘K beside it only while the pointer is over it. The count opens a popover:
words, characters other than whitespace, reading time at 238 words a minute
("4 h 31 min" past the hour), then only the goals that are set, each a line
and a bar that turns green when met. "Set a goal…" (or "Edit goals") shows a
field for Today, This writing and the binder, saved as typed; Enter or Escape
closes.
A ring beside the count shows this writing's goal, else today's. Goals and
the daily tally are where the Svelte app keeps them in the `writing` object
(`dailyGoal`, `sceneGoals`, `projectGoals`, `log`), so both apps share them.
Every change in a writing's word count after it opens goes on today's tally,
never below zero, and days past 90 drop off. The binder's total is the
library's count of its other writings plus this one, live. Settings → Writing
has the daily goal too.

## Cloud sync

`sync.rs`, after `sync.svelte.js`, `git.svelte.js` and `dropbox.svelte.js`,
calling `memoire_core::{git, dropbox}` as the Tauri commands do and reading
and writing the same `config.yaml` (`sync_provider`, `github_repo`,
`auto_push_on_exit`, `dropbox_folder`, `dropbox_auto_push_on_exit`). Core's
network calls need tokio: they run on a two-thread runtime of their own and
are awaited from GPUI; git's blocking calls go to its blocking pool.

- Settings → Cloud sync: one card, "Sync with" (This machine, GitHub,
  Dropbox) at its head and the account under it. GitHub signs in with the device code (the page opens, the code shows with
  Copy, Cancel), then owner/repo with Save and Import, the changes and a
  commit message with Commit & Push. Dropbox signs in through the browser,
  then its folder with Save and Pull, the changes and Push. Each has
  auto-push on exit. A session that can't be read says why in the pane, not
  in a toast at every launch.
- The library's foot is a strip of icons: Settings, the trash and, with a
  provider picked, sync. Sync wears a badge, the count to publish or a dot
  while not set up; its tooltip says which. A click publishes, or opens the
  Cloud sync pane when not set up. Publish in ⌘K too. Both go to the
  preferred storage only.
- Closing the window with auto-push on: the window waits for the push, a
  toast says so, then the app quits; closing again quits at once.
- Results and failures are toasts. Avatars are the initial: fetching the
  picture isn't worth it.

## Writing toolbar and library header

The writing's toolbar is plain icons, no capsules: back and the library on the
left, the title with the save state as a dot beside it (grey while editing,
green once saved, the time in its tooltip; a failed save is still spelled out
and clickable), the scene panel and a ⋯ menu (History, Export…) on the right.
The tile menu and the ⋯ menu share `ui::menu` and `ui::menu_item`.

The library's top bar is the trail from the binder (the sidebar's Home is the
way out), slash-separated with no count. Past three names the middle folds into
a "…" whose menu lists the folders it hides, so the trail never grows wider than
Binder / … / Parent / Folder. Then the export and new-folder icons, and New as
the one filled button. Section headings show only when a page holds both folders and
writings. A selected tile wears a ring; hovering only fills it.

## Review fixes (Dec 2026)

- A writing that can't be saved is never closed: going home, opening another,
  trashing it or closing the window waits, and the command bar says why
  ("Not saved: …") until a save works.
- Opening the writing that's already open just focuses it; reading it again
  had dropped its unsaved edits.
- A new writing whose name an old, deleted one used starts empty: its empty
  text becomes the current version, since reads prefer the history.
- Writings are dated from the configured history folder, not a fixed one.
- Only web, mail and writing links open; anything else isn't handed to the
  system to run.
- The popover hides while the caret's block is scrolled away.
- The sidebar's new-binder button is hidden, and Export is
  disabled, until those are built: no controls that do nothing.
- Home's Continue excerpt reads the current version, as opening it does.

## Shared history, trash, narrow windows (Dec 2026)

- Both apps at once: `UndoTree` re-reads the index, and any history it holds
  with no unsaved changes, when the file on disk changed since it last read
  or wrote it, before every read or change. Neither app writes over the
  other's versions from a stale copy. (Core change; Tauri gets it too.)
- A writing's history goes into the trash with it (`.trash/<id>/<name>` in
  the index), comes back with it under the name it comes back as, and goes
  when it is deleted for good, emptied, or expires. Both apps do this through
  `trash::{stash_history, unstash_history, forget_history,
  forget_all_histories}`.
- Below 1024px the library button opens the library as a sheet over the
  writing; a click outside it or Esc closes it.
- The status menu closes on a click outside it or Esc; the custom status
  keeps what was typed when focus leaves it.

## Writing experience (Dec 2026)

- Autosave: two seconds after the last edit. The toolbar shows "Editing…",
  "Saved just now" (refreshed every 30s), or "Couldn’t save · Try again" in
  red, which retries on click.
- Typing rules (`editor/typing.rs`, a port of `input-rules.js`): Markdown
  shortcuts at a paragraph's start (`#`–`######`, `-`/`*`/`+`, `1.`/`1)`,
  `>`, ```` ``` ````), smart punctuation (em dash, ellipsis, curly quotes)
  and paired brackets that wrap a selection. Backspace removes an empty pair.
  None of it applies in code. The `writing.smartPunctuation` and
  `writing.autoPair` prefs turn it off.
- Return in a list item starts a new item, which is unticked in a task list.
  On an empty item it leaves the list (editor-core `split_list_item`).
- Focus mode (Ctrl/⌘+. or the command menu): the panels go away, the
  toolbar and word count fade until hovered, every block but the caret's
  dims, and the caret line stays mid-screen. Esc or going home ends it. With
  `writing.focusFullscreen` it also goes full screen, and leaves full screen
  only if it was the one that entered it.
- A caret on a soft wrap is drawn at the start of the lower row, where typing
  puts the text. GPUI puts it at the end of the upper row, which also made
  Down stick there. A click, End, or Up/Down aimed at a row's right edge
  lands before the wrap.
- Find in this writing (`find_bar.rs`, `editor/find.rs`): Ctrl/⌘+F, with
  the selected text as the query. Ctrl+H (⌘⌥F) adds replace. The pattern
  comes from `memoire_core::search::build_regex`, so case, whole word and
  regex behave as in the project search; `$1` / `${name}` expand in regex
  mode. Every match is highlighted and the current one is selected, which
  also scrolls it into view. ↵/⇧↵ or Ctrl+G/Ctrl+⇧G step through the matches;
  from a caret moved in between, the nearest match in that direction is
  next. Replace changes the selected match only, so nothing is replaced
  unseen. Replace All (Ctrl+↵) is one undo step. Esc closes the bar and
  leaves the match selected. Edits made with the bar open are rescanned
  (per document revision).

**Settings** (`settings.rs`, from `routes/settings/+page.svelte`): its own
sidebar of panes in the library's place, one pane on the paper. Opening it
saves and closes the open writing, as the web app's route does; "Writings"
goes home. Ported panes:

- Writing: paragraph style, smart punctuation, auto-close brackets, focus
  mode full screen, all in the `writing` object (`Store::set_in` keeps the
  entries this app doesn't read, such as the word log and goals).
- Appearance: theme (System follows the desktop live, through
  `observe_window_appearance`), density (with its text size, as
  `setDensity`), accent colour and style. `theme::refresh` re-reads the theme
  from the store and redraws every window, so changes show at once.
- Storage: the content and history folders.

Not ported, as their features aren't: spellcheck, codex highlighting, the
experimental Rust editor switch, and
the AI pane.

**Export** (`export_dialog.rs`, `manuscript.rs`, from `export-dialog.svelte`
and `export.js`): opened from the toolbar's export button or "Export…" in
⌘K, over the open writing (saved first) or, from home, the binder showing.
It offers the writing and each folder up to its binder, starting on the
binder. `manuscript.rs` lists the contents in the binder tree's order
(writings by their `order` key, then by name; then sub-folders) and builds
the request's items; `memoire_core::export` renders it, off the UI thread,
into Downloads (home if there is none). Everything in the web dialog works:
the five formats, title and author, chapter heading templates, writing
titles, page breaks, contents page, separator, page size, manuscript format,
running head, leaving out writings, folders and statuses, and front and back
matter, written in the dialog or taken from a writing. The writer's settings
go in the store under `export` and the book's in the binder's
`.compile.json`, both as the web app keeps them.
There's no toast system yet, so the dialog itself reports the file written,
with "Show in folder".

## Home and binders (Dec 2026)

Home and the library are redesigned for this app rather than ported: a file
manager of folders and pages, in the app's own tokens (`frame`, `well`,
`page`, the binder colours, the accent), so it follows the theme, accent and
style the writer picks.

- **Home** (`home.rs`): the binders as folders, then the ten writings edited
  last as pages. A binder or a folder in one shows its folders, then its
  writings in book order (`Library::children`, the order the export uses).
  A trail (Novel / Part 1) leads back up.
- **Tiles** (`tiles.rs`): an open folder drawn with paths in its binder's
  colour, with up to two pages tucked in and a badge for when it was last
  edited; a page with its top corner folded down, showing the writing's
  title and opening words (`editor::first_words`). Tiles show how many
  writings a folder holds; the word count appears on hover. A status dot
  uses the scene panel's colours.
- **Actions**: a click opens; right-click or the hover ⋯ opens Open, Rename
  (F2, inline, a click elsewhere keeps the name), Show in folder and Move to
  trash (Delete). The top bar has Export (in a binder), New folder (New
  binder on Home, then straight into renaming) and New writing. Dropping a
  page on a folder, on the screen or in the sidebar, moves the writing.
  Moves and renames keep version history keyed to the new path
  (`Shell::relocate`) and follow `lastWriting`.
- **Sidebar** (`library.rs`): search, Home, then the binders as a tree that
  opens down to the folder showing, each row a drop target, then Recently
  deleted and Settings.
- **Keys**: arrows move between tiles (up and down to the nearest tile in
  the row above or below), ↵ opens, ⌫ or esc goes up a level.
- **Back**: the writing's toolbar has a back arrow (Alt+Left, ⌘[ on macOS, and "Back to its folder" in ⌘K) to
  the binder or folder the writing is in, Home for one at the top.

The tile menu (right-click or ⋯) has Open, Rename, Duplicate, Move to…, Set
status…, Show in folder and Move to trash; folders have no Duplicate or
status. Move to… and Set status… open the ⌘K menu as a picker
(`palette::Mode`): every folder but the one moving and what's inside it, or
the status presets plus whatever is typed. A copy is called "… copy" (then
numbered) and takes the keys. Setting the status of a writing that isn't
open rewrites only its front matter and records a version, as a save does.

Writings and folders a binder's export leaves out (unticked in its
contents, or by status, from `<binder>/.compile.json` or else the writer's
export settings) show faded under a wash of the page; hovering says "not
exported". The library is read again when the export dialog closes.

In a binder, a page dragged onto another goes before or after it, by which
half of it the pointer is over; a bar in the gap shows where. As
`reorderWithin` does, every writing in the folder is then numbered afresh in
tens (`order: "0010"`, …) in its front matter, a version recorded for each
one that changed. Dropped on a folder it still moves there.

## Codex

`codex/`, a page in Home's place (the sidebar's Codex row, or ⌘K "Codex"),
with a sidebar of its own (`sidebar.rs`): the way home, the binder whose
codex shows (or the shared codex alone), the overview, and every entry by
kind with how often the writing names it (counted off the main thread with
`codex::matrix`).

The overview (`overview.rs`) is the binder's name, up to five things worth a
look, and who is in which chapter: every entry against every chapter, a dot
where it appears, darker the more it's named there. Worth a look draws on
`codex::insights`: names the writing uses often with no entry (Add or
Ignore), entries that are only a name so far, and who leaves the story or
goes missing across chapters ("Not seen since chapter 7 of 12", "Missing
only from chapter 4", "Away between chapters 3 and 6").

One entry is read as a page in a single column (`entry.rs`): its name, a line
on what it is and where it appears ("Character · in 9 of 12 chapters"), its
summary as prose, then its sheet (fields, connections, notes) or, a tab
away, its mentions in the writing in book order (a click opens one).
Everything is edited where it stands; kind, scope, aliases, match mode and
the assistant's pin are in the ⋯ menu. Save, ↵ in a one-line field or ⌘S
writes it through `codex::save_entity`, which moves the file when the name,
kind or scope changed; leaving the entry or the page saves it too
(`Shell::leave_pages`), and one with no name keeps the writer on it. Delete
asks first, in a bar under the name. New entry offers the four kinds.

With the assistant set up, an entry the writing mentions that has empty
fields offers "Draft what's empty from N mentions": the assistant fills
those fields (and the summary, if there is none) from what the writing says,
each suggestion kept or discarded one by one. A likely typo of the entry's
name ("“Mirra” turns up twice, probably Mira") can be fixed wherever it's
used, each changed writing saved as a version.

Renaming an entry looks for writings that still use the old name (its
binder's, or every writing for a shared entry) and offers to change them,
whole words in the entry's case mode (`codex::rename_mentions`); each
writing changed is saved as a version.

In the editor, with "Highlight codex names" on (`writing.codexHighlight`,
off by default), the binder's codex names are washed and underlined
(`editor/mentions.rs`, the same `codex::Matcher`); resting the pointer on
one shows a short card about it, and ⌘-click (Ctrl elsewhere) opens its
entry. The scene panel lists the names the scene uses as chips that open
their sheets, names the binder uses often with no entry as dashed chips that
add one, and a continuity check: the assistant reads the scene against the
sheets of the entries it names and lists each clash, which opens its sheet.

Type to find is in ⌘K.

## The web build

`crates/web` puts the whole app in a web page, for the website's `/write`:
home, the library sidebar, binders, the codex, settings, history, import and
export, the same screens as the desktop's. `crates/web/build.sh` builds it
with the `web` profile (size first) and `wasm-bindgen --target web` into
`memoire-web/public/write/` beside this repo. GPUI draws into a canvas:
WebGPU, else WebGL 2. One thread, so the site needs no COOP/COEP headers.

- **The disk.** Code that runs in both reads and writes through
  `memoire_core::disk`, never `std::fs`, and asks `disk::exists(&path)`, never
  `path.exists()`. On the desktop it is `std::fs`. In a browser it is a tree
  in memory (`disk/memory.rs`, with `std::fs`'s calls and errors): the web
  crate fills it from IndexedDB before the app starts and writes back what
  changed after each change (`take_changes`, `idb.js`). The library is at
  `/library`, its history at `/history`. Clocks are `web_time`'s (`std`'s on
  the desktop): `std`'s `SystemTime::now()` panics in a browser.
- **What's desktop-only.** The `desktop` feature (default) keeps cloud sync
  (git, Dropbox), AI (its key is in the keychain), the updater, "Open with",
  the log, the macOS menu bar, the Tauri settings import and PDF (Typst).
  Without it Settings has no Cloud sync pane, Storage says where the library
  is kept, and export has no PDF.
- **Files in and out** (`memoire-gpui/src/files.rs`). The browser's picker
  hands over bytes: they go on the disk under `/uploads`, and their paths
  there back to import or "Insert image…". It picks no folders. An export is
  written under `/downloads`, downloaded, and removed. Files dropped on the
  page go in the same way (`openFiles`), then to the shell as "Open with"
  would send them. Nothing shows in a file manager.
- **The bridge** is `start(mount)`, which resolves once the app shows, and
  `openFiles(files)`. The page going out of sight saves the open writing at
  once. Settings live in `localStorage` under `memoire:settings`.
- Only the page's paste event can read the clipboard, so the web build binds
  no paste keys: the browser's paste reaches the editor's input handler,
  which pastes as ⌘V does (text read as Markdown; no HTML). Mac keys or not
  is the visitor's (`keymap::is_mac`). Pictures from the web aren't fetched.
- What the desktop finds among system fonts comes from small cuts of Noto
  (`crates/web/assets/fonts`, OFL): ❧, ✓ and ⌘ ⌥ ⇧ ⌫ ⌦ from Noto Sans Symbols 2;
  ↵ ↩ ⇥ ⋯ and the arrows from Noto Sans Math. ⌃ is in neither. CJK and emoji the
  bundled fonts lack fall back to the browser's fonts.
- Size: 15 MB, 4.8 MB gzipped, before `wasm-opt`.
