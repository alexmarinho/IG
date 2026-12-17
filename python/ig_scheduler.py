#!/usr/bin/env python3
"""Iterated Greedy for scheduling with rejection (OAS / MaScLib).

The 2015 algorithm in one file with no dependencies: incremental evaluation
(an edit re-times only the jobs after it, and stops at the first idle gap that
absorbs the change) over plain lists. The objective and the parser are the
Rust engine's in ``engine/``: cost = setup cost + mode cost + weighted
tardiness (each job as early as possible) for scheduled jobs, plus the
rejection costs; money is kept in integer deci-units (x10) because the data
has fractional tardiness weights.

Command line (installed by the package as ``ig-solve``):

    ig-solve masclib/NCOS_31.csv --seconds 5

From a checkout (adds the benchmark validation harness):

    python python/ig_scheduler.py solve masclib/NCOS_31.csv --seconds 5
    python python/ig_scheduler.py validate masclib benchmark.json --seconds 2

As a library:

    from ig_scheduler import Instance, solve

    inst = Instance.parse("masclib/NCOS_31.csv")
    result = solve(inst, seconds=5.0)
    print(result.best_cost, result.order)
"""
from __future__ import annotations

import random
import time
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from pathlib import Path

__version__ = "1.1.0"

__all__ = ["Instance", "Job", "Result", "State", "main", "solve"]

#: A custom destroy operator: ``(state, d, rng) -> scheduled job ids to remove``.
DestroyFn = Callable[["State", int, random.Random], Iterable[int]]


# ---------------------------------------------------------------- instance


@dataclass(frozen=True, slots=True)
class Job:
    """One activity of an instance. Money fields are deci-units (x10)."""

    id: int
    fam: int      # setup-state family
    p: int        # processing time
    rel: int      # release date (START_MIN)
    due: int
    w: int        # tardiness weight, deci-units
    mode: int     # mode cost, deci-units
    rej: int      # rejection (unperformed) cost, deci-units
    end_max: int  # hard completion deadline


#: Setup matrices are dense, so a file naming an absurd setup state is refused
#: rather than allowed to exhaust memory. The shipped instances use at most 11.
MAX_STATES = 1024

#: ``END_MAX`` when a file gives none: a deadline that never binds.
NO_DEADLINE = 2**60

_I64 = 2**63 - 1


def _fixed_point(text: str, scale: int) -> int | None:
    """Read a plain decimal (``-12``, ``7.5``, ``0.80``) as the integer
    ``value * 10**scale``, exactly, without going through a float. None when
    the text is not a plain decimal, has more than `scale` significant decimal
    places, or does not fit in 64 bits (the Rust engine's limit)."""
    negative = text.startswith("-")
    digits = text[1:] if text[:1] in "+-" else text
    whole, _, fraction = digits.partition(".")
    if not whole and not fraction:
        return None
    if not all(c in "0123456789" for c in whole + fraction):
        return None
    fraction = fraction.rstrip("0")
    if len(fraction) > scale:
        return None
    value = int(whole + fraction or "0") * 10 ** (scale - len(fraction))
    if value > _I64:
        return None
    return -value if negative else value


