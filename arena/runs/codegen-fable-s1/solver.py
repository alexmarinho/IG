import math
import random
import time
from bisect import bisect_left

INF = float("inf")


def _check(inst, ids):
    """Independent validator: total cost of the schedule or None if invalid."""
    try:
        jobs = {jb["id"]: jb for jb in inst["jobs"]}
        st = inst["setup_time"]
        sc = inst["setup_cost"]
        f = inst["initial_family"]
        t = 0
        seen = set()
        cost = 0.0
        for i in ids:
            if i in seen or i not in jobs:
                return None
            seen.add(i)
            jb = jobs[i]
            g = jb["family"]
            s = st[f][g]
            r = jb["release"] - s
            if t < r:
                t = r
            t += s + jb["p"]
            dl = jb.get("deadline")
            if dl is not None and t > dl:
                return None
            cost += jb["mode_cost"] + sc[f][g]
            if t > jb["due"]:
                cost += jb["weight"] * (t - jb["due"])
            f = g
        for i, jb in jobs.items():
            if i not in seen:
                cost += jb["reject_cost"]
        return cost
    except Exception:
        return None


def solve(inst, time_limit, seed):
    t_start = time.perf_counter()
    holder = [[]]
    try:
        res = _solve(inst, time_limit, seed, t_start, holder)
    except Exception:
        res = holder[0]
    try:
        res = list(res)
        c = _check(inst, res)
        if c is None:
            res = list(holder[0])
            if _check(inst, res) is None:
                return []
            return res
        # make sure we are not worse than the stored fallback
        c2 = _check(inst, holder[0])
        if c2 is not None and c2 < c - 1e-9:
            return list(holder[0])
        return res
    except Exception:
        return []


