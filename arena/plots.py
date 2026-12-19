#!/usr/bin/env python3
"""Render the arena's charts as static SVG from ``results/summary.json``.

    python3 arena/plots.py        # writes docs/assets/arena-*.svg

Zero dependencies: the SVG is written by hand. Static images, so there is no
hover layer; every series is named at its line end, and the numbers behind
each chart are in RESULTS.md as tables.
"""
from __future__ import annotations

import json
import math
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = ROOT / "docs" / "assets"

# Categorical slots 1-4 of the validated reference palette, in fixed order;
# one model keeps one colour in every chart.
COLOR = {"fable": "#257de0", "opus": "#f47230", "sonnet": "#00b894", "haiku": "#f2a600"}
NAME = {"fable": "Fable 5.2", "opus": "Opus 5.5", "sonnet": "Sonnet 5.5", "haiku": "Haiku 5.5"}
INK, INK2, GRID, AXIS, SURFACE = "#191919", "#666666", "#e7e7e7", "#c2c2c2", "#ffffff"
NEUTRAL, NEUTRAL_WASH = "#4d4d4d", "#e3e3e3"
FONT = 'system-ui, -apple-system, "Segoe UI", Helvetica, Arial, sans-serif'


class Svg:
    def __init__(self, w: int, h: int) -> None:
        self.w, self.h, self.parts = w, h, []

    def add(self, s: str) -> None:
        self.parts.append(s)

    def text(self, x, y, s, size=12, fill=INK2, anchor="start", weight=400) -> None:
        s = s.replace("&", "&amp;").replace("<", "&lt;")
        self.add(f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" fill="{fill}" '
                 f'text-anchor="{anchor}" font-weight="{weight}">{s}</text>')

    def line(self, x1, y1, x2, y2, stroke=GRID, width=1, dash=None) -> None:
        d = f' stroke-dasharray="{dash}"' if dash else ""
        self.add(f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" '
                 f'stroke="{stroke}" stroke-width="{width}"{d}/>')

    def path(self, pts, stroke, width=2, fill="none", dash=None) -> None:
        d = " ".join(("M" if i == 0 else "L") + f"{x:.1f},{y:.1f}" for i, (x, y) in enumerate(pts))
        ds = f' stroke-dasharray="{dash}"' if dash else ""
        self.add(f'<path d="{d}" fill="{fill}" stroke="{stroke}" stroke-width="{width}" '
                 f'stroke-linejoin="round" stroke-linecap="round"{ds}/>')

    def area(self, upper, lower, fill) -> None:
        pts = upper + lower[::-1]
        d = " ".join(("M" if i == 0 else "L") + f"{x:.1f},{y:.1f}" for i, (x, y) in enumerate(pts))
        self.add(f'<path d="{d} Z" fill="{fill}" stroke="none"/>')

    def dot(self, x, y, color, r=4.5) -> None:
        self.add(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{r}" fill="{color}" '
                 f'stroke="{SURFACE}" stroke-width="2"/>')

    def write(self, path: Path, title: str) -> None:
        body = "\n".join(self.parts)
        path.write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{self.w}" height="{self.h}" '
            f'viewBox="0 0 {self.w} {self.h}" font-family=\'{FONT}\' role="img">\n'
            f"<title>{title}</title>\n"
            f'<rect width="{self.w}" height="{self.h}" rx="10" fill="{SURFACE}"/>\n{body}\n</svg>\n')


def steps(points):
    """A best-so-far series drawn as a staircase: it only changes at a step."""
    out = []
    for i, (x, y) in enumerate(points):
        if i:
            out.append((x, out[-1][1]))
        out.append((x, y))
    return out


def nice_ticks(lo: float, hi: float, n: int = 5) -> list[float]:
    span = hi - lo
    raw = span / n
    mag = 10 ** math.floor(math.log10(raw))
    step = min((m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw), default=mag * 10)
    start = math.ceil(lo / step) * step
    ticks, v = [], start
    while v <= hi + 1e-9:
        ticks.append(round(v, 10))
        v += step
    return ticks


def place_labels(ys: list[float], gap: float = 15) -> list[float]:
    """Spread end labels vertically so none overlap, keeping their order."""
    order = sorted(range(len(ys)), key=lambda i: ys[i])
    placed = [0.0] * len(ys)
    last = -1e9
    for i in order:
        placed[i] = max(ys[i], last + gap)
        last = placed[i]
    return placed


def fmt(v: float) -> str:
    return f"{v:,.1f}".rstrip("0").rstrip(".") if v != int(v) else f"{int(v):,}"


