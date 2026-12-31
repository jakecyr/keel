"""Time full builds and two-engine testing after independent one-body edits."""
import argparse
import json
import os
import platform
import random
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from feedback import suite
from measure import digest, version


def compare(work, binary, size, repeats, seed):
    cache = dict(os.environ, KEEL_CACHE_DIR=str(work / "cache"))
    modes = {
        "build": ["build", "input.keel", "-o", "app"],
        "test": ["test", "input.keel", "--engine", "both", "--seed", "42", "--cases", "100"],
    }
    modes["incremental"] = modes["build"] + ["--incremental"]
    modes["reuse"] = modes["test"] + ["--reuse-tests"]
    order = random.Random(seed)
    observations = []
    for iteration in range(repeats + 1):
        # Keep offsets stable and change a different constant each time.
        source = suite(size, 1000 + iteration) + f"fn main() {{ assert offset_{size//2}(1) == {size//2 + 1} }}\n"
        (work / "input.keel").write_text(source)
        for mode in order.sample(list(modes), len(modes)):
            start = time.perf_counter_ns()
            result = subprocess.run([binary, *modes[mode], "--json"], env=cache, cwd=work,
                                    check=True, capture_output=True, text=True)
            ms = (time.perf_counter_ns() - start) / 1e6
            report = json.loads(result.stdout)
            sample = dict(mode=mode, edit=iteration, ms=ms, status=report["status"],
                          revision=report["revision"], source_sha256=digest(work / "input.keel"))
            if modes[mode][0] == "test":
                expected = [(f"shift {i}", "TESTED", 100, 42,
                             bool(iteration and mode == "reuse" and i != size//2)) for i in range(size)]
                if report["differential"]["status"] != "TESTED":
                    raise RuntimeError(report)
                for engine in [report, report["differential"]["reference"]]:
                    observed = [(t["name"], t["status"], t["cases"], t["seed"], t.get("cached", False))
                                for t in engine["tests"]]
                    if engine["status"] != "TESTED" or expected != observed:
                        raise RuntimeError("unexpected case, outcome, or cache hit")
                sample["reused_tests"] = report.get("cache", {}).get("reused", 0)
            else:
                if report["status"] != "BUILT":
                    raise RuntimeError(report)
                subprocess.run([work / "app"], check=True, cwd=work)
                if mode == "incremental":
                    build = report["build"]
                    sample.update({k: build[k] for k in ["compiled_objects", "reused_objects"]})
                    if not build["compiled_objects"] or bool(iteration) != bool(build["reused_objects"]):
                        raise RuntimeError(build)
            observations.append(sample)
    return {
        "kind": "Local scripted Keel CLI. Edit 0 starts with an empty private cache and is excluded from medians.",
        "functions_with_properties": size, "order_seed": seed, "repeats": repeats,
        "commands": {k: ["keel", *v, "--json"] for k, v in modes.items()},
        "compiler_sha256": digest(binary), "head": version(["git", "rev-parse", "HEAD"]),
        "compiler_sources_diff": version(["git", "status", "--porcelain", "--", "src", "Cargo.*"]),
        "os": platform.platform(), "cpu": platform.processor(),
        "cc": version([os.environ.get("CC", "cc"), "--version"]), "rustc": version(["rustc", "--version"]),
        "median_ms": {k: statistics.median(x["ms"] for x in observations if x["mode"] == k and x["edit"])
                      for k in modes}, "samples": observations,
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeats", type=int, default=11)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        data = compare(Path(folder), Path("target/release/keel").resolve(), 200, args.repeats, 42)
    args.output.write_text(json.dumps(data, indent=2) + "\n")
    print(data["median_ms"])
