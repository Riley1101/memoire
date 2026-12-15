/**
 * @file Links in the engine's runs, for the link popover over the Rust surface.
 *
 * A link is not a node in the engine: it is an `href` on each run it covers,
 * and formatting inside a link splits it into several runs. These find the
 * whole link a caret touches, the way the Milkdown popover walks a text
 * block's marks.
 */

/** @typedef {import('$lib/rust-editor.js').EditorRun} EditorRun */

/**
 * The link the caret at `offset` touches — including either edge, so a caret
 * just after a link still shows its toolbar — as the range it covers.
 * @param {EditorRun[]} runs
 * @param {number} offset
 * @returns {{ start: number, end: number, href: string } | null}
 */
export function linkAt(runs, offset) {
  let at = 0;
  /** @type {{ start: number, end: number, href: string } | null} */
  let open = null;
  for (const run of runs) {
    const href = run.type === 'text' ? run.href : undefined;
    if (open && href !== open.href) {
      if (open.start <= offset && offset <= open.end) return open;
      open = null;
    }
    if (href) {
      if (!open) open = { start: at, end: at, href };
      open.end = at + run.length;
    }
    at += run.length;
  }
  return open && open.start <= offset && offset <= open.end ? open : null;
}

/**
 * The first link inside `[start, end)`, for editing a selection that is, or
 * holds, a link. Empty when there is none.
 * @param {EditorRun[]} runs
 * @param {number} start
 * @param {number} end
 */
export function hrefWithin(runs, start, end) {
  let at = 0;
  for (const run of runs) {
    const next = at + run.length;
    if (run.type === 'text' && run.href && next > start && at < end) return run.href;
    at = next;
  }
  return '';
}

/**
 * Turns what the writer typed into an href: bare domains get https://,
 * bare email addresses get mailto:, anything with a scheme or path is kept.
 * @param {string} raw
 */
export function normalizeHref(raw) {
  const href = raw.trim();
  if (!href || /^[a-z][a-z\d+.-]*:/i.test(href) || /^[#/.]/.test(href)) return href;
  if (/^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/.test(href)) return `mailto:${href}`;
  if (/^[^\s/]+\.[a-z]{2,}(?:[/?#:]|$)/i.test(href)) return `https://${href}`;
  return href;
}
