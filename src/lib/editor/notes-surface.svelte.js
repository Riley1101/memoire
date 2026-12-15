/**
 * @file Margin notes on the Rust surface: the highlights, following them
 * through edits, and telling `notesState` where the notes are — what
 * `plugins/margin-notes.js` does for the Milkdown editor.
 *
 * A note is held as two engine positions. Typing moves them with the block
 * they are in (`mapOffset`); an edit that reshapes the document moves block
 * ids too, and then each note is found again by its words, which `notesState`
 * keeps current after every edit.
 */

import { notesState } from '$lib/runes/notes.svelte.js';
import { toast } from '$lib/toast.js';
import { indexBlocks } from './doc-index.js';
import { locateNotes, prefixOf, editSpan, mapOffset } from './notes.js';
import { flattenBlocks, textOfRuns } from './decorations.js';

/** @typedef {import('$lib/rust-editor.js').EditorBlock} EditorBlock */
/** @typedef {import('$lib/rust-editor.js').EditorStateView} EditorStateView */
/** @typedef {import('$lib/rust-editor.js').EditorUpdate} EditorUpdate */
/** @typedef {{ block: number, offset: number }} EnginePosition */
/** @typedef {import('./decorations.js').Decoration} Decoration */

/**
 * What the notes need from the surface.
 * @typedef {Object} NotesHost
 * @property {() => EditorStateView | null} snapshot
 * @property {() => import('./dom.js').SelectionInfo | null} selectionInfo
 * @property {(anchor: EnginePosition, head: EnginePosition) => Promise<void>} select
 * @property {(position: EnginePosition) => DOMRect | null} rectOf
 */

/** @param {EditorBlock} block */
function textOfBlock(block) {
  if (block.runs) return textOfRuns(block.runs);
  return block.kind === 'codeBlock' ? (block.text ?? '') : null;
}

export class RustNotes {
  /** The highlights to draw, for the surface's decorations. */
  decorations = $state(/** @type {Decoration[]} */ ([]));

  /** @type {() => NotesHost | null} */
  #host;
  // Plain maps on purpose: nothing renders from these; `decorations` and
  // `notesState` are what change when they do.
  /** Where each placed note is, by id. @type {Map<string, { from: EnginePosition, to: EnginePosition }>} */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #anchors = new Map();
  /** Each textblock's text as last seen, to tell what an edit changed. @type {Map<number, string>} */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #texts = new Map();

  /** @param {() => NotesHost | null} host */
  constructor(host) {
    this.#host = host;
  }

  /** @type {import('$lib/runes/notes.svelte.js').NotesSurface} */
  surface = {
    add: () => this.#add(),
    remove: (id) => {
      this.#anchors.delete(id);
      this.#report();
    },
    reveal: (id) => {
      const at = this.#anchors.get(id);
      if (at) this.#host()?.select(at.from, at.to);
    },
    measure: (page) => {
      const host = this.#host();
      if (!host) return [];
      const base = page.getBoundingClientRect().top;
      /** @type {{ id: string, top: number }[]} */
      const out = [];
      for (const [id, at] of this.#anchors) {
        const rect = host.rectOf(at.from);
        if (rect) out.push({ id, top: rect.top - base });
      }
      return out.sort((a, b) => a.top - b.top);
    },
  };

  /**
   * A writing was opened: place its notes by their words.
   * @param {EditorStateView} state
   */
  open(state) {
    this.#remember(state.blocks);
    this.#relocate(state.blocks);
  }

  /**
   * An edit landed: move the notes with it.
   * @param {EditorUpdate} update
   */
  update(update) {
    if (update.blocks.length === 0) return this.#report();
    const blocks = this.#host()?.snapshot()?.blocks ?? [];
    if (update.structural) {
      this.#remember(blocks);
      return this.#relocate(blocks);
    }
    for (const block of flattenBlocks(update.blocks)) {
      const after = textOfBlock(block);
      if (after === null) continue;
      const before = this.#texts.get(block.id);
      this.#texts.set(block.id, after);
      if (before === undefined || before === after) continue;
      const span = editSpan(before, after);
      for (const at of this.#anchors.values()) {
        if (at.from.block === block.id) at.from = { ...at.from, offset: mapOffset(at.from.offset, span, 'from') };
        if (at.to.block === block.id) at.to = { ...at.to, offset: mapOffset(at.to.offset, span, 'to') };
      }
    }
    this.#report();
  }

