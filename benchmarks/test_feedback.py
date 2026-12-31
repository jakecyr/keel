import json
import unittest
from unittest.mock import patch

import feedback


class FeedbackTests(unittest.TestCase):
    def test_only_the_selected_body_changes(self):
        before = feedback.suite(9, 0).splitlines()
        after = feedback.suite(9, 3).splitlines()
        self.assertEqual(len(before), len(after))
        self.assertEqual([a for a, b in zip(before, after) if a != b],
                         ["fn offset_4(n: Int) -> Int { return n + 4 }"])

    def test_search_oracle_handles_hits_misses_and_partial_cycles(self):
        for length, trials, modulus in [(0, 9, 4), (8, 23, 16), (13, 23, 3)]:
            expected = sum(i % modulus in range(length) for i in range(trials))
            self.assertIn(f"assert hits == {expected}", feedback.membership(length, trials, modulus))

    @patch("feedback.measure")
    def test_wrong_test_or_case_count_cannot_supply_a_timing(self, measure):
        test = {"name": "shift 2", "status": "TESTED", "cases": 100, "seed": 42}
        reference = {"status": "TESTED", "tests": [test.copy()]}
        report = {"status": "TESTED", "tests": [test],
                  "differential": {"status": "TESTED", "reference": reference}}
        for change in [{"name": "shift 1"}, {"cases": 99}, {"status": "UNKNOWN"}]:
            reference["tests"] = [{**test, **change}]
            measure.return_value = {"returncode": 0, "elapsed_ms": 1, "stdout": json.dumps(report)}
            with self.assertRaises(RuntimeError):
                feedback.checked_run(".", ["keel"], "shift 2")