class _Row:
    """One data row of a section, with typed access to its cells by column
    name. Error messages match the Rust parser's."""

    __slots__ = ("_cells", "_columns", "line", "section")

    def __init__(self, section: str, line: int, columns: list[str], cells: list[str]) -> None:
        self.section = section
        self.line = line
        self._columns = columns
        self._cells = cells

    def cell(self, column: str) -> str | None:
        """The cell under `column`; None when the section has no such column,
        the row is shorter than its header, or the cell is empty. The first
        column of that name wins."""
        try:
            at = self._columns.index(column)
        except ValueError:
            return None
        value = self._cells[at] if at < len(self._cells) else ""
        return value or None

    def refuse(self, why: str) -> ValueError:
        return ValueError(f"line {self.line}: {self.section} row: {why}")

    def _bad(self, column: str, value: object, expected: str) -> ValueError:
        shown = f'"{value}"' if isinstance(value, str) else value
        return ValueError(f"line {self.line}: {self.section}.{column} is {shown}, expected {expected}")

    def int(self, column: str) -> int | None:
        """An integer field (a time). ``7`` and ``7.0`` are 7; ``7.5`` is an error."""
        v = self.cell(column)
        if v is None:
            return None
        value = _fixed_point(v, 0)
        if value is None:
            raise self._bad(column, v, "an integer")
        return value

    def duration(self, column: str) -> int:
        """A processing or setup time: an integer that cannot be negative."""
        t = self.int(column) or 0
        if t < 0:
            raise self._bad(column, str(t), "a non-negative time")
        return t

    def index(self, column: str) -> int | None:
        """An activity id or a setup state: a non-negative integer."""
        v = self.int(column)
        if v is not None and v < 0:
            raise self._bad(column, str(v), "a non-negative integer")
        return v

    def require_index(self, column: str) -> int:
        v = self.index(column)
        if v is None:
            raise self.refuse(f"no {column}")
        return v

    def deci(self, column: str) -> int | None:
        """A money field in deci-units: ``0.8`` is 8, ``150`` is 1500, and
        ``0.25`` is an error because it cannot be represented."""
        v = self.cell(column)
        if v is None:
            return None
        value = _fixed_point(v, 1)
        if value is None:
            raise self._bad(column, v, "a number with at most one decimal place")
        return value


@dataclass(slots=True)
class Instance:
    """A parsed single-machine MaScLib instance (see ``masclib/README.md``)."""

    name: str
    jobs: list[Job]
    n_states: int
    init_state: int
    setup_t: list[list[int]]  # [from][to] time
    setup_c: list[list[int]]  # [from][to] cost, deci-units

    @property
    def n(self) -> int:
        """Number of jobs."""
        return len(self.jobs)

    @classmethod
    def parse(cls, path: str | Path) -> Instance:
        """Parse a MaScLib CSV file; the instance name falls back to the file
        stem. A malformed file raises ValueError naming the file and line."""
        path = Path(path)
        text = path.read_text(encoding="utf-8")
        try:
            return cls.parse_text(text, path.stem)
        except ValueError as exc:
            raise ValueError(f"{path}: {exc}") from None

    @classmethod
    def parse_text(cls, text: str, fallback_name: str = "?") -> Instance:
        """Parse MaScLib CSV text, exactly as the Rust engine does.

        A file is a set of sections. A ``SECTION|NAMES,COL,...`` header row
        declares a section's columns, then ``SECTION,value,...`` rows follow;
        values are looked up by column name. A column that is absent takes its
        default. Times are integers; money is kept in deci-units (x10). The
        parser raises ValueError, with the line number, rather than guess: more
        than one machine, mode or due date per activity, a number it cannot
        read, a fractional time, a cost finer than 0.1, or no jobs at all.
        """
        name = ""
        headers: dict[str, list[str]] = {}
        machines = 0
        init_state = 0
        fams: dict[int, int] = {}
        dues: dict[int, tuple[int, int]] = {}
        modes: dict[int, tuple[int, int, int, int, int]] = {}
        setups: list[tuple[int, int, int, int]] = []

        lines = text.lstrip("\ufeff").split("\n")
        if lines and lines[-1] == "":
            lines.pop()
        for number, raw in enumerate(lines, start=1):
            line = raw.strip()
            if not line:
                continue
            cells = [c.strip() for c in line.split(",")]
            tag, cells = cells[0], cells[1:]
            if "|" in tag:
                section, kind = tag.split("|", 1)
                if kind == "NAMES":
                    headers[section] = cells
                continue

            row = _Row(tag, number, headers.get(tag, []), cells)
            if tag == "MODEL":
                name = row.cell("NAME") or name
            elif tag == "RESOURCE":
                machines += 1
                if machines > 1:
                    raise ValueError(
                        "multi-resource (multi-machine) instances are not supported yet; "
                        "this parser would silently collapse them to a wrong single-machine instance")
                capacity = row.int("CAPACITY")
                if capacity is not None and capacity != 1:
                    raise row.refuse("a machine with CAPACITY other than 1 is not supported")
                init_state = row.index("INITIAL_SETUP_STATE") or 0
            elif tag == "ACTIVITY":
                jid = row.require_index("ACTIVITY_ID")
                fam = row.index("SETUP_STATE") or 0
                if jid in fams:
                    raise row.refuse("a second ACTIVITY row for the same activity")
                fams[jid] = fam
            elif tag == "SETUP_MATRIX":
                setups.append((row.require_index("FROM_STATE"), row.require_index("TO_STATE"),
                               row.duration("SETUP_TIME"), row.deci("SETUP_COST") or 0))
            elif tag == "DUE_DATE":
                jid = row.require_index("ACTIVITY_ID")
                due = (row.int("DUE_TIME") or 0, row.deci("TARDINESS_VARIABLE_COST") or 0)
                row.deci("EARLINESS_VARIABLE_COST")  # checked, but not part of the objective
                if jid in dues:
                    raise row.refuse("several DUE_DATE rows for one activity are not supported; "
                                     "the last row would silently win")
                dues[jid] = due
            elif tag == "MODE":
                jid = row.require_index("ACTIVITY_ID")
                end_max = row.int("END_MAX")
                mode = (row.deci("MODE_COST") or 0, row.duration("PROCESSING_TIME"),
                        row.int("START_MIN") or 0, NO_DEADLINE if end_max is None else end_max,
                        row.deci("UNPERFORMED_COST") or 0)
                if jid in modes:
                    raise ValueError(
                        "multiple MODE rows for one activity (machine-choice instances) are not "
                        "supported yet; the last row would silently win")
                modes[jid] = mode

        if not modes:
            raise ValueError("no MODE rows: this is not a MaScLib instance, or it has no jobs")

        jobs = []
        for jid in sorted(modes):
            mode, p, rel, end_max, rej = modes[jid]
            # an activity with no due date is never late: due at its deadline, weight 0
            due, w = dues.get(jid, (end_max, 0))
            jobs.append(Job(jid, fams.get(jid, 0), p, rel, due, w, mode, rej, end_max))

        # Every state anything refers to gets a row and a column, so a family
        # the matrix never mentions still indexes inside it (at zero setup).
        n_states = 1 + max([max(f, t) for f, t, _, _ in setups]
                           + [j.fam for j in jobs] + [init_state])
        if n_states > MAX_STATES:
            raise ValueError(f"setup state {n_states - 1} is out of range "
                             f"(at most {MAX_STATES} states are supported)")
        setup_t = [[0] * n_states for _ in range(n_states)]
        setup_c = [[0] * n_states for _ in range(n_states)]
        for f, t, stime, scost in setups:
            setup_t[f][t] = stime
            setup_c[f][t] = scost
        return cls(name or fallback_name, jobs, n_states, init_state, setup_t, setup_c)


