#!/usr/bin/env python3
"""Aggregate every arena run into one summary and the tables RESULTS.md quotes.

    python3 arena/analyze.py            # writes arena/results/summary.json, prints tables

Inputs: ``arena/runs/*`` (oracle logs and generated solvers), the agents'
usage records (``results/agents.json``), the random-destruction baselines
(``results/guided-random.json``), the race traces (``results/race/``) and the
Python-IG baseline for generated solvers (``results/codegen-ig-python.json``).
Every number in the write-up is read from the summary this produces.
"""
from __future__ import annotations

import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
RUNS = HERE / "runs"
RES = HERE / "results"

MODELS = ["fable", "opus", "sonnet", "haiku"]
MODEL_NAMES = {"fable": "Claude Fable 5.2", "opus": "Claude Opus 5.5",
               "sonnet": "Claude Sonnet 5.5", "haiku": "Claude Haiku 5.5"}

# The best value known for each instance before this campaign: the published
# 2015 best-known, or this repository's own record where it is lower
# (RESULTS.md: NCOS_31 9,420; GPU_RUSH_60 1,077 has no published value).
REPO_RECORDS = {"NCOS_31": 9420, "GPU_RUSH_60": 1077, "STC_NCOS_32": 24054}


def reference() -> dict[str, float]:
    bench = json.loads((ROOT / "benchmark.json").read_text())
    ref = {k: float(v[1]) for k, v in bench.items()}
    ref.update({k: float(v) for k, v in REPO_RECORDS.items()})
    return ref


def published() -> dict[str, float]:
    bench = json.loads((ROOT / "benchmark.json").read_text())
    return {k: float(v[1]) for k, v in bench.items()}


def gap(cost: float, ref: float) -> float:
    return 100.0 * (cost - ref) / ref


def load_runs() -> list[dict]:
    agents = json.loads((RES / "agents.json").read_text())
    runs = []
    for d in sorted(RUNS.iterdir()):
        cfg = json.loads((d / "config.json").read_text())
        rec = {"run": d.name, **cfg, **agents.get(d.name, {})}
        calls = []
        if (d / "calls.jsonl").exists():
            calls = [json.loads(x) for x in (d / "calls.jsonl").read_text().splitlines() if x]
        rec["oracle_calls"] = len(calls)
        if cfg["mode"] in ("direct", "guided"):
            log = [json.loads(x) for x in (d / "log.jsonl").read_text().splitlines() if x]
            rec["instance_name"] = Path(cfg["instance"]).stem
            rec["n"] = n_jobs(cfg["instance"])
            rec["steps_used"] = len(log)
            rec["best"] = min(r["best"] for r in log if r["best"] is not None) / 10
            t0 = calls[0]["t"]
            rec["wall_s"] = log[-1]["t"] - t0
            # best-so-far after each step, with the time it was reached
            rec["trace"] = [(r["t"] - t0, r["best"] / 10) for r in log]
            if cfg["mode"] == "guided":
                rec["removed"] = [len(r["remove"]) for r in log]
                rec["cost_after"] = [r["cost"] / 10 for r in log]
            else:
                rec["candidates"] = sum(len(r["candidates"]) for r in log)
        rec["protocol_ok"] = not rec.get("note", "").startswith("protocol breach")
        runs.append(rec)
    return runs


_N: dict[str, int] = {}


def n_jobs(path: str) -> int:
    if path not in _N:
        sys.path.insert(0, str(ROOT / "python"))
        from ig_scheduler import Instance
        _N[path] = Instance.parse(ROOT / path).n
    return _N[path]


