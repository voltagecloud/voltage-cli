---
name: api-requests-and-waits
description: Use when changing how voltage-cli validates input, submits a change, waits on a payment, presents an invoice, journals a request, or follows pages (src/api.rs, src/input.rs, src/auth.rs, src/payment.rs).
---

# Requests, waits, and pagination

The [style guide](../../../docs/quality.md) is normative. Check each item that your change
touches.

## Checks on input and responses

- A check that rejects a field must hold on every path. When you add an exception to it,
  confirm that the exception cannot let the field through.
- A missing or `null` value is not `false`. Where `has_more` or a cursor decides whether a
  list is complete, decide what absence means for that endpoint. Never report a partial
  `--all` list as complete, or switch a cursor-only endpoint to offset paging.

## Pagination loops

- Every loop is bounded by `--timeout` and fails when the next page does not advance.
- If a loop has a page or item budget, check what remains **before** you send the next
  request, not after you read its response.

## Submitting a change

- Never retry a change. Tell the user that it did not happen only when the response proves
  it. A 4xx rejection can prove that. An unfollowed redirect (3xx), a 5xx, or a lost
  reply can follow a committed change: treat the result as uncertain.

## Waits and invoices

- `--qr` and `--copy` must give the payer the invoice as soon as it exists whenever the
  wait continues past `ready`, including `accepted` for hold invoices. Gate on
  `until != WaitTarget::Ready`, never on `Completed` alone.

## Blocking work

- Run file locks, journal writes, and `fsync` in `spawn_blocking`, so that Ctrl-C can win.
  Await the result before you send the request.

## Imports

- Import project items at module scope. No `crate::...` paths inside a function. Before
  review, check the lines you added: `git diff BASE...HEAD -- src | grep '^+.*crate::'`.
