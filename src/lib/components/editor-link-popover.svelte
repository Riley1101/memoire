<script>
  /**
   * @file The link popover, over the Rust editing surface.
   *
   * `LinkPopover` is the toolbar and the form, shared with the Milkdown path;
   * this decides when it shows and turns what the writer enters into engine
   * commands. With the caret in a link it shows where the link goes, with open,
   * edit and remove; `edit()` (⌘K, the slash menu, the selection toolbar) edits
   * the address, links the selection, or inserts a new link.
   */
  import LinkPopover from '$lib/components/plugins/LinkPopover.svelte';
  import { openHref } from '$lib/components/plugins/link-popover.svelte.js';
  import { flattenBlocks } from '$lib/editor/decorations.js';
  import { linkAt, hrefWithin, normalizeHref } from '$lib/editor/links.js';
  import { DOC_REF_PREFIX } from '$lib/editor/doc-ref.js';
  import { baseOf } from '$lib/runes/fs.svelte.js';

  /**
   * @type {{
   *   info: import('$lib/editor/dom.js').SelectionInfo | null,
   *   surface: {
   *     snapshot: () => import('$lib/rust-editor.js').EditorStateView | null,
   *     selectionInfo: () => import('$lib/editor/dom.js').SelectionInfo | null,
   *     runAsOneEdit: (commands: any[]) => Promise<void>,
   *     focus: () => void,
   *   } | null,
   * }}
   */
  let { info, surface } = $props();

  /** The runs of one block, read from the engine's last state. @param {number} id */
  function runsOf(id) {
    const blocks = flattenBlocks(surface?.snapshot()?.blocks ?? []);
    return blocks.find((block) => block.id === id)?.runs ?? [];
  }

  /** The link the caret is in, for the toolbar. Null with no caret in a link. */
  let caretLink = $derived.by(() => {
    if (!info?.collapsed) return null;
    const link = linkAt(runsOf(info.block), info.offset);
    return link ? { ...link, block: info.block, rect: info.rect } : null;
  });

  /**
   * What is being edited: a block range, its starting href, whether a new
   * link's text is asked for too, and where the form sits. Null when not
   * editing. Kept apart from `info`: the form takes focus, and the surface
   * reports no selection while it has it.
   * @type {{ block: number, start: number, end: number, href: string, needsText: boolean, rect: DOMRect } | null}
   */
  let editing = $state(null);

  let mode = $derived(
    /** @type {'hidden' | 'view' | 'edit'} */ (editing ? 'edit' : caretLink ? 'view' : 'hidden')
  );
  let href = $derived(editing?.href ?? caretLink?.href ?? '');
  let label = $derived(
    href.startsWith(DOC_REF_PREFIX)
      ? baseOf(decodeURIComponent(href.slice(DOC_REF_PREFIX.length))).replace(/\.md$/i, '')
      : href
  );
  let rect = $derived(editing?.rect ?? caretLink?.rect ?? null);

  /**
   * Starts editing at the selection: the link under it, the selection itself,
   * or — with `allowInsert` — a new link at a bare caret.
   * @param {{ allowInsert?: boolean }} [options]
   * @returns {boolean} Whether there was something to edit.
   */
  export function edit({ allowInsert = true } = {}) {
    const now = surface?.selectionInfo();
    if (!now) return false;
    const { anchor, head } = now.selection;
    // A link lives inside one block's text.
    if (anchor.block !== head.block) return false;
    const block = head.block;
    const runs = runsOf(block);
    if (!now.collapsed) {
      const [start, end] = [anchor.offset, head.offset].sort((a, b) => a - b);
      editing = { block, start, end, href: hrefWithin(runs, start, end), needsText: false, rect: now.rect };
      return true;
    }
    const link = linkAt(runs, head.offset);
    if (link) {
      editing = { block, ...link, needsText: false, rect: now.rect };
      return true;
    }
    if (!allowInsert) return false;
    editing = { block, start: head.offset, end: head.offset, href: '', needsText: true, rect: now.rect };
    return true;
  }

  /** @param {number} block @param {number} offset */
  const at = (block, offset) => ({ block, offset });

  /** @param {number} block @param {number} start @param {number} end */
  const select = (block, start, end) => ({
    command: 'setSelection',
    anchor: at(block, start),
    head: at(block, end),
  });

  /**
   * @param {string} rawHref
   * @param {string} rawText
   */
  async function apply(rawHref, rawText) {
    const target = editing;
    editing = null;
    if (!target) return;
    const url = normalizeHref(rawHref);
    const { block, start, end } = target;
    /** @type {any[]} */
    let commands;
    if (target.needsText) {
      const text = rawText.trim() || url;
      if (!text) return surface?.focus();
      const stop = start + text.length;
      commands = [select(block, start, start), { command: 'insertText', text }];
      if (url) commands.push(select(block, start, stop), { command: 'setLink', url });
      // Typing right after the link shouldn't extend it.
      commands.push(select(block, stop, stop));
    } else {
      commands = [
        select(block, start, end),
        { command: 'setLink', url: url || null },
        select(block, end, end),
      ];
    }
    await surface?.runAsOneEdit(commands);
    surface?.focus();
  }

  async function remove() {
    const target = editing ?? caretLink;
    editing = null;
    if (!target) return;
    await surface?.runAsOneEdit([
      select(target.block, target.start, target.end),
      { command: 'setLink', url: null },
      select(target.block, target.end, target.end),
    ]);
    surface?.focus();
  }

  function cancel() {
    editing = null;
    surface?.focus();
  }

  function dismiss() {
    editing = null;
  }
</script>

{#if mode !== 'hidden' && rect}
  <div class="fixed z-50" style="top: {rect.bottom + 6}px; left: {rect.left}px">
    <LinkPopover
      {mode}
      {href}
      {label}
      isDocRef={href.startsWith(DOC_REF_PREFIX)}
      needsText={editing?.needsText ?? false}
      onOpen={() => openHref(href)}
      onEdit={() => edit()}
      onRemove={remove}
      onApply={apply}
      onCancel={cancel}
      onDismiss={dismiss}
    />
  </div>
{/if}