def race_summary() -> dict:
    """Final cost per method at the trace horizon, median over seeds."""
    out: dict = defaultdict(lambda: defaultdict(list))
    long_traces = defaultdict(list)
    for f in sorted((RES / "race").glob("*-s*.jsonl")):
        for line in f.read_text().splitlines():
            r = json.loads(line)
            pts = r["points"]
            if f.name.startswith("ig-trace600-"):
                long_traces[r["instance"]].append({"seed": r["seed"], "points": pts})
                continue
            out[r["instance"]][r["method"]].append(
                {"seed": r["seed"], "final": pts[-1][2], "t_final": pts[-1][0], "points": pts})
    long = defaultdict(list)
    for f in sorted((RES / "race").glob("ig600-*.txt")):
        name = f.stem.split("-")[1]
        head = f.read_text().split()
        if not head:  # still running
            continue
        best = float(next(x for x in head if x.startswith("best=")).split("=")[1])
        t = float(next(x for x in head if x.startswith("t=")).rstrip("s").split("=")[1])
        long[name].append({"best": best, "t": t})
    return {"race": {k: dict(v) for k, v in out.items()}, "ig_long": dict(long),
            "ig_trace600": dict(long_traces)}


def main() -> None:
    ref, pub = reference(), published()
    runs = load_runs()
    summary: dict = {"reference": ref, "models": MODEL_NAMES, "runs": runs}

    # ---------------------------------------------------------------- direct
    direct = defaultdict(dict)
    for r in runs:
        if r["mode"] != "direct":
            continue
        cell = direct[r["instance_name"]].setdefault(r["model"], [])
        cell.append({"best": r["best"], "gap": gap(r["best"], ref[r["instance_name"]]),
                     "steps": r["steps_used"], "wall_min": r["wall_s"] / 60,
                     "tokens": r.get("tokens"), "seed": r["seed"], "ok": r["protocol_ok"]})
    summary["direct"] = direct

    # ---------------------------------------------------------------- guided
    rand = json.loads((RES / "guided-random.json").read_text())
    guided = defaultdict(dict)
    for r in runs:
        if r["mode"] != "guided":
            continue
        name = r["instance_name"]
        base = rand[name]["by_d"]
        best_d = min(base, key=lambda d: statistics.median(base[d]["final_sorted"]))
        finals = base[best_d]["final_sorted"]
        k = r["steps_used"]
        # the random replicate's best after the same number of iterations the LLM used
        at_k = base[best_d]["median"][k]
        beaten_by = sum(1 for x in finals if x < r["best"]) / len(finals)
        guided[name][r["model"]] = {
            "best": r["best"], "gap": gap(r["best"], ref[name]), "iters": k,
            "mean_d": statistics.mean(r["removed"]), "wall_min": r["wall_s"] / 60,
            "random_best_d": int(best_d), "random_median_final": statistics.median(finals),
            "random_median_at_k": at_k, "random_min_final": finals[0],
            "share_random_better": beaten_by, "trace": r["trace"],
            "ok": r["protocol_ok"]}
    summary["guided"] = guided
    summary["guided_random"] = rand

    # ---------------------------------------------------------------- codegen
    ig = json.loads((RES / "codegen-ig-python.json").read_text())
    ig_by = defaultdict(list)
    for x in ig:
        ig_by[x["instance"]].append(x.get("cost"))
    codegen = {"ig_python_10s": {k: v for k, v in ig_by.items()}, "solvers": {}}
    for r in runs:
        if r["mode"] != "codegen" or not (RUNS / r["run"] / "eval.json").exists():
            continue
        ev = json.loads((RUNS / r["run"] / "eval.json").read_text())
        per = defaultdict(list)
        for x in ev:
            per[x["instance"]].append(x.get("cost") if x["status"] == "ok" and not x["late"] else None)
        lines = (RUNS / r["run"] / "solver.py").read_text().count("\n")
        codegen["solvers"][r["run"]] = {"model": r["model"], "lines": lines, "per": per,
                                        "ok": r["protocol_ok"]}
    summary["codegen"] = codegen

    if (RES / "race").exists():
        summary.update(race_summary())

    (RES / "summary.json").write_text(json.dumps(summary, indent=1, default=float) + "\n")
    (RES / "tables.md").write_text(markdown(summary, ref))
    print_tables(summary, ref, pub)


