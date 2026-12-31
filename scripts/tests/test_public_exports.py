"""Catch accidental publication of local data in recorded benchmark evidence."""
import hashlib
import json
from pathlib import Path
import re
import unittest

RESULTS = Path(__file__).resolve().parents[2] / "benchmarks" / "results"
LOCAL_PATH = re.compile(
    r"/(?:Users|home|Volumes)/[^/\s]+/|/(?:private/)?(?:tmp|var/folders)/"
    r"|[a-z]:[\\/]+Users[\\/]+", re.IGNORECASE
)
SESSION = re.compile(r"\b[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\b", re.IGNORECASE)


def digest(data):
    encoded = json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(encoded.encode()).hexdigest()


class PublicExportTests(unittest.TestCase):
    def test_benchmark_exports_omit_local_paths_and_session_ids(self):
        for path in RESULTS.rglob("*"):
            if path.suffix not in {".json", ".jsonl", ".txt"}:
                continue
            text = path.read_text()
            # Report the filename only. CI logs are public too.
            if LOCAL_PATH.search(text) or SESSION.search(text):
                self.fail(f"Review private identifiers in {path.relative_to(RESULTS)}")

    def test_published_trial_integrity_and_event_ledgers(self):
        def check(record, label):
            seal = record.pop("integrity_sha256")
            self.assertEqual(seal, digest(record), label)
            self.assertEqual(record["events_sha256"], digest(record["events"]), label)
            if "prompt" in record:
                self.assertEqual(record["prompt_sha256"], digest(record["prompt"]), label)
                self.assertEqual(record["prompt_bytes"], len(record["prompt"].encode()), label)

        for record in json.loads((RESULTS / "pilot-trials.json").read_text()):
            check(record, "pilot")
        for path in RESULTS.glob("*/trial-*/record.json"):
            label = str(path.relative_to(RESULTS))
            record = json.loads(path.read_text())
            check(record, label)
            events = path.with_name("events.jsonl").read_text().splitlines()
            self.assertEqual(digest([json.loads(line) for line in events]), record["events_sha256"], label)