# ---------------------------------------------------------------- evaluator


class State:
    """One solution: sequence Pi + rejected set Omega, with cached finish times
    and cumulative costs so a candidate edit is evaluated in O(k) — k = jobs
    until the shift is absorbed by an idle gap. All costs are deci-units."""

    __slots__ = ("cum", "fin", "in_seq", "inst", "order", "perf_cost", "rej_cost")

    def __init__(self, inst: Instance) -> None:
        self.inst = inst
        self.order: list[int] = []              # scheduled job ids, in sequence
        self.in_seq: list[bool] = [False] * inst.n
        self.fin: list[int] = []                # finish time per position
        self.cum: list[int] = []                # cumulative performed cost per position
        self.perf_cost = 0
        self.rej_cost = sum(j.rej for j in inst.jobs)

    def total(self) -> int:
        """Total cost (performed + rejected), deci-units."""
        return self.perf_cost + self.rej_cost

    def rejected(self) -> list[int]:
        """Job ids currently not in the sequence."""
        in_seq = self.in_seq
        return [j for j in range(self.inst.n) if not in_seq[j]]

    def clone_from(self, other: State) -> None:
        """Become a copy of `other` (shares only the immutable instance)."""
        self.order = other.order[:]
        self.in_seq = other.in_seq[:]
        self.fin = other.fin[:]
        self.cum = other.cum[:]
        self.perf_cost = other.perf_cost
        self.rej_cost = other.rej_cost

    def rebuild(self) -> None:
        """Recompute finish times and cumulative costs from scratch."""
        inst = self.inst
        jobs, setup_t, setup_c = inst.jobs, inst.setup_t, inst.setup_c
        fin: list[int] = []
        cum: list[int] = []
        t, state, total = 0, inst.init_state, 0
        for jid in self.order:
            j = jobs[jid]
            stime = setup_t[state][j.fam]
            rel_s = j.rel - stime
            f = (t if t > rel_s else rel_s) + stime + j.p
            td = f - j.due
            total += setup_c[state][j.fam] + j.mode + (td * j.w if td > 0 else 0)
            fin.append(f)
            cum.append(total)
            t, state = f, j.fam
        self.fin, self.cum, self.perf_cost = fin, cum, total

    def _rebuild_feasible(self) -> None:
        """Like `rebuild`, but reject every job that would finish after its
        hard deadline, so that what is left is feasible. Removing jobs can
        delay the ones after them when a direct setup takes longer than the
        detour through the removed job's family."""
        inst = self.inst
        jobs, setup_t, setup_c = inst.jobs, inst.setup_t, inst.setup_c
        kept: list[int] = []
        fin: list[int] = []
        cum: list[int] = []
        t, state, total = 0, inst.init_state, 0
        for jid in self.order:
            j = jobs[jid]
            stime = setup_t[state][j.fam]
            rel_s = j.rel - stime
            f = (t if t > rel_s else rel_s) + stime + j.p
            if f > j.end_max:
                self.in_seq[jid] = False
                self.rej_cost += j.rej
                continue
            td = f - j.due
            total += setup_c[state][j.fam] + j.mode + (td * j.w if td > 0 else 0)
            kept.append(jid)
            fin.append(f)
            cum.append(total)
            t, state = f, j.fam
        self.order, self.fin, self.cum, self.perf_cost = kept, fin, cum, total

    def _before(self, pos: int) -> tuple[int, int]:
        """(finish time, setup state) of the machine just before `pos`."""
        if pos == 0:
            return 0, self.inst.init_state
        return self.fin[pos - 1], self.inst.jobs[self.order[pos - 1]].fam

    def try_insert(self, jid: int, pos: int, cutoff: int | None = None) -> int | None:
        """Total cost after inserting `jid` at `pos`, or None if infeasible.

        With `cutoff`, the walk stops as soon as the cost accumulated so far
        reaches it and returns that partial cost. When no cost term is negative
        the partial cost is a lower bound on the total, so a candidate that
        cannot beat `cutoff` is dropped early; a returned cost below `cutoff`
        is always exact. Pass `cutoff` only on instances without negative
        costs (see `_prune_is_exact`).
        """
        inst = self.inst
        jobs, setup_t, setup_c = inst.jobs, inst.setup_t, inst.setup_c
        order, fin, cum = self.order, self.fin, self.cum
        j = jobs[jid]
        t, state = self._before(pos)
        stime = setup_t[state][j.fam]
        rel_s = j.rel - stime
        f = (t if t > rel_s else rel_s) + stime + j.p
        if f > j.end_max:
            return None
        td = f - j.due
        new = setup_c[state][j.fam] + j.mode + (td * j.w if td > 0 else 0)
        t, state = f, j.fam
        prefix = cum[pos - 1] if pos else 0
        tail = prefix + self.rej_cost - j.rej
        budget = None if cutoff is None else cutoff - tail  # bail once new >= budget
        for i in range(pos, len(order)):
            k = jobs[order[i]]
            stime = setup_t[state][k.fam]
            rel_s = k.rel - stime
            f = (t if t > rel_s else rel_s) + stime + k.p
            if f > k.end_max:
                return None
            td = f - k.due
            new += setup_c[state][k.fam] + k.mode + (td * k.w if td > 0 else 0)
            if budget is not None and new >= budget:  # tail+new >= cutoff: can't win
                return tail + new
            t, state = f, k.fam
            if i > pos and f == fin[i]:  # absorbed by an idle gap
                return tail + new + (self.perf_cost - cum[i])
        return tail + new

    def try_replace(self, jid: int, pos: int, cutoff: int | None = None) -> int | None:
        """Total cost after swapping rejected `jid` with the job at `pos`.

        `cutoff` works as in `try_insert`.
        """
        inst = self.inst
        jobs, setup_t, setup_c = inst.jobs, inst.setup_t, inst.setup_c
        order, fin, cum = self.order, self.fin, self.cum
        out, j = jobs[order[pos]], jobs[jid]
        t, state = self._before(pos)
        stime = setup_t[state][j.fam]
        rel_s = j.rel - stime
        f = (t if t > rel_s else rel_s) + stime + j.p
        if f > j.end_max:
            return None
        td = f - j.due
        new = setup_c[state][j.fam] + j.mode + (td * j.w if td > 0 else 0)
        t, state = f, j.fam
        prefix = cum[pos - 1] if pos else 0
        tail = prefix + self.rej_cost - j.rej + out.rej
        budget = None if cutoff is None else cutoff - tail  # bail once new >= budget
        for i in range(pos + 1, len(order)):
            k = jobs[order[i]]
            stime = setup_t[state][k.fam]
            rel_s = k.rel - stime
            f = (t if t > rel_s else rel_s) + stime + k.p
            if f > k.end_max:
                return None
            td = f - k.due
            new += setup_c[state][k.fam] + k.mode + (td * k.w if td > 0 else 0)
            if budget is not None and new >= budget:  # tail+new >= cutoff: can't win
                return tail + new
            t, state = f, k.fam
            if i > pos + 1 and f == fin[i]:  # absorbed by an idle gap
                return tail + new + (self.perf_cost - cum[i])
        return tail + new

    def insert(self, jid: int, pos: int) -> None:
        """Insert rejected job `jid` at `pos` and rebuild the caches."""
        self.order.insert(pos, jid)
        self.in_seq[jid] = True
        self.rej_cost -= self.inst.jobs[jid].rej
        self.rebuild()

    def replace(self, jid: int, pos: int) -> None:
        """Swap rejected job `jid` with the scheduled job at `pos` and rebuild."""
        out = self.order[pos]
        self.in_seq[out] = False
        self.rej_cost += self.inst.jobs[out].rej
        self.order[pos] = jid
        self.in_seq[jid] = True
        self.rej_cost -= self.inst.jobs[jid].rej
        self.rebuild()

    def remove_random(self, d: int, rng: random.Random) -> None:
        """Reject up to `d` random scheduled jobs (the Iterated Greedy's
        destruction). A job left late by the removals is rejected too."""
        for _ in range(min(d, len(self.order))):
            jid = self.order.pop(rng.randrange(len(self.order)))
            self.in_seq[jid] = False
            self.rej_cost += self.inst.jobs[jid].rej
        self._rebuild_feasible()

    def remove_jobs(self, jobs: Iterable[int]) -> None:
        """Reject the given scheduled jobs (what a custom destroy operator
        returns). Ids that are not scheduled are ignored. A job left late by
        the removals is rejected too."""
        drop = set(jobs)
        self.order = [j for j in self.order if j not in drop]
        for jid in drop:
            if 0 <= jid < len(self.in_seq) and self.in_seq[jid]:
                self.in_seq[jid] = False
                self.rej_cost += self.inst.jobs[jid].rej
        self._rebuild_feasible()