def fmt(x: float) -> str:
    return f"{x:,.1f}".rstrip("0").rstrip(".") if x != int(x) else f"{int(x):,}"


def print_tables(s: dict, ref: dict, pub: dict) -> None:
    print("\n## direct (best over seeds; gap vs best known before this campaign)\n")
    print("| instance | n | best known | " + " | ".join(MODEL_NAMES[m] for m in MODELS) + " |")
    order = sorted(s["direct"], key=lambda k: (n_of(s, k), k))
    for name in order:
        cells = []
        for m in MODELS:
            xs = s["direct"][name].get(m)
            if not xs:
                cells.append("–")
                continue
            b = min(xs, key=lambda x: x["best"])
            cells.append(f"{fmt(b['best'])} ({b['gap']:+.2f}%)")
        print(f"| {name} | {n_of(s, name)} | {fmt(ref[name])} | " + " | ".join(cells) + " |")
    print("\n## guided (25 iterations; random = same start, best d, 400 reps)\n")
    for name, per in s["guided"].items():
        for m in MODELS:
            if m in per:
                g = per[m]
                print(f"{name:13} {m:7} best {fmt(g['best'])} iters {g['iters']} mean_d "
                      f"{g['mean_d']:.1f} | random d={g['random_best_d']} median "
                      f"{fmt(g['random_median_final'])} min {fmt(g['random_min_final'])} | "
                      f"random better in {100 * g['share_random_better']:.1f}%")
    print("\n## codegen (median of 3 seeds, 10 s)\n")
    ig = s["codegen"]["ig_python_10s"]
    for name in ig:
        row = [f"IG {fmt(statistics.median(ig[name]))}"]
        for run, v in s["codegen"]["solvers"].items():
            xs = v["per"].get(name, [])
            ok = [x for x in xs if x is not None]
            row.append(f"{run.replace('codegen-', '')} "
                       f"{fmt(statistics.median(ok)) if len(ok) == len(xs) and ok else 'FAIL'}")
        print(f"{name:13} " + " | ".join(row))


def cell(cost: float | None, ref: float) -> str:
    if cost is None:
        return "–"
    g = gap(cost, ref)
    mark = " ★" if cost < ref else (" ✓" if cost == ref else "")
    return f"{fmt(cost)} ({g:+.2f}%){mark}" if cost != ref else f"{fmt(cost)}{mark}"


def first_reach(points: list, target: float) -> float | None:
    for t, _, c in points:
        if c <= target:
            return t
    return None


