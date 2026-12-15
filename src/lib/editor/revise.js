/**
 * @file Revise mode's comparison, as plain text: where the page's wording
 * differs from an earlier version's, word by word. Both editors read their
 * document as text the same way (`plugins/doc-text.js`, `doc-index.js`), so
 * this is shared, and each maps the offsets back to its own positions.
 */

import { diffWordsWithSpace } from 'diff';

/**
 * One change, in offsets: into the earlier text (`old*`) and the page's
 * (`new*`). `addStart`/`addEnd` are the added words without line breaks at
 * either end, which is what gets underlined.
 * @typedef {Object} TextChange
 * @property {string} id
 * @property {number} oldStart
 * @property {number} oldEnd
 * @property {number} newStart
 * @property {number} newEnd
 * @property {number} addStart
 * @property {number} addEnd
 * @property {string} removed - The earlier wording; '' when words were only added.
 */

/**
 * The changes between the earlier text and the page's, in page order.
 * @param {string} base - The earlier version's text.
 * @param {string} text - The page's text.
 * @returns {TextChange[]}
 */
export function diffText(base, text) {
  /** @type {{ oldStart: number, oldEnd: number, newStart: number, newEnd: number }[]} */
  const runs = [];
  let oldAt = 0;
  let newAt = 0;
  /** @type {typeof runs[number] | null} */
  let open = null;
  for (const part of diffWordsWithSpace(base, text)) {
    const length = part.value.length;
    if (!part.added && !part.removed) {
      if (open) runs.push(open);
      open = null;
      oldAt += length;
      newAt += length;
      continue;
    }
    if (!open) {
      const prev = runs[runs.length - 1];
      // Words changed on both sides of a single space read as one change:
      // reopen the change before when only a space or two sits between.
      if (prev && /^[ \t]{1,2}$/.test(base.slice(prev.oldEnd, oldAt))) {
        open = /** @type {typeof runs[number]} */ (runs.pop());
      } else {
        open = { oldStart: oldAt, oldEnd: oldAt, newStart: newAt, newEnd: newAt };
      }
    }
    if (part.removed) {
      oldAt += length;
      open.oldEnd = oldAt;
    } else {
      newAt += length;
      open.newEnd = newAt;
    }
  }
  if (open) runs.push(open);

  /** @type {TextChange[]} */
  const changes = [];
  for (const run of runs) {
    const removed = base.slice(run.oldStart, run.oldEnd);
    const added = text.slice(run.newStart, run.newEnd);
    // A paragraph split or joined, or spacing alone, isn't a change in wording.
    if (!removed.trim() && !added.trim()) continue;
    let s = run.newStart;
    let e = run.newEnd;
    while (s < e && text[s] === '\n') s++;
    while (e > s && text[e - 1] === '\n') e--;
    changes.push({
      id: `${run.oldStart}:${run.newStart}`,
      ...run,
      addStart: s,
      addEnd: e,
      removed,
    });
  }
  return changes;
}
