import math
import random
import time


def solve(inst, time_limit, seed):
    t_start = time.time()
    rng = random.Random(seed)
    jobs = inst.get("jobs", []) or []
    n = len(jobs)
    if n == 0:
        return []
    try:
        tl = float(time_limit)
    except Exception:
        tl = 1.0
    budget = tl * 0.9 - 0.15
    if budget < tl * 0.5:
        budget = tl * 0.5
    t_end = t_start + budget
    INF = float("inf")
    EPS = 1e-7

    def num(x, default):
        return default if x is None else x

    ids = [jb["id"] for jb in jobs]
    fam = [int(num(jb.get("family"), 0)) for jb in jobs]
    p = [num(jb.get("p"), 0) for jb in jobs]
    rel = [num(jb.get("release"), 0) for jb in jobs]
    due = [num(jb.get("due"), INF) for jb in jobs]
    w = [float(num(jb.get("weight"), 0.0)) for jb in jobs]
    mode = [float(num(jb.get("mode_cost"), 0.0)) for jb in jobs]
    rej = [float(num(jb.get("reject_cost"), 0.0)) for jb in jobs]
    dl = [num(jb.get("deadline"), INF) for jb in jobs]
    ST = inst["setup_time"]
    SC = inst["setup_cost"]
    nfam = len(ST)
    f0 = int(num(inst.get("initial_family"), 0))
    STcol = [[ST[a][f] for a in range(nfam)] for f in range(nfam)]
    SCcol = [[SC[a][f] for a in range(nfam)] for f in range(nfam)]
    Rall = sum(rej)

    def build(seq):
        m = len(seq)
        F = [0] * m
        C = [0.0] * m
        t = 0
        pf = f0
        tot = 0.0
        for i in range(m):
            j = seq[i]
            fj = fam[j]
            st = ST[pf][fj]
            rs = rel[j] - st
            f = (t if t > rs else rs) + st + p[j]
            if f > dl[j]:
                return None
            c = SC[pf][fj] + mode[j]
            if f > due[j]:
                c += w[j] * (f - due[j])
            F[i] = f
            C[i] = c
            tot += c
            t = f
            pf = fj
        return F, C, tot

    def total_cost(seq, tot):
        s = 0.0
        for j in seq:
            s += rej[j]
        return tot + Rall - s

    def best_insert(j, seq, F, C, bound, blink):
        m = len(seq)
        fj = fam[j]
        pj = p[j]
        rj = rel[j]
        dj = dl[j]
        duej = due[j]
        wj = w[j]
        mj = mode[j]
        stc = STcol[fj]
        scc = SCcol[fj]
        STr = ST
        SCr = SC
        famr = fam
        relr = rel
        pr = p
        dlr = dl
        duer = due
        wr = w
        moder = mode
        best = bound
        bpos = -1
        rnd = rng.random
        for k in range(m, -1, -1):
            if blink > 0.0 and rnd() < blink:
                continue
            if k == 0:
                t = 0
                pf = f0
            else:
                t = F[k - 1]
                pf = famr[seq[k - 1]]
            st = stc[pf]
            rs = rj - st
            f = (t if t > rs else rs) + st + pj
            if f > dj:
                continue
            d = scc[pf] + mj
            if f > duej:
                d += wj * (f - duej)
            tt = f
            prevf = fj
            ok = True
            for i in range(k, m):
                q = seq[i]
                fq = famr[q]
                st = STr[prevf][fq]
                rs = relr[q] - st
                nf = (tt if tt > rs else rs) + st + pr[q]
                if nf > dlr[q]:
                    ok = False
                    break
                c = SCr[prevf][fq] + moder[q]
                if nf > duer[q]:
                    c += wr[q] * (nf - duer[q])
                oF = F[i]
                d += c - C[i]
                if nf == oF:
                    break
                if nf > oF and d >= best:
                    ok = False
                    break
                tt = nf
                prevf = fq
            if ok and d < best:
                best = d
                bpos = k
        return best, bpos

    def seg_delta(seq, F, C, a, b, L, bound):
        if a == 0:
            tt = 0
            prevf = f0
        else:
            tt = F[a - 1]
            prevf = fam[seq[a - 1]]
        d = 0.0
        for i in range(a, b):
            d -= C[i]
        for q in L:
            fq = fam[q]
            st = ST[prevf][fq]
            rs = rel[q] - st
            nf = (tt if tt > rs else rs) + st + p[q]
            if nf > dl[q]:
                return None
            c = SC[prevf][fq] + mode[q]
            if nf > due[q]:
                c += w[q] * (nf - due[q])
            d += c
            tt = nf
            prevf = fq
        m = len(seq)
        for i in range(b, m):
            q = seq[i]
            fq = fam[q]
            st = ST[prevf][fq]
            rs = rel[q] - st
            nf = (tt if tt > rs else rs) + st + p[q]
            if nf > dl[q]:
                return None
            c = SC[prevf][fq] + mode[q]
            if nf > due[q]:
                c += w[q] * (nf - due[q])
            d += c - C[i]
            if nf == F[i]:
                return d
            if nf > F[i] and d >= bound:
                return None
            tt = nf
            prevf = fq
        return d

    def local_search(seq):
        res = build(seq)
        if res is None:
            return None
        F, C, tot = res
        inseq = [False] * n
        for j in seq:
            inseq[j] = True
        improved = True
        while improved and time.time() < t_end:
            improved = False
            # Pass A: relocate or reject each accepted job
            order = seq[:]
            rng.shuffle(order)
            for j in order:
                if time.time() > t_end:
                    break
                k = seq.index(j)
                s2 = seq[:k] + seq[k + 1:]
                r2 = build(s2)
                if r2 is None:
                    continue
                F2, C2, tot2 = r2
                gainrem = tot - tot2
                bound = min(rej[j], gainrem) - EPS
                d, pos = best_insert(j, s2, F2, C2, bound, 0.0)
                if pos >= 0:
                    s2.insert(pos, j)
                    r3 = build(s2)
                    if r3 is not None:
                        seq = s2
                        F, C, tot = r3
                        improved = True
                elif rej[j] < gainrem - EPS:
                    seq = s2
                    F, C, tot = F2, C2, tot2
                    inseq[j] = False
                    improved = True
            # Pass B: insert rejected jobs
            rejl = [j for j in range(n) if not inseq[j]]
            rng.shuffle(rejl)
            for j in rejl:
                if time.time() > t_end:
                    break
                d, pos = best_insert(j, seq, F, C, rej[j] - EPS, 0.0)
                if pos >= 0:
                    s2 = seq[:pos] + [j] + seq[pos:]
                    r3 = build(s2)
                    if r3 is not None:
                        seq = s2
                        F, C, tot = r3
                        inseq[j] = True
                        improved = True
            # Pass C: adjacent swaps
            k = 0
            while k < len(seq) - 1:
                if (k & 31) == 0 and time.time() > t_end:
                    break
                a = seq[k]
                b = seq[k + 1]
                d = seg_delta(seq, F, C, k, k + 2, (b, a), -EPS)
                if d is not None and d < -EPS:
                    s2 = seq[:k] + [b, a] + seq[k + 2:]
                    r3 = build(s2)
                    if r3 is not None:
                        seq = s2
                        F, C, tot = r3
                        improved = True
                k += 1
        return seq, F, C, tot

    def construct(order):
        seq = []
        F = []
        C = []
        tot = 0.0
        for j in order:
            if time.time() > t_end:
                break
            d, pos = best_insert(j, seq, F, C, rej[j] - EPS, 0.0)
            if pos >= 0:
                seq.insert(pos, j)
                r = build(seq)
                if r is None:
                    del seq[pos]
                else:
                    F, C, tot = r
        return seq, F, C, tot

    holder = {"best": [], "cost": Rall}

    def consider(seq, tot):
        c = total_cost(seq, tot)
        if c < holder["cost"] - EPS:
            holder["best"] = list(seq)
            holder["cost"] = c
        return c

    def run():
        orders = []
        orders.append(sorted(range(n), key=lambda j: -(rej[j] - mode[j])))
        orders.append(sorted(range(n), key=lambda j: (due[j], rel[j])))
        orders.append(sorted(range(n), key=lambda j: (rel[j], due[j])))
        orders.append(sorted(range(n), key=lambda j: -(rej[j] - mode[j]) / max(p[j], 1e-9)))
        best_init = None
        for idx, od in enumerate(orders):
            if idx > 0 and time.time() > t_start + 0.25 * budget:
                break
            s, F, C, tot = construct(od)
            c = consider(s, tot)
            if best_init is None or c < best_init[4]:
                best_init = (s, F, C, tot, c)
        cur, curF, curC, curTot, cur_cost = best_init
        r = local_search(cur)
        if r is not None:
            s, F, C, tot = r
            c = consider(s, tot)
            if c <= cur_cost:
                cur, curF, curC, curTot, cur_cost = s, F, C, tot, c

        best_seq = list(holder["best"])
        best_cost = holder["cost"]
        if best_cost < cur_cost - EPS:
            rb = build(best_seq)
            if rb is not None:
                cur = best_seq
                curF, curC, curTot = rb
                cur_cost = total_cost(cur, curTot)

        avg_rej = Rall / n
        T0 = max(1e-6, 0.08 * avg_rej)
        Tend = T0 * 0.005
        main_end = t_start + budget * 0.92
        t_loop0 = time.time()
        last_ls = t_loop0
        last_imp = t_loop0
        qmax = min(30, max(3, n // 8 + 2))

        while True:
            now = time.time()
            if now >= main_end:
                break
            span = main_end - t_loop0
            frac = (now - t_loop0) / span if span > 1e-9 else 1.0
            if frac > 1.0:
                frac = 1.0
            T = T0 * (Tend / T0) ** frac
            m = len(cur)
            removed = []
            q = 0
            if m > 0:
                q = rng.randint(1, min(m, qmax))
                rr = rng.random()
                if rr < 0.3:
                    idxs = rng.sample(range(m), q)
                elif rr < 0.6:
                    a0 = rng.randint(0, m - q)
                    idxs = list(range(a0, a0 + q))
                elif rr < 0.8:
                    cc = curC
                    cs = cur
                    sc = sorted(range(m), key=lambda i: -(cc[i] - mode[cs[i]]) * (0.5 + rng.random()))
                    idxs = sc[:q]
                else:
                    c0 = rng.randrange(m)
                    fc = fam[cur[c0]]
                    same = [i for i in range(m) if fam[cur[i]] == fc]
                    if len(same) > q:
                        idxs = rng.sample(same, q)
                    else:
                        idxs = same
                iset = set(idxs)
                removed = [cur[i] for i in iset]
                new = [cur[i] for i in range(m) if i not in iset]
            else:
                new = []
            r2 = build(new)
            if r2 is None:
                continue
            F, C, tot = r2
            inn = [False] * n
            for j in cur:
                inn[j] = True
            rejl = [j for j in range(n) if not inn[j]]
            if m > 0:
                ns = min(len(rejl), rng.randint(0, q + 2))
            else:
                ns = min(len(rejl), qmax)
            pool = removed + (rng.sample(rejl, ns) if ns > 0 else [])
            o = rng.random()
            if o < 0.35:
                rng.shuffle(pool)
            elif o < 0.55:
                pool.sort(key=lambda j: -(rej[j] - mode[j]))
            elif o < 0.7:
                pool.sort(key=lambda j: rel[j])
            elif o < 0.85:
                pool.sort(key=lambda j: due[j])
            else:
                pool.sort(key=lambda j: -(rej[j] - mode[j]) / max(p[j], 1e-9))
            blink = 0.0 if rng.random() < 0.6 else rng.choice((0.01, 0.03, 0.08))
            for j in pool:
                d, pos = best_insert(j, new, F, C, rej[j] - EPS, blink)
                if pos >= 0:
                    new.insert(pos, j)
                    r3 = build(new)
                    if r3 is None:
                        del new[pos]
                        continue
                    F, C, tot = r3
            cost = total_cost(new, tot)
            delta = cost - cur_cost
            accept = False
            if delta <= 1e-12:
                accept = True
            else:
                x = delta / T
                if x < 50 and rng.random() < math.exp(-x):
                    accept = True
            if accept:
                cur, curF, curC, curTot, cur_cost = new, F, C, tot, cost
                if cost < best_cost - EPS:
                    best_cost = cost
                    best_seq = list(new)
                    consider(new, tot)
                    last_imp = time.time()
                    if time.time() - last_ls > 0.04 * budget:
                        rl = local_search(new)
                        last_ls = time.time()
                        if rl is not None:
                            s, F2, C2, tot2 = rl
                            c2 = total_cost(s, tot2)
                            consider(s, tot2)
                            if c2 <= cost:
                                cur, curF, curC, curTot, cur_cost = s, F2, C2, tot2, c2
                                if c2 < best_cost:
                                    best_cost = c2
                                    best_seq = list(s)
            if time.time() - last_imp > 0.08 * budget:
                rb = build(best_seq)
                if rb is not None:
                    cur = list(best_seq)
                    curF, curC, curTot = rb
                    cur_cost = total_cost(cur, curTot)
                last_imp = time.time()

        # final polish on best
        if time.time() < t_end:
            rl = local_search(list(holder["best"]))
            if rl is not None:
                s, F2, C2, tot2 = rl
                consider(s, tot2)

    try:
        run()
    except Exception:
        pass

    best = holder["best"]
    if len(set(best)) != len(best) or build(best) is None:
        best = []
    return [ids[j] for j in best]
