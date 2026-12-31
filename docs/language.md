# Keel language, version 0

This document specifies the experimental implemented subset. It is not a claim
that the original language design is complete or production-certified. See the
[architecture](architecture.md), [release gaps](release-gaps.md), and compact
[agent language guide](agent-language.md). The installed compiler embeds that
guide: `keel agent spec language` works without repository paths or web access.

## Source and declarations

Source is UTF-8. Identifiers use ASCII letters, digits, and underscores, and cannot start with a digit. `//` comments run to the end of the line. String literals support UTF-8 and `\n`, `\r`, `\t`, `\"`, and `\\` escapes. There is no interpolation.

A file contains complete type, function, package, test, property and model declarations.
`keel.json` can explicitly compose entry, source, and acceptance-test files into
the project namespace. Each file contains complete declarations. Functions may refer to
declarations later in the file or in another listed file. Duplicate function or
test names are errors. `pub` marks an exported package function or an intended application interface.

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

See [packages](packages.md) for the offline catalog, explicit fetch, workspace
verification and optional exact `toolchain` field. Bundled providers use a
`keel:NAME` source identifier and pin the embedded bytes. Each local dependency
uses a source file or a multi-file package descriptor with a single namespace
matching the manifest key, at least one public function, and no tests or type
declarations. Use a lowercase initial and avoid standard library namespaces.
Packages may call each other's public functions if both are listed. The lock
contains SHA-256 digests of exact source bytes and project-relative paths.
It detects drift from the reviewed copy and does not authenticate publishers.
Dependency files are protected from application body edits and skipped by
project formatting. The compiled source order is dependencies before dependents, entry,
sources, then tests. Inspection and affected-test selectors accept qualified
names such as `scores.twice`.

Source is limited to 4 MiB per compilation snapshot. Parsing rejects nesting over
64 parser levels and more than 64 consecutive infix operators at one precedence
level with `resource_limit`. Split complex expressions into named locals.

```text
pub fn double(value: Int) -> Int
    requires value >= 0 && value <= 1000
    ensures result == value * 2
{
    return value * 2
}
```

Every parameter has an explicit type. A missing return annotation means `Unit`. Executables require `fn main()` with no parameters and a `Unit` result. A non-Unit function must return on every statically recognized path. Loops are not assumed to terminate or to guarantee a return. Unreachable statements after a guaranteed return are rejected.

Braces delimit blocks. Semicolons are optional except when a bare `return` needs disambiguation before another token; prefer `return;` for Unit. Newlines are whitespace, not statement terminators. `else` requires braces; use a nested `if` for an else-if chain. Shadowing is rejected in v0 to keep bindings unambiguous.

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

Build a WebAssembly library with
`keel build examples/kernels.keel --target wasm -o build/kernels.wasm`.
Top-level `pub fn` declarations become exports. Keel checks the entire
source, then lowers reachable pure functions with concrete Int, Bool or Unit
results and scalar parameters. Use JavaScript BigInt for Int and 0 or 1
for Bool. No runtime imports or main function are required. Assertions,
contracts, overflow and invalid division trap. Host calls, containers,
generic functions and user-defined data in the export graph are unsupported.

## Types and expressions

| Type | Meaning |
| --- | --- |
| `Int` | Signed 64-bit integer, including −9,223,372,036,854,775,808 through 9,223,372,036,854,775,807 |
| `Bool` | `true` or `false`; integers do not implicitly convert to Boolean |
| `Text` | Immutable byte-length-tracked UTF-8 text, with static literal or owned heap storage |
| `List<Int>` | Owned contiguous mutable integer buffer; literal syntax `[1, 2]` or `[]` |
| `Option<Int>` | Copyable tagged value: `Some(Int)` or `None` |
| `Result<Int, Text>` | Owned tagged value: `Ok(Int)` or `Err(Text)` |
| `Result<Text, Text>` | Owned tagged value: `Ok(Text)` or `Err(Text)`; both match payloads are borrowed |
| `Unit` | No result; cannot be stored in locals or parameters |

### User-defined types and functions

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