# ---------------------------------------------------------------- IG


@dataclass(slots=True)
class Result:
    """Outcome of one `solve` run. Costs are in data units (deci / 10)."""

    best_cost: float
    order: list[int]
    rejected: list[int]
    iterations: int
    evaluations: int
    elapsed: float
    log: list[tuple[int, float]] = field(default_factory=list)  # (iteration, cost)


def _prune_is_exact(inst: Instance) -> bool:
    """Whether cutoff pruning gives the same search as no pruning: true when
    no cost term is negative, so that a partial cost is a lower bound. True of
    every shipped instance; the search is the same either way, only slower
    without it."""
    return (all(c >= 0 for row in inst.setup_c for c in row)
            and all(j.mode >= 0 and j.w >= 0 and j.rej >= 0 for j in inst.jobs))


def _construct(s: State, rng: random.Random, prune: bool = False) -> int:
    """Greedy rebuild: insert each pending job at its cheapest feasible position,
    only when that beats staying rejected. Returns candidate evaluations done.

    When `prune` is set (a non-negative-cost instance) two exact prunings fire:
    the inner lower-bound bail inside `try_insert`, and an outer position break —
    once the fixed prefix cost ``cum[pos-1]`` reaches the best candidate found so
    far, no later position can win (``cum`` is non-decreasing). Skipped positions
    are credited to `evals` so the reported count is identical to the full scan.
    """
    evals = 0
    pend = s.rejected()
    rng.shuffle(pend)
    for jid in pend:
        best_pos, best_cost = -1, s.total()
        cutoff = best_cost if prune else None
        npos = len(s.order) + 1
        cum = s.cum
        for pos in range(npos):
            if cutoff is not None and pos and cum[pos - 1] >= best_cost:
                evals += npos - pos  # no later position can beat best_cost
                break
            evals += 1
            c = s.try_insert(jid, pos, cutoff)
            if c is not None and c < best_cost:
                best_pos, best_cost = pos, c
                cutoff = best_cost
        if best_pos >= 0:
            s.insert(jid, best_pos)
    return evals


