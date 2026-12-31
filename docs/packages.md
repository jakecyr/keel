# Packages and workspaces

## Choose a package

Run `keel pkg search` outside a project for the bundled catalog. In a project
it also searches the locked exports. Query a name or part of a signature.
Use `--project DIR` to target a different project. Output is JSON.

```sh
keel init demo
cd demo
keel pkg search median
keel pkg add stats --dry-run
keel pkg add stats
keel pkg info stats
keel pkg why stats
keel verify . --summary
```

The bundled sources come from the installed compiler and are pinned by content
in `keel.lock`. A different bundled version requires a reviewed lock update.
The `stats` package provides `min`, `max` and `lower_median` on integer lists.
All three return `Option<Int>` with no value for an empty input. The lower
median is the smaller middle element on even lengths and sorts a copy.
The `ordered` package provides `unique` (a new ascending list) and binary
`contains` and `frequency` on lists already in ascending order. Inputs are borrowed.

`keel pkg list` reports all active pins, exported signatures and direct
callers. `info NAME` and `why NAME` restrict that report to one package.
Callers include tests and other packages. An empty list means no direct calls
outside that package in the checked project.

## Review local changes

A local dependency is one UTF-8 file inside the project. Its package name must
match its alias. Export at least one public function. Type declarations and
tests belong in application files. Declare every dependency explicitly.

```sh
keel pkg add scores vendor/scores.keel --dry-run
keel pkg add scores vendor/scores.keel
keel pkg update scores --dry-run
keel pkg update scores
keel pkg remove scores --dry-run
```

Paths are relative to the project root. Adding and removing a pin changes
`keel.json` and `keel.lock` and preserves the source file. Removing a package
that still has callers fails type checking. Each operation checks the proposed
project and rejects unrelated pin changes. Dry runs write neither file.
The two files are replaced individually. If interrupted, inspect both diffs
and restore the reviewed pair. `keel lock` accepts **all** reviewed source
changes together. Commit local sources, manifest and lockfile together.

## Fetch one reviewed public source

`keel pkg fetch NAME OWNER/REPO@COMMIT/path.keel SHA256 --dry-run` uses curl
over HTTPS to check a single public GitHub file. Supply a full 40-digit
lowercase commit ID and the independent 64-digit lowercase SHA-256 digest.
The preview contacts GitHub. Omit `--dry-run` to create `vendor/NAME.keel`
without overwriting a file. Review the source and its effects, then explicitly
add it with `keel pkg add NAME vendor/NAME.keel`. Ordinary builds, lock updates
and tests stay offline. There is no install script, registry, automatic upgrade
or transitive dependency download. Fetch accepts at most 64 KiB. A digest
checks the selected bytes. Establish publisher trust separately.

## Pin the toolchain and verify projects

Optionally add `"toolchain": "0.1.0"` to a schema 1 project manifest to
require that exact Keel version. A mismatch stops loading. No tool is downloaded.
For several projects, put the following in `keel.workspace.json` at their common root.

```json
{"schema":1,"members":["app","tools/importer"]}
```

Run `keel verify . --workspace --summary --json`. Each member keeps its own
manifest, lock and tests. List 1 to 128 distinct directories inside the workspace.
Every member must pass. The command retains individual diagnostics, returns
nonzero on failure or missing evidence, and preserves the other members' results.
