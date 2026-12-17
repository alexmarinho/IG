"""Heuristic solver: job acceptance and sequencing on a single machine.

Approach: build an initial schedule by greedy EDD insertion, then run
simulated annealing over the accept/reject decisions and the processing
order (insert, remove, move, swap). Every candidate is re-evaluated exactly
with the problem's timing rules; deadline violations are infeasible.
"""

import math
import random
import time


def _evaluate(seq, byid, init_fam, st, sc):
    """Return the cost delta of accepting exactly the jobs in seq (in order).

    Delta is relative to rejecting every job, so the total schedule cost is
    sum(reject_cost over all jobs) + delta. Returns None if infeasible.
    """
    mft = 0.0
    prev = init_fam
    delta = 0.0
    for jid in seq:
        j = byid[jid]
        f = j["family"]
        s_t = st[prev][f]
        s_c = sc[prev][f]
        start = max(mft, j["release"] - s_t)
        fin = start + s_t + j["p"]
        d = j.get("deadline")
        if d is not None and fin > d:
            return None
        due = j.get("due")
        late = 0.0
        if due is not None and fin > due:
            late = j["weight"] * (fin - due)
        delta += j["mode_cost"] + s_c + late - j["reject_cost"]
        mft = fin
        prev = f
    return delta


def solve(inst: dict, time_limit: float, seed: int) -> list[int]:
    start_clock = time.perf_counter()
    budget = max(0.05, time_limit * 0.85 - 0.05)
    end_clock = start_clock + budget

    rng = random.Random(seed)
    jobs = inst.get("jobs", [])
    if not jobs:
        return []

    byid = {j["id"]: j for j in jobs}
    ids = [j["id"] for j in jobs]
    init_fam = inst.get("initial_family", 0)
    st = inst["setup_time"]
    sc = inst["setup_cost"]

    def due_key(jid):
        d = byid[jid].get("due")
        return d if d is not None else float("inf")

    # Initial solution: greedy EDD append, keep a job only if it lowers cost.
    seq = []
    cur_val = 0.0
    for jid in sorted(ids, key=due_key):
        cand = seq + [jid]
        v = _evaluate(cand, byid, init_fam, st, sc)
        if v is not None and v < cur_val:
            seq = cand
            cur_val = v

    best_seq = list(seq)
    best_val = cur_val

    # Temperature scale from typical job economics.
    scale = [abs(j["reject_cost"]) for j in jobs]
    mean_scale = sum(scale) / len(scale) if scale else 1.0
    t0 = max(1e-6, 0.05 * mean_scale)
    t_end = max(1e-9, 0.001 * mean_scale)

    t_begin = time.perf_counter()
    span = max(1e-9, end_clock - t_begin)

    while True:
        now = time.perf_counter()
        if now >= end_clock:
            break
        frac = (now - t_begin) / span
        temp = t0 * (t_end / t0) ** min(1.0, frac)

        accepted_set = set(seq)
        rejected = [i for i in ids if i not in accepted_set]
        r = rng.random()
        cand = list(seq)

        if r < 0.3 and rejected:
            jid = rejected[rng.randrange(len(rejected))]
            cand.insert(rng.randint(0, len(cand)), jid)
        elif r < 0.45 and cand:
            cand.pop(rng.randrange(len(cand)))
        elif r < 0.8 and len(cand) >= 2:
            i = rng.randrange(len(cand))
            item = cand.pop(i)
            cand.insert(rng.randint(0, len(cand)), item)
        elif len(cand) >= 2:
            i, k = rng.sample(range(len(cand)), 2)
            cand[i], cand[k] = cand[k], cand[i]
        else:
            continue

        val = _evaluate(cand, byid, init_fam, st, sc)
        if val is None:
            continue
        diff = val - cur_val
        if diff <= 0 or (temp > 0 and rng.random() < math.exp(-diff / temp)):
            seq = cand
            cur_val = val
            if cur_val < best_val - 1e-12:
                best_val = cur_val
                best_seq = list(seq)

    # Final guard: the returned schedule must be feasible.
    if _evaluate(best_seq, byid, init_fam, st, sc) is None:
        return []
    return best_seq
