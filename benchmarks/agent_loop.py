"""Compare CLI feedback and a small checked arithmetic workload. No inference."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess
import tempfile
import time


def digest(data):
    return hashlib.sha256(data).hexdigest()


def recurrence(n):
    x = 7
    for _ in range(n):
        x = (x * 48271 + 17) % 2147483647
    return x


def sources(n):
    # A closed function with no IO. The executable must check the independent result.
    expected = recurrence(n)
    body = """    while i < n {
        x = (x * 48271 + 17) % 2147483647
        i = i + 1
    }"""
    return {
        "blood": f"""namespace sample
pub fn calculate(n: i64) -> i64 {{
    let x: i64 = 7
    let i: i64 = 0
{body}
    x
}}
pub fn main() {{ assert calculate({n}) == {expected} }}
test "recurrence" {{ assert calculate(1) == 337914 }}
""",
        "keel": f"""fn calculate(n: Int) -> Int {{
    var x = 7
    var i = 0
{body}
    return x
}}
fn main() {{ assert calculate({n}) == {expected} }}
test "recurrence" {{ assert calculate(1) == 337914 }}
""",
        "rust": f"""fn calculate(n: i64) -> i64 {{
    let mut x: i64 = 7;
    let mut i: i64 = 0;
{body.replace('2147483647', '2147483647;').replace('i + 1', 'i + 1;')}
    x
}}
fn main() {{ assert_eq!(calculate({n}), {expected}); }}
""",
    }


def fixture(size):
    declarations = ["fn identity(x: Int) -> Int { return x }"]
    declarations += [f"fn f{i}(x: Int) -> Int {{ return identity(x) + {i} }}" for i in range(size)]
    declarations += [f'test "case {i}" {{ assert f{i}(0) == {i} }}' for i in range(min(size, 64))]
    return "\n".join(declarations) + "\n"


def measure(args, report):
    binaries = {"old": args.before.resolve(), "keel": args.after.resolve()}
    if args.blood:
        binaries.update(blood=args.blood.resolve(), rust=Path(shutil.which("rustc") or "rustc"))
    encoding = None
    if args.tokens:
        import tiktoken
        encoding = tiktoken.get_encoding("o200k_base")
        report["tokenizer"] = [encoding.name, tiktoken.__version__]
    report["cc_version"] = subprocess.check_output(
        [os.environ.get("CC", "cc"), "--version"], text=True).splitlines()[0]
    report["python"] = platform.python_version()
    report["cpu_count"] = os.cpu_count()
    report["driver_sha256"] = digest(Path(__file__).read_bytes())
    report["compilers"] = {name: digest(path.read_bytes()) for name, path in binaries.items()}
    randomizer = random.Random(42)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        home = root / "home"
        home.mkdir()
        work = root / "work"
        work.mkdir()
        report["commands"] = {}
        report["measurements"] = {}
        report["sizes"] = {}

        def run(label, command):
            env = os.environ.copy()
            env["KEEL_CACHE_DIR"] = str(root / "cache")
            if command[0] == "blood":
                env = {"PATH": os.environ["PATH"], "HOME": str(home), "BLOOD_NO_VERDICT_CACHE": "1"}
            report["commands"][label] = command
            argv = [str(binaries.get(command[0], command[0])), *command[1:]]
            start = time.perf_counter_ns()
            p = subprocess.run(argv, env=env, cwd=work, capture_output=True, timeout=120)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            if p.returncode:
                report["failed_command"] = [label, p.returncode]
                raise RuntimeError(f"{label} failed: {p.stderr[:500]!r}")
            return elapsed, p.stdout

        def sample(name, commands, check):
            rows = {key: [] for key in commands}
            for _ in range(args.repeats):
                order = list(commands)
                randomizer.shuffle(order)
                for key in order:
                    ms, data = run(f"{name}/{key}", commands[key])
                    check(key, data)
                    rows[key].append(ms)
            report["measurements"][name] = {
                k: {"samples_ms": values, "median_ms": statistics.median(values)}
                for k, values in rows.items()
            }

        text = fixture(args.declarations)
        report["fixture_sha256"] = digest(text.encode())
        (work / "large.keel").write_text(text)
        inspect = ["inspect", "large.keel", "--json"]
        _, expected = run("baseline", ["old", *inspect])
        expected = json.loads(expected)
        assert len(expected["functions"]) == args.declarations + 1

        def identical(_, data):
            if json.loads(data) != expected:
                raise ValueError("inspection output differs")

        sample("inspect", {k: [k, *inspect] for k in ("old", "keel")}, identical)
        for key, cmd in {
            "full_context": ["keel", "agent", "context", "large.keel", "--json"],
            "map": ["keel", "agent", "context", "large.keel", "--compact", "--json"],
            "full_tests": ["keel", "test", "large.keel", "--engine", "reference", "--json"],
            "summary": ["keel", "test", "large.keel", "--engine", "reference", "--summary", "--json"],
        }.items():
            _, data = run(key, cmd)
            record = json.loads(data)
            if key == "full_context":
                assert record["context"] == expected
            elif key == "map":
                assert record["revision"] == expected["revision"]
                assert record["function_count"] == len(expected["functions"])
            else:
                assert record["status"] == "TESTED"
                count = min(args.declarations, 64)
                if key == "full_tests":
                    assert len(record["tests"]) == count
                    assert all(t["status"] == "TESTED" for t in record["tests"])
                else:
                    assert record["summary"]["passed"] == count and record["summary"]["cached"] == 0
            # Normalize ephemeral sandbox names before counting bytes or tokens.
            text = data.decode().replace(str(work.resolve()), "project")
            report["sizes"][key] = {"bytes": len(text.encode())}
            if encoding:
                report["sizes"][key]["tokens"] = len(encoding.encode_ordinary(text))
        if not args.blood:
            return

        for key in ["blood", "rust", "keel"]:
            report.setdefault("versions", {})[key] = run(key + "_version", [key, "--version"])[1].decode().strip()
        (work / "package.blood").write_text('Package { name: "sample"\n version: "0.1.0"\n entry: "sample.main" }\n')
        builds = {
            "keel": ["keel", "build", "program.keel", "-o", "keel-app", "--json"],
            "rust": ["rust", "-C", "overflow-checks=yes", "-C", "opt-level=2", "program.rs", "-o", "rust-app"],
            "blood": ["blood", "build", "--release", "--opt", "2", "--offline", "-o", "blood-app"],
        }
        for language, source in sources(args.iterations).items():
            file = {"keel": "program.keel", "blood": "main.blood", "rust": "program.rs"}[language]
            (work / file).write_text(source)
            report.setdefault("source_sha256", {})[language] = digest(source.encode())
            report.setdefault("build_ms", {})[language] = run("build/" + language, builds[language])[0]

        def silent(_, data):
            if data:
                raise ValueError("unexpected program output")

        def passed(key, data):
            row = json.loads(data)
            if key == "blood":
                assert row["executed"] == row["passed"] == 1 and row["cached"] == 0
            else:
                assert row["status"] == "TESTED" and len(row["tests"]) == 1
                assert not row["tests"][0].get("cached")
                if key == "incremental":
                    assert row["build"]["reused_test_worker"]

        sample("process", {k: ["./" + k + "-app"] for k in builds}, silent)
        incremental = ["keel", "test", "program.keel", "--engine", "native", "--incremental", "--json"]
        _, cold = run("populate-worker", incremental)
        passed("cold", cold)
        assert not json.loads(cold)["build"]["reused_test_worker"]
        sample("one_test", {
            "incremental": incremental,
            "blood": ["blood", "test", "--offline", "--engine", "native", "--json"],
            "keel": ["keel", "test", "program.keel", "--engine", "native", "--json"],
            "reference": ["keel", "test", "program.keel", "--engine", "reference", "--json"],
        }, passed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("before", "after", "output"):
        parser.add_argument("--" + flag, type=Path, required=True)
    parser.add_argument("--blood", type=Path)
    parser.add_argument("--tokens", action="store_true")
    parser.add_argument("--repeats", type=int, default=9)
    parser.add_argument("--iterations", type=int, default=2000000)
    parser.add_argument("--declarations", type=int, default=2000)
    args = parser.parse_args()
    if not __debug__ or not (1 <= args.repeats <= 100 and 1 <= args.iterations <= 100000000
                             and 1 <= args.declarations <= 10000):
        parser.error("use normal Python and positive bounded workload sizes")
    report = {"schema": 1, "agent_efficiency": "UNKNOWN", "status": "FAILED",
              "iterations": args.iterations, "declarations": args.declarations,
              "repeats": args.repeats, "seed": 42, "os": platform.system(),
              "os_release": platform.release(), "architecture": platform.machine()}
    with args.output.open("x") as dest:
        try:
            measure(args, report)
            report["status"] = "COMPLETE"
        finally:
            json.dump(report, dest, indent=2, sort_keys=True)
            dest.write("\n")


if __name__ == "__main__":
    main()
