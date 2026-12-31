<p>
  <img src="docs/assets/keel-logo.svg" alt="Keel — retro pixel K icon and wordmark" width="380" height="128">
</p>

# Keel

**A programming language for coding agents.** Keel tells an agent which tests
depend on a function, gives it a replayable input when a test fails, and checks
the repair with a native compiler and an independent reference evaluator.
The language is experimental.

## Try a one-character repair

Build this checkout with Rust, Cargo and a C compiler. The release installer
below may predate the features in this checkout.

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
keel inspect examples/counterexample.keel --symbol is_fresh --json
keel test examples/counterexample.keel --affected-by is_fresh --engine both --value 0 --trace --json
```

The last command **intentionally fails**. A value expires at its deadline.
At time zero, the [example](examples/counterexample.keel) still calls it fresh.
Change `now <= deadline` to `now < deadline` in a scratch copy, keep the property
unchanged and run `keel test path/to/copy.keel --engine both`. Or open
[`site/index.html`](site/index.html) locally to run both compiled versions in
your browser.

## What an agent can do

| Task | Start here |
| --- | --- |
| Test retries without a live service | [Substitute files, environment, network, output and time](examples/offline.keel) for each test. |
| Diagnose a failure | [Trace one case](docs/agent-protocol.md) and compare actual and expected values with sensitive payloads summarized. |
| Transform data and publish task results | [Use generic types, trait bounds, list closures and bounded channels](examples/pipeline.keel) |
| Make invalid states explicit | [Use structs, enums, generic functions and typed error propagation](examples/data.keel). |
| Test an invariant | [Generate lists and records or enumerate all 63 short queue histories](examples/model.keel). |
| Iterate on a small change | [Reuse native objects and passing tests](docs/agent-protocol.md#opt-in-local-reuse). Run fresh tests for acceptance. |
| Reproduce cancellation | [Join scoped tasks with a seed and step budget](examples/tasks.keel). |
| Ship and measure code | [Profile vectorized scans](examples/scans.keel), [pin local packages](examples/packages), or [export scalar functions to WebAssembly](examples/kernels.keel). |

## Measured results

On a local 200-property fixture, a warm edit took **145 ms** with 199 cached
passes and one property rerun in both engines. Running all 200 fresh took
**1,382 ms**. The first cached run took **2,112 ms**. See the
[benchmark and limits](docs/feedback.md#what-local-reuse-saves)
before choosing a workflow.

<!-- efficiency-banner:start -->
> **Measured progress: 50.8% fewer agent tokens** with compact context and combined validation (six-task Keel workflow experiment). Reserved-task validation: **61.8% fewer tokens**, **2/4 accepted** versus 0/4 for the Keel protocol baseline.
>
> **Local compiler feedback:** CLI checks were **4.1× faster than C** and **15.2× faster than Rust** on the recorded synthetic ~10,000-line fixture. A cross-language agent-token or dollar-cost advantage is **not established**. [Workflow evidence](benchmarks/results/efficiency.md) · [Compiler methodology](benchmarks/results/README.md)
<!-- efficiency-banner:end -->

## 1. Install

For the published release on macOS or Linux, run

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/jakecyr/keel/master/scripts/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
keel doctor
```

You'll also need a C compiler: run `xcode-select --install` on macOS or `sudo apt-get install build-essential` on Debian/Ubuntu. `keel doctor` checks that you're ready.

Add the `export PATH` line to `~/.zshrc` or `~/.bashrc` to keep Keel available in new terminals. See the [installation guide](docs/installation.md) for supported platforms, upgrades, and source builds, or [review the installer](scripts/install.sh).

## 2. Create your project

```sh
keel init hello-keel
cd hello-keel
keel test --engine both
keel run --allow-stdout
```

You'll see `Hello from Keel!`. Open **`src/main.keel`** to start writing; your tests live in `tests/acceptance.keel`. The `--allow-stdout` flag lets your program print.

Already in a project folder? Run `keel init` there. It preserves existing source files and human-written agent instructions.

For a quick practice run from the compiler checkout, try these commands after
building the local CLI. The first shows the tests without running them.

```sh
keel test examples/ordered.keel --affected-by frequency --list --json
keel test examples/ordered.keel --affected-by frequency --engine reference --summary
keel verify examples/ordered.keel --summary
keel bench examples/ordered.keel --samples 9 --json
```

See the [agent protocol](docs/agent-protocol.md), [package guide](docs/packages.md)
and [native feedback measurements](docs/feedback.md) for replication steps and limits.

## 3. Start your coding agent

Open your new project in your coding agent, then paste:

```text
Read AGENTS.md and run `keel agent context . --compact --json` before editing.
Find existing helpers with `keel agent search QUERY` and `keel pkg search QUERY`.
Use Keel's built-in language guides rather than guessing the syntax.
Keep approved acceptance tests independent of the implementation.
Inspect affected tests and replay any failure at its reported revision.
After changes, run `keel verify . --summary --json` for fresh acceptance checks.
Report any failures or incomplete results.
```

Then tell it what you'd like to build. Keel creates `AGENTS.md` and `CLAUDE.md` for you and includes offline language guides. No Keel-specific plugin is needed—just an agent that can read files and run terminal commands.

During a focused edit in the starter project, `keel inspect --symbol greet --json`
shows which tests reach `greet`. Run them with `keel test --affected-by greet --engine reference --json`.
Use `keel test --since ../baseline --engine both --json` for changes across several
functions. Finish with the complete suite. See [focused validation](docs/agent-protocol.md#focused-validation)
and [local measurements and limits](docs/feedback.md).

## Terminal output

Keel uses a retro terminal theme with colored status markers, source-linked errors
and warnings, and an animated activity indicator for builds, linting, tests, and
other project commands. The indicator shows the current phase and elapsed time;
short operations finish without flicker. `keel run` clears it before starting your
program, preserving the program's own output.

Color is automatic on terminals. Piped output, CI, and `TERM=dumb` use plain text;
`--json` and `keel serve` retain their machine-readable output without decoration.

- `KEEL_COLOR=always` forces color (including redirected output); `KEEL_COLOR=never`
  disables it. The default is `auto`.
- A nonempty `NO_COLOR` or `TERM=dumb` overrides forced color.
- `KEEL_PROGRESS=off` disables animation independently of color. Animation requires
  both stdout and stderr to be terminals and is disabled in CI.

```sh
KEEL_PROGRESS=off keel build
NO_COLOR=1 keel lint
keel check --json
```

## Keep going

- [Keel website](https://jakecyr.github.io/keel/) — explore the agent workflow and recorded benchmarks
- [Language tour](LANGUAGE.md) — learn the syntax with examples
- [Standard library](docs/stdlib.md) — JSON, files, fetching, protocols, and scoped threading
- [Native app and game examples](examples/README.md) — static hosting, an evolving arena, and Jev Pong
- [Jev API example](examples/jev/README.md) — query an API and use its JSON answers
- [Development workflows](docs/workflows.md) — build, test, use agent tools, and try the web-server example
- [Installation guide](docs/installation.md) — platform support, upgrades, and editor setup
- [Contributing](CONTRIBUTING.md) — work on Keel itself
- [Release workflow](docs/releases.md) — PR titles, versioning, and binary publishing
- [Server design review](docs/server-readiness.md) — workloads, security findings, and remaining production needs
- [Catalog API](examples/catalog_api/README.md) — validated HTTP requests and JSON transformations
- [Release gaps](docs/release-gaps.md) — what's supported and what's still experimental
- [Icon and design](docs/design.md) — the retro visual identity