def _solve(inst, time_limit, seed, t_start, holder):
    perf = time.perf_counter
    rng = random.Random(seed)
    rnd = rng.random
    exp = math.exp

    jobs = inst["jobs"]
    n = len(jobs)
    if n == 0:
        return []
    ST = inst["setup_time"]
    SC = inst["setup_cost"]
    nf = len(ST)
    f0 = inst["initial_family"]

    ids = [jb["id"] for jb in jobs]
    fam = [jb["family"] for jb in jobs]
    p = [jb["p"] for jb in jobs]
    rel = [jb["release"] for jb in jobs]
    due = [jb["due"] for jb in jobs]
    w = [jb["weight"] for jb in jobs]
    base = [float(jb["mode_cost"]) - float(jb["reject_cost"]) for jb in jobs]
    dl = [INF if jb.get("deadline") is None else jb["deadline"] for jb in jobs]

    colT = [[ST[a][g] for a in range(nf)] for g in range(nf)]
    colC = [[SC[a][g] for a in range(nf)] for g in range(nf)]
    STJ = [colT[fam[j]] for j in range(n)]
    SCJ = [colC[fam[j]] for j in range(n)]

    # triangle inequality check: decides whether worthless jobs can be dropped
    triangle = True
    if nf > 60:
        triangle = False
    else:
        for a in range(nf):
            if not triangle:
                break
            Ta = ST[a]
            Ca = SC[a]
            for b in range(nf):
                if not triangle:
                    break
                tab = Ta[b]
                cab = Ca[b]
                Tb = ST[b]
                Cb = SC[b]
                for c in range(nf):
                    if tab + Tb[c] < Ta[c] - 1e-9 or cab + Cb[c] < Ca[c] - 1e-9:
                        triangle = False
                        break
        for a in range(nf):
            for b in range(nf):
                if ST[a][b] < 0 or SC[a][b] < 0:
                    triangle = False
    if triangle:
        cands = [j for j in range(n) if base[j] < 0]
    else:
        cands = list(range(n))
    nc = len(cands)
    if nc == 0:
        return []

    budget = min(time_limit * 0.92, time_limit - 0.1)
    if budget < 0:
        budget = 0.0
    t_end = t_start + budget
    sa_end = t_start + budget * 0.9

    # ---------------- state ----------------
    seq = []
    T = [0]
    C = [0.0]
    SL = [INF]
    out = []
    pos_out = [0] * n

    def out_add(j):
        pos_out[j] = len(out)
        out.append(j)

    def out_remove(j):
        i = pos_out[j]
        last = out.pop()
        if last != j:
            out[i] = last
            pos_out[last] = i

    def rebuild(lo):
        m = len(seq)
        del T[lo + 1:]
        del C[lo + 1:]
        t = T[lo]
        c = C[lo]
        f = fam[seq[lo - 1]] if lo else f0
        for idx in range(lo, m):
            j = seq[idx]
            s = STJ[j][f]
            r = rel[j] - s
            if t < r:
                t = r
            t += s + p[j]
            c += base[j] + SCJ[j][f]
            d = t - due[j]
            if d > 0:
                c += w[j] * d
            f = fam[j]
            T.append(t)
            C.append(c)
        del SL[lo:]
        SL.extend([INF] * (m + 1 - lo))
        idx = m - 1
        while idx >= 0:
            j = seq[idx]
            f = fam[seq[idx - 1]] if idx else f0
            idle = rel[j] - STJ[j][f] - T[idx]
            if idle < 0:
                idle = 0
            a = dl[j] - T[idx + 1]
            b = SL[idx + 1]
            if b < a:
                a = b
            a += idle
            if idx < lo and a == SL[idx]:
                break
            SL[idx] = a
            idx -= 1

    def evaluate(lo, mid, hi):
        # cost of seq[:lo] + mid + seq[hi:], INF if infeasible
        t = T[lo]
        c = C[lo]
        f = fam[seq[lo - 1]] if lo else f0
        for j in mid:
            s = STJ[j][f]
            r = rel[j] - s
            if t < r:
                t = r
            t += s + p[j]
            if t > dl[j]:
                return INF
            c += base[j] + SCJ[j][f]
            d = t - due[j]
            if d > 0:
                c += w[j] * d
            f = fam[j]
        m = len(seq)
        if hi >= m:
            return c
        j = seq[hi]
        s = STJ[j][f]
        r = rel[j] - s
        if t < r:
            t = r
        t += s + p[j]
        if t > dl[j]:
            return INF
        c += base[j] + SCJ[j][f]
        d = t - due[j]
        if d > 0:
            c += w[j] * d
        f = fam[j]
        idx = hi + 1
        d = t - T[idx]
        if d == 0:
            return c + C[m] - C[idx]
        if d > SL[idx]:
            return INF
        for idx in range(hi + 1, m):
            if t == T[idx]:
                return c + C[m] - C[idx]
            j = seq[idx]
            s = STJ[j][f]
            r = rel[j] - s
            if t < r:
                t = r
            t += s + p[j]
            c += base[j] + SCJ[j][f]
            d = t - due[j]
            if d > 0:
                c += w[j] * d
            f = fam[j]
        return c

    # ---------------- greedy construction ----------------
    order = sorted(cands, key=lambda j: (due[j], rel[j], j))
    for j in order:
        m = len(seq)
        v = evaluate(m, [j], m)
        if v < C[-1]:
            seq.append(j)
            rebuild(m)
        else:
            out_add(j)

    best_seq = seq[:]
    best_cost = C[-1]
    holder[0] = [ids[j] for j in best_seq]

    if perf() >= sa_end:
        return [ids[j] for j in best_seq]

    def load_best():
        seq[:] = best_seq
        rebuild(0)
        del out[:]
        ins = set(best_seq)
        for j in cands:
            if j not in ins:
                out_add(j)

    def gpos(j, m):
        if rnd() < 0.15:
            return int(rnd() * (m + 1))
        a = rel[j]
        b = due[j] - p[j]
        if b < a:
            b = a
        tau = a + rnd() * (b - a)
        q = bisect_left(T, tau) + int(rnd() * 3) - 1
        if q < 0:
            return 0
        if q > m:
            return m
        return q

    def run_sa(t_from, t_to, T0, T1):
        nonlocal best_cost
        dur = t_to - t_from
        if dur <= 0:
            return 0
        cur = C[-1]
        temp = T0
        lr = math.log(T1 / T0)
        it = 0
        while True:
            if (it & 63) == 0:
                now = perf()
                if now >= t_to:
                    break
                temp = T0 * exp(lr * (now - t_from) / dur)
            it += 1
            m = len(seq)
            no = len(out)
            r = rnd()
            if m == 0 or (r < 0.25 and no):
                if not no:
                    break
                j = out[int(rnd() * no)]
                q = gpos(j, m)
                new = evaluate(q, [j], q)
                d = new - cur
                if d <= 0 or rnd() < exp(-d / temp):
                    seq.insert(q, j)
                    out_remove(j)
                    rebuild(q)
                    cur = C[-1]
                else:
                    continue
            elif r < 0.35:
                a = int(rnd() * m)
                new = evaluate(a, [], a + 1)
                d = new - cur
                if d <= 0 or rnd() < exp(-d / temp):
                    j = seq.pop(a)
                    out_add(j)
                    rebuild(a)
                    cur = C[-1]
                else:
                    continue
            elif r < 0.50 and no:
                j = out[int(rnd() * no)]
                a = gpos(j, m)
                if a >= m:
                    a = m - 1
                new = evaluate(a, [j], a + 1)
                d = new - cur
                if d <= 0 or rnd() < exp(-d / temp):
                    old = seq[a]
                    seq[a] = j
                    out_remove(j)
                    out_add(old)
                    rebuild(a)
                    cur = C[-1]
                else:
                    continue
            elif r < 0.85:
                if m < 2:
                    continue
                x = rnd()
                L = 1 if x < 0.75 else (2 if x < 0.92 else 3)
                if L > m - 1:
                    L = 1
                a = int(rnd() * (m - L + 1))
                if rnd() < 0.7:
                    D = 1 + int(rnd() * 6)
                else:
                    D = 1 + int(rnd() * m)
                if rnd() < 0.5:
                    e = a + L - 1 + D
                    if e >= m:
                        e = m - 1
                    if e < a + L:
                        continue
                    lo = a
                    hi = e + 1
                    mid = seq[a + L:hi] + seq[a:a + L]
                else:
                    e = a - D
                    if e < 0:
                        e = 0
                    if e >= a:
                        continue
                    lo = e
                    hi = a + L
                    mid = seq[a:hi] + seq[e:a]
                new = evaluate(lo, mid, hi)
                d = new - cur
                if d <= 0 or rnd() < exp(-d / temp):
                    seq[lo:hi] = mid
                    rebuild(lo)
                    cur = C[-1]
                else:
                    continue
            else:
                if m < 2:
                    continue
                a = int(rnd() * m)
                if rnd() < 0.7:
                    D = 1 + int(rnd() * 6)
                else:
                    D = 1 + int(rnd() * m)
                b = a + D
                if b >= m:
                    b = m - 1
                if b <= a:
                    continue
                mid = seq[a:b + 1]
                mid[0], mid[-1] = mid[-1], mid[0]
                new = evaluate(a, mid, b + 1)
                d = new - cur
                if d <= 0 or rnd() < exp(-d / temp):
                    seq[a:b + 1] = mid
                    rebuild(a)
                    cur = C[-1]
                else:
                    continue
            if cur < best_cost - 1e-9:
                best_cost = cur
                best_seq[:] = seq
        return it

    # ---------------- temperature ----------------
    sb = 0.0
    for j in cands:
        sb += abs(base[j])
    T0 = 0.2 * sb / nc
    if not (T0 > 1e-9):
        T0 = 1.0
    T1 = T0 * 0.002

    # warm-up to measure speed
    now = perf()
    w_end = now + 0.04 * (sa_end - now)
    its = run_sa(now, w_end, T0, T0)
    now2 = perf()
    el = now2 - now
    rate = its / el if el > 1e-6 else 1e5
    remaining = sa_end - now2
    cycles = int(rate * max(remaining, 0.0) / (6000.0 * max(nc, 5)))
    if cycles < 1:
        cycles = 1
    if cycles > 10:
        cycles = 10

    for cyc in range(cycles):
        ta = perf()
        if ta >= sa_end:
            break
        tb = ta + (sa_end - ta) / (cycles - cyc)
        if cyc > 0:
            load_best()
            run_sa(ta, tb, T0 * 0.5, T1)
        else:
            run_sa(ta, tb, T0, T1)
        holder[0] = [ids[j] for j in best_seq]

    # ---------------- polish (descent from best) ----------------
    load_best()
    WIN = 30
    improved = True
    stop = False
    while improved and not stop:
        improved = False
        for j in list(out):
            if perf() >= t_end:
                stop = True
                break
            bestv = C[-1] - 1e-9
            bq = -1
            one = [j]
            for q in range(len(seq) + 1):
                v = evaluate(q, one, q)
                if v < bestv:
                    bestv = v
                    bq = q
            if bq >= 0:
                seq.insert(bq, j)
                out_remove(j)
                rebuild(bq)
                improved = True
        if stop:
            break
        a = 0
        while a < len(seq):
            if perf() >= t_end:
                stop = True
                break
            m = len(seq)
            j = seq[a]
            bestv = C[-1] - 1e-9
            bmove = None
            v = evaluate(a, [], a + 1)
            if v < bestv:
                bestv = v
                bmove = (a, [], a + 1, True)
            emax = min(m, a + 1 + WIN)
            for e in range(a + 1, emax):
                mid = seq[a + 1:e + 1]
                mid.append(j)
                v = evaluate(a, mid, e + 1)
                if v < bestv:
                    bestv = v
                    bmove = (a, mid, e + 1, False)
            for e in range(max(0, a - WIN), a):
                mid = [j] + seq[e:a]
                v = evaluate(e, mid, a + 1)
                if v < bestv:
                    bestv = v
                    bmove = (e, mid, a + 1, False)
            if bmove is not None:
                lo, mid, hi, rem = bmove
                seq[lo:hi] = mid
                if rem:
                    out_add(j)
                rebuild(lo)
                improved = True
                if rem:
                    continue
            a += 1

    if C[-1] < best_cost - 1e-9:
        best_cost = C[-1]
        best_seq[:] = seq

    return [ids[j] for j in best_seq]
