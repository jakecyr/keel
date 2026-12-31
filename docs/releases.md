# Reviewing and releasing Keel

Keel remains experimental. Passing CI does not satisfy the independent review,
fuzzing, compatibility, and other gates in [release gaps](release-gaps.md).

## Pull requests and merge policy

Use squash merges with the PR title as the commit title. Required checks are
`conventional-title` and all four `verify` matrix jobs. Do not merge with failing
or pending checks. Pages builds are additionally checked when website files change.

Titles follow Conventional Commits: `fix(cli): explain missing compiler`,
`feat(project): add scaffolding`, or `feat!: change project schema`. `fix` triggers
a patch; `feat` triggers a minor release; `!` records a breaking change (a minor while pre-1.0). Docs, tests, and
maintenance changes alone do not normally trigger a release. Explain breaking
changes and migration in the PR body.

## One-time automation setup

Branch protection requires every matrix check. PRs test the merge result once
and cancel superseded checks for that PR. Push verification runs for master
and version tags. Dependabot uses conventional prefixes for new PRs.

The default token has read-only access. When a release credential is missing
or GitHub returns 401, the workflow emits a warning and runs Release Please
in dry-run mode against master. Review the `release-plan` artifact for the
proposed PR title, notes and files. This mode cannot create PRs, tags or
releases. A failed plan, an unexpected API response or a failed write fails
the job. Dispatch with `require_write=true` to require automation access.

For automatic PRs and draft releases, a repository administrator must configure `RELEASE_PLEASE_TOKEN`, a narrowly
scoped token with repository Contents, Issues, and Pull requests write access.
Do not commit credentials. Authentication is not changed by this setup.
The default Actions token cannot trigger downstream PR/tag workflows; see the
[Release Please credential documentation](https://github.com/googleapis/release-please-action#github-credentials).
Manual versioned tags remain supported. Keep the repository Actions approval
setting off when using the separate write credential.

## Release flow

1. With write access, conventional squash commits on master update an automated release PR with
   Cargo version/lockfile changes and a changelog. Review the version and notes.
2. Merge the release PR only after all required checks pass. Release Please
   creates a version tag and draft release. The credential above lets that tag
   trigger the existing four-platform verification and packaging workflow.
3. Only after every platform passes, CI uploads SHA-256-checked archives and
   publishes the draft. The installer then sees a complete release. Post-publication
   CI tests downloading, installing, and building a fresh project on all four platforms.
4. Inspect those installation checks before announcing the release. If they fail,
   mark the release as a prerelease and investigate; do not claim successful validation.

The installer supports macOS and Linux, ARM64 and x86_64. It verifies checksums,
uses an isolated download, and replaces an existing binary atomically. A C compiler
is still required. Checksums are integrity checks, not independent signatures.
Windows, signed provenance, sustained external validation, and production assurance
remain open work. No release is published as part of a repository review.
