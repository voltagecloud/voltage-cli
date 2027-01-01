# Output reference

On a terminal, results are readable tables; when piped, they are JSON. `--json` forces JSON and `--output table|json|ndjson` selects explicitly.

## Read previews

Repeatable API and local reads print up to 100 rows and 65,536 bytes on stdout, including the final newline, wallet headline, styling and truncation notice. Tables say `Output truncated` even with `--quiet`. JSON and NDJSON add top-level `"truncated":true` and a `continuation` string. A preview exits successfully. Scripts that need complete results should check this flag.

- When rows or bytes were omitted locally, repeat the same command with `--full-output` to print the complete response. The preview omits the next cursor because it would skip rows. If even one result or row cannot fit, its preview keeps only a short `id` or `payment_id` when available, otherwise `null`. The envelope keeps its resource ID.
- When another page is available, add `--all` to the original list command. Keep the same filters and starting cursor or offset. On lists served in a single response, this preserves the original array or object.
- If pagination is invalid, the preview reports `Continuation unavailable` and omits the cursor. Explicit `--all` fails at that page. Bills and paginated wallets never fall back to an offset. Without a next cursor, even a short or empty page needs `has_more: false` to confirm the end.

Neither flag changes redaction. These limits exclude writes and dry runs, one-time results, login and key import, waits and invoice presentation, streams and watches, private output files, completions, dotenv output, feedback and help.

## Tables

- Tables show up to seven of the fields a list's items share (ID, name, status, amount, and similar) with aligned columns, a result count, and the next cursor.
- Amounts are shown with grouped digits: every BTC amount in sats, with up to three decimals for msats (`150,000 sats`, `1.5 sats`), so a column never mixes units, and cents as dollars (`$1,234.56`). JSON keeps the API's integer and base unit.
- A table wider than the terminal (its width, or `COLUMNS`) hides trailing columns and then shortens text cells with `…`, naming what it hid. IDs, timestamps, and amounts are never shortened.
- Table timestamps are relative to now, such as `3 minutes ago` or `in 2 days`; anything within a minute either way reads `just now`. A single resource shows the UTC time to the second with the relative time beside it, such as `2024-02-27 01:58:51 UTC (7 months ago)`. JSON keeps the exact value.
- With color on, table headers and field names are bold, a known status is colored by meaning (`completed` green, `failed` red, `sending` yellow), and so is the outcome line (`accepted`, `dry_run`). Color is added after layout, so it never moves a column; an unknown status stays plain.
- A table starts with the outcome only when it adds something, such as `accepted` or `dry_run`, or when there is no data to show.
- A single resource is shown as aligned `field  value` lines, with nested fields joined by dots. `voltage context` shows each setting as `name  value  (source)`.
- On a terminal, `voltage context` and `voltage auth status` draw those lines inside a titled card (rounded corners, or `+-|` without a UTF-8 locale). A card wider than the terminal falls back to the plain lines, and redirected output always gets them.

- With human output on a terminal, an unfiltered empty `wallets list`, `payments list`, or `webhooks list` ends with a `›` line naming the command that makes the first one, and `profiles create` ends with a command that uses the new profile (keeping `--config-dir`). The line comes after the result. `--quiet` hides it, and JSON or redirected output never has it.

`voltage` with no command, on a terminal, greets you: the wordmark, who you are signed in as (read from the configuration, without a network request), your profile, organization, and wallet when set, and three commands to try; it exits 0. When commands would reject the credential, the greeting leads with that problem instead, such as `VOLTAGE_API_KEY is empty` or `Multiple credentials are saved`, with its next step first. Off a terminal, or with `--json`, it prints its usage and exits 2 as before.

The table layout may change between releases; scripts should use JSON.

## JSON

The JSON envelope is stable:

```json
{"http_status":202,"data":null,"resource_id":"PAYMENT_ID","outcome":"accepted"}
```

API fields stay inside `data`. On paginated lists with `--all`, JSON output collects the pages into `data.pages`, and NDJSON writes one envelope per page as it arrives.

## Streams