def markdown(s: dict, ref: dict) -> str:
    """The tables RESULTS.md quotes, generated so no number is retyped."""
    order_m = ["opus", "fable", "sonnet", "haiku"]
    out = []
    # ---- direct
    out.append("| instance | n | best known | Iterated Greedy, 10 s | best of 6 metaheuristics, 10 s | "
               + " | ".join(MODEL_NAMES[m].replace("Claude ", "") for m in order_m) + " |")
    out.append("|---|---:|---:|---:|---:|" + "---:|" * len(order_m))
    for name in sorted(s["direct"], key=lambda k: (n_of(s, k), k)):
        race = s.get("race", {}).get(name, {})
        ig = statistics.median(x["final"] for x in race["ig"]) if "ig" in race else None
        best6 = min(statistics.median(x["final"] for x in v) for v in race.values()) if race else None
        cells = []
        for m in order_m:
            xs = s["direct"][name].get(m)
            cells.append(cell(min(x["best"] for x in xs), ref[name]) if xs else "–")
        out.append(f"| `{name}` | {n_of(s, name)} | {fmt(ref[name])} | {cell(ig, ref[name])} | "
                   f"{cell(best6, ref[name])} | " + " | ".join(cells) + " |")
    out.append("")
    # ---- time: LLM wall-clock vs the IG reaching the same value
    out.append("| instance | LLM value | LLM wall-clock | Iterated Greedy reaches it in (median of 3) |")
    out.append("|---|---:|---:|---:|")
    for name in sorted(s["direct"], key=lambda k: (n_of(s, k), k)):
        allr = [x for m in s["direct"][name].values() for x in m]
        b = min(allr, key=lambda x: (x["best"], x["wall_min"]))
        race = s.get("race", {}).get(name, {})
        traces = s.get("ig_trace600", {}).get(name) or race.get("ig", [])
        ts = [first_reach(tr["points"], b["best"]) for tr in traces]
        horizon = max(tr["points"][-1][0] for tr in traces)
        hit = sorted(t for t in ts if t is not None)
        if len(hit) * 2 > len(ts):
            reach = duration(statistics.median([t if t is not None else 1e9 for t in ts]))
        else:
            reach = f"not in {round(horizon)} s ({len(hit)}/{len(ts)} runs)"
        out.append(f"| `{name}` | {fmt(b['best'])} | {b['wall_min']:.1f} min | {reach} |")
    out.append("")
    # ---- guided
    out.append("| instance | random destruction, 25 iterations: median [10–90%] | "
               + " | ".join(MODEL_NAMES[m].replace("Claude ", "") for m in order_m) + " |")
    out.append("|---|---:|" + "---:|" * len(order_m))
    rand = s["guided_random"]
    for name in s["guided"]:
        per = s["guided"][name]
        d = str(next(iter(per.values()))["random_best_d"])
        fin = rand[name]["by_d"][d]["final_sorted"]
        q = lambda f: fin[min(len(fin) - 1, int(f * (len(fin) - 1) + 0.5))]
        cells = []
        for m in order_m:
            g = per.get(m)
            if not g:
                cells.append("–")
                continue
            share = sum(1 for x in fin if x <= g["best"]) / len(fin)
            cells.append(f"{fmt(g['best'])} ({100 * share:.0f}%)")
        out.append(f"| `{name}` | {fmt(statistics.median(fin))} [{fmt(q(0.1))}–{fmt(q(0.9))}], d={d} | "
                   + " | ".join(cells) + " |")
    out.append("")
    # ---- codegen
    sol = s["codegen"]["solvers"]
    keys = sorted(sol, key=lambda k: (order_m.index(sol[k]["model"]), k))
    out.append("| instance | Iterated Greedy (Python), 10 s | "
               + " | ".join(f"{NAME_SHORT[sol[k]['model']]} {k[-1]}" for k in keys) + " |")
    out.append("|---|---:|" + "---:|" * len(keys))
    ig = s["codegen"]["ig_python_10s"]
    for name in sorted(ig, key=lambda k: (n_of(s, k), k)):
        row = [fmt(statistics.median(ig[name]))]
        for k in keys:
            xs = sol[k]["per"].get(name, [])
            ok = [x for x in xs if x is not None]
            row.append(fmt(statistics.median(ok)) if ok and len(ok) == len(xs) else "fail")
        out.append(f"| `{name}` | " + " | ".join(row) + " |")
    out.append("| lines of code | – | " + " | ".join(str(sol[k]["lines"]) for k in keys) + " |")
    return "\n".join(out) + "\n"


def duration(sec: float) -> str:
    """Seconds as a reader wants them: 3 µs, 350 µs, 20 ms, 1.4 s."""
    if sec < 1e-3:
        return f"{sec * 1e6:.0f} µs"
    if sec < 1:
        return f"{sec * 1e3:.0f} ms"
    return f"{sec:.1f} s"


NAME_SHORT = {"fable": "Fable", "opus": "Opus", "sonnet": "Sonnet", "haiku": "Haiku"}


def n_of(s: dict, name: str) -> int:
    for r in s["runs"]:
        if r.get("instance_name") == name:
            return r["n"]
    return 0


if __name__ == "__main__":
    main()
