"""A simple chart for the 0.4.0 release notes, from the same medians as
charts.py: the cost of a key at each article length, 0.3.3 against 0.4.0 (a
dumbbell). SVG into docs/releases/images/; render PNGs with render_pngs.mjs.

    python3 scripts/bench/release_charts.py
"""

import math
import pathlib

# The medians in charts.py (which writes its charts when it runs, so they're
# repeated here rather than imported). ms per key.
SIZES = ["1k", "10k", "50k", "100k", "200k", "400k"]
CPU = {
    "gpui": [4.5, 4.8, 6.0, 7.6, 10.2, 15.9],
    "tauri": [29.0, 43.4, 120.1, 255.8, 726.3, 4455.1],
}

OUT = pathlib.Path(__file__).resolve().parents[2] / "docs/releases/images"

# Categorical slots 1 and 2 (validated), as in charts.py: 0.4.0 blue, 0.3.3 orange.
STYLE = """<style>
  .bg{fill:#ffffff} .ink{fill:#191919} .ink2{fill:#666666}
  .grid{stroke:#ececec} .axis{stroke:#c2c2c2} .link{stroke:#d4d4d4}
  .new{fill:#257de0;stroke:#257de0} .old{fill:#f47230;stroke:#f47230}
  .ref{stroke:#666666} .halo{stroke:#ffffff}
  @media (prefers-color-scheme: dark){
    .bg{fill:#191919} .ink{fill:#efefef} .ink2{fill:#9c9c9c}
    .grid{stroke:#2b2b2b} .axis{stroke:#474747} .link{stroke:#3d3d3d}
    .new{fill:#338ced;stroke:#338ced} .old{fill:#e76624;stroke:#e76624}
    .ref{stroke:#9c9c9c} .halo{stroke:#191919}
  }
  text{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;font-size:13px}
  .title{font-size:18px;font-weight:650} .sub{font-size:13px}
  .val{font-size:12px;font-variant-numeric:tabular-nums} .bold{font-weight:650}
  .halo{stroke-width:5px;paint-order:stroke;stroke-linejoin:round}
</style>"""

NEW, OLD = "Memoire 0.4.0", "Memoire 0.3.3"
WORDS = ["1,000", "10,000", "50,000", "100,000", "200,000", "400,000"]


def ms(v):
    return f"{v / 1000:.1f} s" if v >= 1000 else (f"{v:.0f} ms" if v >= 20 else f"{v:.1f} ms")


def svg(w, h, title, desc, body):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
        f'role="img" aria-labelledby="t d"><title id="t">{title}</title><desc id="d">{desc}</desc>'
        f'{STYLE}<rect class="bg" width="{w}" height="{h}" rx="12"/>{body}</svg>'
    )


def legend(x, y):
    return (
        f'<circle class="new" cx="{x}" cy="{y}" r="5"/><text class="ink2" x="{x + 10}" y="{y + 4}">{NEW}</text>'
        f'<circle class="old" cx="{x + 130}" cy="{y}" r="5"/><text class="ink2" x="{x + 140}" y="{y + 4}">{OLD}</text>'
    )


def dumbbell():
    W, H = 760, 430
    L, R, top, row = 120, 640, 120, 44
    lo, hi = 1, 10_000  # ms, log scale
    x = lambda v: L + (R - L) * math.log10(v / lo) / math.log10(hi / lo)
    s = [
        '<text class="ink title" x="32" y="42">Typing stays fast in a long book</text>',
        '<text class="ink2 sub" x="32" y="64">CPU time per keystroke, typing at the end of the article. Lower is better.</text>',
        legend(32, 92),
    ]
    bottom = top + row * (len(SIZES) - 1) + 24
    for v, lab in [(1, "1 ms"), (10, "10 ms"), (100, "100 ms"), (1000, "1 s"), (10_000, "10 s")]:
        s.append(f'<line class="grid" x1="{x(v):.1f}" x2="{x(v):.1f}" y1="{top - 20}" y2="{bottom}" stroke-width="1"/>'
                 f'<text class="ink2 val" x="{x(v):.1f}" y="{bottom + 18}" text-anchor="middle">{lab}</text>')
    # Past this line, keys arrive faster than the app can take them.
    xr = x(46)
    s.append(f'<line class="ref" x1="{xr:.1f}" x2="{xr:.1f}" y1="{top - 20}" y2="{bottom}" stroke-width="1.5" stroke-dasharray="4 4"/>'
             f'<text class="ink2 val halo" x="{xr + 6:.1f}" y="{top - 8}">46 ms: keys start to queue</text>')
    s.append(f'<text class="ink2 val" x="{R + 52}" y="{top - 8}" text-anchor="middle">Faster</text>')
    for i, words in enumerate(WORDS):
        y = top + i * row + 10
        new, old = CPU["gpui"][i], CPU["tauri"][i]
        s.append(f'<text class="ink" x="{L - 16}" y="{y + 4}" text-anchor="end">{words} words</text>'
                 f'<line class="link" x1="{x(new):.1f}" x2="{x(old):.1f}" y1="{y}" y2="{y}" stroke-width="2"/>'
                 f'<circle class="new" cx="{x(new):.1f}" cy="{y}" r="5"/>'
                 f'<circle class="old" cx="{x(old):.1f}" cy="{y}" r="5"/>'
                 f'<text class="ink2 val halo" x="{x(new) - 10:.1f}" y="{y + 4}" text-anchor="end">{ms(new)}</text>'
                 # A box of the surface behind it: the 46 ms line can run through the gap
                 # between number and unit, which a halo doesn't cover.
                 f'<rect class="bg" x="{x(old) + 7:.1f}" y="{y - 9}" width="{len(ms(old)) * 7 + 6}" height="18"/>'
                 f'<text class="ink2 val" x="{x(old) + 10:.1f}" y="{y + 4}">{ms(old)}</text>'
                 f'<text class="ink val bold" x="{R + 52}" y="{y + 4}" text-anchor="middle">{old / new:.0f}×</text>')
    s.append(f'<text class="ink2 val" x="32" y="{H - 18}">Median of 3 runs, 200 characters at 22 keys a second. Linux, Intel i7-1360P. '
             f'0.3.3 at 400,000 words: 1 run.</text>')
    desc = "; ".join(f"{w} words: 0.3.3 {ms(o)}, 0.4.0 {ms(n)}" for w, o, n in zip(WORDS, CPU["tauri"], CPU["gpui"]))
    return svg(W, H, "Typing stays fast in a long book", desc, "".join(s))


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for name, make in [("typing-per-key", dumbbell)]:
        (OUT / f"{name}.svg").write_text(make())
        print(OUT / f"{name}.svg")