Use uppercase type names and unique members. The member name `clone` is
reserved. A declaration has 1–256 members with up to 32 nested data types.
Variants have zero or one payload. Members have non-Unit types. Recursive declarations are unavailable. Generic
functions can use multiple type parameters. Each must occur in the inputs.
`keel inspect --json` lists declarations in `types`. A `Named` index refers
to that array and a `Generic` index refers to the function's `generics` array.

### Locals


`let` creates an immutable binding. `var` permits rebinding and explicit exclusive
borrowing through `edit`. Shadowing is rejected. `result` is reserved for
postconditions and cannot name a local or parameter, even without contracts;
use a name such as `output` instead. Optional local type annotations constrain inference:

```text
let limit: Int = 100
var count = 0
while count < limit {
    count = count + 1
}
```

Integer arithmetic operators are `+ - * / %` and unary `-`. Overflow always terminates execution with an `overflow` diagnostic, including negation of minimum Int, minimum Int divided by −1, and minimum Int remainder −1. Division truncates toward zero. Remainder has the sign of the dividend. Division or remainder by zero produces `division_by_zero`. Wrapping and checked-result arithmetic APIs are future additions.

`==` and `!=` compare values of the same non-Unit type. Text equality compares
bytes, list equality compares elements in order, and Option/Result equality
compares tags and active payloads, not allocation identity. Ordering operators
`< <= > >=` accept matching numeric types. `!`, `&&`, and `||` accept Bool; the latter two
short-circuit. Expressions and call arguments evaluate from left to right.
Precedence, highest first: unary; multiplication/division/remainder;
addition/subtraction; ordering; equality; `&&`; `||`.

No implicit conversions or Text concatenation operators exist. Use named library functions.

## Ownership

Int, Bool, and Option<Int> copy by value and use ordinary value parameters. Text,
List<Int>, Result<Int, Text>, and Result<Text, Text> parameters must declare `read`, `edit`, or `take`:

```text
fn length(value: read Text) -> Int { return text.len(value) }
fn consume(value: take Text) -> Text { return value }
fn append(values: edit List<Int>, value: Int) { list.push(edit values, value) }
```

`read` grants a temporary immutable borrow for the call. It cannot be returned
or turned into an owning local. `edit` grants exclusive access to a mutable
binding, with an explicit `edit variable` call argument. An edit parameter can
be replaced with newly owned storage but cannot be moved out or returned as
owned. `take` transfers an owned value to the callee; an existing variable must
be explicitly moved at the call site:

```text
let original = text.clone("hello")
let copied = text.clone(original)
let output = consume(take copied)
assert original == output
// Reading copied here is a static use-after-move error.
```

Constructed temporaries and literals can be passed directly to consuming
parameters. Assigning an owned variable to another binding requires `take` or an
explicit clone. Returning an owned local or consuming parameter transfers it
automatically. Borrowed text and lists must be cloned to return owned values.
There is currently no generic cloning operation for Result. Text literal storage
is static and never freed; transfers still obey the static ownership rules.

Read/edit loans last through later argument evaluation and the call. A live read
loan prevents moving or mutably borrowing the same value; a live edit loan
prevents all other access to it. The left owned operand of an equality
comparison stays read-borrowed while its right operand is evaluated.
For example, `list.push(edit values, list.len(values))` is rejected; compute
the length in a local before borrowing `values` exclusively.

A conditional leaves an outer variable moved if any continuing branch moved it. A returning branch does not restrict the other continuing branch. A loop cannot leave an initially available outer value moved at the next iteration: restore ownership on every path or choose another representation. Analysis is deliberately conservative, with no path-sensitive theorem solving.

Owned locals are destroyed at their lexical block boundary, on rebinding, or at
function exit. Consuming parameters are destroyed on function exit unless
transferred. Expression temporaries are destroyed after their enclosing
statement/condition, except loop inputs and match scrutinees, which remain live
through their bodies. Traps terminate the process without unwinding cleanup.
Field projection makes an independent copy of owned data. Ordinary read loans avoid deep copies. Text uses pointer/length/owned
metadata, lists own pointer/length/capacity storage, and Results own their error
payload. Compiler-generated shallow read copies are borrows. The reference
evaluator may copy values internally and is not a runtime performance model.

Escaping references, shared ownership, escaping closures, arbitrary composite types, and
suspension remain unsupported. There is no general-purpose collector or
reference counting in generated applications.

