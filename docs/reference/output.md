# Output reference

On a terminal, results are readable tables; when piped, they are JSON. `--json` forces JSON and `--output table|json|ndjson` selects explicitly.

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

API fields stay inside `data`. With `--all`, JSON output collects the pages into `data.pages`, and NDJSON writes one envelope per page as it arrives.

## Errors

API errors keep their codes in JSON output. With `--json`, or when stdout is not a terminal, an error is one JSON object on stderr. When the API rejects a request, `error.detail.http_status` is the HTTP status, and `error.detail.data` is the API's response body. That body includes the API's error `type`, `code`, `detail`, and `context`, and any other fields the API sends, such as a request ID. The CLI does not rename, remap, or remove these fields. The only change is that it replaces secret values with `[REDACTED]`: the value of a field such as `api_key` or `access_token`, and the credential the request sent wherever it appears in a string.

```json
{"error":{"message":"Voltage API returned HTTP 400: Quote is required for payment","exit_code":1,"hint":"A wallet on a USD line of credit needs a quote for each payment. ...","detail":{"http_status":400,"data":{"error":{"type":"quote_required","code":"required","detail":"Quote is required for payment","context":{"field":"quote_id","required":true}}}}}}
```

- Branch on `error.detail.http_status` and `error.detail.data.error.type` or `.code`. These values come from the API unchanged.
- `exit_code` is the CLI's failure class, not the HTTP status: 3 for HTTP 401 and 403, and 1 for other API errors. See [exit codes](exit-codes.md).
- `message` and `hint` are written for people and can change between releases. Do not match on them.
- When the CLI uses `VOLTAGE_API_KEY`, an ordinary JSON 403 includes `credential_sources` alongside `data` in `error.detail`. If the API response body sets `error.type` to `missing_credentials`, `error.detail.http_status` stays `403`, but the CLI omits `credential_sources` entirely, even for `VOLTAGE_API_KEY`.
- A response body that is not JSON, such as an HTML error page from a proxy, is omitted. `message` is `HTTP STATUS: non-JSON response omitted`, and `error.detail` is `null`, so the status is only in `message`. A 403 to `VOLTAGE_API_KEY` is the exception: its `error.detail` is `{"http_status":403,"data":null,"credential_sources":{...}}`, with a `null` `data` because the body was omitted. A non-JSON body on a success status (2xx) is a transport failure, exit code 4. An error status with an empty body has `data: null` in a normal `error.detail`.
- A request that gets no response, such as a timeout or a failed connection, has no `http_status`. It exits with code 4 or 5.
- Human output shows the API's error as `details:` lines, without the reason that `error:` already gives. Use JSON to get the complete response.

## Streams

Diagnostics, prompts, and progress go to stderr. Interactive stderr shows an animated spinner for network requests and waits, with the time waited so far on payment waits and device approval and on any wait past two seconds, and a countdown to when login stops waiting for approval (the code's expiry, or 10 minutes at most); it is cut to the terminal's width and cleared when the wait ends or is cancelled. `VOLTAGE_SPINNER=0` (or `false`) or `TERM=dumb` draws it as a still line; a Windows console without ANSI support shows none. Redirected stderr gets no spinner or control codes.

On interactive stderr a payment wait reads as a timeline: `› Payment ID accepted; waiting for completed`, one `› status · time` line each time the status changes, and a closing `⚡ Payment ID completed · 4s` (`✓ Payment ID ready` for an invoice that is ready but unpaid) or `✗ Payment ID failed · 4s` before the error. The closing line comes after the payment's record, so the outcome is the last thing on screen; for a ready invoice with `--qr`, the code follows it. Redirected stderr keeps the plain `Payment ID status: sending; waiting for completed.` lines, repeated every 15 seconds while the status holds. Symbols are Unicode when the locale is UTF-8 and `TERM` is not `dumb` or `linux` (on Windows, in Windows Terminal) and ASCII otherwise (`ok` for `✓` and `⚡`, `x`, `>`). `-q, --quiet` suppresses optional status and notices, never requested results, errors, warnings, or recovery IDs.

Human output and help are colored on a terminal: `error:` is red, `hint:` cyan, and `details:` dim, and color only marks a label, so the words read the same without it. `--color always|never` (or `--no-color`) decides; otherwise `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR_FORCE`, `CLICOLOR`, `TERM=dumb`, and whether each stream is a terminal decide, in that order, separately for stdout and stderr. Help headers and usage are Voltage orange: 24-bit with `COLORTERM=truecolor`, 256-color on a `256color` terminal, and bold elsewhere; every other color is one of the 16 basic colors your terminal theme sets. JSON, NDJSON, `--output-file`, and completions are never colored, even with `--color always`.

Human errors start with `error:`, which leads with the API's reason when it rejects a request with a client error (HTTP 4xx), and may include a safe `hint:` and an indented `details:` block of `field  value` lines. `--json` reports the complete API response in `error.detail` (see [Errors](#errors)), and makes command-line parse errors machine-readable as well as runtime errors. A downstream consumer that closes stdout early is treated as successful pipeline completion.

Related: [scripting](../guides/scripting.md), [safety model](../concepts/safety-model.md#secrets-and-redaction).
