/**
 * @file Revise mode on the Rust surface: the page compared, word by word, with
 * an earlier version — what `plugins/revise.js` does for the Milkdown editor.
 *
 * Added words are underlined; removed ones are shown struck through where
 * they were, drawn by a pseudo-element on the character next to them so
 * nothing that isn't the document's text enters the DOM the caret maps over.
 * Keep and Put back float beside the change the caret is in.
 */

import { reviseState } from '$lib/runes/revise.svelte.js';
import { indexBlocks, LEAF } from './doc-index.js';
import { diffText } from './revise.js';
import { editSpan, mapOffset } from './notes.js';
import { flattenBlocks, textOfRuns } from './decorations.js';

/** @typedef {import('$lib/rust-editor.js').EditorBlock} EditorBlock */
/** @typedef {import('$lib/rust-editor.js').EditorStateView} EditorStateView */
/** @typedef {import('$lib/rust-editor.js').EditorUpdate} EditorUpdate */
/** @typedef {{ block: number, offset: number }} EnginePosition */
/** @typedef {import('./decorations.js').Decoration} Decoration */

/**
 * @typedef {Object} Change
 * @property {string} id
 * @property {EnginePosition} from
 * @property {EnginePosition} to
 * @property {EnginePosition} addFrom
 * @property {EnginePosition} addTo
 * @property {number} oldStart
 * @property {number} oldEnd
 * @property {string} removed
 */

/**
 * What Revise needs from the surface.
 * @typedef {Object} ReviseHost
 * @property {() => EditorStateView | null} snapshot
 * @property {(anchor: EnginePosition, head: EnginePosition) => Promise<void>} select
 * @property {(commands: any[]) => Promise<void>} runAsOneEdit
 * @property {() => void} focus
 * @property {(body: string) => Promise<EditorBlock[]>} parse - An earlier
 *   version's body, read into blocks the way the page's are.
 */

/** Quiet time after typing before the page is compared again, in ms. */
const RECOMPUTE_DELAY = 250;

/** @param {EditorBlock} block */
function textOfBlock(block) {
  if (block.runs) return textOfRuns(block.runs);
  return block.kind === 'codeBlock' ? (block.text ?? '') : null;
}

export class RustRevise {
  /** The changes to draw, for the surface's decorations. */
  decorations = $state(/** @type {Decoration[]} */ ([]));
  /** The change the caret is in, for Keep and Put back. */
  active = $state(/** @type {Change | null} */ (null));

  /** @type {() => ReviseHost | null} */
  #host;
  #on = false;
  #base = '';
  /** @type {Change[]} */
  #changes = [];
  /** @type {ReturnType<typeof setTimeout> | undefined} */
  #timer;
  /** Each textblock's text as last seen, to follow an edit. @type {Map<number, string>} */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing renders from it
  #texts = new Map();

  /** @param {() => ReviseHost | null} host */
  constructor(host) {
    this.#host = host;
  }

  /** @type {import('$lib/runes/revise.svelte.js').ReviseSurface} */
  surface = {
    start: async (body, label) => {
      const host = this.#host();
      if (!host) return null;
      let blocks;
      try {
        blocks = await host.parse(body);
      } catch (e) {
        console.error('Could not read version for comparing:', e);
        return null;
      }
      this.#base = indexBlocks(blocks).text;
      this.#on = true;
      reviseState.label = label;
      this.#recompute();
      return this.#changes.length;
    },
    stop: () => this.#stop(),
    step: (direction) => this.#step(direction),
  };