## Collections, matching, and recoverable errors

`for value in values { ... }` read-borrows a List<Int> and copies each element into
an immutable local. Its body cannot replace, move, or edit the iterated list.
`list.get` returns Option<Int>; `list.at` and `list.set` trap on negative or
out-of-range indices with source-linked bounds diagnostics.

```text
fn parsed_or_zero(raw: read Text) -> Int {
    match text.parse_int(raw) {
        Ok(value) => { return value }
        Err(message) => { assert text.len(message) > 0 return 0 }
    }
}

test "optional indexing" {
    match list.get([17], 0) {
        Some(value) => { assert value == 17 }
        None => { assert false }
    }
}
```

Matches must contain exactly both variants of their scrutinee type. Missing,
duplicate, foreign, or malformed arms are compile errors. Payload bindings are
local to their arm; Err text is read-borrowed and must be cloned to escape.
Owned scrutinees remain borrowed throughout matching. There are no wildcard
patterns, guards or match expressions.

`text.parse_int` accepts an optional minus followed by ASCII decimal digits,
including leading zeros and the full signed 64-bit range. Empty text, plus signs,
whitespace, nondecimal notation, invalid characters, and overflow return Err
instead of trapping. See [collection semantics and examples](features.md) for
the full specialized API and stable-deduplication example.

## Effects and authority

Functions have no external effects unless they declare them:

```text
fn main() effects { io.stdout } {
    io.println("hello")
}
```

Supported effects are `io.stdout`, `net.listen`, `net.connect`, `fs.read`, `fs.write`, `env.read`, `process.exec`, and `clock.read`. Callers must permit every effect declared
by their callees. Declarations are conservative upper bounds; unnecessary effects
are allowed and may receive a lint warning. Local allocation and mutation do not
count as external effects. Contracts cannot call effectful, consuming, or editing
functions. Tests have no external effects; network integration tests belong to
the host regression suite.

Effect declarations grant no runtime authority. The executable receives
`--allow-stdout` and/or `--allow-net=127.0.0.1:PORT` from its launcher. `keel run`
can translate a separately supplied `--policy keel.policy.json` into these grants;
policy and direct permission overrides cannot be combined. Generated policies
deny authority by default. The network host checks the exact port before opening
a socket. This is a local policy binding, not an OS sandbox or independently
administered deployment system. A party controlling launch arguments or the
policy file can grant permissions. Typed capability values remain future work.

New exact grants are `--allow-connect=ORIGIN`, `--allow-read=PATH`, and
`--allow-env=NAME`, with optional policy arrays `connect`, `read`, and `env`.
See the [standard library](stdlib.md) for authority limits and native dependencies.

## Built-in library

| Function | Signature / behavior |
| --- | --- |
| `text.clone` | `(read Text) -> Text`; allocates an explicit byte copy |
| `text.concat` | `(read Text, read Text) -> Text`; allocates the concatenation |
| `text.len` | `(read Text) -> Int`; **byte** length, not character count |
| `text.from_int` | `(Int) -> Text`; allocates decimal representation |
| `text.parse_int` | `(read Text) -> Result<Int, Text>`; recoverable strict decimal parsing |
| `list.new` / `list.clone` | `() -> List<Int>` / `(read List<Int>) -> List<Int>`; empty buffer / explicit owned copy |
| `list.len` / `list.contains` | `(read List<Int>) -> Int` / `(read List<Int>, Int) -> Bool`; length / linear membership |
| `list.at` / `list.get` | `(read List<Int>, Int) -> Int` / `Option<Int>`; trapping / recoverable indexing |
| `list.push` / `list.set` | `(edit List<Int>, Int) -> Unit` / `(edit List<Int>, Int, Int) -> Unit`; append / checked replacement |
| `option.some` / `option.none` | `(Int) -> Option<Int>` / `() -> Option<Int>` |
| `result.ok` / `result.err` | `(Int) -> Result<Int, Text>` / `(take Text) -> Result<Int, Text>` |
| `io.println` | `(read Text) -> Unit`; requires `io.stdout` and runtime permission |
| `http.response` | `(Int, read Text) -> Text`; allocates a complete HTTP/1.1 text/plain response; status 100–599 |
| `http.status` | `(read Text) -> Int`; extracts the status from the supported response form, or 0 |
| `http.body` | `(read Text) -> Text`; copies bytes after the first header separator, or empty Text |
| `http.serve` | `(Int, named_handler) -> Unit`; special intrinsic requiring `net.listen` |
| `http.serve_app` | `(Int, read Text, named_handler) -> Unit`; port, static root, three-Text request handler; requires `net.listen`, `fs.read`, and handler effects |

