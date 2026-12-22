# Payments

## Receive and send

```sh
voltage payments receive --profile prod --wallet WALLET_ID \
  --currency btc --kind bolt11 --amount 1000 --unit sats --wait ready --execute
voltage payments send --profile prod --wallet WALLET_ID \
  --currency btc --invoice BOLT11_INVOICE --max-fee 10 --fee-unit sats --execute
voltage payments send --profile prod --wallet WALLET_ID \
  --currency btc --address BITCOIN_ADDRESS --amount 1000 --unit sats --execute
```

Amounts are decimals in the unit you name with `--unit` (`msats`, `sats`, `btc`, `cents`, `usd`) and are converted to the API's integer base units exactly; a value with more precision than the unit allows is rejected. Without `--unit`, an amount is in the currency's base unit: msats for BTC and cents for USD, so `--amount 1000` is 1 sat. `--max-fee` without `--fee-unit` is in msats. `--currency` is the wallet currency for sends and the receive currency for open-amount receives. Without it, the payment reads the wallet and uses its line of credit's currency. That read needs a credential, also when the change is only described, and stderr says which currency was used. A `--unit` in another currency is then rejected, and a USD wallet's amount needs `--unit`: a cent is worth more than a sat, so an amount meant in sats would overpay. A wallet that holds an asset needs the complete body with `--data`. Fee limits cover network and provider fees only. A send notes on stderr that its fee limit excludes processing fees.

## Promote a policy check

Use `payments check` with an unquoted direct send. Omit `flow_preference`
or set it to `"direct"`. Keep the JSON file and use `payments get` with
its ID until the check is approved or fails. A check moves no funds.

To send after approval, use `payments create` with the same JSON, ID,
organization, environment and local configuration directory. Preview first.
With `--execute`, the CLI reads the ID and requires an approved send with
`check_only: true`. The approval GET and submission POST are separate.
Approval can change between them, and the server must still accept the send.

The CLI saves the promotion attempt before submitting. If interrupted, inspect
the ID even if the check still appears approved. The CLI refuses another
attempt from this journal, including after a restart. It can confirm a lost
response only when the same ID shows `direction: "send"` and an explicit
boolean `check_only: false`. This confirms submission, not settlement.
The [API snapshot](../../api/openapi.json), Payments → List and filter payments,
specifies that same-ID promotion rewrites this flag and list and detail agree.

## Hold invoices

Check the target API and CLI version first. The staging contract includes holds.
The production contract did not advertise them on 2026-12-18. On deployments with
`hold_invoice_settings`, eligible wallets allow creation by default. If you get
`feature_flag_disabled`, check the wallet and credit line preferences and ask
Voltage to check organization access. Older deployments require an administrator
to enable the line. Disabling creation preserves existing holds.

