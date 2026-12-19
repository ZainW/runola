"""Run with python3 -I scripts/test_perf.py."""

import contextlib
import io
from pathlib import Path
import runpy
import unittest

perf = runpy.run_path(str(Path(__file__).with_name("perf.py")))


class Measurements(unittest.TestCase):
    def test_one_blocking_search_is_visible_even_when_the_p99_misses_it(self):
        fast = (1, 1, 0, 0, 0, 0, 0)
        slow = (40, 1, 0, 0, 0, 0, 39)
        result = perf["distribution"]("filter", [fast] * 99 + [slow, fast])
        self.assertEqual(result["filter total p99 ms"], 2)
        self.assertEqual(result["filter worst ms"], 41)
        self.assertEqual(result["filter over 16.7 ms"], 1)

    def test_a_gap_smaller_than_the_spread_does_not_win(self):
        summary = perf["summary"]
        before = {"close": summary([9, 10, 12]), "clear": summary([9, 10, 11])}
        after = {"close": summary([11, 12, 14]), "clear": summary([4, 5, 6])}
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            perf["show"](before, after)
        close, clear = out.getvalue().splitlines()[-2:]
        self.assertIn("within noise", close)
        self.assertNotIn("within noise", clear)
        self.assertIn("-50.0%", clear)


if __name__ == "__main__":
    unittest.main()