def _permute(s: State, rng: random.Random, prune: bool = False) -> int:
    """Swap pass: try exchanging each rejected job with each scheduled one,
    keeping the cheapest improving swap. Returns candidate evaluations done.
    With `prune`, `try_replace` bails early via the same exact lower bound."""
    evals = 0
    pend = s.rejected()
    rng.shuffle(pend)
    for jid in pend:
        best_pos, best_cost = -1, s.total()
        cutoff = best_cost if prune else None
        for pos in range(len(s.order)):
            evals += 1
            c = s.try_replace(jid, pos, cutoff)
            if c is not None and c < best_cost:
                best_pos, best_cost = pos, c
                cutoff = best_cost
        if best_pos >= 0:
            s.replace(jid, best_pos)
    return evals


def solve(inst: Instance, *, seconds: float = 5.0, d: int = 2,
          accept: str = "current", permute: bool = True,
          target: float | None = None, seed: int = 1,
          max_iters: int | None = None,
          destroy_fn: DestroyFn | None = None) -> Result:
    """Run the Iterated Greedy for `seconds` (or `max_iters`, or until `target`).

    Args:
        inst: the parsed instance.
        seconds: wall-clock budget (ignored when `max_iters` is given).
        d: jobs removed per destruction step.
        accept: ``"current"`` (accept the new schedule, classic IG walk) or
            ``"best"`` (restart each iteration from the incumbent).
        permute: run the scheduled/rejected swap pass after each rebuild.
        target: stop early once the best cost (data units) reaches this value.
        seed: RNG seed; runs with `max_iters` are fully deterministic.
        max_iters: iteration budget replacing the time budget.
        destroy_fn: ``(state, d, rng) -> list[int]`` optionally replaces random
            destruction with a custom operator returning the scheduled job ids
            to remove — the hook the LLM heuristic factory (``factory/``) evolves.
    """
    rng = random.Random(seed)
    t0 = time.perf_counter()
    target_deci = None if target is None else round(target * 10)

    if accept not in ("current", "best"):
        raise ValueError(f'accept must be "current" or "best", not {accept!r}')
    prune = _prune_is_exact(inst)

    cur = State(inst)
    evals = _construct(cur, rng, prune)
    if permute:
        evals += _permute(cur, rng, prune)
    best = State(inst)
    best.clone_from(cur)
    iters = 0
    log = [(0, best.total() / 10)]

    while (max_iters is None and time.perf_counter() - t0 < seconds) or \
          (max_iters is not None and iters < max_iters):
        if target_deci is not None and best.total() <= target_deci:
            break
        iters += 1
        if accept == "best":
            cur.clone_from(best)
        if destroy_fn is None:
            cur.remove_random(d, rng)
        else:
            cur.remove_jobs(destroy_fn(cur, d, rng))
        evals += _construct(cur, rng, prune)
        if permute:
            evals += _permute(cur, rng, prune)
        if cur.total() < best.total():
            best.clone_from(cur)
            log.append((iters, best.total() / 10))

    return Result(best.total() / 10, best.order[:], best.rejected(),
                  iters, evals, time.perf_counter() - t0, log)


