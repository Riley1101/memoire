#!/usr/bin/env python3
"""Draws typing-cpu-per-key.svg and typing-backlog.svg from the medians
typing_bench.py printed, into the folder given.

  scripts/bench/charts.py <out-dir>
"""
import math, sys

OUT = sys.argv[1]
SIZES = ["1k", "10k", "50k", "100k", "200k", "400k"]
WORDS = [1e3, 1e4, 5e4, 1e5, 2e5, 4e5]
# Median of 3 runs, ms per key.
CPU = {
    "gpui": [4.5, 4.8, 6.0, 7.6, 10.2, 15.9],
    "tauri": [29.0, 43.4, 120.1, 255.8, 726.3, 4455.1],
}
# Seconds behind after the last key; None = didn't finish.
BACKLOG = {
    "gpui": [0.02, 0.02, 0.02, 0.02, 0.02, 0.03],
    "tauri": [0.7, 0.02, 14.0, 41.4, 137.4, None],
}
NAME = {"gpui": "GPUI 0.4.0", "tauri": "Tauri 0.3.3"}
ORDER = ["gpui", "tauri"]  # legend and slot order: blue, orange

STYLE = """<style>
  .bg{fill:#ffffff} .ink{fill:#191919} .ink2{fill:#666666}
  .grid{stroke:#e7e7e7} .axis{stroke:#c2c2c2}
  .gpui{fill:#257de0;stroke:#257de0} .tauri{fill:#f47230;stroke:#f47230}
  .ring{stroke:#ffffff} .ref{stroke:#666666} .halo{stroke:#ffffff}
  @media (prefers-color-scheme: dark){
    .bg{fill:#191919} .ink{fill:#efefef} .ink2{fill:#9c9c9c}
    .grid{stroke:#303030} .axis{stroke:#474747}
    .gpui{fill:#338ced;stroke:#338ced} .tauri{fill:#e76624;stroke:#e76624}
    .ring{stroke:#191919} .ref{stroke:#9c9c9c} .halo{stroke:#191919}
  }
  text{font-family:system-ui,-apple-system,"Segoe UI",sans-serif;font-size:12px}
  .halo{stroke-width:4px;paint-order:stroke;stroke-linejoin:round}
  .title{font-size:15px;font-weight:600} .sub{font-size:12px} .lbl{font-weight:600}
</style>"""

L, R, T, B = 64, 610, 78, 348


def head(title, desc, sub):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 400" width="800" height="400" '
            f'role="img" aria-labelledby="t d"><title id="t">{title}</title><desc id="d">{desc}</desc>{STYLE}'
            f'<rect class="bg" width="800" height="400" rx="8"/>'
            f'<text class="ink title" x="64" y="30">{title}</text>'
            f'<text class="ink2 sub" x="64" y="50">{sub}</text>')


def legend():
    out, x = [], 64
    for k in ORDER:
        out.append(f'<rect class="{k}" x="{x}" y="57" width="10" height="10" rx="2" stroke="none"/>'
                   f'<text class="ink2" x="{x + 15}" y="66">{NAME[k]}</text>')
        x += 15 + len(NAME[k]) * 6.6 + 22
    return "".join(out)


def fmt_ms(v):
    return f"{v / 1000:.1f} s" if v >= 1000 else (f"{v:.0f} ms" if v >= 100 else f"{v:.1f} ms")


def cpu_chart():
    xs = [L + (R - L) * math.log10(w / 1e3) / math.log10(400) for w in WORDS]
    y = lambda v: B - 67.5 * math.log10(v)
    s = [head("Typing cost by article length",
              "Line chart, both axes log scale. CPU per key at 1k, 10k, 50k, 100k, 200k, 400k words. "
              "GPUI 0.4.0: 4.5, 4.8, 6.0, 7.6, 10.2, 15.9 ms. "
              "Tauri 0.3.3: 29, 43, 120, 256, 726 ms, then 4.5 s at 400k (one run). Time between keys: 46 ms.",
              "CPU per keystroke while typing 200 characters at the end of the article. Median of 3 runs.")]
    for i, lab in enumerate(["1 ms", "10 ms", "100 ms", "1 s", "10 s"]):
        yy = B - 67.5 * i
        s.append(f'<line class="grid" x1="{L}" x2="{R}" y1="{yy}" y2="{yy}" stroke-width="1"/>'
                 f'<text class="ink2" x="56" y="{yy + 4}" text-anchor="end">{lab}</text>')
    s.append(f'<line class="axis" x1="{L}" x2="{R}" y1="{B}" y2="{B}" stroke-width="1"/>')
    for x, lab in zip(xs, SIZES):
        s.append(f'<text class="ink2" x="{x:.1f}" y="368" text-anchor="middle">{lab}</text>')
    s.append('<text class="ink2" x="337" y="390" text-anchor="middle">Article length in words (log scale)</text>'
             f'<text class="ink2" transform="translate(14 213) rotate(-90)" text-anchor="middle">CPU per keystroke (log scale)</text>')
    yr = y(46)
    s.append(f'<line class="ref" x1="{L}" x2="{R}" y1="{yr:.1f}" y2="{yr:.1f}" stroke-width="1.5" stroke-dasharray="5 4"/>'
             f'<text class="ink2" x="618" y="{yr + 4:.1f}">46 ms between keys</text>'
             f'<text class="ink2" x="618" y="{yr + 19:.1f}">above it, keys queue up</text>')
    end_label = {"tauri": "Tauri 0.3.3 · 4.5 s (1 run)", "gpui": "GPUI 0.4.0 · 15.9 ms"}
    for k in ["tauri", "gpui"]:
        pts = " ".join(f"{x:.1f},{y(v):.1f}" for x, v in zip(xs, CPU[k]))
        s.append(f'<polyline class="{k}" style="fill:none" stroke-width="2" stroke-linejoin="round" points="{pts}"/>')
        for x, v in zip(xs, CPU[k]):
            s.append(f'<circle class="{k} ring" cx="{x:.1f}" cy="{y(v):.1f}" r="4.5" stroke-width="2">'
                     f'<title>{NAME[k]}: {fmt_ms(v)}</title></circle>')
        ly = y(CPU[k][-1]) + 4 + (14 if k == "gpui" else 0)
        s.append(f'<text class="ink lbl" x="620" y="{ly:.1f}">{end_label[k]}</text>')
    # Start values.
    s.append(f'<text class="ink halo" x="72" y="{y(29) + 18:.1f}">29 ms</text>')
    s.append(f'<text class="ink halo" x="72" y="{y(4.5) + 20:.1f}">4.5 ms</text>')
    s.append(legend() + "</svg>")
    return "".join(s)


