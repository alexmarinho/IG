"""Tests of the Python reference. The golden costs mirror engine/tests/golden.rs
and the parser tests mirror engine/src/instance.rs, so the two implementations
read and price the same files the same way.

Run: python python/test_ig_scheduler.py"""
from __future__ import annotations

import io
import random
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from ig_scheduler import NO_DEADLINE, Instance, Job, State, _cli, _cost, _fixed_point, solve  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent

GOLDEN = [
    ("masclib/NCOS_01.csv", [0, 1, 2, 3, 4, 5, 6, 7], 29600),
    ("masclib/NCOS_31.csv", [0, 1, 2, 3, 4, 5, 6, 7, 8, 9], 444400),
    ("masclib/STC_NCOS_31.csv", [5, 1, 9, 3, 7, 0, 12, 20], 670150),
    ("masclib-gpu/GPU_RUSH_60.csv", [3, 1, 4, 5], 69925),
]

# A complete two-job instance with a setup matrix, written the way the
# benchmark files are (the same fixture as the Rust parser tests).
SMALL = """\
ILOG_CSV_FORMAT,6.0
MODEL|NAMES,NAME,START_MIN
MODEL,small,0
RESOURCE|NAMES,RESOURCE_ID,SETUP_MATRIX_ID,INITIAL_SETUP_STATE,CAPACITY,START_MIN
RESOURCE,0,0,1,1,0
ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE,PERFORMED_STATUS
ACTIVITY,0,0,PerformedOrUnperformed
ACTIVITY,1,1,PerformedOrUnperformed
SETUP_MATRIX|NAMES,SETUP_MATRIX_ID,FROM_STATE,TO_STATE,SETUP_TIME,SETUP_COST
SETUP_MATRIX,0,0,1,4,2.5
SETUP_MATRIX,0,1,0,3,1
DUE_DATE|NAMES,ACTIVITY_ID,DUE_TIME,TYPE,EARLINESS_VARIABLE_COST,TARDINESS_VARIABLE_COST
DUE_DATE,0,20,Linear,0.2,0.8
DUE_DATE,1,30,Linear,1,2
MODE|NAMES,ACTIVITY_ID,MODE_ID,RESOURCE_ID,MODE_COST,PROCESSING_TIME,START_MIN,END_MAX,UNPERFORMED_COST
MODE,0,0,0,10,5,0,100,150
MODE,1,0,0,0,7,3,90,80.5
"""


def small_with(old: str, new: str) -> str:
    assert old in SMALL, f"fixture has no {old!r}"
    return SMALL.replace(old, new, 1)


def objective(inst: Instance, order: list[int]) -> int | None:
    """The objective from its definition, or None if a job is late."""
    t, state, cost = 0, inst.init_state, 0
    for jid in order:
        j = inst.jobs[jid]
        f = max(t + inst.setup_t[state][j.fam], j.rel) + j.p
        if f > j.end_max:
            return None
        cost += inst.setup_c[state][j.fam] + j.mode + max(f - j.due, 0) * j.w
        t, state = f, j.fam
    return cost + sum(j.rej for i, j in enumerate(inst.jobs) if i not in order)


class Golden(unittest.TestCase):
    def test_reference_costs(self):
        for rel, order, expected in GOLDEN:
            inst = Instance.parse(ROOT / rel)
            s = State(inst)
            for jid in order:
                pos = len(s.order)
                self.assertIsNotNone(s.try_insert(jid, pos), f"infeasible append in {rel}")
                s.insert(jid, pos)
            self.assertEqual(s.total(), expected, f"cost mismatch on {rel}")

    def test_reaches_best_known_on_ncos_11(self):
        inst = Instance.parse(ROOT / "masclib/NCOS_11.csv")
        r = solve(inst, seconds=20.0, d=2, target=2022, seed=1)
        self.assertEqual(r.best_cost, 2022)

    def test_a_fixed_seed_and_iteration_budget_replays_exactly(self):
        inst = Instance.parse(ROOT / "masclib/STC_NCOS_15.csv")
        a = solve(inst, max_iters=200, seed=4)
        b = solve(inst, max_iters=200, seed=4)
        self.assertEqual((a.best_cost, a.order, a.evaluations, a.log), (b.best_cost, b.order, b.evaluations, b.log))
        self.assertEqual(objective(inst, a.order), round(a.best_cost * 10))


