#!/usr/bin/env python3
"""Report Rune launcher summon latency, hidden CPU use, and resident memory."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def parse_proc_stat_cpu_ticks(stat: str) -> int:
    """Return utime + stime from /proc/<pid>/stat."""
    closing_paren = stat.rfind(")")
    if closing_paren < 0:
        raise ValueError("process stat has no closing parenthesis")
    fields = stat[closing_paren + 1 :].split()
    if len(fields) < 13:
        raise ValueError("process stat is missing CPU time fields")
    return int(fields[11]) + int(fields[12])


def parse_status_memory(status: str) -> dict[str, int]:
    """Return VmRSS and RssAnon + RssShmem, in KiB."""
    wanted = {"VmRSS": None, "RssAnon": None, "RssShmem": None}
    for line in status.splitlines():
        key, separator, value = line.partition(":")
        if separator and key in wanted:
            parts = value.split()
            if not parts:
                raise ValueError(f"{key} has no value")
            wanted[key] = int(parts[0])
    missing = [key for key, value in wanted.items() if value is None]
    if missing:
        raise ValueError(f"process status is missing {', '.join(missing)}")
    return {
        "vmrss_kib": wanted["VmRSS"],
        "anon_shmem_kib": wanted["RssAnon"] + wanted["RssShmem"],
    }


def read_process_memory(pid: int) -> dict[str, int]:
    return parse_status_memory(Path(f"/proc/{pid}/status").read_text())


def read_process_cpu_ticks(pid: int) -> int:
    return parse_proc_stat_cpu_ticks(Path(f"/proc/{pid}/stat").read_text())


def summarize(values: list[float]) -> dict[str, float]:
    return {
        "mean": statistics.fmean(values),
        "min": min(values),
        "max": max(values),
    }


def find_lavapipe_icd() -> Path:
    for directory in (Path("/usr/share/vulkan/icd.d"), Path("/etc/vulkan/icd.d")):
        candidates = sorted(directory.glob("lvp_icd*.json"))
        if candidates:
            return candidates[0]
    raise FileNotFoundError("Mesa lavapipe ICD (lvp_icd*.json) was not found")


def run_checked(args: list[str], env: dict[str, str], timeout: float = 10) -> None:
    subprocess.run(args, env=env, check=True, stdout=subprocess.DEVNULL, timeout=timeout)


def screenshot_digest(env: dict[str, str]) -> str:
    result = subprocess.run(
        ["grim", "-t", "ppm", "-"],
        env=env,
        check=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=10,
    )
    return hashlib.sha256(result.stdout).hexdigest()


def wait_for_screen(
    env: dict[str, str], expected: str, *, changed: bool, timeout_seconds: float
) -> str:
    deadline = time.monotonic() + timeout_seconds
    while time.monotonic() < deadline:
        current = screenshot_digest(env)
        if (current != expected) is changed:
            return current
        time.sleep(0.05)
    state = "change" if changed else "hidden frame"
    raise TimeoutError(f"timed out waiting for {state}")


def wait_for_stable_screen(env: dict[str, str], timeout_seconds: float) -> str:
    deadline = time.monotonic() + timeout_seconds
    previous = screenshot_digest(env)
    stable = 0
    while time.monotonic() < deadline:
        time.sleep(0.2)
        current = screenshot_digest(env)
        stable = stable + 1 if current == previous else 0
        if stable >= 2:
            return current
        previous = current
    raise TimeoutError("Sway output did not settle")


def memory_report(
    samples: dict[str, list[dict[str, int]]],
) -> dict[str, dict[str, dict[str, float]]]:
    report: dict[str, dict[str, dict[str, float]]] = {}
    for state, values in samples.items():
        report[state] = {}
        for key in ("vmrss_kib", "anon_shmem_kib"):
            report[state][key] = summarize([float(sample[key]) for sample in values])
    return report


def markdown_report(data: dict[str, object]) -> str:
    if data["status"] != "ok":
        return (
            "### Rune launcher performance (report-only)\n\n"
            "| Status | Result |\n| --- | --- |\n"
            f"| Measurement | Unavailable: {data['error']} |\n"
        )

    latency = data["show_latency_ms"]
    cpu = data["hidden_cpu_seconds"]
    memory = data["memory_kib"]
    hidden = memory["hidden"]
    shown = memory["shown"]

    def kib_pair(key: str) -> str:
        return f"{hidden[key]['mean']:.0f} / {shown[key]['mean']:.0f} KiB"

    return (
        "### Rune launcher performance (report-only)\n\n"
        "| Metric | Result |\n| --- | --- |\n"
        f"| Show latency | median {latency['median']:.1f} ms; "
        f"min {latency['min']:.1f}, max {latency['max']:.1f} ms "
        f"({len(latency['samples'])} summons) |\n"
        f"| Hidden CPU over {cpu['window_seconds']:.0f} s | "
        f"{cpu['seconds']:.3f} CPU seconds |\n"
        f"| VmRSS, hidden / shown | {kib_pair('vmrss_kib')} |\n"
        f"| RssAnon + RssShmem, hidden / shown | {kib_pair('anon_shmem_kib')} |\n"
        "\nMeasurements use lavapipe on headless Sway; they are not hardware figures.\n"
    )


class Measurement:
    def __init__(
        self, binary: Path, output: Path, summons: int, idle_seconds: float, timeout: float
    ) -> None:
        self.binary = binary
        self.output = output
        self.summons = summons
        self.idle_seconds = idle_seconds
        self.timeout = timeout
        self.processes: list[subprocess.Popen[bytes]] = []
        self.logs = []
        self.runtime: Path | None = None

    def start_process(
        self, args: list[str], env: dict[str, str], log_name: str
    ) -> subprocess.Popen[bytes]:
        log = (self.output / log_name).open("wb")
        self.logs.append(log)
        process = subprocess.Popen(args, env=env, stdout=log, stderr=subprocess.STDOUT)
        self.processes.append(process)
        return process

    def stop(self) -> None:
        for process in reversed(self.processes):
            if process.poll() is None:
                process.terminate()
        for process in reversed(self.processes):
            if process.poll() is None:
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
        for log in self.logs:
            log.close()
        if self.runtime is not None:
            shutil.rmtree(self.runtime)

    def run(self) -> dict[str, object]:
        required = ("sway", "swaymsg", "grim", "wtype")
        missing = [tool for tool in required if shutil.which(tool) is None]
        if missing:
            raise FileNotFoundError(f"missing required tools: {', '.join(missing)}")

        icd = find_lavapipe_icd()
        runtime = Path(tempfile.mkdtemp(prefix="rune-perf-"))
        self.runtime = runtime
        for directory in ("run", "home", "config", "data", "cache"):
            (runtime / directory).mkdir(mode=0o700 if directory == "run" else 0o755)
        env = os.environ.copy()
        env.update(
            {
                "XDG_RUNTIME_DIR": str(runtime / "run"),
                "HOME": str(runtime / "home"),
                "XDG_CONFIG_HOME": str(runtime / "config"),
                "XDG_DATA_HOME": str(runtime / "data"),
                "XDG_CACHE_HOME": str(runtime / "cache"),
                "XDG_CURRENT_DESKTOP": "sway",
                "WLR_BACKENDS": "headless",
                "WLR_LIBINPUT_NO_DEVICES": "1",
                "WLR_RENDERER": "vulkan",
                "VK_ICD_FILENAMES": str(icd),
            }
        )
        env.pop("WAYLAND_DISPLAY", None)
        env.pop("DISPLAY", None)
        env.pop("SWAYSOCK", None)

        config = runtime / "sway.cfg"
        config.write_text(
            "output HEADLESS-1 resolution 1280x800 bg #202020 solid_color\n"
            "xwayland disable\n"
        )
        sway_env = env.copy()
        sway_env["XDG_RUNTIME_DIR"] = str(runtime / "run")
        sway = self.start_process(["sway", "-c", str(config)], sway_env, "sway.log")

        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            if sway.poll() is not None:
                raise RuntimeError("Sway exited before creating its sockets")
            wayland = next(
                (p for p in (runtime / "run").glob("wayland-*") if not p.name.endswith(".lock")),
                None,
            )
            sway_socket = next((runtime / "run").glob("sway-ipc.*.sock"), None)
            if wayland and sway_socket:
                env["WAYLAND_DISPLAY"] = wayland.name
                env["SWAYSOCK"] = str(sway_socket)
                break
            time.sleep(0.1)
        else:
            raise TimeoutError("Sway did not create its Wayland and IPC sockets")

        self.start_process(["wtype", "-s", "2147483647"], env, "wtype.log")
        empty_frame = wait_for_stable_screen(env, self.timeout)

        socket = self.output / "compass.sock"
        engine = self.start_process(
            [str(self.binary), "--socket", str(socket), "serve", "--no-hotkey"],
            env,
            "engine.log",
        )
        ping = [str(self.binary), "--socket", str(socket), "ping"]
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            if engine.poll() is not None:
                raise RuntimeError("Compass engine exited before answering ping")
            try:
                run_checked(ping, env, timeout=2)
                break
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                time.sleep(0.1)
        else:
            raise TimeoutError("Compass engine did not answer ping")

        ui_env = env.copy()
        ui_env.update(
            {"COMPASS_NO_ONBOARDING": "1", "RUST_LOG": os.environ.get("RUST_LOG", "info")}
        )
        ui = self.start_process(
            [str(self.binary), "--socket", str(socket), "ui"],
            ui_env,
            "ui.log",
        )
        wait_for_screen(env, empty_frame, changed=True, timeout_seconds=self.timeout)
        run_checked([str(self.binary), "--socket", str(socket), "toggle"], env)
        wait_for_screen(env, empty_frame, changed=False, timeout_seconds=self.timeout)

        hidden_samples = [read_process_memory(ui.pid)]
        cpu_before = read_process_cpu_ticks(ui.pid)
        cpu_start = time.monotonic()
        time.sleep(self.idle_seconds)
        cpu_elapsed = time.monotonic() - cpu_start
        cpu_after = read_process_cpu_ticks(ui.pid)
        cpu_seconds = (cpu_after - cpu_before) / os.sysconf("SC_CLK_TCK")

        latency_samples: list[float] = []
        shown_samples: list[dict[str, int]] = []
        for _ in range(self.summons):
            if ui.poll() is not None:
                raise RuntimeError("Rune UI exited during the measurement")
            started = time.monotonic_ns()
            run_checked([str(self.binary), "--socket", str(socket), "toggle"], env)
            wait_for_screen(env, empty_frame, changed=True, timeout_seconds=self.timeout)
            latency_samples.append((time.monotonic_ns() - started) / 1_000_000)
            shown_samples.append(read_process_memory(ui.pid))
            run_checked([str(self.binary), "--socket", str(socket), "toggle"], env)
            wait_for_screen(env, empty_frame, changed=False, timeout_seconds=self.timeout)
            hidden_samples.append(read_process_memory(ui.pid))

        latency_summary = summarize(latency_samples)
        return {
            "status": "ok",
            "renderer": "lavapipe",
            "compositor": "headless Sway",
            "summons": self.summons,
            "show_latency_ms": {
                "samples": latency_samples,
                "median": statistics.median(latency_samples),
                "min": latency_summary["min"],
                "max": latency_summary["max"],
            },
            "hidden_cpu_seconds": {
                "window_seconds": self.idle_seconds,
                "elapsed_seconds": cpu_elapsed,
                "seconds": cpu_seconds,
            },
            "memory_samples_kib": {"hidden": hidden_samples, "shown": shown_samples},
            "memory_kib": memory_report({"hidden": hidden_samples, "shown": shown_samples}),
        }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="path to the compass-rune binary")
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument(
        "--summons", type=int, default=int(os.environ.get("RUNE_PERF_SUMMONS", "20"))
    )
    parser.add_argument(
        "--idle-seconds", type=float, default=float(os.environ.get("RUNE_PERF_IDLE_SECONDS", "30"))
    )
    parser.add_argument("--timeout-seconds", type=float, default=60)
    args = parser.parse_args()
    args.output_dir.mkdir(parents=True, exist_ok=True)

    result: dict[str, object]
    measurement = Measurement(
        args.binary.resolve(),
        args.output_dir.resolve(),
        args.summons,
        args.idle_seconds,
        args.timeout_seconds,
    )
    try:
        if args.summons < 1 or args.idle_seconds < 0:
            raise ValueError("summons must be positive and idle seconds cannot be negative")
        result = measurement.run()
    except Exception as error:
        result = {"status": "error", "error": f"{type(error).__name__}: {error}"}
        print(f"Rune performance measurement failed: {result['error']}", file=sys.stderr)
    finally:
        measurement.stop()

    (args.output_dir / "rune-perf.json").write_text(json.dumps(result, indent=2) + "\n")
    report = markdown_report(result)
    (args.output_dir / "rune-perf.md").write_text(report)
    print(json.dumps(result, indent=2))
    print(report)
    return 0 if result["status"] == "ok" else 1


if __name__ == "__main__":
    raise SystemExit(main())
