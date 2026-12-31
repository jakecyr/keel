# Measuring Keel feedback

For a quick check while editing, run the reference engine on affected cases.
For repeated native checks use a local worker cache. Finish with the complete
fresh verification, including both engines.

```sh
keel test . --affected-by parse --engine reference --summary --json
keel test . --affected-by parse --engine both --incremental --summary --json
keel verify . --summary --json
```

Replace `parse` with the edited function. An empty selection is UNKNOWN.
Use the [selection and cache rules](agent-protocol.md#opt-in-local-reuse) to
distinguish a reused executable from a reused test result.

## Native test turnaround

See the [measurement procedure](../benchmarks/README.md#inspect-output-size-and-compare-the-feedback-loop).
The command records worker population, repeated execution, edited bodies,
fresh compilation and reference execution separately. The elapsed time
includes process startup. Every timed test must execute a case.
The report measures local commands and output sizes. It cannot establish
task success, total token use or agent cost.

[Raw observations](../benchmarks/results/native-feedback-c8f2a6c.json) compare
release builds of Keel at `3b694c25ef` and `c8f2a6c` on one macOS ARM64 host.
These are medians of nine interleaved runs in milliseconds.

| Operation | Before | After |
| --- | ---: | ---: |
| One native test with an unchanged worker | 74.78 | 13.01 |
| One incremental native test after an edit | 199.45 | 134.07 |
| One native test compiled fresh | 125.94 | 119.87 |
| Inspect 2,001 functions | 11.63 | 12.40 |
| Launch and check two million arithmetic steps | 8.31 | 8.48 |

The first incremental invocation took 276.54 ms and 128.61 ms respectively.
That is one observation per build. The unchanged worker had the largest
improvement. The inspection and arithmetic medians rose slightly. The
reference test took 3.62 ms with the new compiler. Other projects may behave
differently, especially when they use more shared declarations.

With o200k_base, the partial map used 1,455 tokens versus 342,854 for full
context. A passing 64-test report used 106 tokens in summary mode versus
2,942 for all rows. These counts apply only to the specified stdout fixtures.

## Earlier Keel measurements

These measurements cover the initial feedback changes. The [raw samples and environment](../benchmarks/results/feedback-2026-12-30.json)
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