These examples assume the [staging alias](../development.md#try-a-pull-request-on-staging)
and a configured staging profile. The profile name alone does not change the
API host. Check the endpoint and wallet network before executing.

A hold invoice is a Lightning receive that you resolve later. Voltage Swaps
uses `flow_preference` on outgoing payments. Omit that field for holds.

### Check creation and capacity

Use `--scope wallet` with a wallet ID or `--scope line_of_credit` with a credit
line ID. Both `enabled` and `parent_enabled` must be true. To opt out, put
`{"enabled":false}` in `preference.json`. Use `{"enabled":true}` to restore
inheritance. This cannot undo a parent restriction.

```sh
voltage payments hold-settings get WALLET_ID --scope wallet --profile staging --json
voltage payments hold-settings get LINE_ID --scope line_of_credit --profile staging --json
voltage payments hold-settings set WALLET_ID --scope wallet --profile staging --data @preference.json --execute
```

The default is 1,000 active hold invoices per wallet, including unpaid invoices.
To change just this limit, put `{"max_active_hold_invoices":50000}` in
`policies.json`. Use any positive 32-bit unsigned integer, or `null` to restore
the default. Leaving out the field preserves it. Lowering the limit leaves
existing invoices in place. Channel capacity still applies.

```sh
voltage wallets policies update WALLET_ID --profile staging --data @policies.json --execute
voltage wallets policies get WALLET_ID --profile staging --json
```

Reads need Read permission. Writes need Write permission. Remove `--execute`
to preview a change. After a policy update returns HTTP 202, repeat the read
with bounded backoff. Look for `data.limit` on the `max_active_hold_invoices`
entry. After reset that entry disappears.

### Create and resolve

Hold invoices need a secret that only you know. Create it first with
`payments generate-preimage`. The command works offline, needs no account, and
draws 32 bytes from the operating system's random source. `--output-file` names
the new file. The file is readable only by you, is never overwritten, and holds
the bytes as 64 hex digits and a newline. The CLI decodes the 64 digits to the 32
bytes and takes the SHA-256 of those 32 bytes, never of the hex text or the
newline. The command prints only the SHA-256 hash, so the
preimage never reaches your terminal, logs or JSON output. Without `--execute`
it only previews the path.

Preimage files need owner-only access that the CLI can set and check, which it can do
on Linux and macOS (and in WSL). On native Windows it cannot guarantee that, so
`generate-preimage` and every `--preimage-file` use refuse with an error rather than
write or read a file with weaker protection. Hold invoices are not available there.

```sh
voltage payments generate-preimage --output-file hold-1.preimage --execute
voltage payments receive --profile staging --wallet WALLET_ID --currency btc \
  --kind bolt11hold --preimage-file hold-1.preimage \
  --amount 1000 --unit sats --wait ready --execute
voltage payments get PAYMENT_ID --profile staging --json
```

Use one file per invoice and keep it in a directory that only you can write to.
The CLI rejects a symlink, a file that other users can read, and a directory that
group or others can write. It reads the file only to hash it: the request carries
`payment_hash`, never the preimage. Never paste a raw preimage into a command
argument. Without a file, `--payment-hash PAYMENT_HASH` accepts a hash that your
own service computed. Persist the payment UUID with your transaction. Hosted
Checkout does not support hold invoices.

The example requests 1,000 sats. Add `--expiration 7200` for a two-hour
lifetime. On staging, `--expiration` accepts 1–7200 seconds from issuance and
defaults to 600. A quote may shorten the lifetime. An HTLC deadline can trigger
earlier cancellation. The clock does not restart on acceptance, and even two
hours cannot guarantee a particular number of Bitcoin confirmations.

Use a fixed
positive BTC or USD amount. USD credit lines require a matching, fresh quote
(`--quote QUOTE_ID`), including when the invoice amount is in BTC. Omit
`--description`. The policy check endpoint does not support holds.

A ready invoice is available to share. HTTP 202 only queues work. To check
whether the payer's funds are held, poll the payment with your credential:

```sh
voltage payments get PAYMENT_ID --profile staging --wait accepted
```

Check the returned status. `accepted` is nonterminal and the wallet has not
been credited. A regular `bolt11` payment may go straight to `completed`.
The wait also stops on `completed`, `failed` or `expired`. Never settle a
terminal payment. Use `--wait completed` to keep polling past acceptance.
Older deployments that only report `receiving` cannot confirm acceptance.

To find held payments, filter a list with `--statuses accepted`. Repeat the flag to
include other statuses. The filter applies to receives; the backend rejects it with
`--direction send`. No webhook is needed to see acceptance.

If you operate a swap service, verify your settlement condition independently
before releasing the other leg. Inspect the payment's `data.payment_request`,
`data.payment_hash`, `data.expires_at` and `data.settlement_key`. Choose **one**
authorized action. Remove `--execute` for a local preview.

```sh
# Settle: the CLI checks the hold, encrypts the preimage, and sends it once
voltage payments settle PAYMENT_ID --profile staging --preimage-file hold-1.preimage --execute
# Alternatively, cancel while the hold is open or accepted
voltage payments cancel PAYMENT_ID --profile staging --execute
```

`settle` builds the request from `--preimage-file` and does not accept `--data`.
It never sends the preimage in clear text. Before it encrypts anything it
reads the payment again with your credential, and it stops unless all of
these hold:

- the payment is a `bolt11hold` receive in your organization and environment (and
  your `--wallet`, if you pass one), still `accepted`;
- the SHA-256 of the preimage file equals `data.payment_hash`;
- `data.settlement_key` is the supported key (`rsa_3072_spki`, purpose
  `decryption`, `jwe_compact_v1`, version 1);
- a new settlement has more than 60 seconds before the signed `data.expires_at`.
  An identical retained request can be retried until that deadline.

It then encrypts the preimage and the bound IDs to the issued key as a compact JWE
(`RSA-OAEP-256`, `A256GCM`) and sends only `{"id","payload"}`, where `id` is a fresh
UUID that is also the encrypted `operation_id`. Cancellation sends no request body.

Before it sends, the CLI keeps the exact request in `settlements/PAYMENT_ID.json`
below its private configuration directory. The file holds the ID and the ciphertext,
never the preimage. HTTP 202 only queues the settlement: read the payment until it
is `completed`. After a timeout or an unclear result, read the payment first. If it
is still `accepted`, run the same command again: it resends the identical ID and
ciphertext, and the CLI never resubmits on its own. A second attempt with a changed
scope, wallet, payment hash, key or expiry is refused until you reconcile it. For a deliberately
corrected attempt, remove the retained file after you have confirmed that the first
one did not settle.

The settle and cancel request shapes (the settlement `id` and `payload`, and a
bodyless cancel) follow the backend contract merged in backend
[#2488](https://github.com/voltagecloud/backend/pull/2488) and
[#2489](https://github.com/voltagecloud/backend/pull/2489).

## Choose a wallet for an invoice

On a terminal, a payment without `--wallet` offers a wallet picker. Elsewhere, such as with `--json`, `--no-input`, or in a script, `payments send --invoice` without `--wallet` lists the organization's wallets (in the `--env` environment when one is given) and names those that could pay. A wallet qualifies when it is active, is on the invoice's network, holds the `--currency` currency (or BTC or USD without `--currency`), and has funds: its available balance plus its credit limit (`limit`) is positive, since the API lets a payment draw the balance down to minus the limit. A BTC balance's funds must also cover the invoice's amount. A USD balance pays through a quote, so its amount is not compared, and the candidate has `needs_quote: true` and a `quote` command that converts the invoice's amount with `--unit sats --to usd`; add `--quote QUOTE_ID` to the send. The invoice prefix gives the network: `lnbc` is mainnet, `lntb` testnet, `lntbs` signet, which includes mutinynet, and `lnbcrt` regtest, which no wallet uses. The error then exits with code 2. Its hint gives `--wallet ID` with the scope flags for each qualifying wallet, or says why each wallet does not qualify, naming up to five and counting the rest. Without `--env`, each wallet's flags and quote command add that wallet's own `--env`, which the payment and the quote need. An invoice whose prefix or amount the CLI cannot read is not matched, and nothing is listed. `--json` reports the same in `error.detail`:

```json
{"invoice": {"network": "signet", "amount_msats": 1000},
 "candidates": [{"wallet_id": "WALLET_ID", "name": "ops", "network": "mutinynet", "flags": "--wallet WALLET_ID --org ORG_ID", "needs_quote": false}],
 "excluded": [{"wallet_id": "OTHER_ID", "name": "treasury", "network": "mainnet", "reason": "wrong_network"}],
 "basis": "These wallets match the invoice's network and currency and have a balance. ..."}
```

`reason` is `inactive`, `wrong_network`, `wrong_currency`, `no_balance`, or `insufficient_balance` (a BTC wallet whose funds are below the invoice's amount). The list is a shortlist, not a guarantee: fees and line-of-credit rules are checked only when the payment is sent. Listing the wallets needs a credential, also when the change is only described. An on-chain send without `--wallet` reports only the missing flag.

Run a change without `--execute` to see exactly what it would send, then add `--execute` to send it. There is no confirmation prompt. See the [safety model](../concepts/safety-model.md).

## Wait for a payment

An accepted submission returns immediately with `outcome: accepted`. In human output, an accepted receive or quote then names the command that shows it, such as `voltage payments get PAYMENT_ID`. To wait, add `--wait ready` (the invoice or address exists), `--wait accepted` (funds held), or `--wait completed` (the payment settled). Waiting polls the payment, starting quickly and backing off with jitter. The API's retry hints, from the first read on, can lengthen a pause but never shorten it, so a hint of zero or a date already past does not make the CLI poll at once. It tolerates a payment that is not visible yet and stops at `--timeout`, reporting the payment ID with exit code 5 so you can keep watching:

```sh
voltage payments get PAYMENT_ID --profile prod --wait completed --timeout 120
```

## Watch payments

`payments list --watch` keeps reading the list every `--interval` seconds (default 5) until you press Ctrl-C, with the same filters as `payments list`:

```sh
voltage payments list --profile prod --wallet WALLET_ID --watch
voltage payments list --profile prod --watch --interval 2 --json
```

On a terminal it is a live table on the alternate screen, newest first, with `●` beside each payment that is new or changed since the last refresh; Ctrl-C puts your screen back and prints `Stopped watching payments.` (exit code 130). Piped or with `--json`, it writes one event envelope per payment instead: `snapshot` for each payment in the first read, then `new` or `updated` as they appear, with the payment in `data` and its ID in `id`. Each refresh reads the first page of the most recently updated payments (`sort_key=updated_at`, `sort_order=DESC`), so `--watch` cannot be combined with `--all`, `--cursor`, `--sort-key`, or `--sort-order`; more changes than one page holds (`--limit`, the API's default otherwise) between two refreshes are not all reported. A refresh that fails in transport, with a server error (5xx), or with a rate limit (429) is retried after a pause that grows up to a minute, or after the server's `Retry-After` when that is longer, and the live view says why. A `Retry-After` can lengthen the pause the watch would otherwise take, `--interval` after a refresh that worked, but never shorten it. A rejected credential (401) is resolved again once, so a saved login exchanges a fresh organization token. Any other error ends the watch. `--timeout` limits each refresh's request, not the watch, and `--quiet` also hides `Stopped watching payments.` On a terminal, rows beyond its height are left out and counted.

## Show an invoice

For a BOLT11 receive, `--qr` prints the invoice as a terminal QR code and `--copy` puts it on the clipboard as soon as it is ready. Either flag implies `--wait ready`; with `--wait completed` the invoice is shown first and polling continues to settlement. On a terminal with color the QR code is black on white with the QR spec's four-module quiet zone, so it scans on a dark theme too; with color off (`NO_COLOR`, `--color never`, `TERM=dumb`) it is the compact code, which follows your terminal's theme and may read inverted on a dark one. It appears under a bold `Scan to pay` caption with the amount, memo, and expiry when the payment has them. The caption starts with the network, its dot in the website's color (mainnet orange, mutinynet and signet purple, testnet green); the code itself stays black and white. The CLI reads the payment's wallet for its network, since mutinynet and signet invoices share a prefix, and uses the prefix if that read fails. A wait that ends at `ready` shows the code after the result, so the code stays on screen; with `--wait completed` it comes first, and the status line counts down to the expiry. Redirected stderr gets the compact code it always did.

## Quotes and lines of credit

A wallet on a USD line of credit needs a quote for every payment; without one, the API rejects the payment with `quote_required`. `voltage wallets get WALLET_ID` shows the wallet's `line_of_credit_id`, network, and balance currency.

To receive into a USD wallet, quote the USD amount to BTC, wait until `quotes get` shows a `quote` with no `error`, then receive the same USD amount with that quote:

```sh
voltage quotes create --profile prod --credit-line CREDIT_LINE_ID \
  --network mutinynet --amount 10 --unit usd --to btc --execute
voltage quotes get QUOTE_ID --profile prod
voltage payments receive --profile prod --wallet WALLET_ID \
  --currency usd --kind bolt11 --amount 10 --unit usd --quote QUOTE_ID --wait ready --execute
```

A quote converts `--amount` from the currency of its `--unit` into the `--to` currency, so the two must differ. With `--unit` and `--to`, the CLI rejects a quote whose `--unit` is already in the `--to` currency before sending it. A complete `--data` body is sent as is, and the API rejects it with `mismatch_currency`.

The quote must convert to exactly the payment's amount, or the API rejects the payment with `invalid_currency`. `voltage quotes get QUOTE_ID` shows what a quote converts to. To pay a BTC invoice from a USD wallet, quote the invoice's BTC amount with `--unit sats --to usd`. To receive a USD amount, quote it with `--unit usd --to btc`, as above.

A quote is single-use and expires; a quoted receive's expiration is capped by the quote's remaining life.

On-chain and BIP21 payments and treasury movements are features Voltage enables per organization; the API rejects them with `feature_flag_disabled` until then, and the CLI says so.

## Prices

To see what an amount is worth in the other currency, or the current BTC/USD price, use the price service (no credentials needed):

```sh
voltage price
voltage convert 10 usd --to btc
voltage convert 21000 sats --to usd --at 2026-09-01T00:00:00Z
```

A conversion reports the result in every unit of its currency (`msats`, `sats`, and `btc`, or `cents` and `usd`) together with the quote it used, including the minute the service rounded to.

Related: [requests](requests.md), [safety model](../concepts/safety-model.md), [exit codes](../reference/exit-codes.md).
