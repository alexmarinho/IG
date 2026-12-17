#!/usr/bin/env python3
"""Arena, third mode: the LLM writes the solver.

The model gets the problem statement, the data format and one tiny example
instance, and must answer with one Python file, written once, never run: no
test runs, no peeking at the repository, no second attempt. That file is then
frozen and raced against the repository's own Python Iterated Greedy on the
benchmark instances, with the same wall-clock budget per instance, one core
each.

Orchestrator commands::

    codegen.py init RUN --model fable
    codegen.py eval RUN --seconds 10 --seeds 1 2 3 [--instances a.csv b.csv]
    codegen.py baseline --seconds 10 --seeds 1 2 3 --out arena/results/codegen-ig.json

Model command (printed in the agent prompt)::

    codegen.py RUN brief
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "python"))
sys.path.insert(0, str(HERE))

from ig_scheduler import Instance  # noqa: E402
from oracle import MODEL_TEXT, NO_DEADLINE, evaluate  # noqa: E402

LADDER = [
    "masclib/NCOS_01.csv",
    "masclib/NCOS_11.csv",
    "masclib/NCOS_15.csv",
    "masclib/STC_NCOS_15.csv",
    "masclib-gpu/GPU_RUSH_60.csv",
    "masclib/NCOS_31.csv",
    "masclib/STC_NCOS_31.csv",
]


def instance_dict(inst: Instance) -> dict:
    """The instance as the plain dict a generated solver receives (data units)."""
    return {
        "name": inst.name,
        "n": inst.n,
        "n_families": inst.n_states,
        "initial_family": inst.init_state,
        "jobs": [{
            "id": j.id, "family": j.fam, "p": j.p, "release": j.rel, "due": j.due,
            "weight": j.w / 10, "mode_cost": j.mode / 10, "reject_cost": j.rej / 10,
            "deadline": j.end_max if j.end_max < NO_DEADLINE else None,
        } for j in inst.jobs],
        "setup_time": inst.setup_t,
        "setup_cost": [[c / 10 for c in row] for row in inst.setup_c],
    }


def brief(run: Path) -> str:
    example = json.dumps(instance_dict(Instance.parse(ROOT / "masclib/NCOS_01.csv")))
    return f"""\
# Arena task — write the solver

Write a complete heuristic solver, in Python, for the scheduling problem below.
Your file will be frozen and run, unchanged, on benchmark instances from 8 to a
few hundred jobs, with a wall-clock limit per instance on a single core, and
scored by the total cost of the schedules it returns (lower is better).

{MODEL_TEXT}
## The interface

One file, Python 3.11+, **standard library only**, defining

    def solve(inst: dict, time_limit: float, seed: int) -> list[int]:

It must return the accepted job ids in processing order (every other job is
rejected) within `time_limit` seconds of wall-clock, measured from the call; use
`seed` for any randomness. A schedule that breaks a deadline, repeats an id or
arrives late is scored as a failure. `inst` looks like this (money in data units,
`deadline` is null when a job has none, `setup_time[a][b]` / `setup_cost[a][b]`
go from family a to family b):

    {example}

## Rules (strict)

- Single shot. You may not run, test or execute anything, and you may not read
  or list any file. Reason as long as you like, then write the file.
- Use the Write tool exactly once, to save the whole solver to
  `{run.resolve()}/solver.py`. Make no other tool call after this brief.
