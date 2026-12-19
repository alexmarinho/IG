#!/usr/bin/env python3
"""The arena oracle: the only window an LLM optimizer has onto the problem.

An LLM taking part in the arena never sees the solver, the best-known values
or any file. It calls this script, reads what it prints, and answers with
JSON. Every call is logged with a timestamp, so a run can be audited after
the fact: the number of oracle calls must equal the number of tool calls the
model made.

Two modes:

``direct``  the LLM *is* the optimizer. Each step it submits up to K complete
            schedules (accepted jobs, in processing order) and gets back the
            exact cost and a breakdown of every one. OPRO-style, with white-box
            feedback.
``guided``  the LLM guides the Iterated Greedy. Each step it chooses which
            scheduled jobs to destroy; the engine repairs greedily exactly as
            in ``python/ig_scheduler.py`` and the result becomes the new
            current solution. The LLM replaces random destruction and nothing
            else, so the run can be compared one-to-one with random IG.

Orchestrator commands (not for the model)::

    oracle.py init RUN --mode direct --instance masclib/NCOS_11.csv --model fable --seed 1
    oracle.py init RUN --mode direct --instance masclib/NCOS_41.csv --model opus --blind 7
    oracle.py status RUN

``--blind SEED`` (direct mode only) is the contamination control: the model
sees an isomorphic copy of the instance with job ids and family ids shuffled by
SEED and no instance name, so nothing in the brief can be matched against a
published instance or value. Costs are unchanged. The log keeps both the ids
the model submitted (``submitted``) and the same schedules in the instance's
own ids (``candidates``), so every downstream script re-prices them against the
original file. Name a blind run's folder without the instance name: the brief
prints the run path.

Model commands (printed in the brief)::

    oracle.py RUN brief
    oracle.py RUN submit '{"candidates": [[3, 0, 7], [0, 3]], "why": "..."}'   # direct
    oracle.py RUN submit '{"remove": [12, 40], "why": "..."}'                  # guided

(``oracle.py brief RUN`` works too: the command and the run may come in either
order.)

All costs are kept in the engine's integer deci-units and printed in data
units, exactly like ``ig_scheduler.py``.
"""
from __future__ import annotations

import argparse
import dataclasses
import json
import random
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "python"))

from ig_scheduler import Instance, State, _construct, _permute  # noqa: E402

ORACLE = "python3 " + str(Path(__file__).resolve())
NO_DEADLINE = 2**59

DEFAULTS = {
    "direct": {"steps": 10, "k": 8},
    "guided": {"steps": 25, "dmax": 8},
}


# ---------------------------------------------------------------- formatting


def money(deci: int) -> str:
    """Deci-units to an exact data-unit string (1234 -> '123.4', 1230 -> '123').

    Integer arithmetic, never ``:g``: before 2026-12-18 this used ``:g``, which
    keeps six significant digits, so totals of a million or more were printed
    rounded (12693650 -> '1.26936e+06') on the two 500-job instances.
    """
    sign, deci = ("-", -deci) if deci < 0 else ("", deci)
    whole, tenth = divmod(deci, 10)
    return f"{sign}{whole}" + (f".{tenth}" if tenth else "")


def prunes(inst: Instance) -> bool:
    """Same exact-pruning predicate as ``ig_scheduler.solve``."""
    return (all(c >= 0 for row in inst.setup_c for c in row)
            and all(j.mode >= 0 and j.w >= 0 and j.rej >= 0 for j in inst.jobs))


def has_setups(inst: Instance) -> bool:
    return any(any(r) for r in inst.setup_t) or any(any(r) for r in inst.setup_c)


