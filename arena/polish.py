#!/usr/bin/env python3
"""LLM seeds, metaheuristic polishes: restart the Iterated Greedy from the
best schedule an LLM found in a direct run.

    python3 arena/polish.py arena/runs/direct-NCOS_41a-opus-s2 --seconds 120 --seeds 1 2 3

Same loop as ``ig_scheduler.solve`` (random destruction of d jobs, greedy
best-insertion repair, swap pass, accept the new schedule), started from the
LLM's schedule instead of the greedy construction. Prints one JSON line per seed.
"""
from __future__ import annotations

import argparse
import json
import random
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "python"))
sys.path.insert(0, str(HERE))

from ig_scheduler import Instance, State, _construct, _permute  # noqa: E402
from oracle import prunes, state_from  # noqa: E402


def best_schedule(run: Path) -> tuple[str, list[int], int]:
    cfg = json.loads((run / "config.json").read_text())
    best = None
    for line in (run / "log.jsonl").read_text().splitlines():
        r = json.loads(line)
        for cand, cost in zip(r["candidates"], r["costs"]):
            if cost is not None and (best is None or cost < best[1]):
                best = (cand, cost)
    return cfg["instance"], best[0], best[1]


def polish(inst: Instance, order: list[int], seconds: float, seed: int, d: int) -> dict:
    rng = random.Random(seed)
    p = prunes(inst)
    cur = state_from(inst, order)
    start = cur.total()
    best = State(inst)
    best.clone_from(cur)
    t0 = time.perf_counter()
    iters, found_at = 0, 0.0
    while time.perf_counter() - t0 < seconds:
        iters += 1
        cur.remove_random(d, rng)
        _construct(cur, rng, p)
        _permute(cur, rng, p)
        if cur.total() < best.total():
            best.clone_from(cur)
            found_at = time.perf_counter() - t0
    return {"seed": seed, "start": start / 10, "best": best.total() / 10, "iters": iters,
            "found_at_s": round(found_at, 2), "order": best.order}


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("run")
    ap.add_argument("--seconds", type=float, default=60.0)
    ap.add_argument("--seeds", type=int, nargs="+", default=[1, 2, 3])
    ap.add_argument("--d", type=int, default=2)
    a = ap.parse_args()
    path, order, _ = best_schedule(Path(a.run))
    inst = Instance.parse(ROOT / path)
    for s in a.seeds:
        r = polish(inst, order, a.seconds, s, a.d)
        r["run"] = Path(a.run).name
        print(json.dumps(r))


if __name__ == "__main__":
    main()
