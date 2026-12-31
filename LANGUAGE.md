# Keel: syntax and semantics

This is the starting guide for developers and agents using **Keel 0.1.0**.
It describes implemented features, not the full proposed language. Keel is
experimental. See the [detailed language reference](docs/language.md),
[collections and errors](docs/features.md), and [remaining work](docs/release-gaps.md).

Without a checkout, the installed compiler provides versioned offline guidance:

```sh
keel agent spec language
keel agent spec collections
keel agent spec stdlib
keel agent spec protocol
keel api list.get --json
keel agent context . --symbol greet --json
```

## A complete program

Save this as `greeting.keel`; run `keel test greeting.keel --engine both`, then
`keel run greeting.keel --allow-stdout`. Runnable `keel` blocks in this guide are
compiled and tested in the repository's automated suite.

```keel
pub fn greet(name: read Text) -> Text {
    return text.concat("Hello, ", name)
}

fn main() effects { io.stdout } {
    io.println(greet("Keel"))
}

test "greeting" {
    assert greet("developer") == "Hello, developer"
}
```

Functions declare parameter types and return types (`Unit` if omitted). `pub`
marks an intended public interface, not module-level access control. `//` starts
a comment. Blocks use braces. Semicolons are optional; newlines are whitespace.
Names are ASCII identifiers. Strings are UTF-8 with ordinary escaped quotes,
backslashes, newline, carriage-return, and tab escapes.

## Values and control flow

- `let` creates an immutable binding; `var` permits assignment. Shadowing is rejected.
  `result` is reserved for postconditions; use `output` or another name for locals
  and parameters, including in functions without contracts.
- Types: `Int`, `Bool`, `Text`, `List<Int>`, `Option<Int>`, `Result<Int, Text>`, `Result<Text, Text>`, `Unit`.
  See below for narrow integers, Float, channels and generic data.
- Use `if`/`else`, `while`, `for value in list`, exhaustive `match`, and `return`.
  A non-Unit function must return on every checked path. Use `return;` for Unit.
- `Int` is signed 64-bit. Overflow and division by zero trap, including in release
  builds. Division truncates toward zero. There are no implicit conversions.
- Evaluation is left to right; `&&` and `||` short-circuit. Text comparison is by
  bytes and length. `text.len` counts bytes, not Unicode characters.
- List indexing uses `list.get` (returns Option) or `list.at` (traps out of bounds).

## Ownership: read, edit, take

Int, Bool, and Option<Int> copy. Text, List<Int>, Result<Int, Text>, and Result<Text, Text> are owned:

- `read` borrows without mutation for a call.
- `edit` borrows exclusively; the caller writes `edit value` and needs a mutable binding.
- `take` transfers ownership; the caller writes `take value` for an existing binding.
  The old binding can no longer be read until reassigned.
- Returning an owned local transfers it. Borrowed values cannot escape; clone
  explicitly when an independent owner is needed. There are no hidden deep copies.
- Loans include later argument evaluation. A `for` loop read-borrows its input
  throughout the loop. Restore moved outer values on every iteration.
- Owned values are cleaned up on normal scope exit, replacement, and return.
  Traps terminate the process without unwinding cleanup.

```keel
fn unique(values: read List<Int>) -> List<Int> {
    var output = []
    for value in values {
        if !list.contains(output, value) {
            list.push(edit output, value)
        }
    }
    return output
}

test "first occurrences" {
    assert unique([4, 2, 4, 1, 2]) == [4, 2, 1]
}
```

## Structs, enums and generic functions

```keel
struct Count { value: Int }
enum Parsed { Ok(Count), Err(Text) }

fn parse(text: read Text) -> Parsed {
    let n = text.parse_int(text)?
    return Parsed.Ok(Count(n))
}

fn same<T>(left: read T, right: read T) -> Bool {
    return left == right
}

test "parsed count" {
    match parse("42") {
        Ok(count) => { assert same(Count.value(count), 42) }
        Err(_message) => { assert false }
    }
}
```

