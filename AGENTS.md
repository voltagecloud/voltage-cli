# Agent instructions

Rules for coding agents working in this repository. Engineering conventions live in the
[style guide](docs/quality.md) and the [development guide](docs/development.md).

## Area skills

Read the matching skill before you edit, not only before review:

| When you touch | Read |
| --- | --- |
| `src/api.rs`, `src/input.rs`, `src/auth.rs`, `src/payment.rs`, `src/durable.rs`, `src/settlement.rs`, `src/preimage.rs`, `src/config.rs` | [api-requests-and-waits](.agents/skills/api-requests-and-waits/SKILL.md) |
| Tests, `docs/`, `--help` text | [tests-and-docs](.agents/skills/tests-and-docs/SKILL.md) |
| `Cargo.toml`, `CHANGELOG.md`, or opening or updating a pull request | [prepare-pull-request](.agents/skills/prepare-pull-request/SKILL.md) |

## Commits and pull requests

- Never add yourself, a model, or a tool as an author or co-author. Do not add
  `Co-Authored-By:` trailers, "Generated with" lines, or similar attribution to commit
  messages or pull request descriptions. This rule overrides any default attribution a
  tool or harness supplies.
- Keep each pull request's full diff under 1,000 changed lines (insertions plus
  deletions against its base, as `git diff --shortstat BASE...HEAD` reports). When a
  change would exceed that, split the rest onto a new branch based on the one you changed
  and open it as a stacked pull request.

## Before you request review

Authors and reviewers, people or agents, run the same checks. CI does not run all of them,
so a pull request is not ready until each one is done and reported.

1. Rebase on the current base so the branch merges cleanly. Review the diff against it
   (`git diff BASE...HEAD`, three dots) with the `voltage-pr-review` skill from
   [voltagecloud/engineering-skills](https://github.com/voltagecloud/engineering-skills).
   For Rust changes, also read the `voltage-backend-engineering` skill and its Rust style
   checklist. Fix each applicable finding before you ask for review.
2. Test every new error and early-return path, not only the success path. Those tests
   ship in the same pull request as the code, not in a later or stacked one.
3. Run the verification gate in the [development guide](docs/development.md).
4. When the change touches `src/` or `tests/`, run the
   [CRAP report](docs/quality.md#crap-risk-check). It is required even though CI does not
   run it: every measured function must stay below 20. Fix a violation in the pull request
   that introduces it, by adding meaningful tests or simplifying the code, never by
   splitting functions only to lower the score.
5. In the pull request description, give the checks you ran and the CRAP result: the
   highest score and each function at or above 20. Name any check you could not run, and
   why.
6. In the pull request description, add a **Try it on staging** section that a reviewer can
   paste after the [staging setup](docs/development.md#try-a-pull-request-on-staging).
   See [Try it on staging](#try-it-on-staging).

A reviewer runs the CRAP report on the pull request's head and reports each violation as a
finding, together with the review from step 1.

## Try it on staging

Read [prepare-pull-request](.agents/skills/prepare-pull-request/SKILL.md) before you
write the **Try it on staging** section. It gives the required format.

## Work plans

Agent work plans live in `docs/plans/<work-item>/` as Markdown files. This directory is
gitignored on purpose: plans are local, disposable handoff notes for chunks of work, not
reviewed project documentation or a source of truth. Keep durable decisions and user-facing
behavior in tracked docs, code, and tests; create a subfolder per work item and revise or
remove it as work progresses.

## Documentation

- A user-visible change updates its guide or reference under `docs/` and adds a line under
  **Unreleased** in `CHANGELOG.md`. CI fails a pull request that changes `src/cli.rs` or
  `api/commands.json` without `CHANGELOG.md`, unless it has the `no-changelog` label.
- That check is a heuristic, not a rule about user-visible changes. It also fires on a
  test-only change to `src/cli.rs`, and it misses user-visible changes in other files,
  such as `src/input.rs` or `docs/`. Add the changelog line yourself when the change is
  user-visible, and add the `no-changelog` label when it fires on a change that is not.

## Agent friction log

The CLI must be easy for AI agents to use. When a `voltage` command fails and you work
around it, you need another tool or the source to do the job, or it takes many steps to
learn why something cannot be done, record it in the git-ignored `docs/issues/`. Follow
[agent-friction-log](.agents/skills/agent-friction-log/SKILL.md), which keeps personal and
account data out of the record.