Diagnostics, prompts, and progress go to stderr. Interactive stderr shows an animated spinner for network requests and waits, with the time waited so far on payment waits and device approval and on any wait past two seconds, and a countdown to when login stops waiting for approval (the code's expiry, or 10 minutes at most); it is cut to the terminal's width and cleared when the wait ends or is cancelled. `VOLTAGE_SPINNER=0` (or `false`) or `TERM=dumb` draws it as a still line; a Windows console without ANSI support shows none. Redirected stderr gets no spinner or control codes.

On interactive stderr a payment wait reads as a timeline: `› Payment ID accepted; waiting for completed`, one `› status · time` line each time the status changes, and a closing `⚡ Payment ID completed · 4s` (`✓ Payment ID ready` for an invoice that is ready but unpaid) or `✗ Payment ID failed · 4s` before the error. The closing line comes after the payment's record, so the outcome is the last thing on screen; for a ready invoice with `--qr`, the code follows it. Redirected stderr keeps the plain `Payment ID status: sending; waiting for completed.` lines, repeated every 15 seconds while the status holds. Symbols are Unicode when the locale is UTF-8 and `TERM` is not `dumb` or `linux` (on Windows, in Windows Terminal) and ASCII otherwise (`ok` for `✓` and `⚡`, `x`, `>`). `-q, --quiet` suppresses optional status and notices, never requested results, errors, warnings, or recovery IDs.

Human output and help are colored on a terminal: `error:` is red, `hint:` cyan, and `details:` dim, and color only marks a label, so the words read the same without it. `--color always|never` (or `--no-color`) decides; otherwise `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR_FORCE`, `CLICOLOR`, `TERM=dumb`, and whether each stream is a terminal decide, in that order, separately for stdout and stderr. Help headers and usage are Voltage orange: 24-bit with `COLORTERM=truecolor`, 256-color on a `256color` terminal, and bold elsewhere; every other color is one of the 16 basic colors your terminal theme sets. JSON, NDJSON, `--output-file`, and completions are never colored, even with `--color always`.

Errors go to stderr in the format the command uses; see [Errors](#errors) for the JSON error object and human layout. A final `next:` line (or `error.recovery_command` in JSON) gives the [recovery command](exit-codes.md#recovery-command) when one is available. A downstream consumer that closes stdout early is treated as successful pipeline completion.

## Errors

When JSON or NDJSON output is active (`--json`, `--output json|ndjson`, or piped stdout for runtime and validation errors; for command-line parse errors, pass `--json` or `-o json|ndjson`, including clustered forms such as `-qojson` before `--`), stderr receives one compact JSON line (pretty-printed below for readability):

```json
{
  "error": {
    "message": "Voltage API returned HTTP 400: Quote is required for payment",
    "exit_code": 1,
    "hint": "A wallet on a USD line of credit needs a quote for each payment. Create one with `voltage quotes create`, wait until `voltage quotes get QUOTE_ID` shows it, then pass --quote QUOTE_ID. A wallet on a BTC line of credit needs no quote.",
    "recovery_command": "voltage quotes create --help",
    "detail": {
      "http_status": 400,
      "data": {
        "error": {
          "type": "quote_required",
          "code": "required",
          "detail": "Quote is required for payment",
          "context": {
            "field": "quote_id",
            "required": true
          }
        }
      }
    }
  }
}
```

- **Envelope fields**: `error.message` and `error.exit_code` are always present. `error.hint` and `error.recovery_command` appear only when a safe hint or [recovery command](exit-codes.md#recovery-command) is available. `error.detail` is always present and is `null` when no structured detail applies.
- **API fields in `error.detail.data`**: For a non-2xx JSON response from the Voltage API, `error.detail` carries `http_status` and `data` (the parsed API response body). Structured API errors place `type`, `code`, `detail`, and `context` inside `error.detail.data.error`, alongside any sibling fields the API returns (such as `request_id`). On client errors (HTTP 4xx), when `data.error` parses with a string `detail`, `error.message` leads with it (`Voltage API returned HTTP 400: ...`); for `feature_flag_disabled`, it also notes that Voltage must enable the feature for the organization. On server errors (HTTP 5xx), the API's text stays out of `error.message` (`Voltage API returned HTTP 500`) and remains in `error.detail.data`. Other failure classes use their own `error.detail` shapes (unknown-outcome writes, pending payment waits, terminal payment records, expired logins, wallet shortlists, or failed `--all-orgs` listings).
- **HTTP status vs. exit codes**: `error.detail.http_status` is the HTTP status returned by the API; `error.exit_code` (and the process exit code) is the CLI failure class from [exit codes](exit-codes.md). HTTP `401` and `403` map to exit code `3`, and every other non-2xx HTTP status (including `400`, `404`, `422`, `429`, and `5xx`) maps to exit code `1`. An empty `2xx` body is decoded as `null` before command-specific handling; a non-empty `2xx` body that is not valid JSON exits `4`.
- **Redaction**: Known secret keys (such as `api_key`, `access_token`, `refresh_token`, `shared_secret`, `secret`, and `preimage`, matched case-insensitively at any depth) and any credential presented by the request are replaced with `[REDACTED]` in `error.message` and `error.detail`. `--show-secrets` does not disable error redaction. See [secrets and redaction](../concepts/safety-model.md#secrets-and-redaction).
- **`VOLTAGE_API_KEY` 403 `credential_sources`**: On HTTP `403` when the request used the ambient `VOLTAGE_API_KEY` environment variable (without `--profile` or `--account`), `error.detail.credential_sources` reports where the key and organization came from, such as `{"credential":"environment","organization":"flag"}` (`organization` is `"flag"` for `--org`, `"environment"` for `VOLTAGE_ORGANIZATION_ID`, or `"unset"`). Saved credentials, checkout tokens, and HTTP `401` omit `credential_sources`. Exception: when the API responds on HTTP `4xx` with `error.type` equal to `"missing_credentials"` (such as on HTTP `403` or `400`), the CLI keeps the original `http_status` and its mapped exit code (`3` for `403`, `1` for `400`), omits `credential_sources` even for `VOLTAGE_API_KEY`, and applies HTTP `401` rejection guidance — for account credentials, the HTTP `401` hint and `voltage auth status` recovery command; for checkout tokens (on `401`, `403`, or `4xx` `missing_credentials`), token-source guidance (`--token-file` or `VOLTAGE_CHECKOUT_TOKEN`/`VOLTAGE_STREAM_TOKEN`) with `error.recovery_command` omitted.
- **Non-JSON and empty responses**: An empty `2xx` body is decoded as `null` before command-specific handling (it is not an invalid-JSON error). An empty non-2xx body reports `Voltage API returned HTTP <status>` with `error.detail` set to `{"http_status":<status>,"data":null}` (plus `credential_sources` on a `403` to `VOLTAGE_API_KEY`). A non-empty non-JSON body (such as an HTML gateway page) is omitted rather than echoed: `error.message` is `HTTP <status>: non-JSON response omitted`, and the exit code is `4` for `2xx`, `3` for `401`/`403`, and `1` for other non-2xx. For these non-JSON responses, `error.detail` is `null` on reads and non-2xx responses — except on HTTP `403` to `VOLTAGE_API_KEY`, which still reports `{"http_status":403,"data":null,"credential_sources":{...}}`, and on submitted mutations whose `2xx` non-JSON transport failure is wrapped with the unknown-outcome detail — while credential hints and any applicable recovery command still apply (checkout token rejections omit `error.recovery_command`). Responses over 64 MiB or interrupted mid-body exit `4` (with `error.detail: null` on reads, or the unknown-outcome detail on writes). A checkout event stream that returns a non-2xx status reports `Event stream returned HTTP <status>` with `error.detail: null`, the same HTTP-to-exit-code mapping, and checkout token guidance (omitting `error.recovery_command`) on `401`/`403`.
- **Network failures and timeouts**: When no HTTP response arrives, the command exits `4` with no `http_status`, naming the failure class (connect timeout after the fixed 10-second connect limit, response timeout at `--timeout` or the auth service's fixed 30-second limit, TLS handshake failure, connection failure, or closed connection) without exposing raw transport errors. Failed reads report `error.detail: null`, suggest retrying or checking the URL, network, or TLS trust, and set `recovery_command` to `voltage context`. Writes that fail on transport report `error.detail` with `outcome: "unknown"`, the resource and scope IDs, and an action to query the original ID before resubmitting; `recovery_command` names that lookup when known, and timeouts or dropped connections never advise retrying blindly. Payment wait and `--all` pagination deadlines exit `5`; a timed-out payment wait reports `{"resource_id":"<UUID>","outcome":"pending"}` in `error.detail` and its lookup command in `recovery_command`.
- **Human output**: Human errors on stderr start with `error: <message>`, followed by `hint:` when present, an indented `details:` block of `field  value` lines (nested fields joined by dots) when structured detail adds information, and a final `next:` line when a recovery command is available. For API errors with a `data.error` object, `details:` unwraps `data.error` alongside sibling fields (such as `request_id`), and on HTTP 4xx omits `data.error.detail` when `error:` already shows that reason (keeping it when `error:` does not, such as on 5xx or untyped errors). Empty or `null` details and details that repeat the hint (such as a BOLT11 wallet shortlist) omit `details:`. On an interactive terminal, labels are colored per [Streams](#streams), API text is stripped of control, bidirectional, and invisible characters, and a described change without `--execute` (exit code `6`) prints `› Send it: add --execute, or set VOLTAGE_EXECUTE=1` instead of `error:`.

Related: [scripting](../guides/scripting.md), [safety model](../concepts/safety-model.md#secrets-and-redaction), [exit codes](exit-codes.md).
