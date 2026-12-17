import time
import math
import random


def solve(inst, time_limit, seed):
    t_start = time.monotonic()
    budget = max(0.05, time_limit * 0.88 - 0.1)
    deadline_t = t_start + budget
    rng = random.Random(seed)

    jobs = inst["jobs"]
    n = len(jobs)
    if n == 0:
        return []
    INF = float("inf")
    init = inst.get("initial_family", 0)
    STm = inst["setup_time"]
    SCm = inst["setup_cost"]

    ids = [jb["id"] for jb in jobs]
    F = [jb["family"] for jb in jobs]
    P = [jb["p"] for jb in jobs]
    R = [jb["release"] for jb in jobs]
    DUE = [jb["due"] for jb in jobs]
    W = [jb["weight"] for jb in jobs]
    MC = [jb["mode_cost"] - jb["reject_cost"] for jb in jobs]
    D = [(jb["deadline"] if jb.get("deadline") is not None else INF) for jb in jobs]
    RJ = [jb["reject_cost"] for jb in jobs]

    def build(seq):
        pT = [0] * (len(seq) + 1)
        pC = [0.0] * (len(seq) + 1)
        t = 0
        c = 0.0
        pf = init
        for k, j in enumerate(seq):
            f = F[j]
            st = STm[pf][f]
            a = t
            rr = R[j] - st
            if rr > a:
                a = rr
            t = a + st + P[j]
            late = t - DUE[j]
            c += MC[j] + SCm[pf][f] + (W[j] * late if late > 0 else 0.0)
            pf = f
            pT[k + 1] = t
            pC[k + 1] = c
        return pT, pC

    def run(cand, s, pT, pC):
        t = pT[s]
        c = pC[s]
        pf = F[cand[s - 1]] if s > 0 else init
        for k in range(s, len(cand)):
            j = cand[k]
            f = F[j]
            st = STm[pf][f]
            a = t
            rr = R[j] - st
            if rr > a:
                a = rr
            t = a + st + P[j]
            if t > D[j]:
                return INF
            late = t - DUE[j]
            c += MC[j] + SCm[pf][f] + (W[j] * late if late > 0 else 0.0)
            pf = f
        return c

    # ---- greedy initial: EDD append when feasible and improving ----
    order = sorted(range(n), key=lambda j: (DUE[j], R[j]))
    seq = []
    pT, pC = build(seq)
    cur = 0.0
    for j in order:
        if time.monotonic() > deadline_t:
            break
        cand = seq + [j]
        v = run(cand, len(seq), pT, pC)
        if v < cur:
            seq = cand
            pT, pC = build(seq)
            cur = v
    # try best insertion for remaining jobs if cheap enough
    inacc = [False] * n
    for j in seq:
        inacc[j] = True
    if n <= 120:
        improved = True
        while improved and time.monotonic() < deadline_t - budget * 0.7:
            improved = False
            for j in range(n):
                if inacc[j]:
                    continue
                bestv = cur
                bestp = -1
                for pos in range(len(seq) + 1):
                    cand = seq[:pos] + [j] + seq[pos:]
                    v = run(cand, pos, pT, pC)
                    if v < bestv:
                        bestv = v
                        bestp = pos
                if bestp >= 0:
                    seq = seq[:bestp] + [j] + seq[bestp:]
                    pT, pC = build(seq)
                    cur = bestv
                    inacc[j] = True
                    improved = True
                if time.monotonic() > deadline_t - budget * 0.7:
                    break

    best = seq[:]
    best_c = cur
    rej = [j for j in range(n) if not inacc[j]]

    scale = sum(RJ) / n
    if scale <= 0:
        scale = 1.0
    T0 = 0.2 * scale
    Tend = 0.002 * scale
    ratio = Tend / T0

    now = time.monotonic()
    sa_start = now
    sa_len = max(1e-6, deadline_t - sa_start)
    T = T0
    it = 0
    rand = rng.random
    randint = rng.randint

    while True:
        it += 1
        if (it & 31) == 0:
            now = time.monotonic()
            if now >= deadline_t:
                break
            frac = (now - sa_start) / sa_len
            T = T0 * (ratio ** frac)
        na = len(seq)
        m = len(rej)
        r = rand()
        changed_set = False
        if r < 0.28:
            if m == 0:
                continue
            j = rej[randint(0, m - 1)]
            pos = randint(0, na)
            cand = seq[:pos] + [j] + seq[pos:]
            s = pos
            kind = 1
            ri = None
        elif r < 0.42:
            if na == 0:
                continue
            i = randint(0, na - 1)
            cand = seq[:i] + seq[i + 1:]
            s = i
            kind = 2
        elif r < 0.75:
            if na < 2:
                continue
            i = randint(0, na - 1)
            if rand() < 0.5:
                j2 = i + randint(-6, 6)
                if j2 < 0:
                    j2 = 0
                if j2 > na - 1:
                    j2 = na - 1
            else:
                j2 = randint(0, na - 1)
            if j2 == i:
                continue
            cand = seq[:]
            x = cand.pop(i)
            cand.insert(j2, x)
            s = i if i < j2 else j2
            kind = 3
        elif r < 0.88:
            if na < 2:
                continue
            i = randint(0, na - 1)
            if rand() < 0.5:
                j2 = i + randint(-6, 6)
                if j2 < 0:
                    j2 = 0
                if j2 > na - 1:
                    j2 = na - 1
            else:
                j2 = randint(0, na - 1)
            if j2 == i:
                continue
            cand = seq[:]
            cand[i], cand[j2] = cand[j2], cand[i]
            s = i if i < j2 else j2
            kind = 4
        else:
            if na == 0 or m == 0:
                continue
            i = randint(0, na - 1)
            ri = randint(0, m - 1)
            cand = seq[:]
            cand[i] = rej[ri]
            s = i
            kind = 5

        v = run(cand, s, pT, pC)
        if v == INF:
            continue
        d = v - cur
        if d <= 0 or rand() < math.exp(-d / T):
            # apply
            if kind == 1:
                inacc[j] = True
                changed_set = True
            elif kind == 2:
                inacc[seq[i]] = False
                changed_set = True
            elif kind == 5:
                inacc[seq[i]] = False
                inacc[cand[i]] = True
                changed_set = True
            seq = cand
            cur = v
            pT, pC = build(seq)
            if changed_set:
                rej = [q for q in range(n) if not inacc[q]]
            if cur < best_c - 1e-9:
                best_c = cur
                best = seq[:]

    # final safety verification
    pT, pC = build(best)
    t = 0
    pf = init
    ok = True
    for j in best:
        f = F[j]
        st = STm[pf][f]
        a = max(t, R[j] - st)
        t = a + st + P[j]
        if t > D[j]:
            ok = False
            break
        pf = f
    if not ok:
        return []
    return [ids[j] for j in best]
