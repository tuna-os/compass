import argparse
import json
import os
import pathlib
import subprocess
import tempfile
import time
import types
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


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class WarmPingTests(unittest.TestCase):
    def test_process_roots_are_the_processes_still_running_once_the_engines_are_idle(self):
        # Property: a helper that only lives through startup, such as `compass start`'s
        # renderer probe, is not declared as a root whose memory head-to-head must read.
        children = []

        def launch(kind, args, base, run, wayland, bus):
            tag = f"{kind}-{run}-{os.getpid()}"
            for seconds in ("30", "0.2"):
                children.append(subprocess.Popen(["sleep", seconds], env={"COMPASS_BENCH_TAG": tag}))
            logfile = (base / f"{kind}.log").open("w")
            return tag, children[-2], 0.0, lambda: True, logfile, base / f"{kind}.sock"

        def head_to_head(argv, **_):
            time.sleep(0.4)  # the pings; memory is read after them
            config = json.loads(pathlib.Path(argv[1]).read_text())
            for side in ("cpp", "rust"):
                for pid in config[side]["process_roots"]:
                    self.assertTrue(pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text(),
                                    f"{side} root {pid} has no memory to read")
            pathlib.Path(argv[2]).write_text(
                json.dumps({"latency": [{"cpp": {"median": 2}, "rust": {"median": 1}}]}))

        args = types.SimpleNamespace(runs=1, head_to_head="head-to-head")
        screen = types.SimpleNamespace(blank=lambda: True)
        identity = {"upstream": {}, "compass": {}}
        try:
            with tempfile.TemporaryDirectory() as directory, \
                    mock.patch.object(compare, "launch", launch), \
                    mock.patch.object(compare, "IDLE_SETTLE_S", 0.5), \
                    mock.patch.object(compare.subprocess, "run", head_to_head):
                base = pathlib.Path(directory)
                rounds = compare.warm_ping(args, base, base, screen, "wayland", "bus", identity)
        finally:
            for child in children:
                child.kill()
                child.wait()
        self.assertEqual(rounds, [{"upstream": 2, "compass": 1}])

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


if __name__ == "__main__":
    unittest.main()
