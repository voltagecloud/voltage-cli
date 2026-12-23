---
name: api-pagination-and-sends
description: Rules for paginated wallet listing, waits, check/promotion sends and journal writes in src/api.rs. Use when editing those paths.
---

# Pagination, waits and sends

## Pagination and bounds

- Bound every wait, response, queue and batch (see
  [wallets guide](../../../docs/guides/wallets.md)). Follow cursors under both a page budget
  and a wall-clock deadline, and detect repeated cursors.
- Check the remaining budget before dispatching a continuation request in every loop, so
  page 1,001 is never fetched after page 1,000 advertises more.
- Require a boolean `has_more` on each page. A missing or null value is an error, not the
  end of results. Do not fall back to offset paging on a cursor-only endpoint.

## Waits and invoice presentation

- `--wait accepted` with `--qr` or `--copy` must show the invoice before funds are held.
  Gate presentation on `until != WaitTarget::Ready`, not on completion. See
  [receive and send](../../../docs/guides/payments.md#receive-and-send).

## Sends, promotions and journals

- Reject non-null `flow_preference` (including explicit `direct`) before the approval GET.
- A committed POST followed by a redirect or other non-4xx, non-2xx reply is uncertain.
  Only 4xx is a definite rejection. Test that a 303 is never reported as "did not create".
- Do blocking journal reads, fsyncs and locks inside `spawn_blocking`, and await the result
  before sending, so Ctrl-C is polled and execution cannot advance after an interrupt. See
  [lifecycle and security](../../../docs/quality.md#lifecycle-and-security).
- Reconcile a dropped promotion response only when the same ID reads back direction `send`
  with boolean `check_only` false. Otherwise exit 4. Persistence rules are in
  [persistence and HTTP](../../../docs/quality.md#persistence-and-http).
- The approval read and the send are not atomic. The API's gate is the only protection
  against expiry between them; say so in the payments guide.
