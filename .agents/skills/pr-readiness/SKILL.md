---
name: pr-readiness
description: Pre-review checklist for voltage-cli pull requests. Use before requesting review or pushing a correction to an existing PR.
---

# Pull request readiness

Reviews repeatedly found these problems. Check each before asking for review.

## Base and diff

- Rebase on the current `master` and resolve conflicts first. Stacked PRs need the
  predecessor landed or rebased. After a rebase, re-read `CHANGELOG.md`, `src/api.rs` and
  `src/input.rs`: keep master's behavior (for example hold support and `--wait accepted`
  presentation) and put your entry under **Unreleased**, never among released versions.
- Compare with the three-dot form, `git diff BASE...HEAD`, so commits that landed on master
  after the branch point do not look like removals.
- When asked to correct an existing PR, compare the target file against the original PR
  before running checks. An identical file means the requested edit is still missing.

## Verification

- Run the gate in [development guide](../../../docs/development.md#verification-gate)
  before review, including `cargo clippy --locked --all-targets -- -D warnings`. Do this
  after any dependency change: a bumped crate can deprecate an API the code calls (for
  example `rustls` and the `ring` default provider). Keep the pinned version and defer the
  migration unless the PR is about it.
- Every new guard, error and early-return path needs its own test: exit code, redaction,
  account selection and invalid input each get an assertion. Do not rely on a help example.
- Tests that use a local peer or child process must bound every accept, read and wait with a
  deadline, and fail on EOF before the header terminator. Never block on an unguarded
  `wait_with_output()` or `join()`.

## Code style

- Import functions at module scope and call them by short name, as
  [modules and imports](../../../docs/quality.md#modules-and-imports) requires.
- Wire values are validated before domain types are built (for example a Solana mint must
  decode to 32 bytes and not be all zero). See
  [validation and errors](../../../docs/quality.md#validation-and-errors).
- Do not add scaffolding with no second caller, and prefer an enum over a `bool` that mixes
  two meanings.

## Documentation

- When a reference page documents a status or error, state exactly which responses carry
  each field. For example, ordinary 403 responses may include `credential_sources`, while
  `missing_credentials` does not. See
  [tests and documentation](../../../docs/quality.md#tests-and-documentation).
- State unsupported combinations in the guide and reject them in code (for example
  `--wait accepted` on a stablecoin payment, which never reaches Accepted).