# ---------------------------------------------------------------- chart 1


def chart_guided(s: dict, name: str, path: Path, long: bool = False) -> None:
    """Best cost per iteration: LLM-chosen destruction vs random destruction.

    ``long`` draws the 100-iteration runs (the model's own stopping point)
    against the 100-iteration baseline instead of the 25-iteration ones.
    """
    per = s["guided100"][name]["self"] if long else s["guided"][name]
    rand = s["guided_random_100" if long else "guided_random"][name]
    base = rand["by_d"]
    d = str(next(iter(per.values()))["random_best_d"])
    ref = s["reference"][name]
    W, H = 800, 440
    L, R, T, B = 64, 210, 84, 46
    pw, ph = W - L - R, H - T - B
    iters = rand["iters"]
    tick = 5 if iters <= 25 else 10
    ys = [v for m in per.values() for _, v in m["trace"]]
    ys += base[d]["q90"] + [ref]
    lo, hi = min(ys + base[d]["q10"]), max(ys)
    pad = (hi - lo) * 0.06
    lo, hi = lo - pad, hi + pad

    def X(i): return L + pw * i / iters
    def Y(v): return T + ph * (1 - (v - lo) / (hi - lo))

    g = Svg(W, H)
    g.text(L, 28, f"Guiding the Iterated Greedy on {name}: the LLM picks what to destroy",
           15, INK, weight=600)
    g.text(L, 48, "Best cost after each iteration; lower is better. Same start, same greedy repair,",
           12, INK2)
    g.text(L, 64, f"same {iters} iterations. Grey band: 10–90% of {len(base[d]['final_sorted'])} runs "
           "with random destruction.", 12, INK2)
    for t in nice_ticks(lo, hi):
        g.line(L, Y(t), L + pw, Y(t))
        g.text(L - 8, Y(t) + 4, fmt(t), 11, INK2, "end")
    for i in range(0, iters + 1, tick):
        g.text(X(i), T + ph + 18, str(i), 11, INK2, "middle")
    g.text(L + pw / 2, H - 12, "iteration", 11, INK2, "middle")
    g.line(L, T + ph, L + pw, T + ph, AXIS)
    # random destruction: 10-90% band and median
    q10 = [(X(i), Y(v)) for i, v in enumerate(base[d]["q10"])]
    q90 = [(X(i), Y(v)) for i, v in enumerate(base[d]["q90"])]
    g.area(q90, q10, NEUTRAL_WASH)
    med = [(X(i), Y(v)) for i, v in enumerate(base[d]["median"])]
    g.path(med, NEUTRAL, 2)
    # best known: reference line
    g.line(L, Y(ref), L + pw, Y(ref), INK2, 1.5, "6 4")
    g.text(L + pw - 6, Y(ref) + 15, f"best known {fmt(ref)}", 11, INK2, "end")
    ends = [("random", base[d]["median"][-1], NEUTRAL,
             f"Random (d={d}), median  {fmt(base[d]['median'][-1])}")]
    start = base[d]["median"][0]
    for m in ("haiku", "sonnet", "opus", "fable"):
        if m not in per:
            continue
        tr = [(0, start)] + [(i + 1, v) for i, (_, v) in enumerate(per[m]["trace"])]
        pts = steps([(X(i), Y(v)) for i, v in tr])
        last_i = tr[-1][0]
        if last_i < iters:  # stopped early: hold the best to the end, thinner
            g.path([(X(last_i), Y(tr[-1][1])), (X(iters), Y(tr[-1][1]))], COLOR[m], 1.5, dash="2 4")
        g.path(pts, COLOR[m], 2)
        ends.append((m, tr[-1][1], COLOR[m], f"{NAME[m]}  {fmt(tr[-1][1])}"))
    ly = place_labels([Y(v) for _, v, _, _ in ends])
    for (m, v, c, label), y in zip(ends, ly):
        g.dot(X(iters), Y(v), c, 4)
        if abs(y - Y(v)) > 1:
            g.line(X(iters) + 5, Y(v), X(iters) + 12, y - 4, AXIS)
        g.add(f'<rect x="{X(iters) + 14:.1f}" y="{y - 9:.1f}" width="10" height="3" rx="1.5" '
              f'fill="{c}"/>')
        g.text(X(iters) + 28, y - 4, label, 11, INK)
    g.write(path, f"LLM-guided destruction vs random destruction on {name}")


# ---------------------------------------------------------------- chart 2