- Then reply with one line: `WRITTEN`.
"""


RUNNER = r"""
import json, sys, time, importlib.util
spec = importlib.util.spec_from_file_location("solver", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
inst = json.load(open(sys.argv[2]))
t0 = time.perf_counter()
order = mod.solve(inst, float(sys.argv[3]), int(sys.argv[4]))
el = time.perf_counter() - t0
print(json.dumps({"order": [int(x) for x in order], "elapsed": el}))
"""

IG_RUNNER = r"""
import json, sys, time
sys.path.insert(0, sys.argv[5])
from ig_scheduler import Instance, solve
inst = Instance.parse(sys.argv[2])
t0 = time.perf_counter()
d = 50 if inst.n >= 500 else 2
r = solve(inst, seconds=float(sys.argv[3]), seed=int(sys.argv[4]), d=d, permute=inst.n < 500)
el = time.perf_counter() - t0
print(json.dumps({"order": r.order, "elapsed": el}))
"""


def run_one(solver: Path | None, inst_path: str, seconds: float, seed: int) -> dict:
    """Run one (solver, instance, seed) in a fresh isolated interpreter."""
    inst = Instance.parse(ROOT / inst_path)
    rec = {"instance": inst.name, "path": inst_path, "seed": seed, "seconds": seconds}
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        if solver is None:
            script = tmp / "run_ig.py"
            script.write_text(IG_RUNNER)
            args = [sys.executable, "-I", str(script), "-", str(ROOT / inst_path),
                    str(seconds), str(seed), str(ROOT / "python")]
        else:
            data = tmp / "inst.json"
            data.write_text(json.dumps(instance_dict(inst)))
            script = tmp / "run.py"
            script.write_text(RUNNER)
            args = [sys.executable, "-I", str(script), str(solver), str(data),
                    str(seconds), str(seed)]
        t0 = time.perf_counter()
        try:
            p = subprocess.run(args, capture_output=True, text=True, cwd=tmp,
                               timeout=seconds * 1.5 + 5)
        except subprocess.TimeoutExpired:
            rec.update(status="timeout", wall=time.perf_counter() - t0)
            return rec
        wall = time.perf_counter() - t0
    rec["wall"] = wall
    if p.returncode != 0:
        rec.update(status="crash", error=p.stderr.strip().splitlines()[-1:] or ["?"])
        return rec
    try:
        out = json.loads(p.stdout.strip().splitlines()[-1])
    except (json.JSONDecodeError, IndexError):
        rec.update(status="bad-output", error=[p.stdout[-200:]])
        return rec
    e = evaluate(inst, out["order"])
    rec["elapsed"] = out["elapsed"]
    if not e["valid"]:
        rec.update(status="invalid", error=[e["error"]])
    elif not e["feasible"]:
        rec.update(status="infeasible")
    else:
        rec.update(status="ok", cost=e["total"] / 10, accepted=e["n_acc"])
    # over the limit by more than 10% (+0.25 s for interpreter start-up)
    rec["late"] = out["elapsed"] > seconds * 1.1 + 0.25
    return rec


def evaluate_many(solver: Path | None, instances: list[str], seconds: float,
                  seeds: list[int], workers: int) -> list[dict]:
    jobs = [(i, s) for i in instances for s in seeds]
    with ThreadPoolExecutor(max_workers=workers) as ex:
        return list(ex.map(lambda a: run_one(solver, a[0], seconds, a[1]), jobs))


def main() -> None:
    argv = sys.argv[1:]
    cmds = {"init", "brief", "eval", "baseline"}
    if len(argv) >= 2 and argv[0] not in cmds and argv[1] in cmds:
        argv[0], argv[1] = argv[1], argv[0]
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    pi = sub.add_parser("init")
    pi.add_argument("run")
    pi.add_argument("--model", required=True)
    pb = sub.add_parser("brief")
    pb.add_argument("run")
    for name in ("eval", "baseline"):
        pe = sub.add_parser(name)
        if name == "eval":
            pe.add_argument("run")
        else:
            pe.add_argument("--out", required=True)
        pe.add_argument("--seconds", type=float, default=10.0)
        pe.add_argument("--seeds", type=int, nargs="+", default=[1, 2, 3])
        pe.add_argument("--instances", nargs="+", default=LADDER)
        pe.add_argument("--workers", type=int, default=max(1, (os.cpu_count() or 2) - 1))
    a = ap.parse_args(argv)

    if a.cmd == "init":
        run = Path(a.run)
        run.mkdir(parents=True, exist_ok=False)
        (run / "config.json").write_text(json.dumps(
            {"mode": "codegen", "model": a.model, "created": time.time()}, indent=1) + "\n")
        print(f"initialised {run}")
    elif a.cmd == "brief":
        run = Path(a.run)
        with (run / "calls.jsonl").open("a") as fh:
            fh.write(json.dumps({"t": time.time(), "cmd": "brief", "ok": True}) + "\n")
        print(brief(run))
    elif a.cmd == "eval":
        run = Path(a.run)
        res = evaluate_many((run / "solver.py").resolve(), a.instances, a.seconds, a.seeds, a.workers)
        (run / "eval.json").write_text(json.dumps(res, indent=1) + "\n")
        for r in res:
            print(r["instance"], r["seed"], r["status"], r.get("cost"), f"{r.get('elapsed', 0):.2f}s")
    else:
        res = evaluate_many(None, a.instances, a.seconds, a.seeds, a.workers)
        Path(a.out).parent.mkdir(parents=True, exist_ok=True)
        Path(a.out).write_text(json.dumps(res, indent=1) + "\n")
        for r in res:
            print(r["instance"], r["seed"], r["status"], r.get("cost"), f"{r.get('elapsed', 0):.2f}s")


if __name__ == "__main__":
    main()
