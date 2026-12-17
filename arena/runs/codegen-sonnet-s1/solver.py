import math
import random
import time


def solve(inst, time_limit, seed):
    t_start = time.time()
    budget = max(0.05, time_limit * 0.85 - 0.1)
    t_end = t_start + budget
    rng = random.Random(seed)

    jobs = inst["jobs"]
    n = len(jobs)
    init_fam = inst.get("initial_family", 0)
    ST = inst["setup_time"]
    SC = inst["setup_cost"]
    ids = [j["id"] for j in jobs]
    idx_of = {jid: k for k, jid in enumerate(ids)}
    fam = [j["family"] for j in jobs]
    P = [j["p"] for j in jobs]
    R = [j["release"] for j in jobs]
    D = [j["due"] for j in jobs]
    W = [j["weight"] for j in jobs]
    MC = [j["mode_cost"] for j in jobs]
    RC = [j["reject_cost"] for j in jobs]
    INF = float("inf")
    DL = [(j["deadline"] if j["deadline"] is not None else INF) for j in jobs]
    base = sum(RC)

    def evaluate(seq):
        t = 0
        pf = init_fam
        cost = base
        for k in seq:
            f = fam[k]
            st = ST[pf][f]
            s = t if t >= R[k] - st else R[k] - st
            fin = s + st + P[k]
            if fin > DL[k]:
                return None
            late = fin - D[k]
            c = MC[k] - RC[k] + SC[pf][f]
            if late > 0:
                c += W[k] * late
            cost += c
            t = fin
            pf = f
        return cost

    # initial solution: EDD order greedy append
    order = sorted(range(n), key=lambda k: (D[k], R[k]))
    cur = []
    cur_cost = base
    for k in order:
        cand = cur + [k]
        c = evaluate(cand)
        if c is not None and c < cur_cost:
            cur = cand
            cur_cost = c
    # try best insertion for remaining jobs (bounded by time)
    inseq = [False] * n
    for k in cur:
        inseq[k] = True
    improved = True
    guard_end = t_start + budget * 0.2
    while improved and time.time() < guard_end:
        improved = False
        rest = [k for k in range(n) if not inseq[k]]
        rng.shuffle(rest)
        for k in rest:
            if time.time() > guard_end:
                break
            best_c = cur_cost
            best_p = -1
            for pos in range(len(cur) + 1):
                cand = cur[:pos] + [k] + cur[pos:]
                c = evaluate(cand)
                if c is not None and c < best_c - 1e-9:
                    best_c = c
                    best_p = pos
            if best_p >= 0:
                cur = cur[:best_p] + [k] + cur[best_p:]
                cur_cost = best_c
                inseq[k] = True
                improved = True

    best = list(cur)
    best_cost = cur_cost

    if n > 0:
        T0 = max(1e-6, 0.25 * (sum(RC) / n))
        Tend = T0 * 0.003
        sa_start = time.time()
        span = max(1e-6, t_end - sa_start)
        T = T0
        it = 0
        rej = [k for k in range(n) if not inseq[k]]
        while True:
            it += 1
            if (it & 31) == 0:
                now = time.time()
                if now >= t_end:
                    break
                frac = (now - sa_start) / span
                T = T0 * (Tend / T0) ** frac
            m = len(cur)
            r = rng.random()
            new = None
            kind = 0
            if r < 0.25 and rej:
                k = rej[rng.randrange(len(rej))]
                pos = rng.randrange(m + 1)
                new = cur[:pos] + [k] + cur[pos:]
                kind = 1
            elif r < 0.35 and m > 0:
                pos = rng.randrange(m)
                new = cur[:pos] + cur[pos + 1:]
                kind = 2
            elif r < 0.45 and m > 0 and rej:
                # replace an accepted job by a rejected one
                pos = rng.randrange(m)
                k = rej[rng.randrange(len(rej))]
                new = list(cur)
                new[pos] = k
                kind = 3
            elif r < 0.75 and m > 1:
                a = rng.randrange(m)
                b = rng.randrange(m)
                if a == b:
                    continue
                new = list(cur)
                x = new.pop(a)
                new.insert(b, x)
            elif r < 0.9 and m > 1:
                a = rng.randrange(m)
                b = rng.randrange(m)
                if a == b:
                    continue
                new = list(cur)
                new[a], new[b] = new[b], new[a]
            elif m > 1:
                a = rng.randrange(m - 1)
                new = list(cur)
                new[a], new[a + 1] = new[a + 1], new[a]
            else:
                continue
            c = evaluate(new)
            if c is None:
                continue
            d = c - cur_cost
            if d <= 0 or rng.random() < math.exp(-d / T):
                if kind:
                    old = set(cur)
                    cur = new
                    nw = set(cur)
                    for k in nw - old:
                        inseq[k] = True
                    for k in old - nw:
                        inseq[k] = False
                    rej = [k for k in range(n) if not inseq[k]]
                else:
                    cur = new
                cur_cost = c
                if c < best_cost - 1e-9:
                    best_cost = c
                    best = list(cur)

    return [ids[k] for k in best]
