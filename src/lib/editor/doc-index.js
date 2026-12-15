/**
 * @file The engine's document read as plain text, with a way back to engine
 * positions — what `plugins/doc-text.js` is for the Milkdown editor. Margin
 * notes use it to find a note's words again, and Revise to compare the page
 * with an earlier version.
 *
 * Written the same way `doc-text.js` writes a ProseMirror document — every
 * textblock in order, joined by "\n", anything inline that is not text as one
 * `LEAF` — so a note's quote and prefix saved by one editor are found again by
 * the other.
 */

import { flattenBlocks, textOfRuns } from './decorations.js';

/** @typedef {import('$lib/rust-editor.js').EditorBlock} EditorBlock */
/** @typedef {{ block: number, offset: number }} EnginePosition */

/** Placeholder for inline content that isn't text (images, breaks, HTML). */
export const LEAF = '￼';

/**
 * The text of a block that holds text, or null for a container (a quote, a
 * list, a table) or an atom.
 * @param {EditorBlock} block
 */
function ownText(block) {
  if (block.runs) return textOfRuns(block.runs);
  if (block.kind === 'codeBlock') return block.text ?? '';
  return null;
}

/**
 * @param {EditorBlock[]} blocks - The document's top-level blocks.
 */
export function indexBlocks(blocks) {
  let text = '';
  /** @type {{ id: number, start: number, length: number }[]} */
  const spans = [];
  for (const block of flattenBlocks(blocks)) {
    const own = ownText(block);
    if (own === null) continue;
    if (spans.length > 0) text += '\n';
    spans.push({ id: block.id, start: text.length, length: own.length });
    text += own;
  }
  /** @type {Map<number, { id: number, start: number, length: number }>} */
  const byId = new Map(spans.map((span) => [span.id, span]));

  /** The span holding `offset`, or the one before when it is a block break. @param {number} offset */
  function spanAt(offset) {
    let lo = 0;
    let hi = spans.length - 1;
    let at = 0;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (spans[mid].start <= offset) {
        at = mid;
        lo = mid + 1;
      } else hi = mid - 1;
    }
    return spans[at];
  }

  return {
    text,

    /** The text between two offsets, as `doc-text.js`'s `textOf` writes it. */
    slice: (/** @type {number} */ from, /** @type {number} */ to) => text.slice(from, to),

    /**
     * The offset in `text` of an engine position, or null for a block that
     * holds no text.
     * @param {EnginePosition} position
     */
    offsetOf(position) {
      const span = byId.get(position.block);
      return span ? span.start + Math.min(position.offset, span.length) : null;
    },

    /**
     * The engine position at an offset in `text`. On a block break it is the
     * end of the block before.
     * @param {number} offset
     * @returns {EnginePosition | null}
     */
    positionAt(offset) {
      const span = spanAt(offset);
      if (!span) return null;
      return { block: span.id, offset: Math.min(Math.max(offset - span.start, 0), span.length) };
    },

    /**
     * A range of `text` as one range per block it crosses — the shape the
     * surface's decorations take.
     * @param {number} from
     * @param {number} to
     * @returns {{ block: number, start: number, end: number }[]}
     */
    ranges(from, to) {
      /** @type {{ block: number, start: number, end: number }[]} */
      const out = [];
      for (const span of spans) {
        const start = Math.max(from, span.start);
        const end = Math.min(to, span.start + span.length);
        if (end > start) out.push({ block: span.id, start: start - span.start, end: end - span.start });
        if (span.start > to) break;
      }
      return out;
    },
  };
}

/** @typedef {ReturnType<typeof indexBlocks>} DocIndex */
