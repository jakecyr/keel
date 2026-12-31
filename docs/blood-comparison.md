# What Keel can learn from Blood

**Recommendation for agents.** Make the shortest useful feedback loop easy to
discover. Start with the affected tests, give failures reproducible inputs,
and run the full suite before accepting an edit. Keel already has revision-bound
body edits, protected acceptance files, typed holes, offline API lookup, integer
property shrinking and two independent execution engines. Keep those safeguards.

This review compares Keel [6f00378](https://github.com/jakecyr/keel/tree/6f00378)
and the changes in this branch with Blood
[7d1a78e](https://github.com/anomalyco/blood/tree/7d1a78ee168ae5abf08772b22d0c817fffd873ee)
on December 30, 2026. Both languages are experimental.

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
which changes count. Tests always execute afresh. Empty selections return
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

## Keel measurements on this branch

The following are local Keel before/after measurements. Blood and Rust were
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

## Local validation

Formatting, Clippy with warnings denied, all 119 Rust tests, 60 benchmark
methodology tests, 21 installer tests and 14 offline example tests passed.
The example suites emitted Python resource warnings on error responses.
Address and undefined-behavior sanitizer coverage includes list bounds and
the simulated clock. A separate check compared 120 reference-test requests
after edits with fresh service instances. All responses matched. This host's
libcurl 8.7.1 exercised the unsupported WebSocket path. The optional WebSocket
wire exchange and other CI platforms remain unverified here.

## Remaining gaps, in recommended order

| Priority | Blood capability | Keel today and the next useful step |
| --- | --- | --- |
| 1 | [Test services](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md#test-layers) for files, environment, time and output | Only the clock has a test substitute. Add an isolated in-memory filesystem and explicit environment fixtures. Test a missing config file, denied write and retry without granting host access. Reset state on every replay. |
| 2 | [Structured test failures and tracing](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md) | Keel gives locations, shrunk integers and replay data. Add bounded comparison operands and an opt-in reference trace for one failing case. Ensure operands execute once and sensitive values stay redacted. |
| 3 | [Records, enums, generics, refinements and numeric types](https://github.com/anomalyco/blood/blob/dev/docs/guide/language.md) and [typed error propagation](https://github.com/anomalyco/blood/blob/dev/docs/guide/effects.md) | Keel has concrete list, option and result types. Start with nominal records, tagged errors and propagation with tested cleanup. A typed API response could replace repeated JSON pointer lookups and nested matches. Add byte slices, maps, general collections and typed JSON decoding in stages. |
| 4 | [Generated data, differential properties, reachability checks and finite models](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md#pkgverify) | Keel has one bounded Int generator. Add list and structured-input generators, replayable operation sequences and checks that critical paths were reached. Require independent oracles and preserve domains while shrinking. |
| 5 | [Persistent incremental builds and test reuse](https://github.com/anomalyco/blood/blob/dev/docs/compiler-workflow.md) | Keel reuses some static checks and prunes selected native builds. Next measure incremental parsing and native object reuse. Any future test-result cache must account for transitive code, fixtures, compiler/runtime, platform, engine, budgets, cases and seed. Never convert missing evidence into a pass. |
| 6 | [Scoped tasks, cancellation and deterministic scheduling](https://github.com/anomalyco/blood/blob/dev/docs/guide/concurrency.md) | Keel supports ordered pure integer maps. Add bounded tasks and cancellation with replayable timeout and cleanup tests. Specify differences between reference and native execution. |
| 7 | [Profiling](https://github.com/anomalyco/blood/blob/dev/docs/guide/perf.md), [packages](https://github.com/anomalyco/blood/blob/dev/docs/guide/packages.md), [code generation and WebAssembly](https://github.com/anomalyco/blood) | Keel has a flat manifest and one C backend. Add phase timings, allocation counts and explicit package boundaries before investing in another backend. Validate byte search and JSON workloads independently before expanding vector APIs. |

The first agent experiment should compare repairs of the same deadline and
configuration bugs with identical model and tool budgets, protected hidden
tests and all failed attempts retained. Measure time to first useful failure,
time to accepted patch, acceptance rate and cost per accepted change separately.
