# Collections, optional values, and recoverable parsing

The native compiler supports `List<Int>`, `Option<Int>`, `Result<Int, Text>`, and `Result<Text, Text>`.
These built-in containers use concrete payload types.

Declare data types before use, including across files in manifest order.
`struct Row { name: Text, score: Int }` creates a nominal type. Construct it
with `Row("Ana", 42)`. `Row.score(row)` reads a scalar. `Row.name(row)` returns
an owned copy. Use `Row.clone(row)` for a deep copy. A constructor consumes
owned fields, so pass a local as `take name`. `enum Status { Ready, Bad(Text) }`
has constructors `Status.Ready()` and `Status.Bad("reason")`. Match all variants,
using `Ready => { ... }` and `Bad(reason) => { ... }`. Owned match payloads
are borrowed. Named types use the same read, edit and take rules as lists.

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


## Owned contiguous integer lists

`[4, 2, 4]`, `[]`, and `list.new()` create owned contiguous buffers. List literals
evaluate their elements left to right. Buffers grow geometrically; `list.clone`
is the only implicit-size deep copy operation, and must be requested explicitly.
`==` and `!=` compare elements in order. Lists are destroyed on normal scope exit,
function return, or replacement. A runtime trap terminates the process.

```text
fn append(values: edit List<Int>, value: Int) {
    list.push(edit values, value)
}

fn length(values: read List<Int>) -> Int { return list.len(values) }
fn identity(values: take List<Int>) -> List<Int> { return values }

fn main() {
    var values = [1, 2]
    append(edit values, 3)
    let owned = identity(take values)
    assert length(owned) == 3
}
```

Owned parameters require `read`, `edit`, or `take`. Mutable borrowing requires an
explicit `edit variable` call argument and a mutable binding. Borrows last for
the entire call, including later argument evaluation. Thus
`list.push(edit values, list.len(values))` is rejected: calculate the length into
a local first. `read` and `edit` parameters cannot be moved out or returned as
owned values. An `edit` parameter may be replaced with a newly owned value.
Borrowed values cannot be stored, and the language still has no escaping closures.

`for value in values { ... }` borrows the list throughout iteration and copies
each integer into an immutable loop binding. The body cannot replace, move, or
mutably borrow the iterated list. Iterating a newly created list keeps it alive
until the loop exits. Consuming unrelated outer values in repeatable loop bodies
requires restoring them on every iteration.

| Operation | Behavior |
| --- | --- |
| `list.new()` | Empty `List<Int>` |
| `list.clone(values)` | Independent owned copy |
| `list.len(values)` | Length as `Int` |
| `list.contains(values, value)` | Linear membership search |
| `list.at(values, index)` | Read; negative/out-of-range index traps |
| `list.get(values, index)` | Read; out-of-range index returns `None` |
| `list.push(edit values, value)` | Append |
| `list.set(edit values, index, value)` | Replace; out-of-range index traps |

The [collection example](../examples/collections.keel) implements stable
deduplication with independent executable contracts for distinctness, coverage,
and first-occurrence order. It uses linear membership search and is quadratic
in the worst case. There is no hash set implementation yet.

## Exhaustive matching

`Option<Int>` is copyable. `Result<Int, Text>` owns its possible error text and
uses the same explicit ownership rules as lists and text. Constructors are
`option.some(n)`, `option.none()`, `result.ok(n)`, and `result.err(text)`.
An existing error text must be explicitly moved or cloned into `result.err`.

```text
fn parsed_or_zero(raw: read Text) -> Int {
    match text.parse_int(raw) {
        Ok(value) => { return value }
        Err(message) => { assert text.len(message) > 0 return 0 }
    }
}
```

Every match must handle exactly both variants (`Some(value)` / `None`, or
`Ok(value)` / `Err(message)`). Duplicate, missing, mistyped, and malformed arms
are compile errors. Payload bindings are local to their arm. Integer payloads
copy; error text is a read borrow and must be cloned to escape the arm. The
matched owned value remains read-borrowed through all arms.

`text.parse_int` accepts an optional minus followed by ASCII decimal digits,
including leading zeros and the entire signed 64-bit range. It rejects empty
strings, plus signs, whitespace, decimal/exponent notation, non-ASCII digits,
and overflow with a typed error. It never traps on malformed input.

## Guardrails and current limits

Parsing rejects sources over 4 MiB, nesting over 64 parser levels, and more than
64 consecutive infix operators at one precedence level with `resource_limit`
diagnostics. Split complex expressions into named locals. These bounds protect
compiler stack depth; they are not an incremental cache or a production memory
budget implementation.

Bounds checks and integer-overflow checks remain mandatory. Native allocation
failure terminates with a structured diagnostic. Bounds diagnostics identify
the failing call's source offset.

The implemented subset does not yet include generic lists, recursive records,
detached tasks, shared channels or distributed simulation.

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

Scoped pure integer `parallel.map` and recoverable text results are implemented;
see the [standard-library guide](stdlib.md) (`keel agent spec stdlib`).

### Ordered integer lists

`list.sort(edit xs)` sorts ascending in place. `list.reverse(edit xs)` reverses
in place. Both require exclusive mutable access. `list.sum(xs)` adds from left
to right with checked overflow and returns zero for an empty list.
`list.lower_bound(xs, key)` takes an **ascending** list and returns the first
index with a value at least the key, or the list length. It takes logarithmic
time and does not check ordering. Use `list.get` at the result when the key
may be absent. Use `list.contains` on unsorted inputs.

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
