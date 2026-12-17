#!/usr/bin/env python3
"""Smoke tests for the arena harness (no LLM, no network; runs in CI).

    python3 arena/test_arena.py
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "python"))
sys.path.insert(0, str(HERE))

import codegen  # noqa: E402
import oracle  # noqa: E402
from ig_scheduler import Instance, solve  # noqa: E402

ORACLE = [sys.executable, str(HERE / "oracle.py")]


def run(*args: str) -> str:
    return subprocess.run([*ORACLE, *args], capture_output=True, text=True, check=True).stdout


class OracleTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp())

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp)

    def test_direct_prices_like_the_engine(self) -> None:
        inst = Instance.parse(ROOT / "masclib/STC_NCOS_15.csv")
        r = solve(inst, max_iters=50, seed=3)
        e = oracle.evaluate(inst, r.order)
        self.assertTrue(e["valid"] and e["feasible"])
        self.assertEqual(e["total"], round(r.best_cost * 10))

    def test_invalid_and_infeasible_candidates_are_reported(self) -> None:
        inst = Instance.parse(ROOT / "masclib/NCOS_01.csv")
        self.assertFalse(oracle.evaluate(inst, [0, 0])["valid"])
        self.assertFalse(oracle.evaluate(inst, [99])["valid"])

    def test_direct_run_end_to_end_either_argument_order(self) -> None:
        rd = self.tmp / "d"
        run("init", str(rd), "--mode", "direct", "--instance",
            str(ROOT / "masclib/NCOS_01.csv"), "--model", "test", "--steps", "2")
        self.assertIn("NCOS_01", run(str(rd), "brief"))
        out = run(str(rd), "submit", '{"candidates": [[7, 3], [0, 0]], "why": "t"}')
        self.assertIn("total 800", out)
        self.assertIn("INVALID", out)
        run("submit", str(rd), '{"candidates": [[3]]}')
        self.assertIn("BUDGET EXHAUSTED", run(str(rd), "submit", '{"candidates": [[3]]}'))
        calls = (rd / "calls.jsonl").read_text().splitlines()
        self.assertEqual(len(calls), 4)

    def test_guided_starts_from_the_engines_construction(self) -> None:
        rg = self.tmp / "g"
        run("init", str(rg), "--mode", "guided", "--instance",
            str(ROOT / "masclib/STC_NCOS_15.csv"), "--model", "test", "--seed", "1")
        inst = Instance.parse(ROOT / "masclib/STC_NCOS_15.csv")
        st = json.loads((rg / "state.json").read_text())
        self.assertEqual(st["best_cost"], round(solve(inst, max_iters=0, seed=1).best_cost * 10))
        out = run(str(rg), "submit", f'{{"remove": [{st["cur"][0]}, {st["cur"][1]}]}}')
        self.assertIn("Iteration 1/25", out)


class CodegenTest(unittest.TestCase):
    def test_generated_solver_is_scored_and_late_or_bad_output_flagged(self) -> None:
        tmp = Path(tempfile.mkdtemp())
        try:
            good = tmp / "good.py"
            good.write_text("def solve(inst, time_limit, seed):\n    return [7, 3]\n")
            r = codegen.run_one(good, "masclib/NCOS_01.csv", 2.0, 1)
            self.assertEqual((r["status"], r["cost"]), ("ok", 800.0))
            bad = tmp / "bad.py"
            bad.write_text("def solve(inst, time_limit, seed):\n    return [0, 0]\n")
            self.assertEqual(codegen.run_one(bad, "masclib/NCOS_01.csv", 2.0, 1)["status"],
                             "invalid")
        finally:
            shutil.rmtree(tmp)

    def test_instance_dict_is_in_data_units(self) -> None:
        d = codegen.instance_dict(Instance.parse(ROOT / "masclib/STC_NCOS_15.csv"))
        self.assertEqual(d["n"], 30)
        self.assertEqual(len(d["setup_cost"]), d["n_families"])
        self.assertIsInstance(d["jobs"][0]["reject_cost"], float)


class RecordsTest(unittest.TestCase):
    """Every schedule the write-up quotes as a record re-prices to its value."""

    def test_records_reprice(self) -> None:
        recs = json.loads((HERE / "results" / "records.json").read_text())
        self.assertTrue(recs)
        for r in recs:
            inst = Instance.parse(ROOT / r["instance"])
            e = oracle.evaluate(inst, r["order"])
            self.assertTrue(e["valid"] and e["feasible"], r["instance"])
            self.assertEqual(e["total"], round(r["cost"] * 10), r["instance"])
            self.assertLess(r["cost"], r["published_best_known"], r["instance"])

    def test_records_reprice_in_rust(self) -> None:
        exe = ROOT / "engine" / "target" / "release" / "examples" / "reprice"
        if not exe.exists():
            self.skipTest("cd engine && cargo build --release --example reprice")
        for r in json.loads((HERE / "results" / "records.json").read_text()):
            out = subprocess.run([str(exe), str(ROOT / r["instance"]), ",".join(map(str, r["order"]))],
                                 capture_output=True, text=True, check=True).stdout
            self.assertEqual(round(float(out) * 10), round(r["cost"] * 10), r["instance"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