def chart_time(s: dict, name: str, path: Path, models=("opus",)) -> None:
    """Best cost against wall-clock: metaheuristics vs the LLM reasoning alone."""
    ref = s["published"][name] if "published" in s else s["reference"][name]
    race = s["race"][name]
    runs = [r for r in s["runs"] if r["mode"] == "direct" and r.get("instance_name") == name
            and r["model"] in models and not r.get("blind") and not r.get("excluded")]
    W, H = 800, 440
    L, R, T, B = 64, 210, 84, 46
    pw, ph = W - L - R, H - T - B
    t_lo, t_hi = 1e-3, 1e4
    ig = race["ig"]
    lo = ref * 0.997
    hi = ref * 1.03

    def X(t): return L + pw * (math.log10(max(t, t_lo)) - math.log10(t_lo)) / (math.log10(t_hi) - math.log10(t_lo))
    def Y(v): return T + ph * (1 - (min(v, hi) - lo) / (hi - lo))

    g = Svg(W, H)
    g.text(L, 28, f"{name}: a metaheuristic and an LLM, on the same clock", 15, INK, weight=600)
    g.text(L, 48, "Best cost found so far against wall-clock time (log scale); lower is better.",
           12, INK2)
    g.text(L, 64, "Grey: Iterated Greedy (Rust), seeds 1–3. Orange: Opus 5.5 reasoning alone; dot = first schedule.",
           12, INK2)
    for t in nice_ticks(lo, hi):
        g.line(L, Y(t), L + pw, Y(t))
        g.text(L - 8, Y(t) + 4, fmt(t), 11, INK2, "end")
    for e in range(-3, 5):
        lab = {-3: "1 ms", -2: "10 ms", -1: "0.1 s", 0: "1 s", 1: "10 s", 2: "100 s",
               3: "1,000 s", 4: "10,000 s"}[e]
        g.text(X(10 ** e), T + ph + 18, lab, 11, INK2, "middle")
    g.line(L, T + ph, L + pw, T + ph, AXIS)
    g.text(L + pw / 2, H - 12, "wall-clock time", 11, INK2, "middle")
    g.line(L, Y(ref), L + pw, Y(ref), INK2, 1.5, "6 4")
    g.text(L + 6, Y(ref) + 14, f"published best known {fmt(ref)}", 11, INK2)
    ends = []
    # IG, Rust, one line per seed, timed by the same clock
    traces = s.get("ig_trace600", {}).get(name) or ig
    finals = []
    for tr in traces:
        pts = [(X(t), Y(c)) for t, _, c in tr["points"] if t >= t_lo]
        if pts:
            g.path(steps(pts), NEUTRAL, 1.5)
            finals.append((tr["points"][-1][0], tr["points"][-1][2]))
    horizon = max(t for t, _ in finals)
    best_ig = min(c for _, c in finals)
    ends.append((Y(best_ig), NEUTRAL,
                 f"IG (Rust), {len(finals)} × {round(horizon)} s:  {fmt(best_ig)}"))
    for r in runs:
        pts = [(X(t), Y(c)) for t, c in r["trace"]]
        g.path(steps(pts), COLOR[r["model"]], 2)
        for x, y in pts[:1]:
            g.dot(x, y, COLOR[r["model"]], 4)
        g.dot(pts[-1][0], pts[-1][1], COLOR[r["model"]], 4.5)
        ends.append((pts[-1][1], COLOR[r["model"]],
                     f"{NAME[r['model']]}, run {r['rep']}:  {fmt(r['best'])}"))
    ly = place_labels([y for y, _, _ in ends], 15)
    for (y0, c, label), y in zip(ends, ly):
        g.add(f'<rect x="{L + pw + 10:.1f}" y="{y - 9:.1f}" width="10" height="3" rx="1.5" fill="{c}"/>')
        g.text(L + pw + 24, y - 4, label, 11, INK)
    g.write(path, f"{name}: Iterated Greedy vs an LLM over wall-clock time")


def main() -> None:
    s = json.loads((HERE / "results" / "summary.json").read_text())
    bench = json.loads((ROOT / "benchmark.json").read_text())
    s["published"] = {k: float(v[1]) for k, v in bench.items()}
    OUT.mkdir(parents=True, exist_ok=True)
    chart_guided(s, "GPU_RUSH_60", OUT / "arena-guided-gpu-rush-60.svg")
    if "NCOS_41" in s.get("guided100", {}):
        chart_guided(s, "NCOS_41", OUT / "arena-guided100-ncos41.svg", long=True)
    if "race" in s and "NCOS_41" in s["race"]:
        chart_time(s, "NCOS_41", OUT / "arena-ncos41-clock.svg")
    print("written to", OUT)


if __name__ == "__main__":
    main()
