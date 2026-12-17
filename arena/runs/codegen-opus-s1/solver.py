"""Heuristic solver: single-machine order acceptance and scheduling with
sequence-dependent family setups, release dates, due dates and deadlines.

Method: greedy best-insertion construction, insertion-based local search
(relocate / reject / insert rejected / block move) and an iterated greedy
(destroy + greedy best-insertion repair) with annealing-style acceptance.
Standard library only.
"""

import math
import random
import time


class _Sol(object):
    __slots__ = ("seq", "fin", "cc", "XR", "SPP", "TC", "cost")

    def __init__(self):
        self.seq = []
        self.fin = []
        self.cc = []
        self.XR = []
        self.SPP = []
        self.TC = []
        self.cost = 0.0

    def copy(self):
        s = _Sol()
        s.seq = self.seq[:]
        s.fin = self.fin[:]
        s.cc = self.cc[:]
        s.XR = self.XR[:]
        s.SPP = self.SPP[:]
        s.TC = self.TC[:]
        s.cost = self.cost
        return s

    def assign(self, o):
        self.seq = o.seq
        self.fin = o.fin
        self.cc = o.cc
        self.XR = o.XR
        self.SPP = o.SPP
        self.TC = o.TC
        self.cost = o.cost


def _nz(v, default):
    return default if v is None else v


def _finalize(inst, best):
    """Independent re-simulation; drops anything that would break a rule."""
    jobs = inst["jobs"]
    n = len(jobs)
    ST = inst["setup_time"]
    f0 = inst.get("initial_family", 0)
    pf = 0 if f0 is None else int(f0)
    t = 0
    out = []
    seen = set()
    for j in best:
        try:
            j = int(j)
        except Exception:
            continue
        if j < 0 or j >= n or j in seen:
            continue
        jb = jobs[j]
        fq = int(jb["family"])
        s = ST[pf][fq]
        r = _nz(jb.get("release"), 0)
        x = r - s
        F = (t if t > x else x) + s + jb["p"]
        dl = jb.get("deadline")
        if dl is not None and F > dl:
            continue
        seen.add(j)
        out.append(jb.get("id", j))
        t = F
        pf = fq
    return out


def solve(inst, time_limit, seed=0):
    t0 = time.perf_counter()
    try:
        tl = float(time_limit)
    except Exception:
        tl = 1.0
    if not (tl > 0.0):
        tl = 1.0
    if tl > 36000.0:
        tl = 36000.0
    budget = 0.88 * tl - 0.1
    if budget < 0.3 * tl:
        budget = 0.3 * tl
    t_end = t0 + budget
    holder = {"best": []}
    try:
        _search(inst, t_end, seed, holder)
    except Exception:
        pass
    try:
        return _finalize(inst, holder.get("best") or [])
    except Exception:
        return []


