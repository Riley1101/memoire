<script>
  /**
   * @file Keep and Put back for the change the caret is in, over the Rust
   * surface — the buttons the Milkdown editor draws as a widget inside the
   * text. Floated here instead, just above the end of the change.
   */

  /**
   * @type {{
   *   revise: import('$lib/editor/revise-surface.svelte.js').RustRevise,
   *   surface: { rectOf: (position: { block: number, offset: number }) => DOMRect | null } | null,
   * }}
   */
  let { revise, surface } = $props();

  let change = $derived(revise.active);
  /** Bumped on scroll and resize, so the position is measured again. */
  let tick = $state(0);

  let rect = $derived.by(() => {
    void tick;
    void revise.decorations;
    return change ? (surface?.rectOf(change.to) ?? null) : null;
  });

  $effect(() => {
    if (!change) return;
    const bump = () => (tick += 1);
    window.addEventListener('scroll', bump, { capture: true, passive: true });
    window.addEventListener('resize', bump);
    return () => {
      window.removeEventListener('scroll', bump, { capture: true });
      window.removeEventListener('resize', bump);
    };
  });

  const button =
    'px-2.5 py-1.5 rounded-full text-foreground hover:bg-[color-mix(in_oklab,var(--foreground)_8%,transparent)]';
</script>

{#if change && rect}
  <div
    class="fixed z-30 flex gap-0.5 p-[3px] rounded-full glass font-sans text-xs leading-none whitespace-nowrap -translate-x-1/2 -translate-y-full"
    style="top: {rect.top - 6}px; left: {rect.left}px"
    role="toolbar"
    aria-label="Change"
  >
    <button
      type="button"
      class={button}
      onmousedown={(e) => e.preventDefault()}
      onclick={() => change && revise.keep(change.id)}>Keep</button
    >
    <button
      type="button"
      class={button}
      onmousedown={(e) => e.preventDefault()}
      onclick={() => change && revise.putBack(change.id)}
      >{change.removed.trim() ? 'Put back' : 'Remove'}</button
    >
  </div>
{/if}
