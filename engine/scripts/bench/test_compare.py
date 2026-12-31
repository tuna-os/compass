import argparse
import json
import os
import pathlib
import subprocess
import tempfile
import threading
import unittest
from unittest import mock

import compare

UPSTREAM = {"repository": "vicinaehq/vicinae", "tag": "v0.29.0", "commit": "c3415a3", "sha256": "4d32f758"}
WORKLOAD = {"network": "host", "corpus": "c0ffee"}


def summary(**overrides):
    figures = {"ping_ns": 20_000, "ready_ms": 90.0, "first_frame_ms": 800.0, "complete_ms": 900.0,
               "type_ms": 50.0, "idle_rss_kib": 250_000, "idle_pss_kib": 220_000}
    return figures | overrides


class UpstreamGateTests(unittest.TestCase):
    def test_every_gated_action_pairs_both_engines_from_one_run(self):
        section, points = compare.gate({"compass": summary(), "upstream": summary(ping_ns=40_000)},
                                       UPSTREAM, WORKLOAD)
        self.assertEqual([point["metric"] for point in points], [metric for metric, _, _ in compare.GATED])
        ping = points[0]
        self.assertEqual((ping["value"], ping["upstream"]["value"]), (20_000, 40_000))
        self.assertEqual(ping["upstream"]["sha256"], "4d32f758")
        self.assertEqual(ping["env"], {"profile": "release", "renderer": compare.RENDERER, **WORKLOAD})
        self.assertEqual(section["actions"][0], {"metric": "versus.ping", "unit": "ns",
                                                 "compass": 20_000, "upstream": 40_000})

    def test_a_probe_that_differs_between_engines_is_excluded_not_gated(self):
        gated = {key for _, key, _ in compare.GATED}
        self.assertNotIn("ready_ms", gated)
        section, _ = compare.gate({"compass": summary(), "upstream": summary()}, UPSTREAM, WORKLOAD)
        excluded = {entry["comparison"]: entry["reason"] for entry in section["excluded"]}
        self.assertIn("engine ready (ready_ms)", excluded)
        self.assertIn("search over IPC", excluded)
        self.assertTrue(all(reason.endswith(".") for reason in excluded.values()))

    def test_a_missing_figure_is_an_error_not_a_skipped_action(self):
        broken = summary()
        del broken["type_ms"]
        with self.assertRaises(KeyError):
            compare.gate({"compass": broken, "upstream": summary()}, UPSTREAM, WORKLOAD)


class EngineLogTests(unittest.TestCase):
    def test_an_exit_error_quotes_the_end_of_the_engine_log(self):
        with tempfile.NamedTemporaryFile("w", suffix=".log") as log:
            log.write("starting\n")
            log.write("vicinae-server: error while loading shared libraries: libOpenGL.so.0\n")
            quoted = compare.tail(log, lines=1)
        self.assertEqual(quoted, "\n  | vicinae-server: error while loading shared libraries: libOpenGL.so.0")


class ProcessRootTests(unittest.TestCase):
    def test_a_startup_helper_that_exits_is_not_a_memory_root(self):
        tag = f"roots-test-{os.getpid()}"
        env = {**os.environ, "COMPASS_BENCH_TAG": tag}
        engine = subprocess.Popen(["sleep", "30"], env=env)
        helper = subprocess.Popen(["sleep", "0.2"], env=env)
        # Reap the helper as soon as it exits, as its parent engine would.
        reaper = threading.Thread(target=helper.wait, daemon=True)
        reaper.start()
        try:
            compare.wait(lambda: {engine.pid, helper.pid} <= set(compare.tagged(tag)), "both tagged")
            with mock.patch.object(compare, "IDLE_SETTLE_S", 1.0):
                self.assertEqual(compare.settled_roots([tag]), [[engine.pid]])
        finally:
            engine.kill()
            engine.wait()
            reaper.join()


