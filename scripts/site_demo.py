#!/usr/bin/env python3
"""Compile the site's two modules and check the deadline regression on both engines."""
import argparse
import base64
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
HTML = ROOT / "site/index.html"
EXAMPLE = ROOT / "examples/counterexample.keel"


def compile_demo(compiler):
    original = EXAMPLE.read_text()
    if original.count("now <= deadline") != 1:
        raise ValueError("Update the site for the new deadline example")
    modules = {}
    with tempfile.TemporaryDirectory() as temp:
        src = Path(temp) / EXAMPLE.name
        target = src.with_suffix(".wasm")
        for name, expected in [("before", "FAILED"), ("after", "TESTED")]:
            src.write_text(original if name == "before" else original.replace("now <=", "now <"))
            result = subprocess.run([compiler, "test", src, "--engine", "both", "--value", "0",
                                     "--affected-by", "is_fresh", "--trace", "--json"],
                                    text=True, capture_output=True)
            report = json.loads(result.stdout)
            diff = report["differential"]
            if diff["mismatches"] or (result.returncode == 0) != (expected == "TESTED"):
                raise ValueError(report)
            for engine in [report, diff["reference"]]:
                test, = engine["tests"]
                if engine["status"] != expected or test["status"] != expected:
                    raise ValueError(report)
                if expected == "FAILED" and test["failure"]["kind"] != "assertion_failure":
                    raise ValueError(report)
            subprocess.run([compiler, "build", src, "--target", "wasm", "-o", target],
                           check=True, stdout=subprocess.DEVNULL)
            modules[name] = base64.b64encode(target.read_bytes()).decode()
    # Check the page's independent three-case oracle against the emitted bytes.
    subprocess.run(["node", "-e", """
        const modules = JSON.parse(process.argv[1]);
        for (const [name, expected] of [['before', [1,1,0]], ['after', [1,0,0]]]) {
            const mod = new WebAssembly.Module(Buffer.from(modules[name], 'base64'));
            const {is_fresh} = new WebAssembly.Instance(mod).exports;
            expected.forEach((value, i) => {
                if (is_fresh(BigInt(i - 1), 0n) !== value) throw Error(name);
            });
        }
    """, json.dumps(modules)], check=True)
    return modules


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sync", action="store_true")
    parser.add_argument("--compiler", type=Path, default=ROOT / "target/release/keel")
    args = parser.parse_args()
    modules = compile_demo(args.compiler.resolve())
    html = HTML.read_text()
    updated, count = re.subn(r'(<script id="deadline-demo" type="application/json">).*?(</script>)',
                             lambda m: m[1] + json.dumps(modules) + m[2], html)
    if count != 1:
        raise ValueError("Expected one deadline demo")
    if args.sync:
        HTML.write_text(updated)
    elif updated != html:
        raise ValueError("Refresh the embedded modules with scripts/site_demo.py --sync")


if __name__ == "__main__":
    main()
