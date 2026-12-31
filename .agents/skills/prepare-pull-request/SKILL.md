---
name: prepare-pull-request
description: Use when changing Cargo.toml or CHANGELOG.md, rebasing, or opening or updating a voltage-cli pull request, including its Try it on staging section.
---

# Prepare a pull request

Run the checks in [AGENTS.md](../../../AGENTS.md#before-you-request-review). This skill
adds what most often goes wrong.

## Rebase first

- Rebase on the current base branch and resolve conflicts before review. When both sides
  changed the same condition, keep what each one guarantees. Do not take one side whole.
- After a rebase, check that your `CHANGELOG.md` line is still under **Unreleased**. A
  release can move the lines around it into a released section.
- When asked to correct a file in an existing pull request, confirm that the file differs
  from the version you were given (`git diff OLD_HEAD -- FILE`).

## Dependency pins

A version bump can deprecate an API that the code calls, and Clippy fails on warnings.
After any change to a pin in `Cargo.toml`, run
`cargo clippy --locked --all-targets -- -D warnings`. If the bump needs a code migration
that the task does not ask for, keep the old pin.

## Try it on staging

The section tells a reviewer exactly what to run and what to look for. Write it for a
reviewer who is on the branch and has run the setup, and nothing else:

- Start with one line: `Setup: [Try a pull request on staging](docs/development.md#try-a-pull-request-on-staging)`.
- Give the commands in `sh` blocks, ready to paste. Use `voltage` (the staging alias) and
  `--account me`, never a profile the reviewer may not have. Use a placeholder only for a
  value each reviewer has to supply, such as `WALLET_ID`, and say how to find it, such as
  `voltage wallets list --account me`.
- After each command or group, say what to expect in one line: the text, symbol, color, or
  exit code that shows the change works.
- List every `--help` and docs example that the pull request adds or changes, adapted to the
  setup. To find them, run
  `git diff origin/master...HEAD -- README.md docs src | grep '^+.*voltage '`.
- Cover the variants the change affects, such as piped output (`2>&1 | cat`), `--json`,
  `--quiet`, `--color never`, or `--no-input`.
- Mark each command that sends a change. It needs `--execute` and a test-network wallet;
  say so.
- For a change with nothing to see, such as a refactor or a test-only change, write
  `Nothing to try on staging` and the reason.
