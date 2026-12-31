"""Compare two local release compilers on the same scripted work. No model calls."""
import argparse
import json
import os
import platform
import random
import statistics
import sys
import tempfile
import time
from pathlib import Path

from measure import digest, measure, percentile, service_benchmarks, version


def suite(size, delta):
    # Only the middle function changes. Neither tests nor generator domains do.
    lines = []
    for i in range(size):
        body = f"n + {i}"
        if i == size // 2 and delta:
            body = f"n + {delta} + {i} - {delta}"
        lines += [f"fn offset_{i}(n: Int) -> Int {{ return {body} }}",
                  f'property "shift {i}" (n in gen.int(min: -1000, max: 1000)) {{',
                  f"    assert offset_{i}(n) - n == {i}", "}"]
    return "\n".join(lines) + "\n"


def membership(size, trials, modulus):
    cycles, tail = divmod(trials, modulus)
    hits = cycles * min(size, modulus) + min(size, tail)
    return f"""fn main() {{
    var items = []
    var i = 0
    while i < {size} {{
        list.push(edit items, i)
        i = i + 1
    }}
    var hits = 0
    i = 0
    while i < {trials} {{
        if list.contains(items, i % {modulus}) {{ hits = hits + 1 }}
        i = i + 1
    }}
    assert hits == {hits}
}}
"""


def checked_run(work, command, expected_test=None):
    result = measure(command, work)
    if result["returncode"] != 0:
        raise RuntimeError(result)
    if expected_test is not None:
        report = json.loads(result["stdout"])
        expected = [(expected_test, "TESTED", 100, 42)]
        for engine in [report, report["differential"]["reference"]]:
            observed = [(t["name"], t["status"], t["cases"], t["seed"]) for t in engine["tests"]]
            if observed != expected or engine["status"] != "TESTED":
                raise RuntimeError(report)
        if report["differential"]["status"] != "TESTED":
            raise RuntimeError(report)
    return round(result["elapsed_ms"], 4)


def compare(compilers, work, repeats, size, seed):
    rng = random.Random(seed)
    samples = {}
    config = {
        "large": (16385, 32770, 32770),
        "early": (16385, 20_000_000, 4),
        "small": (8, 20_000_000, 16),
    }
    report = {
        "kind": "scripted Keel feedback and runtime comparison",
        "agent_cost": "UNKNOWN",
        "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "os": platform.platform(), "arch": platform.machine(),
        "cpu": version(["sysctl", "-n", "machdep.cpu.brand_string"]) if sys.platform == "darwin" else platform.processor(),
        "python": platform.python_version(), "cpu_count": os.cpu_count(),
        "cc": version([os.environ.get("CC", "cc"), "--version"]),
        "rustc": version(["rustc", "--version"]), "git_base": version(["git", "rev-parse", "HEAD"]),
        "git_status": version(["git", "status", "--short"]),
        "compiler_sha256": {name: digest(exe) for name, exe in compilers.items()},
        "script_sha256": digest(__file__), "measure_sha256": digest(Path(__file__).with_name("measure.py")), "repeats": repeats, "order_seed": seed,
        "properties": size, "list_size_trials_modulus": config, "source_sha256": {},
        "native_flags": "-std=c11 -O2 -g", "runs_ms": samples,
        "scope": "One warm-up per CLI/runtime command. Fresh processes, OS cache uncontrolled. Service uses separate processes with an initial check and exact hits before body edits. All observations must pass.",
    }
    commands = {}
    for label, params in config.items():
        path = work / (label + ".keel")
        path.write_text(membership(*params))
        report["source_sha256"][path.name] = digest(path)
        for name, compiler in compilers.items():
            binary = work / f"{name}-{label}"
            checked_run(work, [compiler, "build", path, "-o", binary, "--json"])
            commands[f"{label}_{name}"] = ([binary], None)
    target = f"shift {size // 2}"
    base = ["test", "edit.keel", "--engine", "both", "--cases", "100", "--seed", "42", "--json"]
    for name, compiler in compilers.items():
        commands[f"filter_{name}"] = ([compiler, *base, "--filter", target], target)
    base = [compilers["after"], *base]
    commands["affected_after"] = ([*base, "--affected-by", f"offset_{size // 2}"], target)
    commands["since_after"] = ([*base, "--since", "base.keel"], target)
    (work / "base.keel").write_text(suite(size, 0))
    report["source_sha256"]["base.keel"] = digest(work / "base.keel")
    for trial in range(repeats + 1):
        (work / "edit.keel").write_text(suite(size, trial + 1))
        report["source_sha256"][f"edit_{trial}"] = digest(work / "edit.keel")
        for key in rng.sample(list(commands), len(commands)):
            command, expected = commands[key]
            elapsed = checked_run(work, command, expected)
            group = "warmup_ms" if trial == 0 else "runs_ms"
            report.setdefault(group, {}).setdefault(key, []).append(elapsed)
    # Alternate the order of service batches to reduce drift.
    report["service_declarations"] = 2500
    report["service_stats"] = {}
    for order in (list(compilers), list(reversed(compilers))):
        for name in order:
            result = service_benchmarks(compilers[name], report["service_declarations"], repeats)
            edits = result["unique_body_edit_cache_misses"]
            if (result["returncode"] or result["first_check"]["returncode"] or edits["failures"]
                    or result["exact_source_cache_hits"]["failures"] or not result["cache_behavior_verified"]):
                raise RuntimeError(result)
            stats = result["final_stats"]["result"]
            report["service_stats"].setdefault(name, []).append(stats)
            samples.setdefault(f"service_edit_{name}", []).extend(
                round(s["elapsed_ms"], 4) for s in edits["samples"])
    if report["compiler_sha256"] != {name: digest(exe) for name, exe in compilers.items()}:
        raise RuntimeError("compiler changed during the run")
    report["summary_ms"] = {key: {"p50": round(statistics.median(values), 4),
                                 "p95": percentile(values, 95)} for key, values in samples.items()}
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, default=Path("target/release/keel"))
    parser.add_argument("--repeats", type=int, default=9)
    parser.add_argument("--properties", type=int, default=200)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.repeats < 1 or args.properties < 2:
        parser.error("need at least one repeat and two properties")
    if args.output.exists():
        parser.error("use a new output file to preserve prior measurements")
    with tempfile.TemporaryDirectory(prefix="keel-feedback-") as temp:
        report = compare({"before": args.before.resolve(), "after": args.after.resolve()},
                         Path(temp), args.repeats, args.properties, 42)
    with args.output.open("x") as output:
        output.write(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print(json.dumps(report["summary_ms"], indent=2, sort_keys=True))