class Parser(unittest.TestCase):
    def test_reads_every_field_in_its_unit(self):
        inst = Instance.parse_text(SMALL)
        self.assertEqual((inst.name, inst.n, inst.n_states, inst.init_state), ("small", 2, 2, 1))
        self.assertEqual((inst.setup_t[0][1], inst.setup_c[0][1]), (4, 25))
        self.assertEqual((inst.setup_t[1][0], inst.setup_c[1][0]), (3, 10))
        self.assertEqual(inst.jobs[0], Job(0, 0, 5, 0, 20, 8, 100, 1500, 100))
        self.assertEqual(inst.jobs[1], Job(1, 1, 7, 3, 30, 20, 0, 805, 90))

    def test_columns_are_found_by_name_not_by_position(self):
        reordered = small_with(
            "MODE|NAMES,ACTIVITY_ID,MODE_ID,RESOURCE_ID,MODE_COST,PROCESSING_TIME,START_MIN,END_MAX,UNPERFORMED_COST\n"
            "MODE,0,0,0,10,5,0,100,150\nMODE,1,0,0,0,7,3,90,80.5\n",
            "MODE|NAMES,UNPERFORMED_COST,END_MAX,START_MIN,PROCESSING_TIME,MODE_COST,ACTIVITY_ID\n"
            "MODE,150,100,0,5,10,0\nMODE,80.5,90,3,7,0,1\n")
        self.assertEqual(Instance.parse_text(reordered).jobs, Instance.parse_text(SMALL).jobs)

    def test_absent_values_take_their_defaults(self):
        inst = Instance.parse_text("MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME,UNPERFORMED_COST,END_MAX\n"
                                   "MODE,0,5,,\nMODE,1,6\n")
        self.assertEqual((inst.n_states, inst.init_state, inst.name), (1, 0, "?"))
        for job in inst.jobs:
            self.assertEqual((job.fam, job.rel, job.mode, job.rej, job.w), (0, 0, 0, 0, 0))
            self.assertEqual((job.end_max, job.due), (NO_DEADLINE, NO_DEADLINE))

    def test_jobs_are_ordered_by_activity_id(self):
        inst = Instance.parse_text("MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME\nMODE,7,1\nMODE,2,2\nMODE,5,3\n")
        self.assertEqual([(j.id, j.p) for j in inst.jobs], [(2, 2), (5, 3), (7, 1)])

    def test_tolerates_a_byte_order_mark_blank_lines_and_padding(self):
        inst = Instance.parse_text("\ufeffMODE|NAMES, ACTIVITY_ID , PROCESSING_TIME\r\n\r\n  MODE, 0 , 5 \r\n")
        self.assertEqual((inst.n, inst.jobs[0].p), (1, 5))

    def test_a_family_outside_the_setup_matrix_gets_zero_setups(self):
        inst = Instance.parse_text("ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE\nACTIVITY,0,3\n"
                                   "MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME,UNPERFORMED_COST\nMODE,0,5,100\n")
        self.assertEqual(inst.n_states, 4)
        self.assertEqual(State(inst).try_insert(0, 0), 0)

    def test_unreadable_numbers_are_errors_not_zeros(self):
        for old, new, expected in [
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,five,", 'MODE.PROCESSING_TIME is "five"'),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,5.5,", "expected an integer"),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,10,-5,", "a non-negative time"),
            ("MODE,0,0,0,10,5,", "MODE,0,0,0,1e1,5,", 'MODE.MODE_COST is "1e1"'),
            ("DUE_DATE,0,20,Linear,0.2,0.8", "DUE_DATE,0,20,Linear,0.2,0.85", "at most one decimal place"),
            ("DUE_DATE,0,20,Linear,0.2,0.8", "DUE_DATE,0,20,Linear,0.2,nan", "TARDINESS_VARIABLE_COST"),
            ("SETUP_MATRIX,0,0,1,4,2.5", "SETUP_MATRIX,0,0,-1,4,2.5", "a non-negative integer"),
            ("SETUP_MATRIX,0,0,1,4,2.5", "SETUP_MATRIX,0,,1,4,2.5", "no FROM_STATE"),
            ("ACTIVITY,1,1,", "ACTIVITY,x,1,", 'ACTIVITY.ACTIVITY_ID is "x"'),
        ]:
            with self.assertRaises(ValueError, msg=new) as caught:
                Instance.parse_text(small_with(old, new))
            self.assertIn(expected, str(caught.exception))
        with self.assertRaises(ValueError) as caught:
            Instance.parse_text(small_with("MODE,1,0,0,0,7,", "MODE,1,0,0,0,7x,"))
        self.assertTrue(str(caught.exception).startswith("line 17: "), caught.exception)

    def test_what_cannot_be_honoured_is_refused(self):
        for text, expected in [
            (small_with("RESOURCE,0,0,1,1,0", "RESOURCE,0,0,1,2,0"), "CAPACITY other than 1"),
            (small_with("RESOURCE,0,0,1,1,0\n", "RESOURCE,0,0,1,1,0\nRESOURCE,1,0,1,1,0\n"), "multi-resource"),
            (small_with("MODE,1,0,0,0,7,3,90,80.5", "MODE,0,1,0,0,7,3,90,80.5"), "multiple MODE rows"),
            (small_with("DUE_DATE,1,30", "DUE_DATE,0,30"), "several DUE_DATE rows"),
            (small_with("ACTIVITY,1,1", "ACTIVITY,0,1"), "second ACTIVITY row"),
            (small_with("SETUP_MATRIX,0,1,0,3,1", "SETUP_MATRIX,0,5000,0,3,1"), "out of range"),
            ("<!doctype html><title>404</title>", "no MODE rows"),
            ("", "no MODE rows"),
        ]:
            with self.assertRaises(ValueError, msg=expected) as caught:
                Instance.parse_text(text)
            self.assertIn(expected, str(caught.exception))

    def test_fixed_point_is_exact(self):
        for text, scale, expected in [
            ("0", 0, 0), ("42", 0, 42), ("-7", 0, -7), ("+7", 0, 7), ("7.0", 0, 7), ("7.", 0, 7),
            ("7.5", 0, None), ("0.8", 1, 8), ("0.80", 1, 8), (".5", 1, 5), ("150", 1, 1500),
            ("-2.5", 1, -25), ("0.25", 1, None), ("0.45", 1, None), ("1e3", 1, None), ("inf", 1, None),
            ("NaN", 1, None), ("", 1, None), (".", 1, None), ("-", 1, None), ("1,5", 1, None),
            ("12 3", 0, None), ("9223372036854775807", 0, 2**63 - 1), ("9223372036854775808", 0, None),
            ("922337203685477580.7", 1, 2**63 - 1), ("922337203685477580.8", 1, None),
        ]:
            self.assertEqual(_fixed_point(text, scale), expected, f"{text!r} at scale {scale}")

    def test_a_file_error_names_the_file_and_the_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "NAMELESS_07.csv"
            path.write_text("MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME\nMODE,0,5\n")
            self.assertEqual(Instance.parse(path).name, "NAMELESS_07")
            path.write_text("MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME\nMODE,0,oops\n")
            with self.assertRaises(ValueError) as caught:
                Instance.parse(path)
            self.assertIn("NAMELESS_07.csv: line 2", str(caught.exception))