# ---------------------------------------------------------------- CLI


def _cost(value: float) -> str:
    """A cost in data units as the Rust CLI prints it: `800`, `25961.1`,
    never in exponent notation."""
    return f"{value:.1f}".removesuffix(".0")


def _print_solution(inst: Instance, r: Result) -> None:
    """Two-line solve report, mirroring the Rust CLI's output style."""
    rate = r.evaluations / max(r.elapsed, 1e-9) / 1e3
    print(f"{inst.name}: n={inst.n} best={_cost(r.best_cost)} iters={r.iterations} "
          f"evals={r.evaluations} ({rate:.0f}k evals/s) t={r.elapsed:.2f}s")
    print(f"  performed {len(r.order)} / rejected {len(r.rejected)}")


def _positive_int(text: str) -> int:
    value = int(text)
    if value < 1:
        raise ValueError(text)
    return value


def _search_options(ap, default_seconds: float) -> None:
    """The options `solve` and `validate` share."""
    ap.add_argument("--seconds", type=float, default=default_seconds,
                    help=f"time budget per run (default: {default_seconds:g})")
    ap.add_argument("--d", type=_positive_int, default=2, help="jobs removed per destruction (default: 2)")
    ap.add_argument("--accept", choices=["current", "best"], default="current",
                    help="where each iteration starts from (default: current)")
    ap.add_argument("--no-permute", action="store_true", help="skip the swap pass")
    ap.add_argument("--seed", type=int, default=1, help="random seed (default: 1)")


