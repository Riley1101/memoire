/**
 * @file Margin notes over the engine's text: finding a note's place again and
 * following it through an edit. The Rust surface's counterpart to what
 * `plugins/margin-notes.js` gets from ProseMirror's decorations and mapping.
 */

/** @typedef {import('./doc-index.js').DocIndex} DocIndex */

/** How much text before a note is remembered, to tell repeated phrases apart. */
export const PREFIX_LENGTH = 32;

/**
 * The text just before `from`, as a note's `prefix`.
 * @param {DocIndex} index
 * @param {number} from
 */
export function prefixOf(index, from) {
  return index.slice(Math.max(0, from - PREFIX_LENGTH * 2), from).slice(-PREFIX_LENGTH);
}

/**
 * Where each note belongs: after its prefix when that still matches, else the
 * first place its quote appears. Notes whose words are gone are left out.
 * @param {DocIndex} index
 * @param {{ id: string, quote: string, prefix: string }[]} notes
 * @returns {{ id: string, from: number, to: number }[]}
 */
export function locateNotes(index, notes) {
  const { text } = index;
  /** @type {{ id: string, from: number, to: number }[]} */
  const found = [];
  for (const note of notes) {
    let at = note.prefix ? text.indexOf(note.prefix + note.quote) : -1;
    if (at >= 0) at += note.prefix.length;
    else at = text.indexOf(note.quote);
    if (at < 0) continue;
    found.push({ id: note.id, from: at, to: at + note.quote.length });
  }
  return found;
}

/**
 * What an edit did to one block's text: where it starts, and where it ends
 * before and after. Read off the common prefix and suffix, which is exact for
 * the edits typing makes.
 * @param {string} before
 * @param {string} after
 */
export function editSpan(before, after) {
  const limit = Math.min(before.length, after.length);
  let start = 0;
  while (start < limit && before[start] === after[start]) start += 1;
  let suffix = 0;
  while (
    suffix < limit - start &&
    before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
  ) {
    suffix += 1;
  }
  return { start, oldEnd: before.length - suffix, newEnd: after.length - suffix };
}

/**
 * Moves one end of a note through an edit of its block. Text typed right at
 * either edge stays outside the note, as ProseMirror's inline decorations
 * behave; text replaced inside it stays in.
 * @param {number} offset
 * @param {{ start: number, oldEnd: number, newEnd: number }} span
 * @param {'from' | 'to'} side
 */
export function mapOffset(offset, { start, oldEnd, newEnd }, side) {
  const delta = newEnd - oldEnd;
  if (side === 'from') {
    if (offset < start) return offset;
    if (offset >= oldEnd) return offset + delta;
    return start;
  }
  if (offset <= start) return offset;
  if (offset >= oldEnd) return offset + delta;
  return newEnd;
}