class Deadlines(unittest.TestCase):
    def test_removals_never_leave_a_late_job(self):
        # From family 0, family 2 is 40 away directly but 2 via family 1.
        text = ("SETUP_MATRIX|NAMES,FROM_STATE,TO_STATE,SETUP_TIME\n"
                "SETUP_MATRIX,0,1,1\nSETUP_MATRIX,1,2,1\nSETUP_MATRIX,0,2,40\n"
                "ACTIVITY|NAMES,ACTIVITY_ID,SETUP_STATE\nACTIVITY,0,0\nACTIVITY,1,1\nACTIVITY,2,2\n"
                "MODE|NAMES,ACTIVITY_ID,PROCESSING_TIME,END_MAX,UNPERFORMED_COST\n"
                "MODE,0,3,100,1\nMODE,1,2,100,1\nMODE,2,4,12,1\n")
        inst = Instance.parse_text(text)
        s = State(inst)
        for pos, jid in enumerate([0, 1, 2]):
            self.assertIsNotNone(s.try_insert(jid, pos))
            s.insert(jid, pos)
        s.remove_jobs([1])
        self.assertEqual(s.order, [0], "job 2 would finish at 47, past 12")
        self.assertEqual(objective(inst, s.order), s.total())
        for seed in range(20):
            t = State(inst)
            for pos, jid in enumerate([0, 1, 2]):
                t.insert(jid, pos)
            t.remove_random(1, random.Random(seed))
            self.assertEqual(objective(inst, t.order), t.total())

    def test_every_result_meets_its_deadlines(self):
        inst = Instance.parse(ROOT / "masclib-domains/SURGERY_BLOCK_40.csv")
        r = solve(inst, max_iters=100, seed=2)
        self.assertEqual(objective(inst, r.order), round(r.best_cost * 10))


class Interface(unittest.TestCase):
    def test_accept_must_be_current_or_best(self):
        with self.assertRaises(ValueError):
            solve(Instance.parse_text(SMALL), accept="worst", max_iters=1)

    def test_validate_compares_with_the_benchmark(self):
        with tempfile.TemporaryDirectory() as tmp:
            bench = Path(tmp) / "bench.json"
            bench.write_text('{"NCOS_01": [8, 800, "0"]}')
            out = io.StringIO()
            with redirect_stdout(out):
                _cli(["validate", str(ROOT / "masclib"), str(bench), "--seconds", "5"])
        self.assertIn("✓", out.getvalue())
        self.assertIn("matched-or-beat: 1/1", out.getvalue())

    def test_costs_print_in_full(self):
        self.assertEqual([_cost(c) for c in (800.0, 25961.1, 1299365.0, 0.5)], ["800", "25961.1", "1299365", "0.5"])

    def test_a_missing_instance_is_a_one_line_error(self):
        with self.assertRaises(SystemExit) as caught:
            _cli(["solve", str(ROOT / "masclib/NO_SUCH_INSTANCE.csv")])
        self.assertIn("NO_SUCH_INSTANCE.csv", str(caught.exception))


if __name__ == "__main__":
    unittest.main(verbosity=2)