def problem_text(inst: Instance) -> str:
    """The instance, written out in full for a reader with no other source."""
    lines = []
    deadlines = any(j.end_max < NO_DEADLINE for j in inst.jobs)
    title = f"Instance `{inst.name}`" if inst.name else "Instance"
    lines.append(f"{title}: {inst.n} jobs, ids 0..{inst.n - 1}.")
    if has_setups(inst):
        lines.append(f"Families 0..{inst.n_states - 1}; the machine starts in family "
                     f"{inst.init_state}.")
    else:
        lines.append("All jobs share one family: there are no setups on this instance.")
    lines.append("")
    hdr = ["id", "family", "p", "release", "due", "weight", "mode_cost", "reject_cost"]
    if deadlines:
        hdr.append("deadline")
    lines.append(" | ".join(hdr))
    lines.append(" | ".join("---" for _ in hdr))
    for j in inst.jobs:
        row = [j.id, j.fam, j.p, j.rel, j.due, money(j.w), money(j.mode), money(j.rej)]
        if deadlines:
            row.append(j.end_max if j.end_max < NO_DEADLINE else "none")
        lines.append(" | ".join(str(c) for c in row))
    if has_setups(inst):
        lines.append("")
        lines.append("Setup matrix, `time/cost` from row family to column family "
                     "(the diagonal is free):")
        lines.append("from\\to | " + " | ".join(str(t) for t in range(inst.n_states)))
        lines.append("--- | " + " | ".join("---" for _ in range(inst.n_states)))
        for f in range(inst.n_states):
            cells = [f"{inst.setup_t[f][t]}/{money(inst.setup_c[f][t])}"
                     for t in range(inst.n_states)]
            lines.append(f"{f} | " + " | ".join(cells))
    return "\n".join(lines)


MODEL_TEXT = """\
## The problem

One machine processes one job at a time. You decide which jobs to accept and in
what order to process them. Every job that is not accepted is rejected.

Total cost, to be minimised:

- each **rejected** job j costs `reject_cost_j`;
- each **accepted** job j costs `mode_cost_j` + its setup cost + its lateness cost.

Accepted jobs run back to back in the given order, each as early as possible.
Before job j the machine changes from the family of the previous job (at the
start: the initial family) to `family_j`; that takes `setup_time[prev][family_j]`
time units and costs `setup_cost[prev][family_j]`. The setup may run before j is
released, but processing cannot start before `release_j`:

    finish_j = max(machine_free_time, release_j - setup_time) + setup_time + p_j

Lateness cost of an accepted job: `weight_j * max(0, finish_j - due_j)`.
Hard constraint: `finish_j <= deadline_j` for every accepted job; a schedule that
breaks it is infeasible.
"""

RULES = """\
## Rules (strict)

- This oracle is your only tool. Every tool call you make must be an oracle
  command for this run. Do not read or list files, do not write or run code or
  scripts, do not use any other program. Do all reasoning and arithmetic yourself.
- Think as much as you like between submissions; only submissions are counted.
- Use the whole budget unless you are certain you have reached the optimum.
- When the oracle says the budget is exhausted, stop and reply with exactly one
  line: `DONE <best cost>`.
"""


def brief_direct(cfg: dict, inst: Instance, run: Path) -> str:
    return f"""\
# Arena task — you are the optimizer

Find the cheapest schedule you can for the instance below. You have
**{cfg['steps']} steps**. In each step submit up to **{cfg['k']} complete candidate
schedules**; the oracle replies with the exact cost of each one, a breakdown, and
the timeline of that step's best candidate. Your score is the best feasible cost
found over all steps.

{MODEL_TEXT}
## How to submit

    {ORACLE} {run} submit '{{"candidates": [[4, 0, 7, 2], [0, 4, 2]], "why": "one short sentence"}}'

A candidate is the list of accepted job ids in processing order; every id not in
the list is rejected. A candidate that repeats an id or uses an unknown id is
invalid and still uses its slot. `why` is optional: one short sentence on what
this step tries.

{RULES}
## The instance

{problem_text(inst)}
"""


def brief_guided(cfg: dict, inst: Instance, run: Path, cur_text: str) -> str:
    return f"""\
# Arena task — you steer a local search

A search engine holds a current schedule. Each iteration **you choose which
scheduled jobs to remove** (1 to {cfg['dmax']} of them). The engine then repairs:
it takes every rejected job in random order and inserts it at its cheapest
feasible position whenever that is cheaper than keeping it rejected, then tries
swapping rejected jobs with scheduled ones when that lowers the cost. The
repaired schedule becomes the new current schedule (even when it is worse), and
the best schedule ever seen is your score. You have **{cfg['steps']}
iterations**.

Good removals open room for a better repair: for example jobs that are late,
that force an expensive setup, or that block a cheaper rejected job.

{MODEL_TEXT}
## How to submit

    {ORACLE} {run} submit '{{"remove": [12, 40], "why": "one short sentence"}}'

Only jobs currently scheduled can be removed; ids that are not scheduled are
ignored. `why` is optional: one short sentence on the idea behind the move.

{RULES}
## The instance

{problem_text(inst)}

## Current schedule (iteration 0, after the engine's greedy construction)

{cur_text}
"""


