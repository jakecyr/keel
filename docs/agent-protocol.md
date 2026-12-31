# Agent protocol

The installed CLI carries its documentation, so agents do not need repository checkout paths or web access:

```sh
keel agent context . --compact --json
keel agent search list.lower_bound --json
keel agent spec packages
keel agent commands --json
keel agent context --json
keel agent context . --symbol route --json
keel agent spec language
keel agent spec collections
keel agent spec protocol
keel api list.get --json
```

`agent context` combines the compact language reference, command catalog, optional project metadata, and a bounded `inspect` bundle. Without a project argument it returns bootstrap instructions. `--max-chars N` controls implementation snippets; metadata and the reference are additional. `incomplete` indicates source truncation. Test-file protection, holes, and unsupported language features are explicit. These documents are versioned with the binary; `keel --version` identifies the toolchain.

`agent spec` is read-only. Topics `language`, `collections`, and `protocol` select the embedded references. `agent commands` provides machine-readable command purposes. There is no model provider dependency.

## Small responses and acceptance

`keel agent context . --compact --json` returns a revision, function
signatures, type names, holes and counts. The default 3,000-character
budget covers signatures. When `incomplete` is true, increase `--max-chars`
or request `--symbol NAME` for an implementation, dependencies, callers,
source location, protection and affected tests. Full context remains available.
`keel agent search QUERY` finds up to ten matching lines in the installed
guides. All search terms must occur on the same line, ignoring case.

`keel test . --list --affected-by NAME --json` uses the same checked selection
as execution and returns PLANNED with zero executed tests. Empty selections
are UNKNOWN. For a shorter report, pass `--summary` to test or verify.
Successful rows are counted, including cached rows. Failures, bounded model
results, mismatches and replay data remain visible. Reported cases may
include historical passes. Omit summary for per-case details and traces.

`keel verify . --summary --json` checks formatting, types, ownership,
effects, holes and lint warnings. It runs every test fresh under both engines
when those checks pass. Selection and reuse flags are rejected. In CI, use the
exit code and retain the JSON. Use `--workspace` for an explicit set of projects.
`keel agent spec packages` covers lock review, workspace limits and pinned sources.

## Focused validation

`keel inspect . --symbol NAME --json` and the corresponding agent context
return `affected_tests`. These are all tests that can reach the named function
through calls, including contracts and named workers. The graph includes paths
that might never execute for a particular input.

- `keel test . --affected-by NAME --engine reference --json` quickly runs that subset.
- `keel test . --since ../baseline --engine both --json` compares against a
  previous source file or project directory. Both snapshots must check. Keel
  compares complete declarations by name and source text, including headers,
  contracts, properties and their generator bounds. It selects new or changed
  tests and tests reaching any new or changed function. Type changes select every test. Removed declarations
  are listed separately. A baseline is a path, not a Git ref or a passing run.
- `--filter TEXT` selects an exact test name first, then substring matches if
  there is no exact match. Choose one selector per run.

The whole current source is checked first. Both engines run the same selection
in source order. The native compiler emits only selected tests and their
transitive function dependencies. Diagnostics use the full source revision.
`selection` gives the mode and selected, omitted and total test counts.
An empty selection is UNKNOWN and exits nonzero. Review acceptance changes
separately, including changes to helper functions. No results are carried
forward from the baseline. A focused pass says nothing about omitted tests,
external changes or other seeds. Finish with `keel test . --engine both --json`.
The edit request mode `affected_checks_and_tests` still requires the full
native suite.

## Persistent service

Run `keel serve --max-cache-mib 64`. Send one JSON object per line; stdout returns one JSON response per line. Diagnostics and normal results are under `result`; invalid protocol requests use `error`. IDs are echoed. Example requests:

```json
{"id":1,"method":"check","path":"."}
{"id":2,"method":"inspect","path":".","args":["--symbol","route","--max-chars","4000"]}
{"id":3,"method":"test","path":".","args":["--cases","1000","--seed","42","--engine","both"]}
{"id":4,"method":"check","source":"fn main() {}"}
{"id":5,"method":"stats"}
{"id":6,"method":"shutdown"}
```

Methods are `check`, `inspect`, `test`, `lint`, `format`, `stats`, and `shutdown`. Provide either `path` or `source`, never both. A path may be a file, a project directory, or `keel.json`. `args` contains the corresponding CLI options. Service `format` returns formatted source without writing. Structural writes use the revision-bound CLI edit operation.

The service caches exact-source snapshots. On a miss, Keel parses the full
source and rebuilds signatures. If the last cached snapshot checked without
holes and all type definitions and function headers match in order, Keel reuses the checks and call
edges of byte-identical declarations at corresponding positions. It always
checks edited bodies. `stats.reused_declarations` counts reused checks on
successful misses, separately from exact snapshot hits. Tests execute afresh by default. Cache byte accounting is conservative estimation, not an OS memory reservation. `stats` reports hits, misses, estimated bytes, and entry count. Inputs are limited to 4 MiB of source and 8 MiB per JSON line. Tests execute with per-worker and suite time budgets; Linux workers also enforce the configured address-space limit. Platform limitations are reported.

## Project initialization

`keel init PATH` creates a CLI project with `keel.json`, `src/main.keel`, `tests/acceptance.keel`, a deny-by-default runtime policy, and guidance in `AGENTS.md` and `CLAUDE.md`. It supports an existing directory if the generated source/manifest paths are unused. Existing human instructions are preserved; only a clearly marked Keel-managed block is added or updated. Re-running init on an existing Keel project refreshes that block without rewriting source or tests.

The generated guidance directs agents to `keel agent context . --json` first. It does not embed a long, stale duplicate specification or require a vendor-specific plugin. The installed compiler remains the authoritative supported-language reference.

