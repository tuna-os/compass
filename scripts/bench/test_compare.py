import os
import subprocess
import tempfile
import threading
import unittest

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
            self.assertEqual(compare.lasting_roots([tag], settle_s=1.0), [[engine.pid]])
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


if __name__ == "__main__":
    unittest.main()
