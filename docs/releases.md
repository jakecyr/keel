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

Keep the default workflow permissions read-only. In Settings → Actions →
General, enable “Allow GitHub Actions to create and approve pull requests”.
The release job uses the short-lived repository token on master. It can
prepare a PR and a draft, and never approves or merges its own changes.
No personal access token is required. Pull requests that change the release
files run a read-only preview against master and upload the proposal.

## Release flow

1. Conventional commits on master update a release PR with the Cargo version,
   lockfile and changelog. Review the version and notes. GitHub may require a
   maintainer to approve **workflow runs** on the generated PR. Check the
   changes and start those runs before merging.
2. Merge the release PR only after all required checks pass. Release Please
   creates the version tag and draft. A separate job explicitly dispatches CI
   on the tag because [token-created tags do not trigger push workflows](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow).
   If dispatch fails, rerun CI manually on the existing draft tag.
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
