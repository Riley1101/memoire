/**
 * @file Revise mode: the page compared with an earlier version of the same
 * writing. The editor plugin (plugins/revise.js) does the comparing and
 * keeps this up to date; the bar above the page reads it.
 */
/**
 * What the mounted editor does for Revise mode: only it can draw the changes
 * and move through them. Milkdown and the Rust surface each register one.
 * @typedef {Object} ReviseSurface
 * @property {(body: string, label: string) => Promise<number | null>} start -
 *   Compares the page with an earlier version's body (Markdown); the number of
 *   changes, or null when the version could not be read.
 * @property {() => void} stop
 * @property {(direction: 1 | -1) => void} step - To the next or previous change.
 */

class ReviseState {
  /**
   * Registered by the mounted editor; null when none is open.
   * @type {ReviseSurface | null}
   */
  surface = null;

  /** Whether the page is being compared with an earlier version. */
  open = $state(false);
  /** What it is compared with, in words ("the start of today"). */
  label = $state('');
  /** How many changes there are now. */
  count = $state(0);
  /** Which change holds the caret, 1-based; 0 when none does. */
  position = $state(0);

  reset() {
    this.open = false;
    this.label = '';
    this.count = 0;
    this.position = 0;
  }
}

export const reviseState = new ReviseState();
