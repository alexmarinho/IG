import math
import random
import time

INF = float("inf")


def solve(inst: dict, time_limit: float, seed: int) -> list[int]:
    t0 = time.perf_counter()
    rng = random.Random(seed)
    budget = max(0.05, time_limit * 0.85 - 0.05)

    jobs = inst.get("jobs", [])
    if not jobs:
        return []

    init = inst.get("initial_family", 0)
    ST = inst.get("setup_time") or [[0]]
    SC = inst.get("setup_cost") or [[0.0]]

    # info[id] = (family, p, release, due, weight, mode_cost, reject_cost, deadline)
    info = {}
    for j in jobs:
        due = j.get("due")
        dl = j.get("deadline")
        info[j["id"]] = (
            j.get("family", 0),
            float(j.get("p", 0)),
            float(j.get("release", 0) or 0),
            float(due) if due is not None else INF,
            float(j.get("weight", 0) or 0),
            float(j.get("mode_cost", 0) or 0),
            float(j.get("reject_cost", 0) or 0),
            float(dl) if dl is not None else INF,
        )
    ids = list(info.keys())
    sum_rej = sum(info[i][6] for i in ids)

    def sim(seq):
        # Returns cost relative to all-rejected baseline, or None if infeasible.
        free = 0.0
        prev = init
        c = 0.0
        for jid in seq:
            fam, p, rel, due, w, mode, rej, dl = info[jid]
            s = ST[prev][fam]
            fin = max(free + s, rel) + p
            if fin > dl:
                return None
            late = w * (fin - due) if fin > due else 0.0
            c += mode - rej + SC[prev][fam] + late
            free = fin
            prev = fam
        return c

    # Greedy insertion, jobs in order of due date.
    order = sorted(ids, key=lambda i: (info[i][3], -info[i][6]))
    seq = []
    cur = 0.0
    for jid in order:
        if time.perf_counter() - t0 > budget * 0.4:
            break
        best_seq = None
        best_c = None
        for k in range(len(seq) + 1):
            cand = seq[:k] + [jid] + seq[k:]
            c = sim(cand)
            if c is not None and (best_c is None or c < best_c):
                best_seq, best_c = cand, c
        if best_c is not None and best_c < cur - 1e-9:
            seq, cur = best_seq, best_c

    best = list(seq)
    best_c = cur

    # Simulated annealing over accept/reject decisions and order.
    scale = max(1e-6, sum(info[i][5] + info[i][6] for i in ids) / len(ids))
    T0 = 0.05 * scale
    Tend = T0 * 1e-3

    while True:
        el = time.perf_counter() - t0
        if el >= budget:
            break
        frac = el / budget
        T = T0 * (Tend / T0) ** frac

        r = rng.random()
        in_seq = set(seq)
        rejected = [i for i in ids if i not in in_seq]
        cand = None
        if rejected and (not seq or r < 0.35):
            jid = rng.choice(rejected)
            pos = rng.randint(0, len(seq))
            cand = seq[:pos] + [jid] + seq[pos:]
        elif seq and r < 0.5:
            pos = rng.randrange(len(seq))
            cand = seq[:pos] + seq[pos + 1:]
        elif len(seq) >= 2 and r < 0.8:
            a = rng.randrange(len(seq))
            jid = seq[a]
            rest = seq[:a] + seq[a + 1:]
            pos = rng.randint(0, len(rest))
            cand = rest[:pos] + [jid] + rest[pos:]
        elif len(seq) >= 2:
            a, b = rng.sample(range(len(seq)), 2)
            cand = list(seq)
            cand[a], cand[b] = cand[b], cand[a]
        if cand is None:
            continue

        c = sim(cand)
        if c is None:
            continue
        delta = c - cur
        if delta <= 0 or (T > 0 and delta / T < 50 and rng.random() < math.exp(-delta / T)):
            seq = cand
            cur = c
            if cur < best_c - 1e-9:
                best_c = cur
                best = list(seq)

    return [int(x) for x in best]