def _solve_one(args) -> None:
    try:
        inst = Instance.parse(args.instance)
    except (OSError, ValueError) as exc:
        raise SystemExit(f"error: {exc}") from None
    r = solve(inst, seconds=args.seconds, d=args.d, accept=args.accept,
              permute=not args.no_permute, target=args.target, seed=args.seed)
    if getattr(args, "quiet", False):
        print(_cost(r.best_cost))
    else:
        _print_solution(inst, r)


def main(argv: list[str] | None = None) -> None:
    """Console entry point (``ig-solve``): solve one MaScLib CSV instance."""
    import argparse

    ap = argparse.ArgumentParser(
        prog="ig-solve",
        description="Iterated Greedy for scheduling with rejection (OAS / MaScLib).")
    ap.add_argument("instance", help="path to a MaScLib CSV instance (e.g. masclib/NCOS_01.csv)")
    _search_options(ap, 5.0)
    ap.add_argument("--target", type=float, default=None,
                    help="stop early at this cost, in data units (e.g. the best known)")
    ap.add_argument("--quiet", action="store_true", help="print only the best cost")
    ap.add_argument("--version", action="version", version=f"%(prog)s {__version__}")
    _solve_one(ap.parse_args(argv))


def _cli(argv: list[str] | None = None) -> None:
    """Checkout CLI (``python ig_scheduler.py``): solve, and validate against
    the best-known costs of a benchmark."""
    import argparse
    import json

    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sp = sub.add_parser("solve", help="solve one instance")
    sp.add_argument("instance")
    _search_options(sp, 2.0)
    sp.add_argument("--target", type=float, default=None, help="stop early at this cost, in data units")
    va = sub.add_parser("validate", help="run every instance of a benchmark and compare")
    va.add_argument("masclib_dir")
    va.add_argument("benchmark")
    _search_options(va, 2.0)

    args = ap.parse_args(argv)
    if args.cmd == "solve":
        _solve_one(args)
        return
    try:
        bench = json.loads(Path(args.benchmark).read_text(encoding="utf-8"))
        cases = [(name, bench[name][1]) for name in sorted(bench)]
    except (OSError, ValueError, KeyError, IndexError, TypeError) as exc:
        raise SystemExit(f"error: {args.benchmark}: {exc}") from None
    hits = 0
    for name, best_known in cases:
        try:
            inst = Instance.parse(Path(args.masclib_dir) / f"{name}.csv")
        except (OSError, ValueError) as exc:
            raise SystemExit(f"error: {exc}") from None
        # The 500-job instances are many identical jobs: as in the 2015
        # runs, they get a larger destruction and no swap pass.
        large = inst.n >= 500
        r = solve(inst, seconds=args.seconds, d=50 if large else args.d, accept=args.accept,
                  permute=not (args.no_permute or large), target=best_known, seed=args.seed)
        found = round(r.best_cost * 10)
        gap = 100 * (r.best_cost - best_known) / best_known
        mark = " ✓" if found <= best_known * 10 else ""
        hits += found <= best_known * 10
        print(f"{name:<14} n={inst.n:>3} found={_cost(r.best_cost):>10} "
              f"best2015={best_known:>9} gap={gap:>7.2f}%{mark}")
    print(f"\nmatched-or-beat: {hits}/{len(cases)}")


if __name__ == "__main__":
    _cli()