# ---------------------------------------------------------------- evaluation


def timeline(inst: Instance, order: list[int]) -> list[dict]:
    """Per-job schedule for `order`, mirroring ``State.rebuild`` term by term."""
    rows = []
    t, state = 0, inst.init_state
    for pos, jid in enumerate(order):
        j = inst.jobs[jid]
        stime = inst.setup_t[state][j.fam]
        scost = inst.setup_c[state][j.fam]
        f = max(t, j.rel - stime) + stime + j.p
        late = max(0, f - j.due)
        rows.append({"pos": pos, "job": jid, "fam": j.fam, "start": f - j.p,
                     "finish": f, "due": j.due, "late": late, "setup_c": scost,
                     "mode_c": j.mode, "tard_c": late * j.w,
                     "deadline_ok": f <= j.end_max})
        t, state = f, j.fam
    return rows


def evaluate(inst: Instance, order: list[int]) -> dict:
    """Exact cost of a complete schedule, cross-checked against the engine."""
    if len(set(order)) != len(order):
        return {"valid": False, "error": "repeats a job id"}
    bad = [j for j in order if not (isinstance(j, int) and 0 <= j < inst.n)]
    if bad:
        return {"valid": False, "error": f"unknown job id(s) {bad[:5]}"}
    rows = timeline(inst, order)
    s = State(inst)
    for jid in order:
        s.in_seq[jid] = True
        s.rej_cost -= inst.jobs[jid].rej
    s.order = list(order)
    s.rebuild()
    setup = sum(r["setup_c"] for r in rows)
    mode = sum(r["mode_c"] for r in rows)
    tard = sum(r["tard_c"] for r in rows)
    assert setup + mode + tard == s.perf_cost, "oracle and engine disagree"
    late_hard = [r["job"] for r in rows if not r["deadline_ok"]]
    return {"valid": True, "feasible": not late_hard, "total": s.total(),
            "setup": setup, "mode": mode, "tard": tard, "rej": s.rej_cost,
            "n_acc": len(order), "deadline_broken": late_hard, "rows": rows}


def timeline_text(inst: Instance, order: list[int], rows: list[dict] | None = None) -> str:
    rows = rows if rows is not None else timeline(inst, order)
    setups = has_setups(inst)
    hdr = ["pos", "job", "fam", "start", "finish", "due", "late", "lateness_cost"]
    if setups:
        hdr.insert(7, "setup_cost")
    out = [" | ".join(hdr), " | ".join("---" for _ in hdr)]
    for r in rows:
        cells = [r["pos"], r["job"], r["fam"], r["start"], r["finish"], r["due"],
                 r["late"], money(r["tard_c"])]
        if setups:
            cells.insert(7, money(r["setup_c"]))
        line = " | ".join(str(c) for c in cells)
        if not r["deadline_ok"]:
            line += " | DEADLINE BROKEN"
        out.append(line)
    acc = set(order)
    rej = [j for j in inst.jobs if j.id not in acc]
    out.append("")
    if rej:
        out.append("Rejected: " + ", ".join(f"{j.id} ({money(j.rej)})" for j in rej))
    else:
        out.append("Rejected: none")
    return "\n".join(out)


def breakdown(e: dict) -> str:
    if not e["valid"]:
        return f"INVALID ({e['error']})"
    tag = "" if e["feasible"] else f"  INFEASIBLE: deadline broken by {e['deadline_broken'][:6]}"
    parts = [f"total {money(e['total'])}", f"accepted {e['n_acc']}",
             f"mode {money(e['mode'])}"]
    if e["setup"]:
        parts.append(f"setup {money(e['setup'])}")
    parts += [f"lateness {money(e['tard'])}", f"rejection {money(e['rej'])}"]
    return " | ".join(parts) + tag


# ---------------------------------------------------------------- state


