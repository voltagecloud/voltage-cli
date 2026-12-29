---
name: tests-and-docs
description: Use when writing or changing voltage-cli tests, user-facing docs, or --help examples.
---

# Tests and documentation

The [style guide](../../../docs/quality.md#tests-and-documentation) is normative.

## Tests

- Give each new branch, rejection, and error message its own assertion. An expected exit
  code alone does not show that the right path ran, or that secrets and contact data were
  redacted.
- A hand-written socket peer must never hang the suite. Put a deadline on `accept` and on
  each read, and fail when a read returns zero bytes before the headers end. Prefer the
  mock HTTP server when it can express the case.

## Documentation

- Describe only behavior that exists on the branch you are changing. Read the code first.
  Do not write rules or exemptions for work that is still in another pull request.
- Check "always" and "every" claims against the code and name the exceptions. For example,
  a 403 includes `error.detail.credential_sources` in JSON only for `VOLTAGE_API_KEY`.
  A `missing_credentials` rejection keeps the original HTTP status but uses the 401
  hint and omits sources even for that key.
- When you move or remove a heading, search for links and mentions of it
  (`git grep -n 'HEADING TEXT'`), including `.github/` templates.
