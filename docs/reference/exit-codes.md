# Exit codes

| Code | Meaning |
|---|---|
| 0 | Success, or an accepted submission without waiting |
| 1 | The API rejected the request or a payment failed |
| 2 | Invalid invocation or configuration |
| 3 | Authentication or authorization failure |
| 4 | Transport failure or a submission with an unknown outcome |
| 5 | A wait or pagination deadline passed |
| 6 | A change was described but not sent: pass `--execute` or set `VOLTAGE_EXECUTE=1` |
| 130 | Interrupted |

## Recovery command

Human errors on stderr can end with one `next:` line. JSON and NDJSON errors on stderr carry the same command as a string in `error.recovery_command`, without the label. The field is absent when there is no safe command. `--quiet` keeps errors. Read the message, hint and detail for context. Treat those as text, never as shell input.

On parse errors, clustered options such as `-qojson` select JSON too. Options after `--` do not select a format.

For example, an invalid amount flag on a send can lead to `next: voltage payments send --help`. The help command cannot submit a payment. Missing scope can lead to a discovery command, and account errors can suggest `voltage auth status` or `voltage context`. A transport error without a submitted change can suggest checking context even when the network is down.

After an interrupted submission, timeout or lost reply, check the original [payment ID](../concepts/safety-model.md#payment-ids-and-the-request-journal). A lookup such as `voltage payments get PAYMENT_ID --org ORG_ID --env ENV_ID` uses the actual request UUIDs. A missing record does not prove the payment failed. Never repeat a write based on a timeout or a missing record. Confirm the outcome first.

If a changed amount or scope conflicts with a journaled payment, the lookup uses the original organization and environment. The CLI refuses the conflicting write.

Run the command with the same service, credentials and scope. Recovery commands omit free-form values such as URLs, profile names and account names. Restore any necessary overrides yourself. Review commands before running them.

For checkout token errors, check the token file, stdin, environment variable, or `checkout_tokens` request body directly. When `checkout sessions get SESSION_ID` fails with `checkout_origin_forbidden`, the recovery command suggests `voltage checkout sessions allowed-origins SESSION_ID` using the validated local session ID; `checkout streams create`, `checkout events watch`, and checkout watch timeouts omit `recovery_command`. An uncertain change without a known lookup requires checking the original resource or contacting support. Neither gets a recovery command. A description without execution (6) and an interruption without a known lookup (130) also omit it. Stopping a watch keeps its usual stop notice.

## Hints

Many errors for exit codes 2 and 3 carry a `hint:` (or `error.hint` with `--json`) that names the next command: the discovery command for a missing `--org`, `--env`, or `--wallet`, the wallets that could pay a BOLT11 invoice for `payments send --invoice` without `--wallet` (in `error.detail` with `--json`), the saved credential and profile names for an unknown or ambiguous selection, `voltage login --account NAME` for an expired or revoked login, `voltage logout --account NAME` and then `voltage login --account NAME --auth-url URL` to move a browser login to a different auth URL, `voltage auth status` for a rejected account credential (HTTP 401), and `voltage context` for an account credential that cannot reach the selected scope (HTTP 403). A 403 to `VOLTAGE_API_KEY` instead names that variable and where the organization came from, and suggests `--account NAME` or unsetting the variable; `--json` reports both sources as `error.detail.credential_sources`. A confirmed `checkout_origin_forbidden` (HTTP 403) points to `--origin` and `voltage checkout sessions allowed-origins`, while other rejected checkout requests point to `--token-file`, `VOLTAGE_CHECKOUT_TOKEN`, `VOLTAGE_STREAM_TOKEN`, or `checkout_tokens` in the request body, never to the account credential. A payment rejected with `quote_required`, or a USD payment without `--quote`, points to `voltage quotes create`, and a payment rejected with `invalid_currency` for a quoted amount says how to quote the payment's exact amount.