def _search(inst, t_end, seed, holder):
    perf = time.perf_counter
    rng = random.Random(seed)
    jobs = inst["jobs"]
    n = len(jobs)
    if n == 0:
        return
    INF = float("inf")

    # ------------------------------------------------------------ data
    fam = [int(jb["family"]) for jb in jobs]
    f0 = inst.get("initial_family", 0)
    f0 = 0 if f0 is None else int(f0)
    st_raw = inst.get("setup_time") or []
    sc_raw = inst.get("setup_cost") or []
    nf = max(max(fam), f0) + 1
    nf = max(nf, len(st_raw), len(sc_raw))
    for row in st_raw:
        nf = max(nf, len(row))
    for row in sc_raw:
        nf = max(nf, len(row))
    ST = [[0] * nf for _ in range(nf)]
    SC = [[0.0] * nf for _ in range(nf)]
    for a, row in enumerate(st_raw):
        for b, v in enumerate(row):
            if v is not None:
                ST[a][b] = v
    for a, row in enumerate(sc_raw):
        for b, v in enumerate(row):
            if v is not None:
                SC[a][b] = float(v)

    P = [_nz(jb.get("p"), 0) for jb in jobs]
    R = [_nz(jb.get("release"), 0) for jb in jobs]
    D = [INF if jb.get("due") is None else jb["due"] for jb in jobs]
    W = [float(_nz(jb.get("weight"), 0.0)) for jb in jobs]
    MC = [float(_nz(jb.get("mode_cost"), 0.0)) for jb in jobs]
    RC = [float(_nz(jb.get("reject_cost"), 0.0)) for jb in jobs]
    DL = [INF if jb.get("deadline") is None else jb["deadline"] for jb in jobs]
    MR = [MC[j] - RC[j] for j in range(n)]
    base = sum(RC)
    EPS = 1e-9 * (1.0 + abs(base) + sum(abs(v) for v in MC))

    nonneg = all(v >= 0 for v in P)
    if nonneg:
        for row in ST:
            for v in row:
                if v < 0:
                    nonneg = False
                    break
            if not nonneg:
                break

    # triangle inequality on setup times -> insertion never makes later jobs earlier
    used = sorted(set(fam))
    A = sorted(set(used) | {f0})
    tri = False
    msd = [0.0] * nf
    if nonneg and len(A) * len(used) * len(used) <= 250000:
        tri = True
        for a in A:
            rowa = ST[a]
            for b in used:
                sab = rowa[b]
                rowb = ST[b]
                for c in used:
                    if rowa[c] > sab + rowb[c]:
                        tri = False
                        break
                if not tri:
                    break
            if not tri:
                break
        if tri:
            # minimal setup-cost change caused by inserting a job of family f
            for f in used:
                rowf = SC[f]
                bv = INF
                for a in A:
                    rowa = SC[a]
                    mn = 0.0
                    for c in used:
                        v = rowf[c] - rowa[c]
                        if v < mn:
                            mn = v
                    v = rowa[f] + mn
                    if v < bv:
                        bv = v
                msd[f] = bv

    useful = []
    for j in range(n):
        if R[j] + P[j] > DL[j]:
            continue
        if tri:
            a = R[j] + P[j] - D[j]
            lb = MR[j] + msd[fam[j]] + (W[j] * a if a > 0 else 0.0)
            if lb >= -EPS:
                continue
        useful.append(j)
    if not useful:
        return

    # ------------------------------------------------------------ core
    def rebuild(sol, k, fam=fam, ST=ST, SC=SC, R=R, P=P, D=D, W=W, MR=MR,
                DL=DL, f0=f0, base=base):
        seq = sol.seq
        fin = sol.fin
        cc = sol.cc
        XR = sol.XR
        SPP = sol.SPP
        TC = sol.TC
        if k < 0:
            k = 0
        del fin[k:]
        del cc[k:]
        del XR[k:]
        del SPP[k:]
        del TC[k:]
        if k > 0:
            t = fin[k - 1]
            pf = fam[seq[k - 1]]
        else:
            t = 0
            pf = f0
        dropped = None
        i = k
        m = len(seq)
        while i < m:
            q = seq[i]
            fq = fam[q]
            s = ST[pf][fq]
            x = R[q] - s
            F = (t if t > x else x) + s + P[q]
            if F > DL[q]:
                del seq[i]
                m -= 1
                if dropped is None:
                    dropped = []
                dropped.append(q)
                continue
            a = F - D[q]
            tcst = W[q] * a if a > 0 else 0.0
            fin.append(F)
            cc.append(MR[q] + SC[pf][fq] + tcst)
            XR.append(x)
            SPP.append(s + P[q])
            TC.append(tcst)
            t = F
            pf = fq
            i += 1
        sol.cost = base + sum(cc)
        return dropped

    def new_sol(seq):
        s = _Sol()
        s.seq = list(seq)
        rebuild(s, 0)
        return s

    def without(sol, i, L=1):
        s = _Sol()
        s.seq = sol.seq[:i] + sol.seq[i + L:]
        s.fin = sol.fin[:i]
        s.cc = sol.cc[:i]
        s.XR = sol.XR[:i]
        s.SPP = sol.SPP[:i]
        s.TC = sol.TC[:i]
        dropped = rebuild(s, i)
        return s, dropped

    def delta_remove(sol, i, fam=fam, ST=ST, SC=SC, R=R, P=P, D=D, W=W,
                     MR=MR, DL=DL, f0=f0):
        seq = sol.seq
        fin = sol.fin
        cc = sol.cc
        m = len(seq)
        if i > 0:
            t = fin[i - 1]
            pf = fam[seq[i - 1]]
        else:
            t = 0
            pf = f0
        delta = -cc[i]
        k = i + 1
        if k < m:
            q = seq[k]
            fq = fam[q]
            s = ST[pf][fq]
            x = R[q] - s
            F = (t if t > x else x) + s + P[q]
            if F > DL[q]:
                return None
            a = F - D[q]
            delta += MR[q] + SC[pf][fq] + (W[q] * a if a > 0 else 0.0) - cc[k]
            if F != fin[k]:
                XR = sol.XR
                SPP = sol.SPP
                TC = sol.TC
                tc = F
                k += 1
                while k < m:
                    x = XR[k]
                    F = (tc if tc > x else x) + SPP[k]
                    if F == fin[k]:
                        break
                    q = seq[k]
                    if F > DL[q]:
                        return None
                    a = F - D[q]
                    delta += (W[q] * a if a > 0 else 0.0) - TC[k]
                    tc = F
                    k += 1
        return delta

    def best_insert(j, sol, bound, fam=fam, ST=ST, SC=SC, R=R, P=P, D=D,
                    W=W, MR=MR, DL=DL, f0=f0, tri=tri, msd=msd, dlb=nonneg,
                    perf=perf, t_end=t_end):
        seq = sol.seq
        fin = sol.fin
        cc = sol.cc
        XR = sol.XR
        SPP = sol.SPP
        TC = sol.TC
        m = len(seq)
        fj = fam[j]
        pj = P[j]
        rj = R[j]
        dj = D[j]
        wj = W[j]
        dlj = DL[j]
        mrj = MR[j]
        lb0 = mrj + msd[fj]
        STfj = ST[fj]
        SCfj = SC[fj]
        best = bound
        bestk = -1
        t = 0
        pf = f0
        for k in range(m + 1):
            if k:
                t = fin[k - 1]
                pf = fam[seq[k - 1]]
                if not (k & 31) and perf() > t_end:
                    break
            if dlb and t + pj > dlj:
                break
            if tri:
                a = t + pj - dj
                if a > 0:
                    if lb0 + wj * a >= best:
                        break
                elif lb0 >= best:
                    break
            s = ST[pf][fj]
            x = rj - s
            F = (t if t > x else x) + s + pj
            if F > dlj:
                continue
            a = F - dj
            delta = mrj + SC[pf][fj] + (wj * a if a > 0 else 0.0)
            if k < m:
                q = seq[k]
                fq = fam[q]
                s = STfj[fq]
                x = R[q] - s
                Fq = (F if F > x else x) + s + P[q]
                if Fq > DL[q]:
                    continue
                a = Fq - D[q]
                delta += MR[q] + SCfj[fq] + (W[q] * a if a > 0 else 0.0) - cc[k]
                fo = fin[k]
                if Fq != fo:
                    if Fq > fo and delta >= best:
                        continue
                    tc = Fq
                    i = k + 1
                    ok = True
                    while i < m:
                        x = XR[i]
                        Fq = (tc if tc > x else x) + SPP[i]
                        fo = fin[i]
                        if Fq == fo:
                            break
                        q = seq[i]
                        if Fq > DL[q]:
                            ok = False
                            break
                        a = Fq - D[q]
                        delta += (W[q] * a if a > 0 else 0.0) - TC[i]
                        if Fq > fo and delta >= best:
                            ok = False
                            break
                        tc = Fq
                        i += 1
                    if not ok:
                        continue
            if delta < best:
                best = delta
                bestk = k
        return best, bestk

    def best_insert_block(blk, sol, bound, fam=fam, ST=ST, SC=SC, R=R, P=P,
                          D=D, W=W, MR=MR, DL=DL, f0=f0, dlb=nonneg,
                          perf=perf, t_end=t_end):
        seq = sol.seq
        fin = sol.fin
        cc = sol.cc
        XR = sol.XR
        SPP = sol.SPP
        TC = sol.TC
        m = len(seq)
        b0 = blk[0]
        p0 = P[b0]
        dl0 = DL[b0]
        best = bound
        bestk = -1
        t = 0
        pf = f0
        for k in range(m + 1):
            if k:
                t = fin[k - 1]
                pf = fam[seq[k - 1]]
                if not (k & 31) and perf() > t_end:
                    break
            if dlb and t + p0 > dl0:
                break
            tc = t
            pc = pf
            delta = 0.0
            ok = True
            for q in blk:
                fq = fam[q]
                s = ST[pc][fq]
                x = R[q] - s
                F = (tc if tc > x else x) + s + P[q]
                if F > DL[q]:
                    ok = False
                    break
                a = F - D[q]
                delta += MR[q] + SC[pc][fq] + (W[q] * a if a > 0 else 0.0)
                tc = F
                pc = fq
            if not ok:
                continue
            if k < m:
                q = seq[k]
                fq = fam[q]
                s = ST[pc][fq]
                x = R[q] - s
                Fq = (tc if tc > x else x) + s + P[q]
                if Fq > DL[q]:
                    continue
                a = Fq - D[q]
                delta += MR[q] + SC[pc][fq] + (W[q] * a if a > 0 else 0.0) - cc[k]
                fo = fin[k]
                if Fq != fo:
                    if Fq > fo and delta >= best:
                        continue
                    tc = Fq
                    i = k + 1
                    while i < m:
                        x = XR[i]
                        Fq = (tc if tc > x else x) + SPP[i]
                        fo = fin[i]
                        if Fq == fo:
                            break
                        q = seq[i]
                        if Fq > DL[q]:
                            ok = False
                            break
                        a = Fq - D[q]
                        delta += (W[q] * a if a > 0 else 0.0) - TC[i]
                        if Fq > fo and delta >= best:
                            ok = False
                            break
                        tc = Fq
                        i += 1
                    if not ok:
                        continue
            if delta < best:
                best = delta
                bestk = k
        return best, bestk

    # ------------------------------------------------------------ local search
    def ls_remove(sol):
        improved = False
        i = 0
        while i < len(sol.seq):
            if perf() > t_end:
                break
            dr = delta_remove(sol, i)
            if dr is not None and dr < -EPS:
                s2, _dd = without(sol, i)
                if s2.cost < sol.cost - 0.5 * EPS:
                    sol.assign(s2)
                    improved = True
                    continue
            i += 1
        return improved

    def ls_relocate(sol, order):
        improved = False
        for j in order:
            if perf() > t_end:
                break
            try:
                i = sol.seq.index(j)
            except ValueError:
                continue
            s2, _dd = without(sol, i)
            dr = s2.cost - sol.cost
            if dr < 0.0:
                bound = -EPS
            else:
                bound = -dr - EPS
            bi, k = best_insert(j, s2, bound)
            if k >= 0:
                s2.seq.insert(k, j)
                rebuild(s2, k)
                if s2.cost < sol.cost - 0.5 * EPS:
                    sol.assign(s2)
                    improved = True
            elif dr < -EPS:
                sol.assign(s2)
                improved = True
        return improved

    def ls_insert(sol, cands):
        improved = False
        for j in cands:
            if perf() > t_end:
                break
            bi, k = best_insert(j, sol, -EPS)
            if k >= 0:
                s2 = sol.copy()
                s2.seq.insert(k, j)
                rebuild(s2, k)
                if s2.cost < sol.cost - 0.5 * EPS:
                    sol.assign(s2)
                    improved = True
        return improved

    def ls_block(sol, L=2):
        improved = False
        i = 0
        while i + L <= len(sol.seq):
            if perf() > t_end:
                break
            blk = sol.seq[i:i + L]
            s2, _dd = without(sol, i, L)
            dr = s2.cost - sol.cost
            bi, k = best_insert_block(blk, s2, -dr - EPS)
            if k >= 0:
                s2.seq[k:k] = blk
                rebuild(s2, k)
                if s2.cost < sol.cost - 0.5 * EPS:
                    sol.assign(s2)
                    improved = True
            i += 1
        return improved

    def full_ls(sol):
        while perf() < t_end:
            imp = False
            order = sol.seq[:]
            rng.shuffle(order)
            if ls_relocate(sol, order):
                imp = True
            inS = set(sol.seq)
            rej = [j for j in useful if j not in inS]
            rng.shuffle(rej)
            if ls_insert(sol, rej):
                imp = True
            if not imp:
                if ls_block(sol, 2):
                    imp = True
            if not imp:
                break

    # ------------------------------------------------------------ incumbent
    best_box = [new_sol([])]
    holder["best"] = []

    def consider(s):
        if s.cost < best_box[0].cost - 0.5 * EPS:
            nb = s.copy()
            best_box[0] = nb
            holder["best"] = nb.seq[:]
            return True
        return False

    def construct(order):
        s = new_sol([])
        for j in order:
            if perf() > t_end:
                break
            bi, k = best_insert(j, s, -EPS)
            if k >= 0:
                s.seq.insert(k, j)
                rebuild(s, k)
        return s

    # ------------------------------------------------------------ construction
    orders = [
        sorted(useful, key=lambda j: MR[j] / (P[j] + 1.0)),
        sorted(useful, key=lambda j: MR[j]),
        sorted(useful, key=lambda j: (D[j], MR[j])),
    ]
    cur = None
    for od in orders:
        tc0 = perf()
        if tc0 > t_end:
            break
        s = construct(od)
        consider(s)
        if cur is None or s.cost < cur.cost:
            cur = s
        el = perf() - tc0
        if el * 4.0 > t_end - perf():
            break
    if cur is None:
        return

    t1 = perf()
    full_ls(cur)
    fl_ema = perf() - t1
    consider(cur)

    # ------------------------------------------------------------ iterated greedy
    gains = [-MR[j] for j in useful if MR[j] < 0.0]
    if gains:
        avg_gain = sum(gains) / len(gains)
    else:
        avg_gain = base / n if base > 0 else 1.0
    if not (avg_gain > 0.0):
        avg_gain = 1.0
    T0 = 0.03 * avg_gain
    t_ig0 = perf()
    span_ig = max(1e-6, t_end - t_ig0)
    last_imp = t_ig0

    while True:
        if perf() >= t_end:
            break
        new = cur.copy()
        seq = new.seq
        m = len(seq)
        removed = []
        d = 0
        tlo = 0
        thi = 0
        if m > 0:
            dcap = min(m, max(2, min(10, 3 + m // 20)))
            if dcap >= 2:
                d = rng.randint(2, dcap)
            else:
                d = 1
            u = rng.random()
            if u < 0.35 or m <= d:
                pos = rng.sample(range(m), d)
            elif u < 0.65:
                s0 = rng.randrange(0, m - d + 1)
                pos = list(range(s0, s0 + d))
            elif u < 0.85:
                wdw = min(m, 3 * d)
                s0 = rng.randrange(0, m - wdw + 1)
                pos = rng.sample(range(s0, s0 + wdw), d)
            else:
                TCc = cur.TC
                noise = 0.5 * avg_gain
                rr = rng.random
                pos = sorted(range(m), key=lambda i: -(TCc[i] + rr() * noise))[:d]
            pos.sort()
            pmin = pos[0]
            pmax = pos[-1]
            tlo = cur.fin[pmin - 1] if pmin > 0 else 0
            thi = cur.fin[pmax]
            for p_ in reversed(pos):
                removed.append(seq[p_])
                del seq[p_]
            dropped = rebuild(new, pmin)
            if dropped:
                removed.extend(dropped)

        inS = set(new.seq)
        remset = set(removed)
        pool = [j for j in useful if j not in inS and j not in remset]
        extras = []
        if pool:
            if m > 0:
                hi = min(len(pool), max(1, d))
                ne = rng.randint(0, hi)
            else:
                hi = min(len(pool), 5)
                ne = rng.randint(1, hi)
            if ne > 0:
                if m > 0 and rng.random() < 0.6:
                    spanr = float(thi - tlo) if thi > tlo else 1.0
                    rr = rng.random
                    th_ = thi
                    tl_ = tlo
                    pool.sort(key=lambda j: max(0, R[j] - th_) + max(0, tl_ - D[j]) + rr() * spanr)
                    extras = pool[:ne]
                else:
                    extras = rng.sample(pool, ne)

        cands = removed + extras
        u = rng.random()
        if u < 0.5:
            rng.shuffle(cands)
        elif u < 0.75:
            cands.sort(key=lambda j: MR[j])
        else:
            cands.sort(key=lambda j: D[j])
        for j in cands:
            if perf() > t_end:
                break
            bi, k = best_insert(j, new, -EPS)
            if k >= 0:
                new.seq.insert(k, j)
                rebuild(new, k)

        ls_remove(new)
        inS = set(new.seq)
        ins = [j for j in cands if j in inS]
        rng.shuffle(ins)
        ls_relocate(new, ins)
        inS = set(new.seq)
        outs = [j for j in cands if j not in inS]
        ls_insert(new, outs)

        did_full = False
        if fl_ema * 50.0 < t_end - perf():
            t1 = perf()
            full_ls(new)
            fl_ema = 0.8 * fl_ema + 0.2 * (perf() - t1)
            did_full = True
        if not did_full:
            bc = best_box[0].cost
            if new.cost < bc - 0.5 * EPS or (new.cost < bc + 0.05 * avg_gain and rng.random() < 0.2):
                t1 = perf()
                full_ls(new)
                fl_ema = 0.8 * fl_ema + 0.2 * (perf() - t1)
        if consider(new):
            last_imp = perf()

        diff = new.cost - cur.cost
        frac = (perf() - t_ig0) / span_ig
        T = T0 * (1.0 - frac)
        if diff <= 0.0:
            cur = new
        elif T > 0.0:
            ex = -diff / T
            if ex > -40.0 and rng.random() < math.exp(ex):
                cur = new
        if perf() - last_imp > 0.2 * span_ig:
            cur = best_box[0].copy()
            last_imp = perf()
