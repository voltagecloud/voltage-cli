---
name: try-on-staging
description: Write the "Try it on staging" section of a pull request description for voltage-cli.
---

# Try it on staging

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
