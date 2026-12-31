# Keel agent language reference

For a repository-based syntax tour, read root `LANGUAGE.md`; its runnable examples are regression-tested. Project commands such as `keel check`, `keel test`, and `keel build` default to the current directory. Use `keel COMMAND --help` for focused options and examples. `keel agent context` without a path deliberately returns only bootstrap guidance; include `.` to inspect the project.

This guide is embedded in the installed compiler. It describes supported syntax, not future design promises. Start with `keel agent context . --json` and request a symbol with `--symbol NAME` to keep implementation context small. Use `keel agent spec collections` or `keel api BUILTIN --json` for exact interfaces. Use `keel agent spec stdlib` for JSON, files, fetching, protocols, and scoped threading.

## Workflow

1. Read the project's AGENTS.md/CLAUDE.md and approved acceptance criteria.
2. Run `keel agent context . --symbol NAME --json`; inspect the returned revision, source, dependencies, contracts, and permissions.
3. Make a small implementation edit. Prefer `keel edit . --request edit.json --json` with the current revision. Ordinary text edits are also supported.
4. For quick feedback, use `keel test . --affected-by NAME --engine reference --json` or `--since BASELINE` with a previous file/project. A selection covers only the reported tests. Run `keel fmt . --check`, `keel check . --json`, `keel lint . --json`, and `keel test . --json`.
5. For semantic changes, use `keel test . --engine both --json` to compare native execution with the bounded reference evaluator. Review the diff and report remaining uncertainty.

Never weaken acceptance assertions, specification helpers, expected outcomes, or generator domains to obtain a pass. Manifest `tests` files are protected from structural edits, including helper functions. Filesystem access is not sandboxed by that policy. Holes, permission failures, timeouts, and incomplete evidence are not successful tests.

## Syntax

```text
pub fn square(value: Int) -> Int
    requires value >= -1000 && value <= 1000
    ensures result >= 0
{
    return value * value
}

test "square" { assert square(12) == 144 }
property "nonnegative" (n in gen.int(min: -1000, max: 1000)) {
    assert square(n) >= 0
}
```

Functions have explicitly typed parameters; an omitted return type means Unit. Blocks use braces. `let` is immutable; `var` allows assignment. `if`/`else`, `while`, `for value in list`, `return`, `assert`, and exhaustive `match` are supported. No shadowing. `result` is reserved for postconditions: use a name such as `output` for local variables and parameters, even in functions without contracts. Newlines are whitespace; optional semicolons can disambiguate. `//` comments are preserved by formatting and edits outside the replaced body.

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

Built-in types: `Int` (signed 64-bit), `Bool`, `Text`, `List<Int>`, `Option<Int>`, `Result<Int, Text>`, `Result<Text, Text>`, and `Unit`. The numeric extensions and channels above are built in. Async functions and automatic package installation are unavailable.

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


Arithmetic overflow and invalid indexing trap consistently. Evaluation is left to right; `&&`/`||` short-circuit. No implicit numeric/text conversions. `text.len` counts UTF-8 bytes. Use `text.from_int`, `text.concat`, and explicit `text.clone`.

## Ownership and errors

Owned Text/List/Result parameters require `read`, `edit`, or `take`. `read` borrows for a call. `edit` borrows a mutable binding exclusively and must be explicit at the call site. `take` transfers ownership and invalidates the old binding. Returning an owned local transfers it. To retain two owners, explicitly clone. Borrowed values cannot escape or be returned as owned.

```text
fn append(values: edit List<Int>, value: Int) { list.push(edit values, value) }
fn length(values: read List<Int>) -> Int { return list.len(values) }
fn identity(values: take List<Int>) -> List<Int> { return values }

fn parsed_or_zero(raw: read Text) -> Int {
    match text.parse_int(raw) {
        Ok(value) => { return value }
        Err(message) => { assert text.len(message) > 0 return 0 }
    }
}
```

List literals are `[1, 2]` or `[]`. `list.at` traps on invalid indices; `list.get` returns `Option<Int>` and must be matched with `Some(value)` / `None`. Matches require both variants. Error Text payloads are borrowed inside their match arm; clone to retain them.

Read/edit argument loans last through later argument evaluation. Compute `let n = list.len(values)` before `list.push(edit values, n)`; nested reads during an exclusive argument borrow are rejected. A for-loop holds a read borrow on its input. Restore moved outer values on every loop iteration.

## Effects, contracts, evidence

Functions are externally pure unless declaring `io.stdout`, `net.listen`, `net.connect`, `fs.read`, `fs.write`, `env.read`, `process.exec`, or `clock.read` effects. Effects propagate through calls. Runtime authority is separate: use a launcher-controlled policy with `keel run . --policy keel.policy.json` or explicit CLI permission flags. Do not broaden policy without the user's authorization.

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

For deadline tests, `test "expiry" with clock(99) { test.advance_clock(1) assert clock.millis() == 100 }` supplies simulated time to the test and its callees. A property can add the same clause after the generator. Each case starts fresh. Only the test body can advance time. Functions still declare `clock.read`.

`requires` and `ensures` are pure Boolean runtime checks; `result` denotes the return value. They are ENFORCED when executed, never PROVEN. Specifications should be independent of the implementation being tested. Invalid external input should use typed errors where available.