Declare data types before use, including across files in manifest order.
`struct Row { name: Text, score: Int }` creates a nominal type. Construct it
with `Row("Ana", 42)`. `Row.score(row)` reads a scalar. `Row.name(row)` returns
an owned copy. Use `Row.clone(row)` for a deep copy. A constructor consumes
owned fields, so pass a local as `take name`. `enum Status { Ready, Bad(Text) }`
has constructors `Status.Ready()` and `Status.Bad("reason")`. Match all variants,
using `Ready => { ... }` and `Bad(reason) => { ... }`. Owned match payloads
are borrowed. Named types use the same read, edit and take rules as lists.

### Numeric values and byte ranges

`Float` is finite binary64. Use `1.5`, `2e3`, `float.from_int(n)` and
`float.to_int(x)`. Conversion to Int truncates toward zero and checks range.
Addition, subtraction, multiplication and division reject nonfinite results.
Division by either signed zero fails. Compare values of the same type.
A conversion from a large Int can round.

`I8`, `I16`, `I32`, `U8`, `U16` and `U32` use checked arithmetic at
their declared width. Convert explicitly with, for example, `U8.from_int(42)`
and `U8.to_int(value)`. Overflow and invalid narrowing fail. All numeric
types copy by value. The WebAssembly backend still accepts only Int and Bool
as scalar values.

`bytes.at(text, index)` returns the unsigned UTF-8 byte as Int.
`bytes.sum(text, start, end)` sums a half-open range without allocating
a substring in native code. Both check bounds. Indexes count bytes.

### Generic data, trait bounds and list closures

Declare `struct Pair<A, B> { first: A, second: B }`. Construct a concrete
value with `Pair<Int, Text>(1, "one")` and access it with
`Pair<Int, Text>.first(pair)`. Enums support the same syntax, including
`enum Maybe<T> { Present(T), Missing }` and `Maybe<Text>.Present("ok")`.
Use 1–16 parameters. A member can be a parameter or a concrete type. Type
arguments must be concrete storable types. Recursive data is unsupported.

A trait describes readable fields. For `trait Labeled { label: Text }`, a
struct with a Text field named label satisfies the bound in any field order.
Use `fn label<T: Labeled>(x: read T) -> Text { return Labeled.label(x) }`.
An owned projection returns a copy. Traits have no methods or dynamic objects.

`list.map(xs, |x| x + delta)` and `list.filter(xs, |x| x > limit)` produce
new integer lists in input order. `list.fold(xs, 0, |acc, x| acc + x)`
returns the final integer accumulator, or the initial value for an empty list.
The closure is a pure expression with read-only captures. It cannot escape,
edit captured bindings or consume them.

### Bounded task channels

Use `var q: Channel<Int> = channel.new(8)` with capacity 1–65,536.
`channel.try_send(edit q, n)` returns false if full or closed.
`channel.try_receive(edit q)` returns the oldest value as an Option, or
None if empty. `channel.close(edit q)` stops sends and preserves queued values.
Read state with `channel.len(q)` and `channel.closed(q)`.

`task.publish(input, worker, width, steps, seed, edit q)` uses the task.scope
worker signature and limits. It checks capacity before dispatch, joins all
workers and enqueues successful results together in input order. Cancellation,
insufficient space or a closed channel leaves the queue unchanged. The channel
has one owner. Tasks never receive a mutable reference to it.

Generic functions infer each type parameter from arguments. Use
`fn same<T>(a: read T, b: read T) -> Bool { return a == b }` or
`fn identity<T>(x: take T) -> T { return x }`. Parameters of type T require
read or take. Scalar callers pass values normally. An owned variable passed
to a take parameter needs `take`. Type parameters support equality and
transfer. Arithmetic requires concrete types. A trait bound permits field access.

Within a result-returning function, `let n = text.parse_int(input)?` binds
the success value or immediately returns the error through postconditions
and cleanup. Use `?` only at the end of a let or var initializer. Both
built-in results and enums declared as `enum Lookup { Ok(Row), Err(Text) }`
support this form. The enclosing result must have the same error type.
Tests must handle errors explicitly.

