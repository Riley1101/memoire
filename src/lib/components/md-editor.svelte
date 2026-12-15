<script>
  import { editorState } from '$lib/runes/editor.svelte.js';
  import { fileManager, baseOf, dirOf } from '$lib/runes/fs.svelte.js';
  import { appState } from '$lib/runes/app.svelte.js';
  import { toast } from '$lib/toast.js';
  import { deriveTitle, sanitizeTitle, isUntitled, UNTITLED, writingUrl } from '$lib/new-writing.js';
  import Editor from './editor.svelte';
  import RustEditor from './rust-editor.svelte';
  import EditorAiBox from './editor-ai-box.svelte';
  import EditorSlashMenu from './editor-slash-menu.svelte';
  import EditorDocRefMenu from './editor-doc-ref-menu.svelte';
  import EditorLinkPopover from './editor-link-popover.svelte';
  import { RustNotes } from '$lib/editor/notes-surface.svelte.js';
  import { RustRevise } from '$lib/editor/revise-surface.svelte.js';
  import EditorReviseActions from './editor-revise-actions.svelte';
  import { reviseState } from '$lib/runes/revise.svelte.js';
  import { openText, close as closeRustDocument } from '$lib/rust-editor.js';
  import { addNoteOnSelection } from '$lib/components/plugins/margin-notes.js';
  import {
    buildFindRegex,
    findAll,
    findDecorations,
    firstFrom,
    replaceCommands,
  } from '$lib/editor/find.js';
  import { flattenBlocks } from '$lib/editor/decorations.js';
  import { mentionDecorations } from '$lib/editor/mentions.js';
  import { save as rustSave, getMarkdown as getRustMarkdown } from '$lib/rust-editor.js';
  import { invalidateAll, goto, beforeNavigate } from '$app/navigation';
  import { page } from '$app/state';
  import { editorViewCtx } from '@milkdown/kit/core';
  import { getMarkdown } from '@milkdown/kit/utils';
  import { untrack } from 'svelte';
  import { parseWriting, serializeWriting } from '$lib/front-matter.js';
  import { formatDate, formatTime } from '$lib/utils.js';
  import { writingState } from '$lib/runes/writing.svelte.js';
  import { notesState } from '$lib/runes/notes.svelte.js';
  import { codexManager } from '$lib/runes/codex.svelte.js';

  /** Strip .md for display */
  function stripMd(name) {
    if (!name || typeof name !== 'string') return '';
    return name.replace(/\.md$/i, '').trim();
  }

  /**
   * @type {{
   *   fileName: string,
   *   body?: string,
   *   isDraft?: boolean,
   *   docKey?: number,
   * }}
   * `fileName` is the real path, or for a draft the planned path (nothing on
   * disk yet). `docKey` changes only on real navigation between documents, so
   * a rename can move the URL without remounting the editor.
   */
  let { fileName, body: content, isDraft = false, docKey = 0 } = $props();

  // The editor only ever sees the body; metadata lives in editorState and is
  // put back on save.
  let parsed = $derived(parseWriting(content));

  /** @param {string} markdown - Body from the editor. */
  function fileContent(markdown) {
    return serializeWriting(
      editorState.meta,
      editorState.metaExtra,
      markdown,
      editorState.metaOriginal
    );
  }

  // Reload metadata when the document changes or is restored to another version.
  $effect(() => {
    void docKey;
    void appState.ui.editorVersion;
    untrack(() => {
      editorState.loadMeta(parsed);
      notesState.load(parsed.meta.notes);
    });
  });

  /** The path we are currently saving to. Follows the prop, and any rename we perform. */
  let currentName = $state(untrack(() => fileName));
  let draft = $state(untrack(() => isDraft));

  /** Display-only title (no .md, no folders); user edits this */
  let displayTitle = $state('');
  /** Once the writer edits the title, we stop deriving it from the body. */
  let titleTouched = $state(false);
  /** Drafts keep following the first line until the title is touched. */
  let autoTitle = $state(untrack(() => isDraft));
  let isRenaming = $state(false);
  let titleInput = $state(/** @type {HTMLInputElement | null} */ (null));

  /** Byline under the title (Paper style only): folder · last modified. */
  let byline = $derived.by(() => {
    const dir = dirOf(currentName);
    const where = dir ? dir.replaceAll('/', ' / ') : '';
    const modified = fileManager.files.find((f) => f.name === currentName)?.last_modified;
    const stamp = modified ?? Math.floor(Date.now() / 1000);
    const when = `${formatDate(stamp)}, ${formatTime(stamp)}`;
    return where ? `${where} · ${when}` : when;
  });

  $effect(() => {
    currentName = fileName;
    draft = isDraft;
  });

  // Reset per-document state on real navigation only (not on our own renames).
  $effect(() => {
    void docKey;
    untrack(() => {
      titleTouched = false;
      autoTitle = isDraft;
      displayTitle = isDraft ? '' : stripMd(baseOf(fileName));
    });
  });

  $effect(() => {
    editorState.setName(displayTitle || UNTITLED);
  });

  /** The binder the writing is in; '' at the top level. */
  let binder = $derived(currentName.includes('/') ? currentName.split('/')[0] : '');

  $effect(() => {
    if (writingState.codexHighlight) codexManager.load(binder || null);
  });

  let codexEntities = $derived(
    writingState.codexHighlight ? codexManager.entities(binder || null) : []
  );

  function focusEditor() {
    editorState.editor?.action((ctx) => {
      const view = ctx.get(editorViewCtx);
      view.focus();
    });
  }

  /**
   * Writes any pending edits before something renames the file. The engine's
   * session is keyed by path: after a rename the surface reopens under the new
   * name and reads it from disk, so whatever hadn't been saved would be lost.
   */
  async function flushBeforeRename() {
    if (useRust && rustTimer) await flushRustSave();
  }

  /**
   * Moves the URL to `newName` without remounting the editor. Skipped if the
   * writer already navigated elsewhere (e.g. a flush on the way out), which
   * `docKey` detects even when the next page has the same URL (draft → draft).
   * @param {string} newName
   * @param {number} startKey - `docKey` when the save began.
   */
  async function followUrl(newName, startKey) {
    const here = page.params.lexical ?? '';
    const stillHere = docKey === startKey && (here === fileName || here === currentName);
    if (!stillHere) return;
    // The engine's session is keyed by path: move it with the file, so the
    // open document carries on instead of being reopened from disk.
    if (useRust && rustSurface) {
      try {
        await rustSurface.rename(newName);
      } catch (e) {
        console.error('Could not move the editor session:', e);
      }
    }
    currentName = newName;
    displayTitle = stripMd(baseOf(newName));

    editorState.silentNavigation = true;
    try {
      await goto(writingUrl(newName), {
        replace: true,
        reset: false,
      });
    } finally {
      editorState.silentNavigation = false;
    }
  }

  /** In-flight first save of a draft; later saves wait on it instead of creating twice. */
  let materializing = /** @type {Promise<void> | null} */ (null);

  /**
   * First save of a draft: pick a name and create the file. Safe to call
   * repeatedly; only the first call creates anything.
   * @param {string} markdown
   * @returns {Promise<void>}
   */
  function materialize(markdown) {
    if (materializing) return materializing;
    const startKey = docKey;
    const dir = dirOf(currentName);
    const typed = titleTouched ? sanitizeTitle(displayTitle) : '';
    const wanted = typed || deriveTitle(markdown) || UNTITLED;
    const base = fileManager.uniqueName(dir, wanted);
    const full = dir ? `${dir}/${base}.md` : `${base}.md`;

    materializing = (async () => {
      try {
        await fileManager.createFileAt(full, fileContent(markdown));
        if (docKey !== startKey) return; // writer already moved on
        draft = false;
        autoTitle = !typed;
        await followUrl(full, startKey);
      } finally {
        materializing = null;
      }
    })();
    return materializing;
  }

  /**
   * How long the first line has to hold still before an auto-titled writing is
   * renamed to match it. Renaming moves the file, its history and its index
   * entry, so it should not happen on every autosave while the line is still
   * being typed.
   */
  const AUTO_RENAME_IDLE_MS = 4000;

  /** @type {ReturnType<typeof setTimeout> | null} */
  let autoRenameTimer = null;
  /** The rename waiting on the timer, with the path it was queued against. */
  let pendingRename = /** @type {{ name: string, markdown: string, key: number } | null} */ (null);

  /**
   * Queues an auto-rename for when typing stops. Any further save pushes it
   * back; leaving the document runs it instead of dropping it, so a writing
   * named from its first line still gets that name.
   * @param {string} markdown
   */
  function scheduleAutoRename(markdown) {
    if (!autoTitle || isRenaming) return;
    if (autoRenameTimer) clearTimeout(autoRenameTimer);
    pendingRename = { name: currentName, markdown, key: docKey };
    autoRenameTimer = setTimeout(flushAutoRename, AUTO_RENAME_IDLE_MS);
  }

  /** Runs the queued rename now, if there is one. */
  function flushAutoRename() {
    if (autoRenameTimer) clearTimeout(autoRenameTimer);
    autoRenameTimer = null;
    const pending = pendingRename;
    pendingRename = null;
    // A title typed since this was queued already renamed the file, which
    // leaves `pending.name` pointing at a path that no longer exists.
    if (pending && autoTitle) maybeAutoRename(pending.markdown, pending.name, pending.key);
  }

  $effect(() => {
    void docKey;
    return flushAutoRename;
  });

  /**
   * Keeps an auto-titled file's name in step with its first line. `name` and
   * `startKey` are the path and document this was queued for, so a rename
   * flushed on the way out still targets the writing it was meant for.
   * @param {string} markdown
   * @param {string} name
   * @param {number} startKey
   */
  async function maybeAutoRename(markdown, name, startKey) {
    if (isRenaming) return;
    const derived = deriveTitle(markdown);
    const currentBase = stripMd(baseOf(name));
    if (!derived) return;
    if (derived === currentBase) return;
    // "Untitled 3" -> "Untitled" is not an improvement worth a rename.
    if (isUntitled(derived) && isUntitled(currentBase)) return;

    const base = fileManager.uniqueName(dirOf(name), derived);
    if (base === currentBase) return;

    isRenaming = true;
    try {
      await flushBeforeRename();
      const renamed = await fileManager.renameFile(name, base);
      // `followUrl` is a no-op once the writer has moved on, which is what we
      // want when this ran on the way out of the document.
      if (renamed) await followUrl(renamed, startKey);
    } finally {
      isRenaming = false;
    }
  }

  /**
   * Renames the file when the title loses focus or Enter is pressed.
   */
  async function commitTitle() {
    if (isRenaming) return;
    const cleaned = sanitizeTitle(displayTitle);
    const currentBase = stripMd(baseOf(currentName));

    if (draft) {
      // Nothing on disk yet. A typed title is enough to create the file so it
      // isn't lost if the writer leaves before typing a body.
      if (cleaned) {
        titleTouched = true;
        displayTitle = cleaned;
        try {
          const markdown = editorState.editor?.action(getMarkdown()) ?? '';
          await materialize(markdown);
        } catch (e) {
          toast.error('Could not create writing', e);
        }
      }
      return;
    }

    if (!cleaned || cleaned === currentBase) {
      displayTitle = currentBase;
      return;
    }

    titleTouched = true;
    autoTitle = false;
    isRenaming = true;
    const startKey = docKey;
    try {
      await flushBeforeRename();
      const renamed = await fileManager.renameFile(currentName, cleaned);
      if (renamed) {
        await followUrl(renamed, startKey);
      } else {
        displayTitle = currentBase;
      }
    } finally {
      isRenaming = false;
    }
  }

  /** @param {KeyboardEvent} e */
  function handleTitleKeydown(e) {
    if (e.key === 'Enter' || e.key === 'ArrowDown') {
      e.preventDefault();
      titleInput?.blur();
      focusEditor();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      displayTitle = draft ? '' : stripMd(baseOf(currentName));
      titleInput?.blur();
    }
  }

  function handleTitleInput() {
    titleTouched = true;
    autoTitle = false;
  }

  /** The Rust engine as the editing surface, instead of Milkdown. */
  let useRust = $derived(writingState.rustEditor);

  /**
   * A draft has no file to open, so the engine opens it from its text instead.
   * Fixed when the writing is opened: the first save creates the file and moves
   * the session to it (`followUrl`), and a change here would reopen it.
   * @type {string | undefined}
   */
  let rustText = $state(untrack(() => (isDraft ? parsed.body : undefined)));
  $effect(() => {
    void docKey;
    void appState.ui.editorVersion;
    untrack(() => {
      rustText = isDraft ? parsed.body : undefined;
    });
  });

  /** @type {RustEditor | null} */
  let rustSurface = $state(null);

  /**
   * The selection the Rust surface last reported, which is what decides whether
   * the AI box is on screen and where. Milkdown mounts its own copy from a
   * ProseMirror widget, so this is only for the engine path.
   * @type {import('$lib/editor/dom.js').SelectionInfo | null}
   */
  let rustSelection = $state(null);

  /**
   * Find state for the engine path. The matches are not mapped through edits —
   * they are rescanned, which is what `$lib/editor/find.js` explains — so the
   * only state worth keeping is the search itself and which match is current.
   * @type {{ regex: RegExp, useGroups: boolean } | null}
   */
  let rustSearch = $state(null);
  /** @type {import('$lib/editor/find.js').FindMatch[]} */
  let rustMatches = $state([]);
  let rustCurrent = $state(-1);
  /**
   * Bumped whenever the engine path redraws, so the mentions are recomputed
   * once per edit rather than on every read of the derived value.
   */
  let rustRevision = $state(0);

  /**
   * Codex names underlined where they appear. Recomputed when the document or
   * the entries change, rather than mapped through the edit — the same choice
   * the find highlights make, and for the same reason.
   */
  let rustMentions = $derived.by(() => {
    void rustRevision;
    if (!useRust || codexEntities.length === 0) return [];
    return mentionDecorations(rustSurface?.snapshot()?.blocks ?? [], codexEntities);
  });

  /** Margin notes on the engine path: their highlights and where they are. */
  const rustNotes = new RustNotes(() => rustSurface);

  /**
   * Revise mode on the engine path. An earlier version is read into blocks by
   * opening it in the engine under a name no writing can have, then closing it.
   */
  const rustRevise = new RustRevise(() =>
    rustSurface
      ? {
          snapshot: () => rustSurface?.snapshot() ?? null,
          select: (anchor, head) => rustSurface?.select(anchor, head) ?? Promise.resolve(),
          runAsOneEdit: (commands) => rustSurface?.runAsOneEdit(commands) ?? Promise.resolve(),
          focus: () => rustSurface?.focus(),
          parse: async (body) => {
            const name = `\u0000revise/${currentName}`;
            try {
              return (await openText(name, body)).blocks;
            } finally {
              closeRustDocument(name).catch(() => {});
            }
          },
        }
      : null
  );

  /** What the surface draws: notes, changes and mentions, with any search matches over them. */
  let rustDecorations = $derived([
    ...rustNotes.decorations,
    ...rustRevise.decorations,
    ...rustMentions,
    ...(rustSearch ? findDecorations(rustMatches, rustCurrent) : []),
  ]);

  /**
   * Rescans for the active search, keeping the writer on the match they were
   * on — or the next one after it, when the one they were on has been edited
   * out from under them.
   * @param {{ block: number, offset: number }} [from]
   */
  function rustRescan(from) {
    const blocks = rustSurface?.snapshot()?.blocks ?? [];
    if (!rustSearch) {
      rustMatches = [];
      rustCurrent = -1;
      return { total: 0, current: -1 };
    }
    const anchor =
      from ??
      (rustMatches[rustCurrent]
        ? { block: rustMatches[rustCurrent].block, offset: rustMatches[rustCurrent].start }
        : (rustSurface?.snapshot()?.selection.head ?? { block: -1, offset: 0 }));
    rustMatches = findAll(blocks, rustSearch.regex);
    rustCurrent = firstFrom(
      rustMatches,
      flattenBlocks(blocks).map((block) => block.id),
      anchor
    );
    return { total: rustMatches.length, current: rustCurrent };
  }

  /** Puts the caret on the current match and scrolls to it. */
  function revealRustMatch() {
    const match = rustMatches[rustCurrent];
    if (match) rustSurface?.selectRange(match.block, match.start, match.end);
  }
  /** @type {ReturnType<typeof setTimeout> | null} */
  let rustTimer = null;

  /** @type {EditorLinkPopover | null} */
  let rustLinkPopover = $state(null);


  /**
   * The document as text, for the word count and the progress log.
   * @param {import('$lib/rust-editor.js').EditorBlock[]} blocks
   * @returns {string}
   */
  function plainTextOf(blocks) {
    return blocks
      .map((block) => {
        const own = (block.runs ?? []).map((run) => run.text ?? '').join('') || (block.text ?? '');
        const nested = plainTextOf([
          ...(block.children ?? []),
          ...(block.items ?? []).flatMap((item) => item.blocks),
          ...(block.rows ?? []).flatMap((row) => row.cells.flat()),
        ]);
        return [own, nested].filter(Boolean).join('\n\n');
      })
      .filter(Boolean)
      .join('\n\n');
  }

  /**
   * Past this many characters the page lets the browser skip offscreen
   * blocks, and the count and autosave wait longer — the Milkdown editor's
   * threshold.
   */
  const RUST_LARGE_DOC = 100_000;
  let rustLargeDoc = $state(false);

  /** @type {ReturnType<typeof setTimeout> | null} */
  let rustCountTimer = null;

  /**
   * Word and character counts walk the whole document, so they are batched
   * while typing, as the Milkdown editor batches its scan.
   */
  function scheduleRustCount() {
    if (rustCountTimer) return;
    rustCountTimer = setTimeout(flushRustCount, rustLargeDoc ? 1000 : 250);
  }

  function flushRustCount() {
    if (rustCountTimer) clearTimeout(rustCountTimer);
    rustCountTimer = null;
    const state = rustSurface?.snapshot();
    if (!state) return;
    const text = plainTextOf(state.blocks);
    rustLargeDoc = text.length > RUST_LARGE_DOC;
    writingState.updateDocument(text);
  }

  /** @param {import('$lib/rust-editor.js').EditorStateView} state */
  function onRustState(state) {
    // Mentions are drawn from the blocks, so the first draw needs this too.
    rustRevision += 1;
    // The engine already knows the headings. `pos` carries the block id here,
    // which is what the outline hands back when one is clicked.
    editorState.setHeadings(
      state.outline.map((heading) => ({
        level: heading.level,
        text: heading.text,
        pos: heading.id,
      }))
    );
    writingState.resetBaseline();
    const text = plainTextOf(state.blocks);
    rustLargeDoc = text.length > RUST_LARGE_DOC;
    writingState.updateDocument(text);
    rustNotes.open(state);
    // A project search that opened this writing lands on its match.
    if (editorState.pendingReveal) revealRustPending();
  }

  /** @param {import('$lib/rust-editor.js').EditorUpdate} update */
  function onRustUpdate(update) {
    // A rescan rather than mapping anything through the edit: cheap enough over
    // the blocks the view already holds, and it cannot drift from them.
    rustRevision += 1;
    if (rustSearch) rustRescan();
    if (update.outline) {
      editorState.setHeadings(
        update.outline.map((heading) => ({
          level: heading.level,
          text: heading.text,
          pos: heading.id,
        }))
      );
    }
    if (update.blocks.length > 0) scheduleRustCount();
    rustNotes.update(update);
    rustRevise.update(update);
  }

  /**
   * Selects `editorState.pendingReveal` — a project search match — in the open
   * writing, the same occurrence the Milkdown editor would pick.
   */
  function revealRustPending() {
    const pending = editorState.pendingReveal;
    editorState.pendingReveal = null;
    if (!pending?.query) return;
    let regex;
    try {
      regex = buildFindRegex(pending.query, pending.options);
    } catch {
      return; // Rust-only regex syntax; opening the writing is still useful.
    }
    const matches = findAll(rustSurface?.snapshot()?.blocks ?? [], regex);
    const found = matches[Math.min(pending.occurrence, matches.length - 1)];
    if (found) rustSurface?.selectRange(found.block, found.start, found.end);
  }

  /** Background save retries after a failure: 2s, 5s, 15s, then every 30s. */
  const RUST_RETRY_DELAYS = [2000, 5000, 15000, 30000];
  let rustRetryAttempt = 0;
  /** @type {ReturnType<typeof setTimeout> | null} */
  let rustRetryTimer = null;

  /**
   * Writes through `editor_save`, which takes the same path `update_file` does.
   * The front matter is the host's — the scene panel and margin notes change
   * it — so it goes with the save, as it does on the Milkdown path.
   */
  async function flushRustSave() {
    if (rustTimer) {
      clearTimeout(rustTimer);
      rustTimer = null;
    }
    if (rustRetryTimer) clearTimeout(rustRetryTimer);
    rustRetryTimer = null;
    const name = currentName;
    editorState.setSaveStatus({ status: 'saving' });
    try {
      if (materializing) await materializing;
      if (draft) {
        // A draft becomes a file on its first save with any words in it.
        const markdown = await getRustMarkdown(name);
        if (!markdown.trim()) {
          editorState.setSaveStatus({ status: 'idle' });
          return;
        }
        await materialize(markdown);
        rustRetryAttempt = 0;
        editorState.setSaveStatus({ lastSaved: new Date(), status: 'saved' });
        toast.dismiss(SAVE_FAILED_TOAST);
        return;
      }
      await rustSave(currentName, fileContent(''));
    } catch (e) {
      editorState.setSaveStatus({ status: 'error' });
      // The same promise the Milkdown path makes: the text is still here, and
      // the save keeps retrying in the background, backing off.
      toast.errorWithRetry(`Couldn’t save “${stripMd(baseOf(name)) || UNTITLED}”`, {
        id: SAVE_FAILED_TOAST,
        description: 'Your text is still here. Memoire will keep trying.',
        onRetry: () => editorState.flushSave?.(),
        err: e,
      });
      const delay = RUST_RETRY_DELAYS[Math.min(rustRetryAttempt, RUST_RETRY_DELAYS.length - 1)];
      rustRetryAttempt += 1;
      rustRetryTimer = setTimeout(() => {
        rustRetryTimer = null;
        flushRustSave();
      }, delay);
      return;
    }
    rustRetryAttempt = 0;
    editorState.setSaveStatus({ lastSaved: new Date(), status: 'saved' });
    toast.dismiss(SAVE_FAILED_TOAST);
    flushRustCount();
    try {
      // Only an auto-titled writing needs its Markdown back, for the title.
      if (autoTitle && !isRenaming) scheduleAutoRename(await getRustMarkdown(name));
      await fileManager.getRecents();
      // Only the history sidebar needs the route's versions re-read.
      if (appState.ui.isHistoryOpen) await invalidateAll();
    } catch (e) {
      console.error('After-save refresh failed:', e);
    }
  }

  /** Autosave, on the same debounce the Milkdown editor uses. */
  function scheduleRustSave() {
    if (editorState.saveStatus.status !== 'unsaved') {
      editorState.setSaveStatus({ status: 'unsaved' });
    }
    if (rustTimer) clearTimeout(rustTimer);
    rustTimer = setTimeout(flushRustSave, rustLargeDoc ? 5000 : 2000);
  }

  // ⌘S, the command bar and the outline all go through whichever surface is
  // mounted, so they don't have to know which one that is.
  $effect(() => {
    if (!useRust) return;
    editorState.flushSave = flushRustSave;
    editorState.revealHeading = (heading) => rustSurface?.goToBlock(heading.pos);
    editorState.headingAbove = (heading, threshold) =>
      rustSurface?.blockAbove(heading.pos, threshold) ?? null;
    // The selection if there is one, the whole document if not — what the AI
    // edit actions act on, the same contract Milkdown registers.
    editorState.selectedText = () => {
      const selected = rustSurface?.selectionInfo()?.text;
      if (selected) return selected;
      const blocks = rustSurface?.snapshot()?.blocks ?? [];
      return plainTextOf(blocks);
    };
    editorState.focusEditor = () => rustSurface?.focus();
    editorState.revealPending = revealRustPending;
    notesState.surface = rustNotes.surface;
    reviseState.surface = rustRevise.surface;
    editorState.find = {
      search: (regex, useGroups) => {
        rustSearch = regex ? { regex, useGroups } : null;
        const counts = rustRescan(rustSurface?.snapshot()?.selection.head);
        if (regex) revealRustMatch();
        return counts;
      },
      step: (direction) => {
        if (rustMatches.length === 0) return { total: 0, current: -1 };
        rustCurrent = (rustCurrent + direction + rustMatches.length) % rustMatches.length;
        revealRustMatch();
        return { total: rustMatches.length, current: rustCurrent };
      },
      replaceCurrent: async (replacement) => {
        const match = rustMatches[rustCurrent];
        if (!match) return { total: rustMatches.length, current: rustCurrent };
        await rustSurface?.runAsOneEdit(
          replaceCommands([match], replacement, rustSearch?.useGroups ?? false)
        );
        // Carry on from just past the replacement, not from its start, or the
        // next step lands back on text that was just put in.
        const counts = rustRescan({
          block: match.block,
          offset: match.start + replacement.length,
        });
        revealRustMatch();
        return counts;
      },
      replaceAll: async (replacement) => {
        const count = rustMatches.length;
        if (!count) return 0;
        // One edit, so one press of undo brings them all back.
        await rustSurface?.runAsOneEdit(
          replaceCommands(rustMatches, replacement, rustSearch?.useGroups ?? false)
        );
        rustRescan();
        return count;
      },
      selectedQuery: () => {
        const selected = rustSurface?.selectionInfo()?.text ?? '';
        return selected.includes('\n') ? '' : selected;
      },
    };
    return () => {
      if (editorState.flushSave === flushRustSave) editorState.flushSave = null;
      editorState.revealHeading = null;
      editorState.headingAbove = null;
      editorState.selectedText = null;
      editorState.focusEditor = null;
      editorState.find = null;
      editorState.revealPending = null;
      if (notesState.surface === rustNotes.surface) notesState.surface = null;
      rustNotes.close();
      if (reviseState.surface === rustRevise.surface) reviseState.surface = null;
      rustRevise.close();
      rustSearch = null;
      if (rustCountTimer) clearTimeout(rustCountTimer);
      rustCountTimer = null;
      if (rustRetryTimer) clearTimeout(rustRetryTimer);
      rustRetryTimer = null;
    };
  });

  // Leaving the page with a pending autosave would lose the last words typed.
  // This runs before anything unmounts, so the engine's session is still open.
  beforeNavigate(() => {
    if (useRust && rustTimer) flushRustSave();
  });

  /**
   * Save callback for the editor. Drafts are created on their first non-empty
   * save; existing files are written in place and, if still auto-titled,
   * renamed to match their first line.
   * @param {string} markdown
   */
  const SAVE_FAILED_TOAST = 'save-failed';

  async function onSave(markdown) {
    if (!editorState.editor) return;
    try {
      if (materializing) await materializing;
      if (draft) {
        if (!markdown.trim()) return;
        await materialize(markdown);
        return;
      }
      await fileManager.saveFile(currentName, fileContent(markdown));
      scheduleAutoRename(markdown);
      // Re-running the route load re-reads the file and its whole version
      // history; only the history sidebar needs that, so only pay for it
      // while the sidebar is showing. The writings list refreshes itself.
      if (appState.ui.isHistoryOpen) await invalidateAll();
      toast.dismiss(SAVE_FAILED_TOAST);
    } catch (e) {
      // A failed save is the one error a writer can't shrug off, so it stays
      // on screen until a save goes through, says the text is safe, and
      // offers a retry. The editor also retries on its own in the background.
      toast.errorWithRetry(`Couldn’t save “${stripMd(baseOf(currentName)) || UNTITLED}”`, {
        id: SAVE_FAILED_TOAST,
        description: 'Your text is still here. Memoire will keep trying.',
        onRetry: () => editorState.flushSave?.(),
        err: e,
      });
      throw e;
    }
  }