The HTTP handler must be a named pure function `(read Text) -> Text`. It receives
the request path with the query removed, without URL decoding, and returns the
complete response. Function values are otherwise unsupported. Request/response
helpers are demonstration primitives, not general HTTP validation libraries.
Invalid status codes or ports still trap; those host APIs do not yet return typed
errors. Retrieve ordinary built-in signatures with `keel api NAME --json`;
`http.serve`, `http.serve_app`, and `parallel.map` are special compiler intrinsics.

The application handler for `http.serve_app` accepts three borrowed Text values:
method, path before the query (not URL-decoded), and UTF-8 request body. It returns
a complete response and may declare effects, which must propagate to the caller.
On GET/HEAD, a returned 404 falls back to the authorized static root. An empty
root disables static files. HEAD omits the response body. The host sends binary
files directly without exposing them as Text. See [application-server limits,
MIME types, and root permissions](stdlib.md#application-server-and-static-assets)
and the [runnable example](../examples/http_app/README.md).

The [standard-library reference](stdlib.md), also embedded as
`keel agent spec stdlib`, defines JSON, CSV, XML, SSE, dotenv, file/environment,
HTTP clients, TCP/UDP/WebSocket exchanges, and scoped integer parallel mapping.
Recoverable text APIs return `Result<Text, Text>` and borrow both match payloads.
HTTP/XML selectively link libcurl/libxml2; pure core programs do not need them.

Native orchestration also includes atomic `fs.write_text`, bounded `process.run` / `process.run_timeout`,
owned child handles from `process.spawn`/`process.poll`/`process.terminate`, and
monotonic `clock.millis`. Their effects are `fs.write`, `process.exec`, and
`clock.read`, with separate launcher grants. See the [orchestration reference](stdlib.md#native-application-orchestration)
for exact limits and executable/child authority; these are trusted host adapters,
not language concurrency or an OS sandbox.

## Contracts, holes, and tests

`requires` runs on entry. `ensures` runs before function cleanup and return, with
an immutable `result` binding. Both must be Boolean and externally pure. They are
executable checks, never proofs or optimizer assumptions. A postcondition cannot
read an owned parameter that the implementation moved. Validate external input
with typed errors where supported; preconditions must not hide malformed inputs
from the test domain. The current Result specialization does not cover arbitrary
domain error types.

`hole("identifier")` adopts an expected type. Return position, annotated binding, or a typed call argument can supply it. Inspection reports the expected type, available bindings, allowed effects, and source position. A reached hole aborts its test worker with `BLOCKED`; it does not fabricate a value. Static checking reports `INCOMPLETE`, and executable builds reject all holes, including those in tests. A filtered unaffected test can pass while the report still lists remaining holes.

```text
property "double is even" (n in gen.int(min: -1000, max: 1000)) {
    assert (n * 2) % 2 == 0
}
```

Single Int properties have inclusive constant bounds. The runner visits bounds and valid 0/−1/1 cases first, then uses seeded xorshift64 samples. Seed 0 is normalized to 1. This is deterministic testing randomness, not cryptographic randomness. No precondition-based filtering is performed: a violated precondition is a failure.

### Product domains and bounded models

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

[The queue example](../examples/model.keel) compares a list with a separate
counting model after every operation. It enumerates 1 + 2 + 4 + 8 + 16 + 32
paths, covering every binary sequence of length zero through five. Model
enumeration uses a mixed-radix index, including list length. At most 1,000,000
paths can be declared. Each case may occupy 512 slots, counting the record
nodes, scalars, list lengths and maximum list elements. A list holds up to
256 generated integers. Generated variable and field names fit in 128 bytes.
There can be up to 63 distinct targets of up to 128 bytes each.

Both engines use a shared domain enumerator and sampler. Native workers
receive validated binary batches. Each engine checks the program separately.
Reachability is reported for fully completed batches. After a failure the
runner tries shorter lists and smaller members within the declared bounds,
retaining the failure kind and position. A failed or incomplete search
cannot establish unreachability. A successful search covers the declared
inputs and bounds only.

### Isolated services

Use `with fs, env, net, stdout` to run application code against isolated services.
Request only the fixtures you use. They can combine with `clock(0)`.
Seed files with `test.file("config", "value")`, deny writes with
`test.deny_write("config")`, supply variables with `test.set_env("KEY", "value")`
and read captured output with `test.stdout()`. Queue a transport failure with
`test.reply("GET", url, "", result.text_err("timeout"))`. Unexpected and
unused requests fail the test. See `keel agent spec stdlib` for request matching.
Real processes and listeners are unavailable in tests.

### Simulated time

Add `with clock(START_MS)` just before the opening brace of a test or property,
after any generator. The start is a nonnegative Int literal. Both engines
supply that clock to all `clock.millis()` calls in the case, including functions
declaring `clock.read`. Only the test body may call `test.advance_clock(delta)`.
Zero is allowed. Negative deltas trap with `negative_clock_advance`, and values
above the Int range trap with `overflow`. Each case, shrink attempt and replay
starts at the declared time. No other effect becomes available. Real worker
deadlines still apply.

```text
fn expired(deadline: Int) -> Bool effects { clock.read } {
    return clock.millis() >= deadline
}
property "deadline" (n in gen.int(min: 0, max: 2)) with clock(99) {
    test.advance_clock(n)
    assert expired(100) == (n >= 1)
}
```

### Test selection and limits

Use `--affected-by NAME` for tests reaching a named function or `--since PATH`
for new and changed tests plus tests reaching changed declarations. See the
[selection rules](agent-protocol.md#focused-validation). With no selector,
the full suite runs.

Optional [local reuse](agent-protocol.md#opt-in-local-reuse) is available during development. Omit both cache flags for final validation.

The default native engine runs each test declaration in its own subprocess;
all samples of a property share that process. Defaults are 100 samples, seed 1,
2,000 ms per test declaration, and a 30,000 ms suite execution budget.
`--cases`, `--seed`, `--timeout-ms`, and `--budget-ms` configure those values.
Native compilation has a separate 30,000 ms default timeout, configurable through
`KEEL_BUILD_TIMEOUT_MS`, and is outside the suite execution budget.

Native workers default to a 256 MiB address-space limit on Linux. `--memory-mib 0`
disables it; macOS does not enforce this address-space budget. Process groups,
bounded stderr capture, and CPU/wall deadlines constrain worker execution but do
not provide a syscall sandbox.

`--engine reference` runs the independent evaluator without a native compiler or
host effects. It enforces the time budgets plus per-case limits of 1,000,000
steps, 64 nested function calls, 128 nested expression evaluations, and 32 MiB of
cumulative owned payload allocation. That counter is not a total heap limit and
does not model native allocation cost. `--engine both` runs each engine with its
own budgets and compares test status and failure kind/location/input. Mismatches
fail; inconclusive runs remain UNKNOWN. Agreement is sampled evidence, not proof.

A failed property may receive up to 32 shrinking attempts, each bounded by its
worker timeout and remaining suite budget. Shrinking stays within the generator
domain and requires the same failure kind and source offset. It seeks a smaller
absolute integer without claiming a globally minimal counterexample. Replay
requires selecting exactly one property or model with an in-range input. An exact
`--filter` name takes priority over substring matching. Preconditions are checked on every case.

Statuses are `TESTED`, `FAILED`, `BLOCKED`, and `UNKNOWN`. Timeouts, resource limits,
and empty selections are UNKNOWN; reached holes are BLOCKED. `cases` is the
completed count on success and generally the requested budget on failure,
marked by `case_count_is_budget`; native tests skipped after suite exhaustion
report zero. Exit status is nonzero for failures, blocking, uncertainty, and
incomplete static checks. Tests cannot return early. Assertions and contracts
run in optimized builds as well.

For project setup, revision-bound transactions, managed agent instructions,
formatting/linting, and the persistent service, see the
[agent protocol](agent-protocol.md) and [developer workflow](getting-started-review.md).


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
