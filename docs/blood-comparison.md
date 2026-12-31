# What Keel can learn from Blood

**Recommendation for agents.** Make the shortest useful feedback loop easy to
discover. Start with the affected tests, give failures reproducible inputs,
and run the full suite before accepting an edit. Keel already has revision-bound
body edits, protected acceptance files, typed holes, offline API lookup, integer
property shrinking and two independent execution engines. Keep those safeguards.

This review compares Keel [c51007a51f](https://github.com/jakecyr/keel/tree/c51007a51f)
and the integrated compiler with Blood
[7d1a78e](https://github.com/anomalyco/blood/tree/7d1a78ee168ae5abf08772b22d0c817fffd873ee)
on December 30, 2026. Both languages are experimental.

## Direct comparison on December 31, 2026

The [raw observations](../benchmarks/results/agent-loop-2026-12-31.json)
and [reproduction instructions](../benchmarks/README.md#inspect-output-size-and-compare-the-feedback-loop)
cover nine runs per command on one Apple Silicon Mac. The Blood executable
was [0.0.28](https://github.com/anomalyco/blood/releases/tag/v0.0.28).
The capability review also checked its
[development guides at 28be019](https://github.com/anomalyco/blood/tree/28be0190c321b4931529a9ff4384b8f5f8667dcd/docs/guide).
The two versions may differ.

| Task | Median elapsed time |
| --- | ---: |
| Inspect 2,001 functions in Keel at `86b1449469` | 31.60 ms |
| Inspect the same project with indexed declarations and callers | 13.09 ms |
| Execute one Keel example in the reference engine | 3.93 ms |
| Run one Blood native test with verdict reuse disabled | 41.57 ms |
| Run one Keel native test with a warm incremental worker | 79.65 ms |
| Compile and run one Keel native test from scratch | 126.04 ms |

The inspection comparison requires identical decoded reports. The worker
reuses a linked executable and runs the test again. Blood has the faster
native feedback path here. Keel agents can use the reference engine while
editing and require both engines for acceptance.

For a two-million-step integer recurrence with an independent final assertion,
median process times were 8.13 ms for Keel, 8.37 ms for Blood and 8.44 ms for
Rust. This includes startup. The differences are small, compiler defaults
vary, and the result does not establish a general speed ranking.

| CLI output on the same fixture | Full tokens | Reduced tokens | What the smaller response omits |
| --- | ---: | ---: | --- |
| Agent context | 342,052 | 1,455 | Full guide, command catalog, graph and signatures past the character budget |
| 64 passing reference examples | 2,942 | 106 | Individual passing rows |

Counts use `o200k_base` on normalized stdout. The compact map is **partial**.
Use the revision to fetch the relevant symbol. A full interaction may need
additional turns. Neither response sizes nor wall times measure task acceptance,
total model tokens or spending.

## Choosing the next capability

| Area | This Keel update | Remaining work relative to Blood |
| --- | --- | --- |
| Performance | One call index per inspection, linked test workers, ordered integer operations, bounded whole-process `bench` with output checks and a median budget | Investigate native compiler startup and worker launch separately. Blood supports per-function benchmarks, profiles, LTO and PGO. |
| Language | Checked list sum, in-place sort and reverse, binary lower bound, mathematical properties in both engines | Numeric widths, floats, general generic containers, traits, closures, byte views and broader target support need type and runtime designs. |
| Packages | Offline catalog, bundled `stats` and `ordered`, explicit GitHub file fetch with independent checksum, reviewed per-package pin updates, manifest version pin and workspace verification | Blood supports multi-file packages, graph resolution, test dependencies, per-dependency capability grants and toolchain switching. Keel loads explicitly listed function packages. |
| Agent feedback | Searchable installed guides, compact signatures, test plans, failure-preserving summaries and one fresh verify command | The next experiment needs identical hidden tasks, tools and budgets. Keep every attempt, including timeouts, and price only observed usage. |
| Concurrency and testing | Existing seeded task scopes, deterministic fixtures, shrinking and bounded model checks remain available | Channels, cancellation propagation across services, crash sweeps and larger simulation libraries are separate work. |
| CI | Test the PR merge result once, run a small workflow smoke without model calls and preserve strict checks. Release preparation supports a read-only plan when automation cannot authenticate. | Native Windows builds, a broader target matrix and independent release review remain open. |

See the [package workflow](packages.md) and [agent protocol](agent-protocol.md)
for exact supported commands. This table distinguishes implemented behavior
from future design work.

## Try the changes

From the Keel repository after `cargo build --release --locked`, use the
local compiler so the commands match this source tree.

```sh
target/release/keel inspect examples/collections.keel --symbol distinct --json
target/release/keel test examples/collections.keel --affected-by distinct --engine reference --json
target/release/keel test examples/collections.keel --engine both --json
```

The first two commands find and run the tests of `stable_unique` through its
postcondition. For a change spanning multiple functions, use
`keel test . --since ../baseline --engine both --json` with a saved copy of the
project. The [selection rules](agent-protocol.md#focused-validation) explain
which changes count. Tests run fresh unless you request eligible local passes with `--reuse-tests`. Empty selections return
UNKNOWN. The structural edit gate still runs the whole native suite.

For time-dependent logic, declare `with clock(99)` on a test, call the real
application function, advance one millisecond with `test.advance_clock(1)`,
and check the boundary again. Both engines reset the clock for every case,
shrink and replay. See the [tested example](../LANGUAGE.md#effects-contracts-holes-and-evidence).

## What the speed claims measure

Blood's [published compile-scale comparison](https://github.com/anomalyco/blood-benchmarks/tree/510e46f8465c8fdc10e6c19ef990510a5fadd637)
is provisional. Its 0.0.17 data comes from a shared VM, a synthetic chain of
50 packages and very few sequential samples. The Rust check uses batch Cargo.
For the same kind of leaf edit, the ranking changes with the operation.

| Operation on about 1.045 million lines | Blood | Cargo |
| --- | ---: | ---: |
| Check a leaf function body edit | 77.84 ms | 541.2 ms |
| Build the edited development executable | 9,480 ms | 742.9 ms |
| Run a single leaf test after editing | 1,056 ms | 667.3 ms |

The [regex result](https://blood-lang.org/) compares two search tools on
specific data. Search algorithms, layouts, CPU instructions and library
versions all matter. An [independent port-back experiment](https://news.sulat.com/2026/12/23/blood-compiler/)
also found that Rust benefited from the revised data structures. These
comparisons cannot rank either language for arbitrary application code.

## Earlier Keel measurements

The following are local Keel measurements of the initial feedback changes, before the seven extensions below. Blood and Rust were
not part of these runs. The [raw samples and environment](../benchmarks/results/feedback-2026-12-30.json)
and [reproduction instructions](../benchmarks/README.md#compare-focused-feedback-and-integer-list-search)
cover Apple M5 Pro, macOS ARM64, release compilers and Apple Clang 21 at
`-O2 -g`. Times below are medians. Each row compares the same work.

| Workload | Before | After | Interpretation |
| --- | ---: | ---: | --- |
| Exact-name filter, one property out of 200, both engines | 727.66 ms | 132.25 ms | 5.50× faster for this selection |
| Resident check after one body edit, about 10,000 lines | 2.96 ms | 2.43 ms | 18% lower latency |
| 32,770 searches, 16,385 integers, half misses | 94.18 ms | 32.16 ms | 2.93× faster for this workload |
| 20 million hits in the first four slots of a long list | 18.56 ms | 13.76 ms | Lower median on this host |
| 20 million lookups on eight integers | 10.64 ms | 10.51 ms | Little change relative to run-to-run variation |

- **Test turnaround.** Eleven interleaved samples after one warm-up per command,
  with a new process and a different body edit per trial. The same named
  property ran 100 cases per engine with seed 42. Before, the native compiler
  received every declaration. Now [test selection](../src/impact.rs) retains
  only reachable functions and the selected tests after checking the source.
  The new `--affected-by` and `--since` commands selected that same property
  in 133.06 and 133.42 ms respectively. This isolates the effect of compiling
  less code. Full-suite speed and results for highly connected projects may differ.
- **Resident checks.** Two batches of 11 distinct edits per compiler with
  reversed batch order. The [service](../src/service.rs) still parses the file
  and rebuilds signatures. [Checking](../src/check.rs) reused 2,500 unchanged
  declarations per edit. A changed header, a previous hole or a missing
  snapshot forces fresh checks. This does not accelerate a new CLI process.
- **Runtime.** The [integer search](../src/runtime.c) checks four positions
  individually, then compares 16 integers per block so a C compiler can
  vectorize. A scalar tail preserves bounds. Each native process built its
  list, ran a deterministic query sequence and asserted the hit count. Times
  include startup. The algorithm remains linear. The language exposes no new
  unchecked memory operations.

These scripted measurements cannot establish changes in agent cost, acceptance
rate or time to a correct repair. No paid agent evaluation was run.

## Check against the integrated toolchain

The [repeat run](../benchmarks/results/feedback-129e9ad.json) compares the
same baseline with the compiler at `89891e8b75` after all seven extensions.
The archived measurements retain the original commit IDs and filenames.
Median filtered test time fell from 713.62 to 131.74 ms. The large integer
search fell from 93.90 to 30.51 ms. Resident edit checks took 2.95 and
2.47 ms respectively.

The fixed eight-item program **slowed** from 10.39 to 13.35 ms on this run.
Apple Clang reduced the lookup loop in both programs to the same bit test.
That program gives little information about actual list traversal.

In a [separate measurement](../benchmarks/results/runtime-lengths-129e9ad.json)
the executable read the length at runtime. Two million lookups took 5.09
versus 5.18 ms at eight items, and 100.75 versus 24.73 ms at 256 items.
Some short lists were slower. This workload benefits most when a scan can
use whole blocks. The results include startup, a single environment read
and a check of the hit count. The JSON includes the exact Keel program.
To reproduce, build it with each compiler using the default native flags.
For each reported length set `KEEL_SAMPLE_SIZE` and run each binary with
`--allow-env=KEEL_SAMPLE_SIZE`. Randomize order within each pair, discard the
first pair as warmup and take the median of the next 11 pairs.

## What local reuse saves

Compare the same release-mode compiler in four configurations
on an Apple M5 Pro with Apple Clang 21. The [raw observations](../benchmarks/results/reuse-2026-12-30.json)
include an initial edit with an empty private cache and 11 more distinct edits
in seeded, shuffled command order. Each edit changes one independent function
without shifting source offsets. Each command starts a new CLI process.

| CLI operation | First observation | Median of the next 11 |
| --- | ---: | ---: |
| Full native build | 278.13 ms | 139.03 ms |
| Native build with `--incremental` | 1,251.13 ms | 113.82 ms |
| All 200 properties fresh, both engines | 1,410.61 ms | 1,381.95 ms |
| Both engines with `--reuse-tests` | 2,111.98 ms | 145.23 ms |

After the initial build, one object changed and 29 were reused. Each rebuilt
executable ran its own check outside the measured interval. Each warm test
command with reuse executed **one** property and returned labeled historical
passes for 199. The harness checks the identities, outcomes, seeds, case counts
and cache flags in both engines. It fails on unexpected reuse.

This is a favorable workload for caching. Broad edits, changes in source
offsets, shared helpers or an empty cache can eliminate the benefit.
A cache hit cannot demonstrate what a fresh test would do today. Use the
full fresh suite for acceptance. [Reproduce the comparison](../benchmarks/README.md#measure-local-reuse).

## Earlier seven changes for agents and their limits

| Area | Blood capability | What this Keel branch implements |
| --- | --- | --- |
| 1 | [Test services](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md#test-layers) for files, environment, time and output | [Per-case fixtures](../examples/offline.keel) substitute a virtual filesystem, environment, queued network responses, stdout and clock. Unexpected or unconsumed requests fail. Processes and listeners stay outside the fixture set. |
| 2 | [Structured test failures and tracing](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md) | [Comparison operands and traces](agent-protocol.md) evaluate expressions once, summarize owned values and show up to 128 recent reference events for one selected case. Native instructions and full payloads are outside the trace. |
| 3 | [Records, enums, generics, refinements and numeric types](https://github.com/anomalyco/blood/blob/dev/docs/guide/language.md) and [typed error propagation](https://github.com/anomalyco/blood/blob/dev/docs/guide/effects.md) | [Nominal structs and enums, inferred generic functions and typed propagation](../examples/data.keel) support owned fields and explicit matching. Generic containers, refinements, additional numeric widths and typed JSON decoding remain open. |
| 4 | [Generated data, differential properties, reachability checks and finite models](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md#pkgverify) | [Structured properties and bounded models](../examples/model.keel) combine integers, booleans, lists and records. Shrink and replay a counterexample or check every path and require named states. A truncated search is UNKNOWN. A completed run is bounded evidence. |
| 5 | [Persistent incremental builds and test reuse](https://github.com/anomalyco/blood/blob/dev/docs/compiler-workflow.md) | [Opt-in object and test caches](agent-protocol.md#opt-in-local-reuse) complement the service’s declaration checks. Parsing still covers the source and some edits invalidate many objects. |
| 6 | [Scoped tasks, cancellation and deterministic scheduling](https://github.com/anomalyco/blood/blob/dev/docs/guide/concurrency.md) | [Scoped tasks](../examples/tasks.keel) join before publication, can yield or cancel, and follow a seeded order. Tests simulate workers. Native applications can run pthreads. Cancellation is cooperative. General channels and preemption remain open. |
| 7 | [Profiling](https://github.com/anomalyco/blood/blob/dev/docs/guide/perf.md), [packages](https://github.com/anomalyco/blood/blob/dev/docs/guide/packages.md), [code generation and WebAssembly](https://github.com/anomalyco/blood) | [Profiling](agent-protocol.md#profiling), [SIMD counts](../examples/scans.keel), [local packages](../examples/packages) and [WebAssembly exports](../examples/kernels.keel) are available. Packages contain functions and use local source locks. WebAssembly supports pure scalar exports. There is no registry or full runtime in the browser. |

The first agent experiment should compare repairs of the same deadline and
configuration bugs with identical model and tool budgets, protected hidden
tests and all failed attempts retained. Measure time to first useful failure,
time to accepted patch, acceptance rate and cost per accepted change separately.
