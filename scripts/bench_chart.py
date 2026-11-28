#!/usr/bin/env python3
"""Writes docs/bench.svg from the benchmark table in README.md (numbers below must match it)."""
import sys

ROWS = [  # (label, svgo ms, svgtrim ms)
    ("One icon (822 B)", 214.7, 1.9),
    ("4.2 MB illustration", 998.0, 80.9),
    ("3,472 icons (folder)", 2222.2, 182.7),
]
W, LAB, BAR_X, BAR_W = 800, 230, 240, 380
FONT = "-apple-system,Segoe UI,Helvetica,Arial,sans-serif"
MONO = "ui-monospace,SFMono-Regular,Menlo,monospace"


def fmt(ms):
    return f"{ms / 1000:.2f} s" if ms >= 1000 else f"{ms:g} ms"


def ratio(r):
    return f"{r:.0f}x" if r >= 10 else f"{r:.1f}x"


def bar(v, ref, color, text, y):
    w = max(3, BAR_W * v / ref)
    return (f'<rect x="{BAR_X}" y="{y}" width="{w:.1f}" height="22" rx="4" fill="{color}"/>'
            f'<text x="{BAR_X + w + 8:.1f}" y="{y + 16}" class="v">{text}</text>')


parts, y = [], 70
for label, ref, ours in ROWS:
    parts.append(f'<text x="{LAB}" y="{y + 16}" class="l" text-anchor="end">{label}</text>')
    parts.append(bar(ref, ref, "#9ca3af", fmt(ref), y))
    parts.append(bar(ours, ref, "#10b981", f"{fmt(ours)}  ({ratio(ref / ours)} faster)", y + 28))
    y += 78
h = y + 30
sys.stdout.write(f'''<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{h}" viewBox="0 0 {W} {h}">
<style>.t{{font:600 18px {FONT};fill:#111827}}.s{{font:13px {FONT};fill:#6b7280}}.l{{font:14px {FONT};fill:#374151}}.v{{font:13px {MONO};fill:#374151}}@media (prefers-color-scheme:dark){{.t{{fill:#f9fafb}}.l,.v{{fill:#d1d5db}}.s{{fill:#9ca3af}}}}</style>
<text x="20" y="30" class="t">svgtrim vs svgo 4.1.0 - byte-identical output</text>
<text x="20" y="50" class="s">Command line, wall time, GitHub runner ubuntu-latest (lower is better)</text>
<rect x="{BAR_X}" y="{h - 26}" width="12" height="12" rx="2" fill="#9ca3af"/><text x="{BAR_X + 18}" y="{h - 16}" class="l">svgo</text>
<rect x="{BAR_X + 170}" y="{h - 26}" width="12" height="12" rx="2" fill="#10b981"/><text x="{BAR_X + 188}" y="{h - 16}" class="l">svgtrim</text>
{"".join(parts)}
</svg>
''')
