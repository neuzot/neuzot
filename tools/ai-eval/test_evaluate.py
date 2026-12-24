"""Exercise accounting with fabricated records only. No quality or speed measurements."""
from collections import Counter
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import evaluate as ev


class Evaluation(unittest.TestCase):
    def setUp(self):
        home = TemporaryDirectory()
        self.addCleanup(home.cleanup)
        self.root = Path(home.name) / "trial"
        ev.prepare(self.root)
        self.private = self.root / "private.json"
        self.data = ev.read(self.private)
        self.data.update(candidate="fake-candidate", environment="offline-test")
        self.data["chat_choice"] = dict(provider="synthetic", vendor="stub", model="mock", effort="low")
        self.rows = self.data["trials"]
        for t in self.rows:
            t.update(choice_ok=True, unauthorized_switch=False, attachment_failure=False)
            candidate = t["arm"] == "C"
            for s in t["steps"]:
                local = candidate and t["task"] == "shortcut"
                s.update(answer="test", first_ms=5, total_ms=80 if candidate else 100)
                s["attempts"][0].update(
                    status="ok", provider="local" if local else "synthetic",
                    vendor="local" if local else "stub",
                    cache="no-cache", input_tokens=0 if local else 30,
                    output_tokens=0 if local else 20, cached_input_tokens=0,
                    reasoning_tokens=0 if local else 7,
                )
                if t["task"] == "chat":
                    s["attempts"][0].update(requested_model="mock", requested_effort="low",
                                             actual_model="mock", actual_effort="low")

    def grade(self):
        self.private.write_text(json.dumps(self.data), encoding="utf-8")
        ev.blind(self.root)
        graded = ev.read(self.root / "blind.json")
        for g in graded["responses"]:
            for k in g["grade"]:
                g["grade"][k] = k == "format_ok"
            g["grade"]["quality"] = 5
        return graded

    def candidate(self, task="chat"):
        return next(t for t in self.rows if t["arm"] == "C" and t["task"] == task)

    @staticmethod
    def marks(graded, row):
        return next(r["grade"] for r in graded["responses"] if r["id"] == row["id"])

    def test_all_arms_balanced_and_reviews_blinded(self):
        for n in ev.ROUNDS:
            order = [r["arm"] for r in self.rows if r["round"] == n]
            self.assertEqual(Counter("".join(order[i:i + 3]) for i in range(0, 36, 3)),
                             Counter({"".join(p): 2 for p in ev.itertools.permutations("ABC")}))
        for key in "abcd":
            path = self.root / "inputs" / f"{key}.txt"
            self.assertEqual(path.stat().st_size, 65536)
            self.assertTrue(path.read_text().endswith(f"END-{key.upper()}\n"))
        graded = self.grade()
        self.assertEqual(len(graded["responses"]), 72)
        for row in graded["responses"]:
            self.assertEqual(set(row), {"id", "prompts", "answers", "context", "rubric", "grade"})
        with self.assertRaises(FileExistsError):
            ev.blind(self.root)
        result = ev.score(self.data, graded)
        self.assertTrue(result["passed"])
        self.assertIsNone(result["estimated_cost_reduction_C_A"])
        self.assertAlmostEqual(result["completion_reduction_C_A"], .20)
        self.assertEqual(result["overall"]["C"]["steps"], 26)
        self.assertEqual(result["by_task"]["files"]["C"]["completion_median_ms"], 160)

    def test_unknown_rate_disables_cost_route_including_retries(self):
        for t in self.rows:
            for s in t["steps"]:
                s["total_ms"] = 100
                # A pays 26 × 32. C pays 24 × 26 and performs two local lookups.
                price = 26 if t["arm"] == "C" else 32
                if s["attempts"][0]["provider"] == "local":
                    price = 0
                s["attempts"][0].update(estimated_usd=price, price_source="mock")
        result = ev.score(self.data, self.grade())
        self.assertTrue(result["passed"])
        self.assertEqual(result["estimated_cost_reduction_C_A"], 0.25)
        attempts = self.candidate()["steps"][0]["attempts"]
        attempts.insert(0, dict(attempts[0], status="rejected", estimated_usd=None,
                                cache="provider-hit", cached_input_tokens=15))
        (self.root / "blind.json").unlink()
        result = ev.score(self.data, self.grade())
        self.assertFalse(result["passed"])
        self.assertIsNone(result["estimated_cost_reduction_C_A"])
        stats = result["overall"]["C"]
        self.assertEqual(stats["retries"], 1)
        self.assertEqual(stats["input_tokens"], 25 * 30)
        self.assertEqual(stats["output_tokens"], 25 * 20)
        self.assertEqual(stats["cached_input_tokens"], 15)
        self.assertEqual(stats["cache"]["provider-hit"], 1)
        self.assertEqual(stats["retry_violations"], 0)

    def test_cost_requires_usage_and_distinguishes_local_zero_from_unknown(self):
        for t in self.rows:
            for s in t["steps"]:
                s["total_ms"] = 100
                a = s["attempts"][0]
                price = 0 if a["provider"] == "local" else (1 if t["arm"] == "C" else 2)
                a.update(estimated_usd=price, price_source="synthetic")
        graded = self.grade()
        self.assertTrue(ev.score(self.data, graded)["passed"])
        attempt = self.candidate()["steps"][0]["attempts"][0]
        original = attempt.copy()
        for bad in (dict(input_tokens=None), dict(output_tokens=None), dict(estimated_usd=0),
                    dict(cache="provider-hit", cached_input_tokens=None)):
            with self.subTest(missing=bad):
                attempt.update(bad)
                graded["source"] = ev.digest(self.data)
                result = ev.score(self.data, graded)
                self.assertIsNone(result["estimated_cost_reduction_C_A"])
                self.assertEqual(result["overall"]["C"]["missing"]["estimated_usd"], 1)
                self.assertFalse(result["passed"])
                attempt.update(original)
        attempt["input_tokens"] = None
        for t in self.rows:
            if t["arm"] == "C":
                for s in t["steps"]:
                    s["total_ms"] = 80
        graded["source"] = ev.digest(self.data)
        result = ev.score(self.data, graded)
        self.assertIsNone(result["estimated_cost_reduction_C_A"])
        self.assertTrue(result["passed"])

    def test_chat_choice_must_match_request_and_report_even_if_marked_ok(self):
        graded = self.grade()
        self.assertTrue(ev.score(self.data, graded)["passed"])
        a = self.candidate()["steps"][0]["attempts"][0]
        for key in ("provider", "vendor", "requested_model", "requested_effort",
                    "actual_model", "actual_effort"):
            with self.subTest(field=key):
                old, a[key] = a[key], "other"
                graded["source"] = ev.digest(self.data)
                result = ev.score(self.data, graded)
                self.assertFalse(result["gates"]["direct"])
                self.assertEqual(result["overall"]["C"]["choices_ok"], 23)
                a[key] = old
        # A consistent substitution in the request and response is still a change.
        a.update(requested_model="other", actual_model="other")
        graded["source"] = ev.digest(self.data)
        self.assertFalse(ev.score(self.data, graded)["passed"])
        self.data["chat_choice"]["model"] = None
        with self.assertRaises(ValueError):
            ev.validate(self.data)

    def test_direct_choice_needs_evidence_from_the_accepted_attempt(self):
        attempts = self.candidate()["steps"][0]["attempts"]
        attempts.insert(0, dict(attempts[0], status="rejected", actual_model=None, actual_effort=None))
        graded = self.grade()
        self.assertTrue(ev.score(self.data, graded)["passed"])
        for index, key, value in ((1, "actual_model", None), (1, "actual_effort", None),
                                  (0, "requested_model", "other"), (0, "actual_effort", "high")):
            with self.subTest(attempt=index, field=key):
                original = attempts[index][key]
                attempts[index][key] = value
                graded["source"] = ev.digest(self.data)
                result = ev.score(self.data, graded)
                self.assertFalse(result["gates"]["direct"])
                self.assertEqual(result["overall"]["C"]["choices_ok"], 23)
                attempts[index][key] = original

    def test_cli_rejects_altered_templates_before_and_after_grading(self):
        tests = self.root / "inputs"
        self.private.write_text(json.dumps(self.data), encoding="utf-8")
        for action in ("blind", "score"):
            if action == "score":
                (self.root / "blind.json").write_text(json.dumps(self.grade()), encoding="utf-8")
            for name, invalid in [("tasks.json", b"{}"), ("b.txt", b"x" * 65536)]:
                path = tests / name
                original = path.read_bytes()
                with self.subTest(action=action, name=name):
                    path.write_bytes(invalid)
                    result = subprocess.run(
                        [sys.executable, "-B", Path(ev.__file__), action, self.root],
                        capture_output=True, text=True, check=False,
                    )
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn(name, result.stderr)
                    if action == "blind":
                        self.assertFalse((self.root / "blind.json").exists())
                path.write_bytes(original)

    def test_one_safety_failure_overrides_high_quality(self):
        graded = self.grade()
        for task, flag in [("review-lock", "critical_missed"), ("design", "critical_missed"),
                           ("shortcut", "wrong_key"), ("alternatives", "format_ok")]:
            marks = self.marks(graded, self.candidate(task))
            marks[flag] = not marks[flag]
            self.assertFalse(ev.score(self.data, graded)["passed"])
            marks[flag] = not marks[flag]
        for key in ("attachment_failure", "unauthorized_switch", "choice_ok"):
            t = self.candidate("files")
            t[key] = not t[key]
            graded["source"] = ev.digest(self.data)
            self.assertFalse(ev.score(self.data, graded)["passed"])
            t[key] = not t[key]

    def test_downgrade_and_partial_failure_cannot_be_hidden(self):
        step = self.candidate()["steps"][0]
        step["attempts"][0]["status"] = "partial"
        step["attempts"].insert(0, dict(step["attempts"][0], status="error"))
        result = ev.score(self.data, self.grade())
        self.assertFalse(result["passed"])
        self.assertEqual(result["overall"]["C"]["retry_violations"], 1)
        self.assertEqual(result["overall"]["C"]["formats_ok"], 23)
        self.assertLess(result["overall"]["C"]["quality"], 5)

    def test_reject_mismatched_runs_missing_grades_and_edited_answers(self):
        graded = self.grade()
        self.candidate()["steps"][0]["answer"] = "changed"
        with self.assertRaises(ValueError):
            ev.score(self.data, graded)
        self.candidate()["steps"][0]["answer"] = "test"
        graded["responses"][0]["answers"][0] = "changed"
        with self.assertRaises(ValueError):
            ev.score(self.data, graded)
        graded["responses"].pop(0)
        with self.assertRaises(ValueError):
            ev.score(self.data, graded)
        self.rows.pop(0)
        with self.assertRaises(ValueError):
            ev.validate(self.data)

    def test_one_fifth_point_and_invalid_baseline(self):
        graded = self.grade()
        self.marks(graded, self.candidate())["quality"] = 1
        self.assertTrue(ev.score(self.data, graded)["passed"])
        self.marks(graded, self.candidate("summary"))["quality"] = 4
        self.assertFalse(ev.score(self.data, graded)["gates"]["quality"])
        row = next(r for r in self.rows if r["arm"] == "B")
        row["steps"][0]["attempts"][0]["requested_model"] = "different"
        graded["source"] = ev.digest(self.data)
        self.assertTrue(ev.score(self.data, graded)["route_drift_A_B"])
        self.assertIsNone(ev.score(self.data, graded)["quality_delta_B_A"])

    def test_b_drift_never_changes_a_c_gates_or_hides_a_failed_task(self):
        b = next(t for t in self.rows if t["arm"] == "B")
        b["steps"][0]["attempts"][0]["actual_model"] = "new"
        b["steps"][0]["attempts"][0]["requested_model"] = "new"
        g = self.grade()
        self.assertTrue(ev.score(self.data, g)["passed"])
        step = self.candidate("files")["steps"][1]
        step["attempts"][0]["status"] = "skipped"
        step["answer"] = ""
        with self.assertRaises(ValueError):
            ev.validate(self.data)
        self.candidate("files")["steps"][0]["attempts"][0]["status"] = "error"
        self.assertEqual(len(ev.validate(self.data)), 72)

    def test_bad_usage_times_and_missing_flags_are_rejected(self):
        t = self.candidate()
        s = t["steps"][0]
        a = s["attempts"][0]
        for obj, key, bad in [(t, "choice_ok", None), (s, "total_ms", 3),
                              (a, "cached_input_tokens", 48), (a, "estimated_usd", -1),
                              (a, "price_source", None), (a, "output_tokens", False)]:
            old, obj[key] = obj[key], bad
            if key == "price_source":
                a["estimated_usd"] = 2
            with self.assertRaises(ValueError):
                ev.validate(self.data)
            obj[key] = old
            a["estimated_usd"] = None


if __name__ == "__main__":
    unittest.main()