</script>

<div class="writing-area">
  <input
    bind:this={titleInput}
    type="text"
    class="writing-area__title w-full"
    placeholder={UNTITLED}
    aria-label="Writing title"
    bind:value={displayTitle}
    oninput={handleTitleInput}
    onblur={commitTitle}
    onkeydown={handleTitleKeydown}
    spellcheck="false"
    autocomplete="off"
  />
  <p class="writing-area__byline">{byline}</p>
  <div class="writing-area__ornament" aria-hidden="true">❧</div>
  <div class="writing-area__body">
    {#key `${docKey}:${appState.ui.editorVersion}`}
      {#if useRust}
        <!-- The engine owns the document here: no Milkdown, no second model. -->
        <main
          class="markdown w-full"
          class:manuscript-paragraphs={writingState.paragraphStyle === 'indented'}
          class:large-doc={rustLargeDoc}
          style="font-size: {appState.ui.fontSize}px;"
        >
        <RustEditor
          bind:this={rustSurface}
          name={currentName}
          text={rustText}
          autofocus={draft}
          spellcheck={writingState.spellcheck}
          class="w-full"
          onstate={onRustState}
          onupdate={onRustUpdate}
          onedit={scheduleRustSave}
          decorations={rustDecorations}
          onselection={(info) => {
            rustSelection = info;
            writingState.updateSelection(info && !info.collapsed ? info.text : '');
            rustNotes.caretMoved();
            rustRevise.caretMoved();
          }}
          onlink={() => rustLinkPopover?.edit({ allowInsert: false }) ?? false}
          onerror={(message) => toast.error('Editor error', message)}
        />
        </main>
        <EditorAiBox
          info={rustSelection}
          surface={rustSurface}
          onlink={() => rustLinkPopover?.edit()}
          onnote={() => addNoteOnSelection()}
        />
        <EditorSlashMenu
          info={rustSelection}
          surface={rustSurface}
          onlink={() => rustLinkPopover?.edit()}
        />
        <EditorLinkPopover bind:this={rustLinkPopover} info={rustSelection} surface={rustSurface} />
        <EditorReviseActions revise={rustRevise} surface={rustSurface} />
        <EditorDocRefMenu info={rustSelection} surface={rustSurface} />
      {:else}
        <Editor defaultValue={parsed.body} {onSave} autofocus={draft} {codexEntities} />
      {/if}
    {/key}
  </div>
</div>

<style>
  .writing-area {
    padding-bottom: 0;
  }

  /* Byline and ornament are Paper-only; see .style-paper in app.css. */
  .writing-area__byline,
  .writing-area__ornament {
    display: none;
  }

  .writing-area__body {
    margin-top: var(--writer-gap-title, 0.75rem);
  }

  :global(.ProseMirror:focus) {
    outline: none;
  }

  :global(.ProseMirror) {
    min-height: 280px;
  }
</style>