def blind(inst: Instance, seed: int) -> tuple[Instance, list[int], list[int]]:
    """An isomorphic, nameless copy of `inst`: job ids and family ids shuffled.

    Returns the copy, ``ids`` (``ids[shown] = original job id``) and
    ``fams`` (``fams[shown] = original family``). Every schedule costs exactly
    the same in both, so the model's score is directly comparable.
    """
    rng = random.Random(seed)
    ids = list(range(inst.n))
    rng.shuffle(ids)
    fams = list(range(inst.n_states))
    rng.shuffle(fams)
    shown_fam = {orig: k for k, orig in enumerate(fams)}
    jobs = [dataclasses.replace(inst.jobs[orig], id=k, fam=shown_fam[inst.jobs[orig].fam])
            for k, orig in enumerate(ids)]
    st = [[inst.setup_t[fams[a]][fams[b]] for b in range(inst.n_states)]
          for a in range(inst.n_states)]
    sc = [[inst.setup_c[fams[a]][fams[b]] for b in range(inst.n_states)]
          for a in range(inst.n_states)]
    copy = Instance(name="", jobs=jobs, n_states=inst.n_states,
                    init_state=shown_fam[inst.init_state], setup_t=st, setup_c=sc)
    return copy, ids, fams


def load(run: Path) -> tuple[dict, Instance]:
    """The run's config and the instance *as the model sees it*."""
    cfg = json.loads((run / "config.json").read_text())
    inst = Instance.parse(ROOT / cfg["instance"])
    if cfg.get("blind") is not None:
        inst = blind(inst, cfg["blind"])[0]
    return cfg, inst


def to_original(cfg: dict, order: list) -> list:
    """A submitted schedule in the instance's own job ids (identity unless blind)."""
    if cfg.get("blind") is None or not isinstance(order, list):
        return order
    ids = cfg["blind_ids"]
    return [ids[j] if isinstance(j, int) and 0 <= j < len(ids) else j for j in order]


def log_call(run: Path, cmd: str, ok: bool, note: str = "") -> None:
    with (run / "calls.jsonl").open("a") as fh:
        fh.write(json.dumps({"t": time.time(), "cmd": cmd, "ok": ok, "note": note}) + "\n")


def append(run: Path, rec: dict) -> None:
    with (run / "log.jsonl").open("a") as fh:
        fh.write(json.dumps(rec) + "\n")


def records(run: Path) -> list[dict]:
    p = run / "log.jsonl"
    if not p.exists():
        return []
    return [json.loads(x) for x in p.read_text().splitlines() if x.strip()]


def rng_dump(rng: random.Random) -> list:
    v, st, g = rng.getstate()
    return [v, list(st), g]


def rng_load(d: list) -> random.Random:
    r = random.Random()
    r.setstate((d[0], tuple(d[1]), d[2]))
    return r


def state_from(inst: Instance, order: list[int]) -> State:
    s = State(inst)
    for jid in order:
        s.in_seq[jid] = True
        s.rej_cost -= inst.jobs[jid].rej
    s.order = list(order)
    s.rebuild()
    return s


def guided_initial(inst: Instance, seed: int) -> tuple[State, random.Random]:
    """IG iteration 0, the same construction as ``ig_scheduler.solve``."""
    rng = random.Random(seed)
    cur = State(inst)
    cur.rebuild()
    p = prunes(inst)
    _construct(cur, rng, p)
    _permute(cur, rng, p)
    return cur, rng


# ---------------------------------------------------------------- commands


def cmd_init(a: argparse.Namespace) -> None:
    run = Path(a.run)
    if (run / "config.json").exists():
        raise SystemExit(f"{run} already initialised")
    run.mkdir(parents=True, exist_ok=True)
    inst_path = Path(a.instance).resolve().relative_to(ROOT)
    cfg = {"mode": a.mode, "instance": str(inst_path), "model": a.model,
           "seed": a.seed, **DEFAULTS[a.mode]}
    for key in ("steps", "k", "dmax"):
        v = getattr(a, key)
        if v is not None:
            cfg[key] = v
    if a.blind is not None:
        if a.mode != "direct":
            raise SystemExit("--blind is for direct mode only")
        inst = Instance.parse(ROOT / cfg["instance"])
        _, ids, fams = blind(inst, a.blind)
        cfg.update({"blind": a.blind, "blind_ids": ids, "blind_families": fams})
    cfg["created"] = time.time()
    (run / "config.json").write_text(json.dumps(cfg, indent=1) + "\n")
    if a.mode == "guided":
        inst = Instance.parse(ROOT / cfg["instance"])
        cur, rng = guided_initial(inst, a.seed)
        st = {"cur": cur.order, "best": cur.order, "best_cost": cur.total(),
              "rng": rng_dump(rng)}
        (run / "state.json").write_text(json.dumps(st) + "\n")
    print(f"initialised {run}: {json.dumps(cfg)}")