See [data.keel](examples/data.keel) for nested typed errors and [pipeline.keel](examples/pipeline.keel) for a complete task pipeline.

## Recoverable errors

Handle both arms of Option/Result with `match`. There are no implicit nulls,
exceptions, wildcard arms, or `?` propagation yet. Err text is borrowed inside
its match arm; explicitly clone it to retain it. Strict integer parsing accepts
an optional minus and decimal digits; whitespace, plus signs, and overflow fail.

```keel
fn parsed_or_zero(raw: read Text) -> Int {
    match text.parse_int(raw) {
        Ok(value) => { return value }
        Err(message) => { assert text.len(message) > 0 return 0 }
    }
}

test "recoverable parsing" {
    assert parsed_or_zero("42") == 42
    assert parsed_or_zero("bad") == 0
}
```

## Effects, contracts, holes, and evidence

Functions are externally pure unless declaring effects such as `io.stdout`,
`net.listen`, `net.connect`, `fs.read`, `fs.write`, `env.read`, `process.exec`, or `clock.read`; local mutation/allocation are allowed. Effects propagate
through calls. Declarations grant no authority: a launcher must separately grant
permissions. `keel init` creates a deny-by-default policy. A greeting therefore
needs `keel run --allow-stdout`; policy files are never silently broadened.

`requires` checks entry conditions; `ensures` checks the returned `result`.
Contracts must be pure, cannot consume/edit borrowed inputs, and run in optimized
builds. They are executable checks, never proofs or optimizer assumptions. Use
typed errors for ordinary invalid external input, not precondition traps.

```keel
pub fn square(value: Int) -> Int
    requires value >= -1000 && value <= 1000
    ensures result >= 0
{
    return value * value
}

fn expired(deadline: Int) -> Bool effects { clock.read } {
    return clock.millis() >= deadline
}

test "expires at the exact deadline" with clock(99) {
    assert !expired(100)
    test.advance_clock(1)
    assert expired(100)
}

test "square" { assert square(12) == 144 }
property "nonnegative" (n in gen.int(min: -1000, max: 1000)) {
    assert square(n) >= 0
}
```

Use `with clock(START_MS)` on a test or property to replace clock reads throughout
its calls. The simulated clock starts fresh for each case. Only the test body
can advance it, using a nonnegative number of milliseconds. This needs no grant.

Use `with fs, env, net, stdout` to run application code against isolated services.
Request only the fixtures you use. They can combine with `clock(0)`.
Seed files with `test.file("config", "value")`, deny writes with
`test.deny_write("config")`, supply variables with `test.set_env("KEY", "value")`
and read captured output with `test.stdout()`. Queue a transport failure with
`test.reply("GET", url, "", result.text_err("timeout"))`. Unexpected and
unused requests fail the test. See `keel agent spec stdlib` for request matching.
Real processes and listeners are unavailable in tests.

Properties can combine generators, as in
`property "size" (xs in gen.list(min: -2, max: 2, length: 8), flag in gen.bool()) { assert list.len(xs) <= 8 }`.
The list length ranges from zero through the specified maximum. For a declared
`struct Point { x: Int, y: Int }` use
`gen.record(Point, gen.int(min: 0, max: 9), gen.int(min: 0, max: 9))`.
Supply one generator per field in declaration order. Use `--value N` for a
single Int property. For all other domains pass the failure's `replay.input`
as a JSON object using `--input` with an exact `--filter`.

Use `model` in place of `property` to enumerate every input in a small finite
domain. For operation sequences check invariants after each step. Declare
required states with `reaches("full")` after the input list and call
`test.reach("full")` when the state occurs. Missing targets fail a completed
search. Resource limits or a case cap below the full count give UNKNOWN.
One replay checks only that input. A complete bounded run is TESTED.

```keel
model "light switch" (toggles in gen.list(min: 0, max: 1, length: 4)) reaches("lit") {
    var light = false
    var presses = 0
    for toggle in toggles {
        if toggle == 1 {
            light = !light
            presses = presses + 1
        }
        assert light == (presses % 2 == 1)
        if light { test.reach("lit") }
    }
}
```