def backlog_chart():
    top = 150.0
    y = lambda v: B - (B - T) * min(v, top) / top
    s = [head("How far behind each app falls",
              "Grouped bar chart. Seconds behind after the last key. GPUI 0.4.0: under 0.1 s at every "
              "length up to 400k words. Tauri 0.3.3: 0.7 s, under 0.1 s, 14 s, 41 s, 137 s, and more than 15 minutes at 400k.",
              "Seconds the app kept working after the last key. Median of 3 runs.")]
    for v in range(0, 151, 30):
        yy = y(v)
        s.append(f'<line class="grid" x1="{L}" x2="{R}" y1="{yy}" y2="{yy}" stroke-width="1"/>'
                 f'<text class="ink2" x="56" y="{yy + 4}" text-anchor="end">{v} s</text>')
    gw, bw, gap = (R - L) / 6, 30, 2
    for g, lab in enumerate(SIZES):
        cx = L + gw * (g + 0.5)
        s.append(f'<text class="ink2" x="{cx:.1f}" y="368" text-anchor="middle">{lab}</text>')
        x0 = cx - (len(ORDER) * bw + (len(ORDER) - 1) * gap) / 2
        for i, k in enumerate(ORDER):
            v = BACKLOG[k][g]
            x = x0 + i * (bw + gap)
            if v is None:
                h_top, tip = T, "didn't finish within 15 min"
            else:
                h_top, tip = y(v), (f"{v:.1f} s" if v >= 0.1 else "under 0.1 s")
            if B - h_top < 2:  # under 0.1 s: a 2px stub on the baseline
                d = f"M{x},{B} V{B - 2} H{x + bw} V{B} Z"
            else:
                r = 4
                d = (f"M{x},{B} V{h_top + r} Q{x},{h_top} {x + r},{h_top} H{x + bw - r} "
                     f"Q{x + bw},{h_top} {x + bw},{h_top + r} V{B} Z")
            s.append(f'<path class="{k}" stroke="none" d="{d}"><title>{NAME[k]}, {lab} words: {tip}</title></path>')
            if v is None:
                mx = x + bw / 2
                s.append(f'<line class="ring" x1="{x - 2}" x2="{x + bw + 2}" y1="100" y2="92" stroke-width="3"/>'
                         f'<line class="ring" x1="{x - 2}" x2="{x + bw + 2}" y1="108" y2="100" stroke-width="3"/>'
                         f'<text class="ink lbl halo" x="{mx}" y="{T - 6}" text-anchor="middle">&gt;15 min</text>')
            elif v >= 10:
                s.append(f'<text class="ink lbl halo" x="{x + bw / 2}" y="{h_top - 6:.1f}" text-anchor="middle">{v:.0f} s</text>')
            elif v >= 0.5:
                s.append(f'<text class="ink2 halo" x="{x + bw / 2}" y="{B - 8}" text-anchor="middle">{v:.1f} s</text>')
    s.append(f'<line class="axis" x1="{L}" x2="{R}" y1="{B}" y2="{B}" stroke-width="1"/>'
             '<text class="ink2" x="337" y="390" text-anchor="middle">Article length in words</text>')
    note = ["The typing itself", "took 9 s. Anything", "past it is keys still", "waiting to appear.", "",
            "GPUI keeps up at", "every length: under", "0.1 s behind.", "",
            "Tauri at 400k: one", "run; still busy after", "15 minutes.", "",
            "Bars at zero are", "under 0.1 s."]
    for i, line in enumerate(note):
        if line:
            s.append(f'<text class="ink2" x="622" y="{92 + 15 * i}">{line}</text>')
    s.append(legend() + "</svg>")
    return "".join(s)


open(f"{OUT}/typing-cpu-per-key.svg", "w").write(cpu_chart())
open(f"{OUT}/typing-backlog.svg", "w").write(backlog_chart())
