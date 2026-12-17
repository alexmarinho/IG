import time
import random
import math
from bisect import bisect_left


def solve(inst, time_limit, seed):
    t_start = time.perf_counter()
    t_end = t_start + max(0.02, time_limit * 0.85 - 0.02)
    rng = random.Random(seed)
    rnd = rng.random
    INF = float("inf")

    jobs = inst.get("jobs", [])
    n = len(jobs)
    if n == 0:
        return []
    ST = inst["setup_time"]
    SC = inst["setup_cost"]
    f0 = inst.get("initial_family", 0)

    ids = [jb["id"] for jb in jobs]
    fam = [jb["family"] for jb in jobs]
    p = [jb["p"] for jb in jobs]
    rel = [(jb.get("release") or 0) for jb in jobs]
    due = [(jb["due"] if jb.get("due") is not None else INF) for jb in jobs]
    w = [(jb.get("weight") or 0.0) for jb in jobs]
    dl = [(jb["deadline"] if jb.get("deadline") is not None else INF) for jb in jobs]
    base = [(jb.get("mode_cost") or 0.0) - (jb.get("reject_cost") or 0.0) for jb in jobs]

    # ---- pruning of never-useful jobs (only valid under triangle inequality)
    F = len(ST)
    tri = False
    if F <= 40:
        tri = True
        for X in (ST, SC):
            for a in range(F):
                Xa = X[a]
                for b in range(F):
                    xab = Xa[b]
                    if xab < 0:
                        tri = False
                        break
                    Xb = X[b]
                    for c in range(F):
                        if Xa[c] > xab + Xb[c] + 1e-9:
                            tri = False
                            break
                    if not tri:
                        break
                if not tri:
                    break
            if not tri:
                break
    if tri:
        cand = [j for j in range(n) if base[j] < 0]
    else:
        cand = list(range(n))
    if not cand:
        return []

    seq = []
    E = [0]
    C = [0.0]
    rej = []

    def evaluate(i, mid, k):
        t = E[i]
        c = C[i]
        pf = fam[seq[i - 1]] if i else f0
        for j in mid:
            f = fam[j]
            s = t + ST[pf][f]
            r = rel[j]
            if s < r:
                s = r
            t = s + p[j]
            if t > dl[j]:
                return INF
            c += base[j] + SC[pf][f]
            d = due[j]
            if t > d:
                c += w[j] * (t - d)
            pf = f
        m = len(seq)
        q = k
        if q < m:
            j = seq[q]
            f = fam[j]
            s = t + ST[pf][f]
            r = rel[j]
            if s < r:
                s = r
            t = s + p[j]
            if t > dl[j]:
                return INF
            c += base[j] + SC[pf][f]
            d = due[j]
            if t > d:
                c += w[j] * (t - d)
            pf = f
            q += 1
            while q < m:
                if t == E[q]:
                    return c + C[m] - C[q]
                j = seq[q]
                f = fam[j]
                s = t + ST[pf][f]
                r = rel[j]
                if s < r:
                    s = r
                t = s + p[j]
                if t > dl[j]:
                    return INF
                c += base[j] + SC[pf][f]
                d = due[j]
                if t > d:
                    c += w[j] * (t - d)
                pf = f
                q += 1
        return c

    def recompute(i):
        del E[i + 1:]
        del C[i + 1:]
        t = E[i]
        c = C[i]
        pf = fam[seq[i - 1]] if i else f0
        for q in range(i, len(seq)):
            j = seq[q]
            f = fam[j]
            s = t + ST[pf][f]
            r = rel[j]
            if s < r:
                s = r
            t = s + p[j]
            c += base[j] + SC[pf][f]
            d = due[j]
            if t > d:
                c += w[j] * (t - d)
            pf = f
            E.append(t)
            C.append(c)

    def choose_pos(j, m):
        if rnd() < 0.6:
            lo = rel[j]
            hi = due[j]
            if hi == INF:
                hi = E[m]
            if hi < lo + p[j]:
                hi = lo + p[j]
            target = lo + rnd() * (hi - lo)
            pos = bisect_left(E, target)
            if pos > m:
                pos = m
            return pos
        return int(rnd() * (m + 1))

    def gen():
        m = len(seq)
        nr = len(rej)
        x = rnd()
        if x < 0.22:
            if nr == 0:
                return None
            ridx = int(rnd() * nr)
            j = rej[ridx]
            pos = choose_pos(j, m)
            return (pos, [j], pos, ridx, -1)
        if x < 0.32:
            if m == 0:
                return None
            i = int(rnd() * m)
            return (i, [], i + 1, -1, seq[i])
        if x < 0.44:
            if m == 0 or nr == 0:
                return None
            ridx = int(rnd() * nr)
            j = rej[ridx]
            i = choose_pos(j, m)
            if rnd() < 0.5:
                i -= 1
            if i >= m:
                i = m - 1
            if i < 0:
                i = 0
            return (i, [j], i + 1, ridx, seq[i])
        if x < 0.74:
            if m < 2:
                return None
            a = int(rnd() * m)
            if rnd() < 0.5:
                b = a + int(rnd() * 11) - 5
                if b < 0:
                    b = 0
                elif b >= m:
                    b = m - 1
            else:
                b = int(rnd() * m)
            if a == b:
                return None
            if a < b:
                mid = seq[a + 1:b + 1]
                mid.append(seq[a])
                return (a, mid, b + 1, -1, -1)
            mid = [seq[a]]
            mid.extend(seq[b:a])
            return (b, mid, a + 1, -1, -1)
        if x < 0.90:
            if m < 2:
                return None
            a = int(rnd() * m)
            if rnd() < 0.5:
                b = a + int(rnd() * 11) - 5
                if b < 0:
                    b = 0
                elif b >= m:
                    b = m - 1
            else:
                b = int(rnd() * m)
            if a == b:
                return None
            if a > b:
                a, b = b, a
            mid = [seq[b]]
            mid.extend(seq[a + 1:b])
            mid.append(seq[a])
            return (a, mid, b + 1, -1, -1)
        if x < 0.95:
            if m < 3:
                return None
            L = 2 if (m < 4 or rnd() < 0.6) else 3
            a = int(rnd() * (m - L + 1))
            b = int(rnd() * (m - L + 1))
            if a == b:
                return None
            block = seq[a:a + L]
            if b > a:
                mid = seq[a + L:b + L]
                mid.extend(block)
                return (a, mid, b + L, -1, -1)
            mid = block
            mid.extend(seq[b:a])
            return (b, mid, a + L, -1, -1)
        if m < 2:
            return None
        a = int(rnd() * m)
        b = a + 1 + int(rnd() * 8)
        if b >= m:
            b = m - 1
        if a >= b:
            return None
        mid = seq[a:b + 1]
        mid.reverse()
        return (a, mid, b + 1, -1, -1)

    def apply(i, mid, k, ridx, out):
        seq[i:k] = mid
        recompute(i)
        if ridx >= 0:
            if out >= 0:
                rej[ridx] = out
            else:
                rej[ridx] = rej[-1]
                rej.pop()
        elif out >= 0:
            rej.append(out)

    # ---- greedy start: EDD order, append when it pays
    order = sorted(cand, key=lambda j: (due[j], rel[j]))
    cur = 0.0
    inseq = [False] * n
    for j in order:
        m = len(seq)
        nc = evaluate(m, [j], m)
        if nc < cur:
            seq.append(j)
            recompute(m)
            cur = C[-1]
            inseq[j] = True
    rej = [j for j in cand if not inseq[j]]

    best = seq[:]
    bestc = cur

    # ---- temperature calibration
    ups = []
    for _ in range(300):
        mv = gen()
        if mv is None:
            continue
        nc = evaluate(mv[0], mv[1], mv[2])
        if nc == INF:
            continue
        d = nc - cur
        if d > 1e-9:
            ups.append(d)
    if ups:
        ups.sort()
        T_base = ups[len(ups) // 2] * 0.5
    else:
        T_base = 1.0
    if T_base <= 0:
        T_base = 1.0

    now = time.perf_counter()
    total = t_end - now
    cycles = [(0.4, 1.0), (0.3, 0.5), (0.3, 0.25)]
    exp = math.exp
    perf = time.perf_counter
    cyc_start = now
    for ci, (fr, mult) in enumerate(cycles):
        if total <= 0:
            break
        cyc_end = cyc_start + total * fr
        if ci == len(cycles) - 1 or cyc_end > t_end:
            cyc_end = t_end
        span = cyc_end - cyc_start
        if span <= 0:
            break
        if ci > 0:
            seq[:] = best
            recompute(0)
            cur = C[-1]
            for j in range(n):
                inseq[j] = False
            for j in seq:
                inseq[j] = True
            rej[:] = [j for j in cand if not inseq[j]]
        T0 = T_base * mult
        ratio = 0.002
        T = T0
        it = 0
        while True:
            if (it & 31) == 0:
                now = perf()
                if now >= cyc_end:
                    break
                T = T0 * (ratio ** ((now - cyc_start) / span))
                if T < 1e-12:
                    T = 1e-12
            it += 1
            mv = gen()
            if mv is None:
                continue
            i, mid, k, ridx, out = mv
            nc = evaluate(i, mid, k)
            if nc == INF:
                continue
            d = nc - cur
            if d <= 0 or rnd() < exp(-d / T):
                apply(i, mid, k, ridx, out)
                cur = C[-1]
                if cur < bestc - 1e-9:
                    bestc = cur
                    best = seq[:]
        cyc_start = cyc_end
        if perf() >= t_end:
            break

    # ---- final independent verification
    def full_check(s):
        seen = set()
        t = 0
        pf = f0
        c = 0.0
        for j in s:
            if j in seen:
                return None
            seen.add(j)
            f = fam[j]
            st = t + ST[pf][f]
            if st < rel[j]:
                st = rel[j]
            t = st + p[j]
            if t > dl[j]:
                return None
            c += base[j] + SC[pf][f]
            if t > due[j]:
                c += w[j] * (t - due[j])
            pf = f
        return c

    c = full_check(best)
    if c is None or c > 0:
        return []
    return [ids[j] for j in best]
