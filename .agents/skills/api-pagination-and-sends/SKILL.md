---
name: api-pagination-and-sends
description: Rules for paginated wallet listing, waits, check/promotion sends and journal writes in src/api.rs. Use when editing those paths.
---

# Pagination, waits and sends

Some rules below describe code that lands in open pull requests (#140, #141 and the
promotion stack), not in `master`. A rule marked *(once <PR> merges)* applies only after
that change exists. Check the code first: do not assume `WalletBudget`, `claim_promotion`,
`flow_preference` handling or the promotion journal is present. Unmarked rules are general
and apply today.

## Pagination and bounds

- Bound every wait, response, queue and batch (see
  [wallets guide](../../../docs/guides/wallets.md)). Follow cursors under both a page budget
  and a wall-clock deadline, and detect repeated cursors.
- *(once #141 merges, `WalletBudget`)* Check the remaining budget before dispatching a continuation request in every loop, so
  page 1,001 is never fetched after page 1,000 advertises more.
- *(once #141 merges)* Require a boolean `has_more` on each page. A missing or null value is an error, not the
  end of results. Do not fall back to offset paging on a cursor-only endpoint.

## Waits and invoice presentation

- *(once #140 and the stack merge)* `--wait accepted` with `--qr` or `--copy` must show the invoice before funds are held.
  Gate presentation on `until != WaitTarget::Ready`, not on completion. See
  [receive and send](../../../docs/guides/payments.md#receive-and-send).

## Sends, promotions and journals

- *(once the promotion stack merges)* Reject non-null `flow_preference` (including explicit `direct`) before the approval GET.
- A committed POST followed by a redirect or other non-4xx, non-2xx reply is uncertain.
  Only 4xx is a definite rejection. Test that a 303 is never reported as "did not create".
- *(once the promotion stack merges, `claim_promotion`)* Do blocking journal reads, fsyncs and locks inside `spawn_blocking`, and await the result
  before sending, so Ctrl-C is polled and execution cannot advance after an interrupt. See
  [lifecycle and security](../../../docs/quality.md#lifecycle-and-security).
- *(once the promotion stack merges)* Reconcile a dropped promotion response only when the same ID reads back direction `send`
  with boolean `check_only` false. Otherwise exit 4. Persistence rules are in
  [persistence and HTTP](../../../docs/quality.md#persistence-and-http).
- *(once the promotion stack merges)* The approval read and the send are not atomic. The API's gate is the only protection
  against expiry between them; say so in the payments guide.