class SummonTests(unittest.TestCase):
    def test_percentiles_are_nearest_rank_over_every_sample_of_every_run(self):
        runs = [{"summons": [{"shown_ms": float(n), "ack_ms": n / 10} for n in range(start, start + 10)]}
                for start in (11, 1)]
        figures = compare.summon_figures(runs)
        self.assertEqual(figures["shown_ms"]["samples"], [float(n) for n in [*range(11, 21), *range(1, 11)]])
        self.assertEqual((figures["shown_ms"]["p50"], figures["shown_ms"]["p95"]), (10.0, 19.0))
        self.assertEqual((figures["ack_ms"]["p50"], figures["ack_ms"]["p95"]), (1.0, 1.9))

    def test_a_percentile_is_always_a_measured_sample(self):
        self.assertEqual(compare.percentile([7.0], 95), 7.0)
        self.assertEqual(compare.percentile([30.0, 10.0, 20.0], 50), 20.0)
        self.assertEqual(compare.percentile([30.0, 10.0, 20.0], 95), 30.0)

    def test_no_samples_is_an_error_not_a_zero(self):
        with self.assertRaises(ValueError):
            compare.summon_figures([{"summons": []}])


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class WarmPingTests(unittest.TestCase):
    def test_a_short_lived_startup_child_is_not_a_memory_root(self):
        """head-to-head samples every root's memory and fails on one that has exited."""
        clock = FakeClock()
        configs = []

        def launch(kind, *_):
            logfile = mock.Mock()
            return kind, mock.Mock(), 0.0, lambda: True, logfile, pathlib.Path(f"/run/{kind}.sock")

        def tagged(tag):
            # Compass answers a ping while its renderer probe (99) is still running.
            if tag == "upstream":
                return [1]
            return [2, 99] if clock.now < 0.8 else [2, 3]

        def head_to_head(argv, **_):
            configs.append(json.loads(pathlib.Path(argv[1]).read_text()))
            row = {"cpp": {"median": 1}, "rust": {"median": 1}}
            pathlib.Path(argv[2]).write_text(json.dumps({"latency": [row]}))

        identity = {kind: {"revision": "r", "build": "b"} for kind in ("upstream", "compass")}
        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.object(compare, "time", clock), \
                mock.patch.object(compare, "launch", launch), \
                mock.patch.object(compare, "tagged", tagged), \
                mock.patch.object(compare, "kill_tag"), \
                mock.patch.object(compare.subprocess, "run", head_to_head):
            base = pathlib.Path(directory)
            args = argparse.Namespace(runs=1, head_to_head=base / "head-to-head")
            compare.warm_ping(args, base, base, mock.Mock(), "wayland", "bus", identity)
        self.assertEqual(configs[0]["rust"]["process_roots"], [2, 3])

    def test_a_failed_or_timed_out_head_to_head_run_quotes_its_log(self):
        """The CI log must show why the ping failed, not only that head-to-head exited non-zero."""
        def launch(kind, *_):
            return kind, mock.Mock(**{"poll.return_value": None}), 0.0, lambda: True, mock.Mock(), pathlib.Path(f"/run/{kind}.sock")

        identity = {kind: {"revision": "r", "build": "b"} for kind in ("upstream", "compass")}
        failures = (subprocess.CalledProcessError(1, "head-to-head"),
                    subprocess.TimeoutExpired("head-to-head", 120))
        for failure in failures:
            def head_to_head(argv, stdout, **_):
                stdout.write("Error: read /proc/7/smaps_rollup\n")
                raise failure

            with self.subTest(failure=type(failure).__name__), \
                    tempfile.TemporaryDirectory() as directory, \
                    mock.patch.object(compare, "launch", launch), \
                    mock.patch.object(compare, "settled_roots", lambda tags: [[1], [2]]), \
                    mock.patch.object(compare, "kill_tag"), \
                    mock.patch.object(compare.subprocess, "run", head_to_head):
                base = pathlib.Path(directory)
                args = argparse.Namespace(runs=1, head_to_head=base / "head-to-head")
                with self.assertRaisesRegex(RuntimeError, r"\| Error: read /proc/7/smaps_rollup"):
                    compare.warm_ping(args, base, base, mock.Mock(), "wayland", "bus", identity)


if __name__ == "__main__":
    unittest.main()
