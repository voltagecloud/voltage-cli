# Agent instructions

Rules for coding agents working in this repository. Engineering conventions live in the
[style guide](docs/quality.md) and the [development guide](docs/development.md).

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

1. Review the diff against its base with the `voltage-pr-review` skill from
   [voltagecloud/engineering-skills](https://github.com/voltagecloud/engineering-skills).
   For Rust changes, also read the `voltage-backend-engineering` skill and its Rust style
   checklist. Fix each applicable finding before you ask for review.
2. Test every new error and early-return path, not only the success path.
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
   Follow `.agents/skills/try-on-staging/SKILL.md`.

Before dispatching review, follow `.agents/skills/pr-readiness/SKILL.md`: rebase on current
`master`, run locked all-target Clippy, and cover every new guard with a test.
When editing wallet listing, wait or send code in `src/api.rs` or `src/input.rs`, read
`.agents/skills/api-pagination-and-sends/SKILL.md`.

A reviewer runs the CRAP report on the pull request's head and reports each violation as a
finding, together with the review from step 1.

## Try it on staging

See `.agents/skills/try-on-staging/SKILL.md` for the pull request description section.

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

When `voltage` is hard for an agent to use (an error you work around, a tool other than
`voltage` needed, or many steps to learn why something is impossible), record it in
`docs/issues/` (git ignores it). Follow `.agents/skills/agent-friction-log/SKILL.md`.
