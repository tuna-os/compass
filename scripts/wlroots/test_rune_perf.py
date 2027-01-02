import unittest
from unittest.mock import patch

from rune_perf import (
    markdown_report,
    parse_proc_stat_cpu_ticks,
    parse_status_memory,
    wait_for_screen,
)


class MarkdownReportProperties(unittest.TestCase):
    def test_summary_reports_the_number_of_summon_samples(self) -> None:
        report = markdown_report(
            {
                "status": "ok",
                "show_latency_ms": {
                    "samples": [123.4, 145.6],
                    "median": 134.5,
                    "min": 123.4,
                    "max": 145.6,
                },
                "hidden_cpu_seconds": {
                    "window_seconds": 30,
                    "elapsed_seconds": 30,
                    "seconds": 0.1,
                },
                "memory_kib": {
                    "hidden": {
                        "vmrss_kib": {"mean": 100},
                        "anon_shmem_kib": {"mean": 60},
                    },
                    "shown": {
                        "vmrss_kib": {"mean": 120},
                        "anon_shmem_kib": {"mean": 70},
                    },
                },
            }
        )

        self.assertIn("(2 summons)", report)
        self.assertNotIn("[123.4, 145.6]", report)


class ProcMetricsProperties(unittest.TestCase):
    def test_cpu_ticks_ignore_parenthesized_process_names(self) -> None:
        for name in ("compass", "compass ui", "compass (rune)"):
            fields = ["S", *(str(value) for value in range(4, 14)), "211", "37"]
            stat = f"123 ({name}) {' '.join(fields)}"
            self.assertEqual(parse_proc_stat_cpu_ticks(stat), 248)

    def test_resident_memory_keeps_rss_and_sums_anon_with_shared(self) -> None:
        for vmrss, anon, shared in ((100, 60, 10), (4096, 3072, 512), (0, 0, 0)):
            status = (
                f"Name:\tcompass\nVmRSS:\t{vmrss} kB\n"
                f"RssAnon:\t{anon} kB\nRssShmem:\t{shared} kB\n"
            )
            self.assertEqual(
                parse_status_memory(status),
                {"vmrss_kib": vmrss, "anon_shmem_kib": anon + shared},
            )

    def test_screen_wait_returns_first_frame_matching_requested_state(self) -> None:
        with (
            patch("rune_perf.screenshot_digest", side_effect=("hidden", "shown")),
            patch("rune_perf.time.sleep"),
        ):
            self.assertEqual(
                wait_for_screen({}, "hidden", changed=True, timeout_seconds=1),
                "shown",
            )


if __name__ == "__main__":
    unittest.main()
