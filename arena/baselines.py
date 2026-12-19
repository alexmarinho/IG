#!/usr/bin/env python3
"""Random-destruction baselines for the arena's guided runs.

A guided run lets an LLM choose which jobs the Iterated Greedy destroys, for a
fixed number of iterations, starting from the engine's own greedy construction.
The fair baseline is the same engine, the same starting schedule and the same
number of iterations with the classic random destruction, repeated many times:
the LLM's run is then placed inside that distribution.

For each guided instance this writes, per destruction size d, the best cost
after every iteration for every replicate, summarised as quantiles::

    python3 arena/baselines.py --out arena/results/guided-random.json
    python3 arena/baselines.py --out arena/results/guided-random-100.json \
        --iters 100 --instances NCOS_41 STC_NCOS_41a
"""
from __future__ import annotations

import argparse
import json
import random
import statistics
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "python"))
sys.path.insert(0, str(HERE))

from ig_scheduler import Instance, State, _construct, _permute  # noqa: E402
from oracle import guided_initial, prunes  # noqa: E402

GUIDED = {
    "STC_NCOS_15": "masclib/STC_NCOS_15.csv",
    "GPU_RUSH_60": "masclib-gpu/GPU_RUSH_60.csv",
    "NCOS_31": "masclib/NCOS_31.csv",
    "STC_NCOS_31": "masclib/STC_NCOS_31.csv",
    "NCOS_41": "masclib/NCOS_41.csv",
    "STC_NCOS_41a": "masclib/STC_NCOS_41a.csv",
}


def curves(inst: Instance, seed: int, d: int, iters: int, reps: int) -> list[list[int]]:
    """Best-so-far cost after each iteration, one list per replicate (deci)."""
    p = prunes(inst)
    start, _ = guided_initial(inst, seed)
    out = []
    for r in range(reps):
        rng = random.Random(seed * 100003 + r)
        cur = State(inst)
        cur.clone_from(start)
        best = cur.total()
        trace = [best]
        for _ in range(iters):
            cur.remove_random(d, rng)
            _construct(cur, rng, p)
            _permute(cur, rng, p)
            best = min(best, cur.total())
            trace.append(best)
        out.append(trace)
    return out


def quantile(xs: list[float], q: float) -> float:
    xs = sorted(xs)
    k = (len(xs) - 1) * q
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--iters", type=int, default=25)
    ap.add_argument("--reps", type=int, default=400)
    ap.add_argument("--d", type=int, nargs="+", default=[2, 3, 4, 6, 8])
    ap.add_argument("--instances", nargs="+", choices=sorted(GUIDED), default=list(GUIDED))
    a = ap.parse_args()
    res = {}
    for name in a.instances:
        path = GUIDED[name]
        inst = Instance.parse(ROOT / path)
        res[name] = {"seed": a.seed, "iters": a.iters, "reps": a.reps, "by_d": {}}
        for d in a.d:
            cs = curves(inst, a.seed, d, a.iters, a.reps)
            per_iter = list(zip(*cs))
            final = sorted(c[-1] / 10 for c in cs)
            res[name]["by_d"][str(d)] = {
                "q10": [quantile([x / 10 for x in it], 0.1) for it in per_iter],
                "median": [statistics.median(x / 10 for x in it) for it in per_iter],
                "q90": [quantile([x / 10 for x in it], 0.9) for it in per_iter],
                "final_sorted": final,
            }
            print(name, "d", d, "median final", statistics.median(final), "min", final[0])
    Path(a.out).write_text(json.dumps(res) + "\n")


if __name__ == "__main__":
    main()