## Diagnosing a failure

Run `keel test examples/offline.keel --filter "retry without" --trace --json`.
Select one test or property. Trace mode defaults to the reference engine.
With `--engine both` look under `differential.reference.tests[0].trace`.
The trace follows the reported failing input through shrinking or shows the
last passing case. The most recent 128 call sites, returns, branches, loop
iterations, assertions and faults include byte offsets, depth and up to 80
characters of event detail. Check `omitted` and `truncated` before interpreting
missing events. Trace mode adds overhead and still obeys execution limits.

In either engine a failed direct comparison in an assertion or contract
reports `failure.comparison` with `operator`, `actual` (left) and `expected`
(right). Operands run once in source order. Integers and booleans appear
directly. Text reports a redaction marker and byte count, lists give length
and options and results give their tag. Numeric data, identifiers and test
names are visible. Use synthetic data for sensitive scenarios.

## Opt-in local reuse

```sh
keel build . --incremental --json
keel test . --engine both --incremental --reuse-tests --json
keel test . --engine both --json
```

The final command always compiles and executes afresh. Use it for acceptance.
The two flags are independent.

- `--incremental` on build, run or native tests compiles separate C objects and
  links a new application binary. For native tests without the XML adapter,
  an exact match of every object key can also restore the linked worker.
  Check `build.reused_test_worker`. Its cases still run under the requested
  seed and limits unless historical passes are requested separately.
  With standard include settings, up to eight selected functions and tests
  compile as one unit. A warm run checks the recorded system header contents
  and executable digest before launch. With custom include settings the
  compiler preprocesses the headers afresh. Larger projects group declarations to limit compiler invocations.
  Global state lives in the driver, including permission checks and test services.
  The key includes the Keel executable, C toolchain, flags, expanded system
  headers or their fingerprints, runtime, signatures and generated code. A change in byte offsets
  can invalidate later objects. Inspect `build.compiled_objects`,
  `build.reused_objects` and `build.elapsed_us`. Cold builds can be slower.
- `--reuse-tests` restores completed passes only. Each key covers the exact test,
  including fixture and generator declarations, reachable function bodies,
  contracts, type definitions, Keel executable, platform, selected engine and
  execution options. Native keys include C compiler identity and toolchain
  settings. This is local development evidence. Clear the cache after changes
  to the external host environment. Replays, traces, holes, host XML and
  parallel workers bypass result reuse. A missing or corrupt entry triggers
  execution. Empty selections stay UNKNOWN.
- `cache.reused` counts restored tests. Each restored row includes `cached: true`
  and `tested_revision`. Test results may apply across revisions if unrelated
  code changed. Cached evidence is historical. It says nothing about whether a
  new run would finish within its current resource budget.

The private local store is `$HOME/.cache/keel/v1` or `$KEEL_CACHE_DIR/v1`
when an absolute override is set. It contains executable build artifacts and
test metadata. Use a trusted local directory. Entries have integrity checks,
without authentication against the owner. No automatic eviction runs. The
versioned cache directory is disposable when no build is using it.

## Process benchmarks

`keel bench . --samples 9 --max-median-us 20000 --json` compiles once,
warms up once, then launches the executable for every sample. Only a main
with no effects or stdout is eligible. Every run must succeed and produce
identical stdout within the 64 KiB capture limit. Include assertions for
correctness. Empty stdout alone proves nothing. The optional median budget
fails the command if exceeded. The default timeout is 5 seconds per run.
Results include compilation time, raw microseconds, median, nearest-rank p95,
architecture and stdout digest. Startup, polling and output capture affect
short samples. This measures a whole process and does not time individual calls.

## Profiling

`keel test examples/scans.keel --engine both --profile --json` reports CLI
load, parse/check, command and overall elapsed microseconds under `timing_us`.
The command interval includes native compilation and execution. The reference
engine adds `reference_profile` with interpreted calls, cases including any
shrink attempts, evaluator steps and cumulative owned-payload accounting.
Profiling bypasses test-result reuse. CLI check and build support timings too.

`keel run examples/scans.keel --profile` writes the executable's native profile
as one JSON line on stderr at normal exit. `build --profile` instruments the
resulting executable the same way. It counts Keel function entries, runtime
allocation requests and requested bytes, including reallocations. These are
neither peak live bytes nor allocations internal to third-party libraries.
Instrumentation adds overhead. Measure performance with an ordinary build.

## Native tuning and function timing

Set `KEEL_NATIVE_PROFILE` to `dev` for -O0, `release` for the default
-O2 with debug information, `speed` for -O3 with link-time optimization,
or `size` for -Os with link-time optimization. LTO needs linker support.
Numeric checks remain active. Build and benchmark JSON records the flags.

```sh
keel bench . --function score --input 7 --expect 14 --iterations 10000 --samples 9 --json
KEEL_NATIVE_PROFILE=speed keel build . --pgo -o build/trained --json
```

The function form needs a public pure fn(Int) returning Int. Each sample
checks every invocation against the supplied result. Timings include process
startup. Compare the same iteration count and host. A mismatch fails the run.

Optional `--pgo` on build or bench executes the pure entry point once without
host permissions and compiles again using the resulting profile. It requires
Clang with its profiling runtime and matching llvm-profdata (via xcrun on
macOS). Training is limited to five seconds on build, or the benchmark timeout
on bench. Build training cannot combine with --profile or --incremental.
The compiler discards training files. Use a representative workload and
measure the result before adopting an optimization profile.

Use `keel agent context . --compact --symbol TYPE --json` to fetch a data
declaration or field trait. Quote a concrete instantiation such as
`'Pair<Int,Text>'` in the shell. The response includes field types and names
for referenced nominal types, along with the project revision.