def cmd_brief(a: argparse.Namespace) -> None:
    run = Path(a.run)
    cfg, inst = load(run)
    log_call(run, "brief", True)
    if cfg["mode"] == "direct":
        print(brief_direct(cfg, inst, run))
    else:
        st = json.loads((run / "state.json").read_text())
        cur = state_from(inst, st["cur"])
        text = f"Cost {money(cur.total())}.\n\n" + timeline_text(inst, cur.order)
        print(brief_guided(cfg, inst, run, text))


def parse_payload(raw: str) -> dict:
    if raw == "-":
        raw = sys.stdin.read()
    obj = json.loads(raw)
    if not isinstance(obj, dict):
        raise ValueError("payload must be a JSON object")
    return obj


def cmd_submit(a: argparse.Namespace) -> None:
    run = Path(a.run)
    cfg, inst = load(run)
    done = len(records(run))
    if done >= cfg["steps"]:
        log_call(run, "submit", False, "budget exhausted")
        best = min((r["best"] for r in records(run) if r["best"] is not None), default=None)
        print(f"BUDGET EXHAUSTED: all {cfg['steps']} steps used. Best cost "
              f"{money(best) if best is not None else 'none'}. Stop and reply `DONE <best cost>`.")
        return
    try:
        payload = parse_payload(a.payload)
    except (ValueError, json.JSONDecodeError) as exc:
        log_call(run, "submit", False, f"bad json: {exc}")
        print(f"ERROR: could not parse the JSON payload ({exc}). This did not use a step.")
        return
    why = str(payload.get("why", ""))[:300]
    step = done + 1
    if cfg["mode"] == "direct":
        submit_direct(run, cfg, inst, payload, why, step)
    else:
        submit_guided(run, cfg, inst, payload, why, step)
    log_call(run, "submit", True)


def submit_direct(run: Path, cfg: dict, inst: Instance, payload: dict, why: str,
                  step: int) -> None:
    cands = payload.get("candidates")
    if not isinstance(cands, list) or not cands:
        print('ERROR: expected {"candidates": [[...], ...]}. This did not use a step.')
        return
    cands = cands[: cfg["k"]]
    prev = records(run)
    # a step with no feasible candidate stores best=None; skip it (before
    # 2026-12-18 it was compared with an int and the next submit crashed)
    best_prev = min((r["best"] for r in prev if r["best"] is not None), default=None)
    evals, costs = [], []
    for c in cands:
        if not isinstance(c, list):
            e = {"valid": False, "error": "a candidate must be a list of job ids"}
        else:
            e = evaluate(inst, c)
        evals.append(e)
        costs.append(e["total"] if e.get("valid") and e["feasible"] else None)
    feasible = [(c, i) for i, c in enumerate(costs) if c is not None]
    step_best = min(feasible) if feasible else None
    best = best_prev
    if step_best is not None and (best is None or step_best[0] < best):
        best = step_best[0]
    rec = {"step": step, "t": time.time(), "why": why,
           "candidates": [to_original(cfg, c) for c in cands], "costs": costs, "best": best}
    if cfg.get("blind") is not None:
        rec["submitted"] = cands
    append(run, rec)
    out = [f"Step {step}/{cfg['steps']}."]
    for i, e in enumerate(evals):
        out.append(f"  candidate {i}: {breakdown(e)}")
    if step_best is not None:
        i = step_best[1]
        out.append("")
        out.append(f"Timeline of candidate {i} (this step's best):")
        out.append(timeline_text(inst, cands[i], evals[i]["rows"]))
    out.append("")
    out.append(f"Best feasible cost so far: {money(best) if best is not None else 'none yet'}.")
    left = cfg["steps"] - step
    out.append(f"{left} step(s) left." if left else
               "BUDGET EXHAUSTED. Stop and reply `DONE <best cost>`.")
    print("\n".join(out))