  /** The caret moved: which note it is in may have changed. */
  caretMoved() {
    if (this.#anchors.size > 0) this.#report();
  }

  /** The writing closed. */
  close() {
    this.#anchors.clear();
    this.#texts.clear();
    this.decorations = [];
    notesState.anchors = {};
    notesState.activeId = null;
  }

  /** @param {EditorBlock[]} blocks */
  #remember(blocks) {
    this.#texts.clear();
    for (const block of flattenBlocks(blocks)) {
      const text = textOfBlock(block);
      if (text !== null) this.#texts.set(block.id, text);
    }
  }

  /** Finds every note again by its words. @param {EditorBlock[]} blocks */
  #relocate(blocks) {
    const index = indexBlocks(blocks);
    this.#anchors.clear();
    for (const { id, from, to } of locateNotes(index, notesState.list)) {
      const start = index.positionAt(from);
      const end = index.positionAt(to);
      if (start && end) this.#anchors.set(id, { from: start, to: end });
    }
    this.#report();
  }

  /** Tells `notesState` where the notes are, and redraws their highlights. */
  #report() {
    const state = this.#host()?.snapshot();
    if (!state) return;
    if (this.#anchors.size === 0 && notesState.list.length === 0) {
      if (this.decorations.length > 0) this.decorations = [];
      return;
    }
    const index = indexBlocks(state.blocks);
    const head = index.offsetOf(state.selection.head);
    /** @type {Record<string, { from: number, to: number, quote: string, prefix: string }>} */
    const placed = {};
    /** @type {Decoration[]} */
    const decorations = [];
    let active = /** @type {string | null} */ (null);
    for (const [id, at] of this.#anchors) {
      const from = index.offsetOf(at.from);
      const to = index.offsetOf(at.to);
      // Its words were deleted, or its block went: the note has lost its place.
      if (from === null || to === null || to <= from) {
        this.#anchors.delete(id);
        continue;
      }
      placed[id] = { from, to, quote: index.slice(from, to), prefix: prefixOf(index, from) };
      if (active === null && head !== null && head >= from && head <= to) active = id;
      for (const range of index.ranges(from, to)) {
        decorations.push({ ...range, class: 'margin-note', attrs: { 'data-note': id } });
      }
    }
    if (active) {
      const at = placed[active];
      for (const range of index.ranges(at.from, at.to)) {
        decorations.push({ ...range, class: 'margin-note-active' });
      }
    }
    this.decorations = decorations;
    notesState.sync(placed, active);
  }

  /** Leaves a note on the selection. @returns {string | null} */
  #add() {
    const host = this.#host();
    const state = host?.snapshot();
    const info = host?.selectionInfo();
    if (!host || !state || !info) return null;
    const index = indexBlocks(state.blocks);
    const a = index.offsetOf(info.selection.anchor);
    const b = index.offsetOf(info.selection.head);
    if (a === null || b === null) return null;
    let [from, to] = a < b ? [a, b] : [b, a];
    // A note sits on words, not on the spaces or line breaks around them.
    const raw = index.slice(from, to);
    from += raw.length - raw.trimStart().length;
    to -= raw.length - raw.trimEnd().length;
    const quote = index.slice(from, to);
    const start = index.positionAt(from);
    const end = index.positionAt(to);
    if (from >= to || !quote.trim() || !start || !end) {
      toast.info('Select some text to leave a note on');
      return null;
    }
    const note = notesState.create({ quote, prefix: prefixOf(index, from) });
    this.#anchors.set(note.id, { from: start, to: end });
    host.select(end, end);
    this.#report();
    return note.id;
  }
}