See [model.keel](examples/model.keel) for a record property and queue.
Seeds and budgets
are explicit; failures may be shrunk and replayed. Independent specifications
and approved acceptance assertions must not be weakened to pass a change.

`hole("name")` represents unfinished work and needs an expected type. Inspection
reports its context; builds reject unresolved holes. `TESTED` means recorded cases
passed, reached holes are `BLOCKED`, and time/resource exhaustion is `UNKNOWN`.
None means `PROVEN`. Native/reference agreement is additional sampled evidence.

## Standard library: JSON, files, networking, and threading

Built-ins cover JSON validation/pointers/escaping, CSV cells, XML element text,
file and environment reads, dotenv, HTTP fetching/JSON responses, TCP/UDP
exchanges, conditional WebSocket exchanges, buffered SSE parsing, and scoped
`parallel.map`. Read the [standard-library guide](docs/stdlib.md) or run
`keel agent spec stdlib` for exact limits and native dependencies. These are
built-ins, not a package manager or a production networking framework.

```keel
fn square_item(value: Int) -> Int { return value * value }
test "JSON and scoped workers" {
    match json.text("{\"team\":\"billing\"}", "/team") {
        Ok(team) => { assert team == "billing" }
        Err(error) => { assert false }
    }
    assert parallel.map([3, 2, 1], square_item) == [9, 4, 1]
}
```

`Result<Text, Text>` owns its success or error text; match payloads are borrowed.
Use `text.clone` to return either payload. Host calls require separate exact
`--allow-read=PATH`, `--allow-env=NAME`, or `--allow-connect=ORIGIN` grants (or a
launcher policy). The [Jev example](examples/jev/README.md) queries an API and
uses a decoded JSON answer with no hand-written JSON parser.

Use `task.scope(input, step, width, budget, seed, edit output)` for bounded
work that can yield or cancel. Pass two different integer lists. Declare
`enum Step { Yield(Int), Done(Int), Cancel(Text) }` and a pure worker
`fn step(id: Int, state: Int) -> Step`. The initial state comes from
`input[id]`. Yield requeues the next state. Done provides the final value.
Cancel returns its error to the caller after the current group joins.

On success the call returns `result.ok(steps)` and replaces output in input
order. On error output stays unchanged. Width is 1–4, budget is 0–100000
worker calls, and input holds at most 4096 tasks. Seed sets the initial
shuffle. The native executable runs concurrent workers. Both test engines
use deterministic scheduling. A step must return to observe cancellation.

Use `list.count(xs, key)` for integer matches and `text.count_byte(text, byte)`
for UTF-8 bytes. Native builds use SIMD on supported targets. Run
`keel test . --engine both --profile --json` for timings and evaluator counters
or `keel run . --profile` for native calls and allocation requests on stderr.

Build a WebAssembly library with
`keel build examples/kernels.keel --target wasm -o build/kernels.wasm`.
Top-level `pub fn` declarations become exports. Keel checks the entire
source, then lowers reachable pure functions with concrete Int, Bool or Unit
results and scalar parameters. Use JavaScript BigInt for Int and 0 or 1
for Bool. No runtime imports or main function are required. Assertions,
contracts, overflow and invalid division trap. Host calls, containers,
generic functions and user-defined data in the export graph are unsupported.

## Projects and agent workflow

`keel init` scaffolds the current directory; `keel init NAME` creates a directory.
A local package groups functions under a namespace. For example,
`package scores { pub fn twice(n: Int) -> Int { return n * 2 } }`
exports `scores.twice`. Other functions in the block are private.
Inside the block, ordinary function calls resolve in the same package.

To use a separate package file, add
`"dependencies": {"scores": "vendor/scores.keel"}` to `keel.json`.
Review the source before running `keel lock .` to pin it in `keel.lock`.
Commit both files and the package source. A missing or changed pin stops
validation. Never relock an unexpected change to make a test pass.
There are no registry downloads or build scripts.

See [examples/packages](examples/packages) for the full layout.