`hole("name")` needs an expected type (return position, annotated binding, or typed argument). Inspect returns its expected type/bindings/effects. `check` returns INCOMPLETE; builds reject holes; reached holes return BLOCKED.

Use `--incremental` for native object reuse and `--reuse-tests` for labeled local passes. Omit both flags for fresh acceptance. A focused `--trace` shows the final or failing reference case.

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

Tests return TESTED, FAILED, BLOCKED, or UNKNOWN. TESTED means recorded cases passed, not universal correctness. Reference/native parity is additional sampled evidence, not a soundness proof. Replay using the returned revision and `keel test . --filter 'exact property name' --value N --json`. Timeouts and resource limits must be reported, not hidden by retries.

## Structural edit request

```json
{
  "base_revision": "COPY_FROM_CONTEXT",
  "target": "fn:square",
  "operation": "replace_body",
  "source": "{ return value * value }",
  "run": "affected_checks_and_tests"
}
```

Edits preserve interfaces, contracts, and acceptance files. The run mode above checks the entire candidate and conservatively runs all tests. Multiple body replacements can be supplied in an `edits` array; all targets must share one physical file for an atomic transaction. Stale revisions are rejected; retrieve fresh context and reconsider the change instead of blindly retrying.

`keel serve` exposes a local JSON-lines protocol for repeated check/inspect/test/lint/format requests. It caches snapshots and can reuse checks of unchanged declarations after body edits. See `keel agent spec protocol`. No installed tool reaches the internet to resolve an unknown API.

## Everyday built-ins

Use `json.text(body, "/answers/team/choice")` for decoded strings and `json.get`
for JSON fragments (including exact decimal spelling). Match `Ok(value)` and
`Err(error)`; both are borrowed Text. `Result<Text, Text>` also carries file and
network results. Clone payloads when returning them. `http.post_json(url, body,
token)` returns a response: inspect `http.status` before parsing `http.body`.
`json.quote` safely escapes strings for request construction.

`csv.get`, `xml.text`, `sse.data`, and `dotenv.get` cover common data extraction.
`fs.read_text` and `env.get` require declared effects and separate exact runtime
grants. `parallel.map(list, worker)` joins up to four pure `fn(Int) -> Int`
workers and preserves output order; it has no shared mutable state or escaping
threads. HTTP clients and XML require system libcurl/libxml2 development libraries;
WebSocket availability depends on libcurl's build. Read `keel agent spec stdlib`
for all signatures, bounded protocol behavior, permissions, and remaining gaps.

For browser apps, use `http.serve_app(port, static_root, handler)`. Its named
handler is `fn(method: read Text, path: read Text, body: read Text) -> Text`.
Declare `net.listen`, `fs.read`, and the handler's effects in the caller. A
GET/HEAD handler response with status 404 falls back to the static directory;
an empty root disables files. The launcher must grant the exact nonempty root
with `--allow-read=ROOT` or policy `read: ["ROOT"]`, plus the listen address.
Use `http.json_response` for JSON API responses. This sequential localhost host
supports Content-Length UTF-8 request bodies and binary static files; read
`keel agent spec stdlib` for bounds and restrictions. Existing `http.serve`
retains its pure path-only GET handler.

Native orchestration uses `fs.write_text(path, text)` (atomic exact-path writes),
`process.run(executable, json_argv)` (30-second bounded captured output),
`process.run_timeout(executable, json_argv, timeout_ms)` (1..30000 ms), and
`process.spawn` / `process.poll` / `process.terminate` (owned background handles).
Process calls require `process.exec`; launching requires `--allow-exec=PATH`.
Write calls require `fs.write` and `--allow-write=PATH`. `clock.millis()` requires
`clock.read` and `--allow-clock=monotonic`. The JSON argv is an array of strings;
no shell is invoked automatically. Background children need application deadlines.
See the stdlib guide for limits, result types, and child-authority boundaries.


For metadata-aware APIs, `http.serve_api(port, root, handler)` expects
`fn(method: read Text, target: read Text, headers: read Text, body: read Text) -> Text`.
It has the same effects/permissions as `http.serve_app`. Use `http.path(target)`
for routing, `http.query(target, name)` and `http.header(headers, name)` for
recoverable extraction (duplicate matches are errors). `json.array_len(document)`
returns `Result<Int, Text>`; `json.set(document, pointer, replacement_json)` returns
`Result<Text, Text>` and only replaces existing values. Use `json.quote` to encode
string replacements. Bounds and exact semantics are in the stdlib guide; the
runnable example is `examples/catalog_api`.

### Ordered integer lists

`list.sort(edit xs)` sorts ascending in place. `list.reverse(edit xs)` reverses
in place. Both require exclusive mutable access. `list.sum(xs)` adds from left
to right with checked overflow and returns zero for an empty list.
`list.lower_bound(xs, key)` takes an **ascending** list and returns the first
index with a value at least the key, or the list length. It takes logarithmic
time and does not check ordering. Use `list.get` at the result when the key
may be absent. Use `list.contains` on unsorted inputs.

Use `keel agent spec packages` for pinned sources and workspaces.