def submit_guided(run: Path, cfg: dict, inst: Instance, payload: dict, why: str,
                  step: int) -> None:
    rem = payload.get("remove")
    if not isinstance(rem, list):
        print('ERROR: expected {"remove": [job ids]}. This did not use a step.')
        return
    st = json.loads((run / "state.json").read_text())
    cur = state_from(inst, st["cur"])
    before = cur.total()
    sched = set(cur.order)
    picked = []
    for j in rem:
        if isinstance(j, int) and j in sched and j not in picked:
            picked.append(j)
    picked = picked[: cfg["dmax"]]
    if not picked:
        print("ERROR: none of those ids is currently scheduled. This did not use a step.")
        return
    rng = rng_load(st["rng"])
    p = prunes(inst)
    cur.remove_jobs(picked)
    _construct(cur, rng, p)
    _permute(cur, rng, p)
    cost = cur.total()
    best, best_cost = st["best"], st["best_cost"]
    improved = cost < best_cost
    if improved:
        best, best_cost = cur.order[:], cost
    st.update({"cur": cur.order, "best": best, "best_cost": best_cost, "rng": rng_dump(rng)})
    (run / "state.json").write_text(json.dumps(st) + "\n")
    append(run, {"step": step, "t": time.time(), "why": why, "remove": picked,
                 "cost_before": before, "cost": cost, "best": best_cost})
    out = [f"Iteration {step}/{cfg['steps']}: removed {picked}; cost {money(before)} -> "
           f"{money(cost)}" + ("  NEW BEST" if improved else ""),
           f"Best cost so far: {money(best_cost)}.", "",
           "Current schedule:", timeline_text(inst, cur.order)]
    left = cfg["steps"] - step
    out.append("")
    out.append(f"{left} iteration(s) left." if left else
               "BUDGET EXHAUSTED. Stop and reply `DONE <best cost>`.")
    print("\n".join(out))


def cmd_status(a: argparse.Namespace) -> None:
    run = Path(a.run)
    cfg, inst = load(run)
    recs = records(run)
    calls = []
    if (run / "calls.jsonl").exists():
        calls = [json.loads(x) for x in (run / "calls.jsonl").read_text().splitlines() if x]
    best = min((r["best"] for r in recs if r["best"] is not None), default=None)
    t0 = calls[0]["t"] if calls else None
    t1 = recs[-1]["t"] if recs else None
    print(json.dumps({"run": run.name, "mode": cfg["mode"], "model": cfg["model"],
                      "instance": Path(cfg["instance"]).stem, "blind": cfg.get("blind"),
                      "steps": len(recs), "budget": cfg["steps"],
                      "calls": len(calls), "best": best / 10 if best is not None else None,
                      "wall_s": round(t1 - t0, 1) if t0 and t1 else None}))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    pi = sub.add_parser("init")
    pi.add_argument("run")
    pi.add_argument("--mode", choices=["direct", "guided"], required=True)
    pi.add_argument("--instance", required=True)
    pi.add_argument("--model", required=True)
    pi.add_argument("--seed", type=int, default=1)
    pi.add_argument("--steps", type=int)
    pi.add_argument("--k", type=int)
    pi.add_argument("--dmax", type=int)
    pi.add_argument("--blind", type=int, metavar="SEED",
                    help="contamination control: shuffle job and family ids, hide the name")
    for name in ("brief", "status"):
        sub.add_parser(name).add_argument("run")
    ps = sub.add_parser("submit")
    ps.add_argument("run")
    ps.add_argument("payload", help="JSON object, or - to read it from stdin")
    argv = sys.argv[1:]
    cmds = {"init", "brief", "submit", "status"}
    if len(argv) >= 2 and argv[0] not in cmds and argv[1] in cmds:
        argv[0], argv[1] = argv[1], argv[0]  # accept `oracle.py RUN brief` too
    a = ap.parse_args(argv)
    {"init": cmd_init, "brief": cmd_brief, "submit": cmd_submit, "status": cmd_status}[a.cmd](a)


if __name__ == "__main__":
    main()