```sh
keel fmt --check
keel check
keel lint --deny-warnings
keel test --affected-by greet --engine reference --json  # Starter project
keel test --engine both
keel build
```

Project commands default to `.`. Use `keel COMMAND --help` for options. Agents
should read generated AGENTS.md/CLAUDE.md, inspect focused revision-bound context,
make small edits, run checks/tests, and retain the evidence. See the
[agent protocol](docs/agent-protocol.md) for protected structural transactions.

## Serve a browser app

`http.serve_app(port, static_root, handler)` serves static assets and API routes
from one native process. The named handler receives `method`, `path`, and UTF-8
`body` as three `read Text` parameters and returns an HTTP response. A 404 on
GET/HEAD falls back to the static root, including `index.html` and binary assets
with MIME types. Declare `net.listen`, `fs.read`, and any handler effects; grant
the listen address and exact static root separately in the launcher policy.
Use an empty root for an API-only server. `http.json_response` builds JSON replies.
See [the complete runnable example](examples/http_app/README.md) and
[HTTP limits and permissions](docs/stdlib.md#application-server-and-static-assets).
The existing path-only `http.serve` remains available.

For native application state and background workers, use `fs.write_text`,
`process.run`, `process.run_timeout`, `process.spawn`, `process.poll`, `process.terminate`, and
`clock.millis`. Each host operation requires its declared effect and separate
launcher grants. Process arguments are a JSON string array and never implicitly
run through a shell. Read [the orchestration reference](docs/stdlib.md#native-application-orchestration)
before granting executable authority or launching generated code.

## Not implemented

Recursive data types, registry packages, shared ownership, escaping closures,
detached tasks, shared channels, distributed simulation, formal proofs, and Cranelift are
not supported. Native compilation currently lowers through C and your system C
compiler. The HTTP host is an example, not a production web framework.


## JSON transformation and request metadata

`json.set` returns a new document, replacing an existing JSON Pointer location.
Other values retain their exact source spelling. `json.array_len` validates a
root array and returns its length. Both report invalid inputs with Result.

```keel
fn main() {}

test "replace a price while retaining decimal metadata" {
    let source = "[{\"price_cents\":199,\"score\":0.9900}]"
    match json.set(source, "/0/price_cents", "180") {
        Ok(updated) => { assert updated == "[{\"price_cents\":180,\"score\":0.9900}]" }
        Err(_error) => { assert false }
    }
    match json.array_len(source) {
        Ok(count) => { assert count == 1 }
        Err(_error) => { assert false }
    }
    match http.query("/api/discount?percent=%31%30", "percent") {
        Ok(percent) => { assert percent == "10" }
        Err(_error) => { assert false }
    }
}
```

`http.serve_api(port, root, handler)` supplies borrowed method, raw target,
CRLF headers, and body to a named four-Text handler. `http.path` returns the
path before `?`; `http.query` and `http.header` return text results and reject
duplicate matches. Read [the catalog example](examples/catalog_api/README.md)
for a complete API and [the standard library](docs/stdlib.md) for limits.

### Ordered integer lists

`list.sort(edit xs)` sorts ascending in place. `list.reverse(edit xs)` reverses
in place. Both require exclusive mutable access. `list.sum(xs)` adds from left
to right with checked overflow and returns zero for an empty list.
`list.lower_bound(xs, key)` takes an **ascending** list and returns the first
index with a value at least the key, or the list length. It takes logarithmic
time and does not check ordering. Use `list.get` at the result when the key
may be absent. Use `list.contains` on unsorted inputs.

```keel
test "ordered list lookup" {
    var prices = [4, 2, 4, 1]
    list.sort(edit prices)
    assert list.lower_bound(prices, 4) == 2
    assert list.lower_bound(prices, 9) == 4
    assert list.sum(prices) == 11
    list.reverse(edit prices)
    assert prices == [4, 4, 2, 1]
}
```

Run `keel agent spec packages` for the local and bundled package workflow.
Use `keel verify . --summary` to check formatting and lint and run both test engines.
