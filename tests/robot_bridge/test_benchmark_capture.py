import unittest

from benchmark_capture import summarize


class CaptureReport(unittest.TestCase):
    def test_counts_distinguish_capture_retention_and_delivery(self):
        rows = [(i / 10, {"front": {
            "interval": [1, 30], "healthy": True, "sequence": i * 2,
            "age_s": i / 1000, "driver_age_ms": i / 2, "dequeued": i * 3,
            "superseded": i, "driver_gaps": 0, "invalid": 0,
        }}) for i in range(21)]
        report = summarize(rows)
        self.assertEqual(report["observations_per_s"], 10)
        cam = report["front"]
        self.assertEqual(cam["dequeued_per_s"], 30)
        self.assertEqual(cam["retained_per_s"], 20)
        self.assertEqual(cam["snapshot_age_p95_ms"], 19)
        self.assertEqual(cam["sampled_driver_age_p95_ms"], 9.5)
        self.assertEqual(cam["superseded"], 20)

    def test_old_host_does_not_invent_capture_rate(self):
        state = {"healthy": True, "sequence": 12, "age_s": .01}
        rows = [(0, {"front": state}), (1, {"front": dict(state, sequence=27)})]
        report = summarize(rows)["front"]
        self.assertIsNone(report["negotiated_fps"])
        self.assertIsNone(report["dequeued_per_s"])
        self.assertEqual(report["retained_per_s"], 15)
        with self.assertRaises(ValueError):
            summarize(rows + [(2, {"front": state})])