  /**
   * An edit landed: follow it now, and compare again once typing pauses.
   * @param {EditorUpdate} update
   */
  update(update) {
    const blocks = this.#host()?.snapshot()?.blocks ?? [];
    if (!this.#on) return;
    if (update.blocks.length === 0) return this.#render();
    if (update.structural) {
      // Block ids moved: nothing can be followed, so nothing is drawn until
      // the page is compared again.
      this.#changes = [];
      this.#remember(blocks);
    } else {
      for (const block of flattenBlocks(update.blocks)) {
        const after = textOfBlock(block);
        if (after === null) continue;
        const before = this.#texts.get(block.id);
        this.#texts.set(block.id, after);
        if (before === undefined || before === after) continue;
        const span = editSpan(before, after);
        /** @param {EnginePosition} at @param {'from' | 'to'} side */
        const move = (at, side) =>
          at.block === block.id ? { ...at, offset: mapOffset(at.offset, span, side) } : at;
        this.#changes = this.#changes.map((change) => ({
          ...change,
          from: move(change.from, 'from'),
          to: move(change.to, 'to'),
          addFrom: move(change.addFrom, 'from'),
          addTo: move(change.addTo, 'to'),
        }));
      }
    }
    this.#render();
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.#recompute(), RECOMPUTE_DELAY);
  }

  /** The caret moved: which change it is in may have changed. */
  caretMoved() {
    if (this.#on) this.#render();
  }

  /** The writing closed. */
  close() {
    if (this.#on) this.#stop();
  }

  /** Accepts a change: the earlier text takes on the page's wording there. @param {string} id */
  keep(id) {
    const change = this.#changes.find((c) => c.id === id);
    const state = this.#host()?.snapshot();
    if (!change || !state) return;
    const index = indexBlocks(state.blocks);
    const from = index.offsetOf(change.from);
    const to = index.offsetOf(change.to);
    if (from === null || to === null) return;
    this.#base = this.#base.slice(0, change.oldStart) + index.slice(from, to) + this.#base.slice(change.oldEnd);
    this.#recompute();
    this.#host()?.focus();
  }

  /**
   * Undoes a change on the page: the earlier wording goes back in its place.
   * Its words come back; their formatting (bold, links) doesn't.
   * @param {string} id
   */
  async putBack(id) {
    const host = this.#host();
    const change = this.#changes.find((c) => c.id === id);
    if (!host || !change) return;
    /** @type {any[]} */
    const commands = [{ command: 'setSelection', anchor: change.from, head: change.to }];
    const empty = change.from.block === change.to.block && change.from.offset === change.to.offset;
    if (!empty) commands.push({ command: 'delete', forward: true });
    change.removed
      .replaceAll(LEAF, '')
      .split('\n')
      .forEach((piece, i) => {
        if (i > 0) commands.push({ command: 'splitBlock' });
        if (piece) commands.push({ command: 'insertText', text: piece });
      });
    await host.runAsOneEdit(commands);
    clearTimeout(this.#timer);
    this.#recompute();
    host.focus();
  }

  #stop() {
    clearTimeout(this.#timer);
    this.#on = false;
    this.#base = '';
    this.#changes = [];
    this.#texts.clear();
    this.decorations = [];
    this.active = null;
    reviseState.reset();
  }

  /** @param {EditorBlock[]} blocks */
  #remember(blocks) {
    this.#texts.clear();
    for (const block of flattenBlocks(blocks)) {
      const text = textOfBlock(block);
      if (text !== null) this.#texts.set(block.id, text);
    }
  }

  /** Compares the page with the earlier text from scratch. */
  #recompute() {
    const state = this.#host()?.snapshot();
    if (!this.#on || !state) return;
    this.#remember(state.blocks);
    const index = indexBlocks(state.blocks);
    /** @type {Change[]} */
    const changes = [];
    for (const change of diffText(this.#base, index.text)) {
      const from = index.positionAt(change.newStart);
      const to = index.positionAt(change.newEnd);
      const addFrom = index.positionAt(change.addStart);
      const addTo = index.positionAt(change.addEnd);
      if (!from || !to || !addFrom || !addTo) continue;
      changes.push({
        id: change.id,
        from,
        to,
        addFrom,
        addTo,
        oldStart: change.oldStart,
        oldEnd: change.oldEnd,
        removed: change.removed,
      });
    }
    this.#changes = changes;
    this.#render();
  }

  /** Redraws the changes and tells the bar where the caret is among them. */
  #render() {
    const state = this.#host()?.snapshot();
    if (!this.#on || !state) return;
    const index = indexBlocks(state.blocks);
    const head = index.offsetOf(state.selection.head);
    /** @type {Decoration[]} */
    const decorations = [];
    /** @type {Change | null} */
    let active = null;
    for (const change of this.#changes) {
      const from = index.offsetOf(change.from);
      const to = index.offsetOf(change.to);
      if (from === null || to === null) continue;
      const isActive = !active && head !== null && head >= from && head <= to;
      if (isActive) active = change;
      const suffix = isActive ? ' revise-active' : '';

      const addFrom = index.offsetOf(change.addFrom);
      const addTo = index.offsetOf(change.addTo);
      if (addFrom !== null && addTo !== null && addTo > addFrom) {
        for (const range of index.ranges(addFrom, addTo)) {
          decorations.push({ ...range, class: `revise-added${suffix}` });
        }
      }
      if (change.removed.trim()) {
        const removed = change.removed.replaceAll('\n', ' ¶ ');
        const at = change.from;
        const length = textLength(state.blocks, at.block);
        // Hung on the character after the gap, or before it at a block's end.
        if (at.offset < length) {
          decorations.push({
            block: at.block,
            start: at.offset,
            end: at.offset + 1,
            class: `revise-removed-before${suffix}`,
            attrs: { 'data-removed': removed },
          });
        } else if (at.offset > 0) {
          decorations.push({
            block: at.block,
            start: at.offset - 1,
            end: at.offset,
            class: `revise-removed-after${suffix}`,
            attrs: { 'data-removed': removed },
          });
        }
      }
    }
    this.decorations = decorations;
    this.active = active;
    reviseState.open = true;
    reviseState.count = this.#changes.length;
    reviseState.position = active ? this.#changes.indexOf(active) + 1 : 0;
  }

  /** @param {1 | -1} direction */
  #step(direction) {
    const host = this.#host();
    const state = host?.snapshot();
    if (!host || !state || this.#changes.length === 0) return;
    const index = indexBlocks(state.blocks);
    const offsets = this.#changes.map((c) => ({
      change: c,
      from: index.offsetOf(c.from) ?? 0,
      to: index.offsetOf(c.to) ?? 0,
    }));
    const head = index.offsetOf(state.selection.head) ?? 0;
    const current = offsets.find((o) => o.change === this.active);
    const target =
      direction > 0
        ? (offsets.find((o) => o.from > (current ? current.to : head)) ?? offsets[0])
        : (offsets.findLast((o) => o.to < (current ? current.from : head)) ??
          offsets[offsets.length - 1]);
    host.select(target.change.from, target.change.from);
  }
}

/**
 * The length of a block's text, for where a removal can be drawn.
 * @param {EditorBlock[]} blocks
 * @param {number} id
 */
function textLength(blocks, id) {
  const block = flattenBlocks(blocks).find((b) => b.id === id);
  return block ? (textOfBlock(block)?.length ?? 0) : 0;
}
