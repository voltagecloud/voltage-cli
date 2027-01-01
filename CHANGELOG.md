# Changelog

User-visible changes to `voltage`, newest first. Each pull request that changes what users see adds a line under **Unreleased**; see [AGENTS.md](AGENTS.md).

## Unreleased

## 0.4.0 - 2027-01-04

### Output

- Repeatable reads now preview up to 100 rows and 65,536 bytes on stdout. Use `--full-output` for one complete response or `--all` for the entire list.
- Bills and paginated wallets now report `Continuation unavailable` when a short or empty page lacks both a next cursor and explicit confirmation that the list ended.

### Error recovery

- Recoverable errors now suggest a single read-only command on stderr. Machine errors include the same optional `error.recovery_command`. Payment lookups use the original ID even when the submission outcome is unknown.
- Payment conflicts point to the original payment and scope. Checkout token read errors explain how to fix the input. Parse errors honor clustered output flags such as `-qojson`.
- Confirmed `checkout_origin_forbidden` (HTTP 403) errors on `checkout sessions get`, `checkout streams create`, and `checkout events watch` now guide users to `--origin` and `voltage checkout sessions allowed-origins`; `checkout sessions get` suggests the read-only `voltage checkout sessions allowed-origins SESSION_ID` recovery command (#193).
- `checkout streams create` 401 and 403 rejections now give checkout-specific token guidance and omit `recovery_command` instead of falling back to `voltage auth status` (#193).
- `checkout events watch` now exits 5 with a timeout message (and no `voltage context` recovery command) when `--timeout` elapses after connecting, keeping exit 4 for real disconnects and preconnection failures (#193).

### Security

- Update `rustix` to 1.1.6, `zbus` and `zbus_macros` to 5.19.3, `zvariant` to 5.15.2, and `serde` to 1.0.230, addressing RUSTSEC-2026-0486, RUSTSEC-2026-0724, RUSTSEC-2026-0740, RUSTSEC-2026-0741, and RUSTSEC-2026-0752 (#191) and refreshing locked dependencies.
- Redact submitted `checkout_tokens` from `checkout streams create` error responses (#193).

### Other changes

- Switching from file storage to the keychain now reuses the new login for profile discovery within the same process. The OS can still prompt for keychain access.

## 0.3.0 - 2026-12-22

### Hold invoices

- `payments settle --help` now shows only the supported `--preimage-file` input and removes the incorrect advice to supply a JSON body.

- `payments list --statuses accepted` (alone or repeated with other statuses) and `payments summary --statuses accepted` filter on the new `accepted` receive status, which a hold reports between `receiving` and `completed`. The backend rejects it together with `--direction send`.
- `payments generate-preimage --output-file PATH --execute` creates a private, never-overwritten file with 32 random bytes for a hold invoice, offline, and prints only its SHA-256 hash. `payments receive --kind bolt11hold --preimage-file PATH` sends that hash, never the preimage. A preview writes nothing. Hold preimage files are refused on native Windows, where owner-only files cannot be guaranteed; use WSL. The preimage file and the payment hash record are flushed to disk, with their directories, before a hash is shown or a request is sent.
- `payments get PAYMENT_ID --wait accepted` stops on acceptance or a terminal status. `--wait completed` continues past acceptance.
- `payments cancel` sends no request body. `payments settle PAYMENT_ID --preimage-file PATH` replaces `--data`: it checks the hold, the preimage hash, the issued key, the signed expiry and the authenticated payment status (`accepted`), encrypts the preimage (compact JWE, RSA-OAEP-256 with A256GCM), keeps the exact request, and sends only `{id, payload}`. Run it again after an uncertain result to resend the identical request.
- Set a wallet's hold limit above 100 with `wallets policies update`. Any positive 32-bit unsigned integer is valid. Send null to restore the 1,000-invoice default.
- Check hold expiry (1–7200 seconds) and wallet capacity before submitting. Use `payments hold-settings get` and `set` to manage wallet and credit line preferences on supported deployments.
- Create fixed hold invoices with `payments receive --kind bolt11hold --payment-hash HASH`, then use `payments settle` with an encrypted body or `payments cancel` on supported deployments. Added `wallets summary` from the same API snapshot.

### Security

- Security: update `serde_json` to 1.0.157 and `url` to 2.5.9, which fix RUSTSEC-2026-0592 (stack overflow on nested `blob:` URLs, reachable through `--origin`), RUSTSEC-2026-0650 (stack overflow parsing hostile JSON), and RUSTSEC-2026-0649 and RUSTSEC-2026-0659 (not reachable in this CLI).
- `ctutils` 0.4.5, whose constant-time comparisons no longer branch on secret values (RUSTSEC-2026-0385). It reaches the CLI through `sha2` and `digest`.

### Other changes

- `voltage context --format env` prints the effective organization, environment, and wallet as `VOLTAGE_*` dotenv lines, the names the `voltage-api` agent skill's helper reads, so a profile's scope can be handed to it. It leaves out unset values, never prints a credential, and fails with exit code 2 when more than one environment is selected.
- A command that ignores a set `VOLTAGE_*` variable, because `--profile` or a flag such as `--wallet` takes precedence, says so on stderr with one `warning:` line per variable, even with `--quiet`. Before, only `voltage context` reported it, so the CLI and a tool that lets the variable win could act on different wallets in one shell. Stdout is unchanged. `auth import-key` and `profiles create`, which save what their flags name, do not warn about the flags they were given.
- `organizations list`, `environments list`, and `profiles list` accept `--all` and ignore it, like the other lists that return every item at once. Before, they rejected it.
- Filter `payments list` with `--check-only true|false`, and `wallets ledger list` with `--event-type adjustment`, from the refreshed API contract. Omit `--event-type` for payment ledger entries. Filters carry across pagination.
- `webhooks test WEBHOOK_ID` without `--data` sends a test event, with a new `delivery_id` and a payload of type `test` and event `created`. Before, it failed with "This operation requires --data". `--data` still sends your own payload.
- A list that returns every item in one response, such as `wallets list`, accepts `--all` and ignores it, because there are no more pages. Before, it rejected `--all`. `--all` still pages through lists that take `--limit`.
- A command that acts on one wallet, such as `wallets get`, also takes the wallet as `--wallet ID`. If the argument and `--wallet` name different wallets, the command stops. Without either, the error names both ways to pass it. A profile's or `VOLTAGE_WALLET_ID`'s wallet is never used, so a delete always names its wallet.
- A request that gets no response says why: a timeout (for the auth service, its fixed 30-second limit, which `--timeout` does not change), a connection not made within the 10-second connect limit (which `--timeout` does not change), a failed TLS connection, a connection that could not be made, or one that closed early. A hint names the next step. A write that timed out or closed early may have been applied, so its hint says to look up the resource ID before running the command again, never to retry. This covers API, auth, price, and checkout stream requests, which before said only that the request failed.
- `--output-file` on a path that already exists says so and suggests a new path, instead of showing an OS error; any other refusal keeps its cause and gets the same hint. Both say that no change was sent.
- `-o` is short for `--output`, as in `voltage wallets list -o json`.
- Color on a terminal: help, `error:`, `hint:`, and `details:` labels. `--color auto|always|never` (or `--no-color`) decides, else `NO_COLOR`, `CLICOLOR_FORCE`, and `CLICOLOR`. JSON is never colored.
- An animated spinner on interactive stderr, with the time waited after two seconds; `VOLTAGE_SPINNER=0` keeps it still. A payment wait on a terminal reads as a timeline: one line per status change and a closing `✓` or `✗` line.
- `voltage login` on a terminal shows the verification URL as a clickable link, the code in bold, a countdown to the code's expiry, and a closing `✓ Logged in as EMAIL` line.
- A change described without `--execute` starts, on a terminal, with what it would do and the values it would use (`! Not sent: this would send a payment`) and ends with how to send it, instead of an `error:` line. Exit code 6 is unchanged.
- Human output shows amounts with grouped digits, every BTC amount in sats (`150,000 sats`, `1.5 sats`) and cents as dollars (`$1,234.56`), and table timestamps relative to now (`3 minutes ago`); single resources show the UTC time with the relative time beside it. With color on, headers and field names are bold and known statuses are colored. JSON is unchanged.
- Help headers and usage are Voltage orange where the terminal draws 256 or 24-bit color, and bold elsewhere. `FORCE_COLOR` is honored: `0` or `false` turns color off, other values turn it on when redirected; `--color` and `NO_COLOR` still win.
- A successful `voltage login` on a terminal shows the `voltage` wordmark, a lightning bolt beside the name in Voltage orange, above `✓ Logged in as`.
- `voltage context` and `voltage auth status` draw their fields in a titled card on a terminal, with sources dimmed. Redirected output is unchanged.
- `voltage wallets get` on a terminal leads with the wallet's name, its balances (with a USD estimate on mainnet), and a 14-day sparkline of completed payments.
- `--qr` on a terminal draws the invoice black on white with a quiet zone, so it scans on dark themes, under a `Scan to pay` caption with the amount, memo, and expiry, and after the result so it stays on screen; `--wait completed` counts down to the expiry. The caption leads with the network, its dot in the website's color.
- A payment that settles on a terminal closes with `⚡ Payment ID completed` instead of a check mark, printed after the payment's record so it stays on screen.
- `voltage payments list --watch` follows payments until Ctrl-C: a live table that marks new and changed payments on a terminal, or one `snapshot`, `new`, or `updated` event per payment when piped or with `--json`. `--interval` sets the refresh (default 5 seconds). A server's `Retry-After` can lengthen the pause between refreshes but never shorten it, and `payments get --wait` (`ready`, `accepted`, or `completed`) follows the same rule when it polls.
- `voltage` with no command, on a terminal, greets you with the wordmark, who you are signed in as, your saved scope, and commands to try; off a terminal it is still a usage error. An empty wallet, payment, or webhook list, and a new profile, end with a `›` line naming the next command.
- A command reads a saved login's or API key's secret from the OS credential store once, instead of once for each lookup, so macOS asks for keychain access at most once per command. A login refresh still reads it again under the credential lock, to see a refresh that another command saved.
- `voltage feedback` prints a link that opens a new GitHub issue with the CLI version, platform, and the misbehaving command's words and flag names (never their values) filled in, and a link to search existing issues first. On a terminal it opens the link in your browser instead of printing it, unless `--no-browser`; off a terminal, with `--no-input`, or with `--json` it never does, marks the report as agent-written, and returns the title, body, and labels for `gh issue create`. After a panic, the CLI prints the same kind of link with the source line and a scrubbed message.
- Browse with the pickers: on a terminal, `voltage wallets get`, `wallets ledger list`, `wallets policies get`, and `wallets payments summary` without a wallet ID open the wallet picker and show the wallet you pick. New `voltage organizations get` and `voltage environments get` show the organization or environment the scope selects, and on a terminal pick it when none is selected. Wallet changes still name their wallet. Off a terminal, or with `--json` or `--no-input`, nothing is asked and a missing ID fails as before.
- The hidden API-key prompt of `voltage auth import-key` is shown on stderr, accepts Ctrl-U to clear what was typed, and restores the terminal after Ctrl-C on every platform. Ctrl-C there exits 130 with `Interrupted before any resource change was submitted`, as it did on Unix. A key longer than 1,000 bytes is refused with exit 2 instead of being read without limit, and the rest of such a paste is discarded so that it never reaches the shell.

## 0.2.0 - 2026-10-22

Commands that change something now only describe the change (exit code 6) unless `--execute` or `VOLTAGE_EXECUTE=1` asks to send them: add one of them to scripts that send payments or make other changes. Also new: `voltage context`, interactive pickers, `--no-input` and `--quiet`, and errors that name the next command.

### Added

- Pick a missing organization, environment, or wallet from a list on a terminal.
- `voltage context` shows the effective profile, scope, credential, API and auth URLs, and where each came from.
- Changes are only described (exit code 6) unless `--execute` or `VOLTAGE_EXECUTE=1` asks to send them; the description is built offline and sends nothing.
- `--no-input` and `--quiet`, with interrupt-safe progress and the time waited so far on payment waits and device approval.
- `voltage --version` shows the git build.
- A payment without `--currency` uses its wallet's line of credit currency, and its `--unit` must be in that currency. An amount without `--unit` is in the currency's base unit (msats or cents), except on a USD wallet read this way, which needs `--unit`. `--max-fee` without `--fee-unit` is in msats.
- Every command that changes something has examples in `--help`, and every command links its guide.
- Guides for wallets, webhooks, troubleshooting, and getting started, and references for global flags, environment variables, and configuration.
- A command that takes a resource ID as an argument also accepts `--id ID`, so the flag that `quotes create` and `payments send` take works there too. It takes one of the two, and its usage line shows both, as in `voltage quotes get <QUOTE_ID|--id <ID>>`.
- In human output, an accepted `payments receive` or `quotes create` names the command that shows the invoice, address, or quote, with the organization, environment, and account that the command used.
- A 403 to `VOLTAGE_API_KEY` says that the key came from that variable and where the organization came from, and suggests `--account NAME` or unsetting the variable. `--json` reports both as `error.detail.credential_sources`.
- Without a picker, `payments send --invoice` without `--wallet` names the wallets in scope that match the invoice's network and currency and have funds, counting their credit limit, with `--wallet ID` and the scope flags ready to paste, or says why each wallet does not qualify. A BTC wallet's funds must cover the invoice's amount, and a USD wallet comes with the quote it needs. `--json` reports them in `error.detail`. The list is a shortlist, not a guarantee.
- Without `--env`, each wallet the shortlist names comes with its own `--env`, in its flags and its quote command, so the pasted command does not fail for a missing environment. The hint names at most five wallets that do not qualify; `--json` lists all of them.
- `wallets list --all-orgs` lists the wallets in every organization a browser login can see, with an organization column, by reading the organizations in parallel. When some organizations fail, the others are listed and the command then fails, naming each failed organization in `error.detail.failed_organizations`.
- The wallet picker shows a wallet's currency when its balances report one, and typing a currency filters on it. A wallet with no balance yet shows no currency.

### Changed

- On a terminal, `voltage login` offers to save a profile pinned to an organization and environment, and the picker takes the only organization or environment without asking. A wallet is still always asked for. Nothing changes off a terminal, with `--json`, or with `--no-input`.
- `voltage login` under a saved name replaces that login when it is the same user at the same auth URL, and revokes the replaced session. A different user is still refused. With `--account NAME`, a name saved for an API key or for another auth URL is refused before the browser step. An expired or revoked login's hint is now only `voltage login --account NAME`. A saved login whose secret cannot be read is refused, also before the browser step, with a hint that names `voltage logout --local --account NAME`, and `logout --local` removes an account whose secret is already gone or cannot be removed, with a warning for the latter. Without `--credential-store`, a replaced login keeps its credential store, and a new login uses the keychain. `voltage login --json` reports `replaced: true` when the login replaced a saved one. When a replacement cannot be saved, the replaced login stays saved, and the error says so if it could not be restored.
- Human tables fit the terminal width, and all API text is scrubbed of terminal control characters.
- Each item of a string list gets its own line in human output.
- A saved login the auth service no longer accepts reports `credential_problem: login_expired` in `--json` `error.detail`. `voltage context` cannot detect it, because it makes no network request.
- Errors name the next command: missing scope names the command that lists IDs, credential and profile errors list the saved names, HTTP 401 and 403 point to `voltage auth status` and `voltage context`, and `quote_required` points to `voltage quotes create`.
- An API rejection's error leads with the API's reason, and human output shows the rest of the API error as field/value lines instead of JSON.
- `-h` shows usage and options; `--help` adds notes, examples, and the guide link.
- A USD payment without a quote names `--quote QUOTE_ID` and how to create one, and an `invalid_currency` rejection of a quoted amount says how to quote the payment's exact amount.
- `quotes create` rejects a `--unit` already in the `--to` currency before sending it, and its help says which currency each flag names.

### Fixed

- TLS certificate checks reject the distrusted emSign intermediates: `rustls-webpki` 0.103.16 and `webpki-root-certs` 1.0.10 (RUSTSEC-2026-0382, RUSTSEC-2026-0383).
- Help and README examples for changes include `--execute`, so copying one sends it.
- `voltage auth import-key` removes the saved key again when it cannot save the configuration, as `voltage login` does, and reports a name in use with the same message.

## 0.1.0 - 2026-09-18

First release: a command for every Voltage API operation, browser login and API keys, profiles, payment waits with a request journal, hosted checkout, prices, and signed release artifacts.
