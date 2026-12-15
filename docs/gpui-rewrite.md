# Memoire on GPUI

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
  memoire-gpui/         the new app
src-tauri/              Tauri shell: commands, editor wire format, window wiring
src/                    Svelte UI, frozen as the behaviour reference
```

Run: `cargo run -p memoire-gpui -- path/to/writing.md`

## Phases

| Phase | Work | Gate |
| --- | --- | --- |
| Setup | Root workspace, `memoire-gpui` drawing an `editor-core` document read-only | done |
| 0 | Extract `memoire-core`: fs, undotree, codex, search, export, git, dropbox, workers. `tauri::State` → plain `AppState`, `AppHandle.emit` → an event sink. Tauri app unchanged in behaviour | done |
| 1 | **Editor spike**: caret, selection, typing, IME, undo, marks through `editor-core` commands; virtualised scrolling | go / no-go (below) |
| 2 | Shell: window frame, sidebar, binder tree, library list/grid, ⌘K, theme tokens from `progress.md` | |
| 3 | Editor features: find, outline, margin notes, link popover, Revise, slash menu, stats, history | |
| 4 | Codex, settings, import/export, AI chat, trash, sync | |
| 5 | Packaging, updater, logging; parity against the `progress.md` inventory; last Tauri update ships the GPUI app | |

### Phase 1 go / no-go

All must hold, or the rewrite stops and the Tauri app loses nothing:

1. IME composition works under fcitx5 on Wayland, and on macOS.
2. A 100k-character document types and scrolls without visible lag.
3. Spellcheck squiggles from a Rust dictionary (`spellbook` + Hunspell dictionaries).
4. Copy and paste of Markdown and HTML (rich paste is a feature today).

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
| Fonts | Bundled fonts must be TTF/OTF (the web build ships woff2). **Variable-font weight is not applied on Linux**: Source Serif 4's variable TTF renders bold/semibold at regular weight. Ship static Bold/Semibold instances. Code blocks need a bundled mono face |
| Markdown in AI chat, code highlighting | gpui-component's markdown view; tree-sitter or syntect instead of shiki |
| Widgets | gpui-component (1.0 on crates.io) covers dialogs, menus, select, inputs |
| Glass / blur | `WindowBackgroundAppearance::Blurred`; compositor-dependent on Linux |
| API churn | gpui is pre-1.0 (0.3 on crates.io); pin versions, upgrade deliberately |
| Shared lockfile | Adding gpui bumped a few Tauri deps within semver (tokio, libc, toml); the Tauri crate still checks |

## Auto-update

The current updater reads `latest.json` from GitHub releases and checks a
minisign signature. The GPUI app uses `cargo-packager-updater`, which speaks the
same format, so:

- Existing installs move over through their normal update: the first GPUI
  release is signed with the same key, keeps `com.memoire.app` and the same
  install paths, and ships in the formats the Tauri updater installs
  (`.app.tar.gz`, NSIS/MSI, AppImage).
- A test release must show a v0.3.x install upgrading cleanly before the real one.
